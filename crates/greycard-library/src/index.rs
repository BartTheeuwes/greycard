//! Indexing: a folder's files against the rows the index holds for
//! it, as little read as the rules allow.
//!
//! The rules, in the order they are tried for each file on disk:
//!
//! 1. A row at this path with the same size and mtime: the file is
//!    not read. Its sidecar is looked for, read (it is small) and
//!    hashed, and when that is not the sidecar the row knows — a
//!    different place or different bytes, or none where there was
//!    one — the meta is written again and only the meta.
//! 2. A row at this path with another size or mtime: the file
//!    changed on disk, and is hashed and probed again.
//! 3. No row at this path: the file is hashed. A row with that hash
//!    whose file is gone from a folder that is still there is this
//!    file moved, and keeps its id and its EXIF; only its path and
//!    its meta are written. A row whose whole folder is gone is not
//!    a move's other end — the folder is on a drive that is not
//!    mounted, as likely as not — so the file is a copy, and a new
//!    row. Otherwise the file is probed and a row is added.
//!
//! What was in the folder's rows and not on disk is marked missing,
//! with the time, and kept: a move to a folder not yet indexed is
//! found when that folder is, from the missing row's hash. A folder
//! that is gone marks its rows missing the same way, from its parent
//! or from a pass over the tree above it.
//!
//! A file the probe cannot read is still a row, with no EXIF, so it
//! is listed by name and rating with the rest; the error is in the
//! report. It is not retried until the file changes. A file whose
//! data makes the decoder panic is the same case: the panic is
//! caught at the file and never takes the folder with it.
//!
//! The pass works in batches of [`BATCH`] files, or of a second,
//! each in two phases: the files are stat'd, hashed and probed with
//! no transaction open, then the batch's rows are written in one
//! short write transaction taken as a write from the start. So a
//! listing never waits, and a second writer — another pass, or the
//! editor's [`Library::index_file`] after a save — gets in between
//! batches rather than polling a lock that is never free. A folder
//! found empty on disk with rows in the index under it is left as it
//! was and counted unavailable: an unmounted drive leaves its mount
//! point behind, and marking a shoot missing because its disk is in
//! a drawer would be Lightroom's exclamation mark.
//!
//! A folder on a network mount ([`Library::set_network`]) has its
//! first phase read ahead, a few files at once and each read under a
//! limit (the `far` module): a read that does not answer stops the pass
//! where it was ([`Report::unanswered`]), its row and those after it
//! kept as they were, to be taken up there once the read is back. A
//! Lightroom take there is made on a thread of its own beside the
//! reads ahead, a few at once, and reads again from what they read
//! (`greycard_core::kept`): an XMP and a raw's metadata once a frame.
//!
//! A pass over a share also records where the share is mounted (the
//! `mounts` table): the highest folder above it on its device. Once
//! nothing is mounted there (the mount point gone, or a bare local
//! folder on its parent's device), the share is away, as one that does
//! not answer is: a pass under it that would read local folders as the
//! share's, a folder pass or a walk, is refused with nothing marked
//! ([`crate::nothing_mounted`]). The caller's mount table cannot say
//! so: once the share is unmounted its folders are local to it.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use greycard_core::kept::Names;
use greycard_edit::baseline::FrameStart;
use greycard_edit::meta::{Meta, Place as MetaPlace, Position};
use greycard_edit::{CopyIs, Placement, Sidecar};
use rusqlite::{Connection, Transaction, TransactionBehavior, params};

use crate::far::Far;
use crate::{
    Error, Exif, FileMosaic, Library, Result, StyleTags, canonical, canonical_file, filter, hash,
    mtime_of, now_secs, path_bytes, path_from_bytes, path_text,
};

pub(crate) mod owed;

/// Files a transaction holds before it is committed.
pub const BATCH: usize = 50;

/// The longest a transaction is held.
const BATCH_TIME: Duration = Duration::from_secs(1);

/// Where an index run is, for a progress bar: `done` of `total`
/// files in this folder, the one about to be looked at.
#[derive(Debug, Clone, Copy)]
pub struct Progress<'a> {
    pub done: usize,
    pub total: usize,
    pub path: &'a Path,
    /// Rows this folder's pass has written so far, added, moved,
    /// changed, refreshed or back: whether there is anything new for
    /// a window to read.
    pub written: usize,
    /// Of those, rows added, moved, or back, and rows marked missing:
    /// what changes which files are where, and so a root's tree and its
    /// counts. A sidecar's refresh (a rating) is in `written` alone.
    pub placed: usize,
    /// Files whose size and time the disk gave so far on this library's
    /// connection, over every folder and pass, whatever came of them
    /// after (a raw the decoder refused is counted): the files reached on
    /// the disk, which a dead disk's failing reads are not. It only grows,
    /// so a folder's last file shows in the next folder's first word.
    pub read: usize,
    /// In a tree's walk, the files of the folders it has done; none in a
    /// folder's own pass.
    pub walked: usize,
    /// The files the index held under the walk's root when it began, for a
    /// root walked whole before ([`Library::walked_whole`]); none on a
    /// first walk, whose end is not known, and in a folder's own pass.
    pub held: usize,
}

impl Progress<'_> {
    /// How far a walk over a root walked whole before has got: files looked
    /// at, of those the index held when it began. A root that grew since
    /// stops at the whole; one that shrank ends short of it.
    pub fn of_root(&self) -> Option<(usize, usize)> {
        (self.held > 0).then(|| ((self.walked + self.done).min(self.held), self.held))
    }
}

/// What an index run did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// Files not in the index before.
    pub added: usize,
    /// Files found under a new path by their hash.
    pub moved: usize,
    /// Those files, by the path the row had and the one it has now: a
    /// stack whose member was at the old path follows it.
    pub moved_files: Vec<(PathBuf, PathBuf)>,
    /// Folders found renamed, by the folder the rows had and the one
    /// their files are in now: a folder gone, and one whose rows came
    /// live (added, or back from missing) holding more than half its
    /// files by name and content hash, the two found by this pass or
    /// one a few minutes before it on the same connection
    /// ([`Renames`]). The index keeps such files as rows of their own,
    /// the old ones missing, since a folder gone is what an unmounted
    /// drive looks like too; a stack in the old folder follows to the
    /// new.
    pub moved_folders: Vec<(PathBuf, PathBuf)>,
    /// Of those, the ones whose sidecar was left behind at the old
    /// path and carried to the new one by the pass.
    pub carried: usize,
    /// Files whose size or mtime changed, read again whole.
    pub changed: usize,
    /// Those files, by path: whose pictures are to be made again.
    pub changed_files: Vec<PathBuf>,
    /// Of those, the ones whose content hash changed with them: another
    /// tool rewrote the file in place (a metadata write moves the head
    /// and the size). A collection that holds the old hash takes the
    /// new one from here, by the path.
    pub rehashed: Vec<Rehash>,
    /// Files unchanged whose sidecar changed: the meta written again.
    pub meta_refreshed: usize,
    /// Files whose row was right already.
    pub unchanged: usize,
    /// Files unchanged whose maker's tags were read for the first
    /// time: rows from a library made before the tags were indexed.
    /// Counted among `unchanged` as well.
    pub styled: usize,
    /// Frames whose preview was scored after the pass
    /// ([`crate::score`]); a pass itself scores none.
    pub scored: usize,
    /// Files back at a path the index had marked missing.
    pub returned: usize,
    /// Rows whose file, or whose whole folder, is gone.
    pub missing: usize,
    /// Rows a tree pass forgot because their folder lies in another
    /// program's package below the root, which the walk does not go
    /// into ([`greycard_core::decode::is_package`]): indexed before the
    /// walk passed over packages, and forgotten once a root. Only the
    /// rows; nothing on the disk, and no archive write owed.
    pub forgotten: usize,
    /// Folders found empty on disk with rows in the index under
    /// them: a drive not mounted, its mount point left behind, as
    /// likely as a shoot deleted, so left as they were.
    pub unavailable: Vec<PathBuf>,
    /// Files that could not be read, and why; each has a row anyway
    /// when it could be hashed. A folder a tree pass could not read is
    /// here too, and in `unreadable`.
    pub errors: Vec<(PathBuf, String)>,
    /// Folders under the pass's own that it could not read (no
    /// permission, a mount gone bad), left as they were.
    pub unreadable: Vec<PathBuf>,
    /// Of `unreadable`, those whose error can pass ([`may_pass`]): a disk
    /// that dropped and comes back, across a sleep. Worth a later walk;
    /// one locked is not.
    pub may_pass: Vec<PathBuf>,
    /// The walk met folders gone that may have gone with its root's disk:
    /// the root did not read, or read empty, when the walk ended, or it
    /// read again but a folder gone had been indexed before (a disk that
    /// dropped and came back mid-walk). Worth one walk of the root again.
    pub disk_dropped: bool,
    /// Folders a tree pass did not go into: symbolic links, which
    /// could lead back up the tree.
    pub skipped: Vec<PathBuf>,
    /// The collections, smart collections, and stacks carried in the
    /// folders passed over (`carry`), each file once on a connection
    /// until it changes: what the editor joins into its own.
    pub sets: Vec<crate::carry::File>,
    /// The leftovers in those folders' carried sets, every pass: part
    /// files a write left and deletions past their keep
    /// (`carry::listing`), for the editor's writer to clear.
    pub sets_stale: Vec<PathBuf>,
    /// The pass was asked to stop and did, between two batches: what
    /// it wrote is written, and nothing was marked missing, since the
    /// files it did not reach were not looked for.
    pub stopped: bool,
    /// It stopped (`stopped` is set with it) because a read over a
    /// network mount went unanswered past its limit: where, the file or
    /// the folder. That file and those after it are not looked at, and
    /// a tree's walk holds where it got to. Taken up again once the read
    /// is back ([`crate::reads_out`]), it goes on from there; a walk
    /// stopped twice running at one file or folder gives that one up
    /// ([`GIVE_UP_AFTER`]). The first cut recorded every file and folder
    /// after the stall as not read and finished, and a share whose disks
    /// were waking was left indexed in part until some later pass came.
    pub unanswered: Option<PathBuf>,
    /// Files this pass left unread because a read of them went
    /// unanswered: given up on, not counted among the files looked at.
    pub given_up: usize,
}

/// A file at a path the index knew, rewritten in place so its content
/// hash is another: the path, the hash the row had and the one it has
/// now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rehash {
    pub path: PathBuf,
    pub old: String,
    pub new: String,
}

impl Report {
    /// Files looked at.
    pub fn seen(&self) -> usize {
        self.added + self.moved + self.changed + self.meta_refreshed + self.unchanged
    }

    /// `other`'s counts and lists added to these: two passes said as
    /// one.
    pub fn add(&mut self, other: Report) {
        self.added += other.added;
        self.moved += other.moved;
        self.moved_files.extend(other.moved_files);
        self.moved_folders.extend(other.moved_folders);
        self.carried += other.carried;
        self.changed += other.changed;
        self.changed_files.extend(other.changed_files);
        self.rehashed.extend(other.rehashed);
        self.meta_refreshed += other.meta_refreshed;
        self.unchanged += other.unchanged;
        self.styled += other.styled;
        self.scored += other.scored;
        self.returned += other.returned;
        self.missing += other.missing;
        self.forgotten += other.forgotten;
        self.unavailable.extend(other.unavailable);
        self.errors.extend(other.errors);
        self.unreadable.extend(other.unreadable);
        self.may_pass.extend(other.may_pass);
        self.disk_dropped |= other.disk_dropped;
        self.skipped.extend(other.skipped);
        self.sets.extend(other.sets);
        self.sets_stale.extend(other.sets_stale);
        self.stopped |= other.stopped;
        if other.unanswered.is_some() {
            self.unanswered = other.unanswered;
        }
        self.given_up += other.given_up;
    }
}

/// A tree pass in steps: where [`Library::walk_until`] got to. See
/// [`Library::tree_walk`].
#[derive(Debug)]
pub struct TreeWalk {
    root: PathBuf,
    exists: bool,
    /// The folders still to look at, the next on the end.
    dirs: Vec<PathBuf>,
    visited: HashSet<Vec<u8>>,
    /// Folders found empty with rows under them, or unreadable:
    /// nothing under them is marked.
    shielded: Vec<Vec<u8>>,
    /// Folders under the root walked by a pass of their own (a network
    /// mount below a local root): not gone into, and nothing in or
    /// under them marked or asked of the disk.
    left_out: Vec<PathBuf>,
    /// The folders it was told to leave out, as told: filtered again
    /// against the root once a walk begun unresolved has resolved it.
    left_given: Vec<PathBuf>,
    report: Report,
    /// What a pass over the folder on top of `dirs` did before it
    /// stopped partway, to be counted with the pass that finishes it.
    partial: Option<Report>,
    /// The folder on top of `dirs` when the walk was asked to stop inside
    /// it, and its files whose rows were settled by then: not looked at
    /// again when it is taken up. None for a stop at a read that went
    /// unanswered, whose folder is done again.
    settled: Option<(PathBuf, HashSet<Vec<u8>>)>,
    /// The reads of a root on a network mount, each under a limit;
    /// one walk's, so a read gone unanswered in one folder holds the
    /// next folders' reads too.
    far: Option<Far>,
    /// The root not made canonical yet: its own read went unanswered,
    /// or was not asked for a read still out. Done by the first call
    /// that finds the share answering.
    unresolved: bool,
    /// Whether a call has walked it: every later one is a take-up, which
    /// on a share looks at the root again first.
    begun: bool,
    /// Where the walk last stopped for a read that went unanswered, and
    /// how many times running it stopped there.
    stalls: Option<(PathBuf, u32)>,
    /// Files and folders given up on: each stopped the walk
    /// [`GIVE_UP_AFTER`] times running, and is an error in the report,
    /// left as it was, for the walk to go on past it.
    given_up: Vec<PathBuf>,
    /// Folders that could not be read because they were not there (or
    /// their mount was): may pass only if the root does not read either
    /// when the walk ends, else they were deleted.
    gone_maybe: Vec<PathBuf>,
    /// [`Progress::held`], counted by the first call.
    held: Option<usize>,
    /// Where the walk is, written down now and then for the walk after a
    /// quit ([`Library::keeping_place`]).
    place: Option<Place>,
}

/// A walk's place kept across a quit.
#[derive(Debug)]
struct Place {
    /// The folder the last walk of the root had reached when it was cut
    /// short: this one begins there, and comes round to those before it.
    from: Option<PathBuf>,
    /// When the place was last written, or the walk begun.
    written: Instant,
    every: Duration,
}

/// How often a walk writes down where it is: what a quit loses of it.
const PLACE_EVERY: Duration = Duration::from_secs(60);

/// How many times running a walk stops at one file or folder whose read
/// goes unanswered before it gives that one up and goes on: a bad sector
/// the server retries, or a file a tiered store keeps evicting, would
/// otherwise hold the walk there for the session.
pub const GIVE_UP_AFTER: u32 = 2;

impl TreeWalk {
    /// The root, canonical.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// What the walk has found so far, over every leg of it.
    pub fn report(&self) -> &Report {
        &self.report
    }

    /// The walk with each of `folders` strictly under its root left out:
    /// not gone into, and nothing in or under them marked missing or
    /// looked for on disk. For a network mount below a local root, which
    /// is passed over as its own.
    pub fn leaving_out(mut self, folders: &[PathBuf]) -> TreeWalk {
        self.leave_out(folders);
        self
    }

    /// [`TreeWalk::leaving_out`] in place.
    fn leave_out(&mut self, folders: &[PathBuf]) {
        self.left_given = folders.to_vec();
        self.left_out = folders
            .iter()
            .filter(|f| f.starts_with(&self.root) && **f != self.root)
            .cloned()
            .collect();
        // Taken up again: the folders already queued under one are not
        // gone into either.
        let left_out = std::mem::take(&mut self.left_out);
        let out = |d: &PathBuf| left_out.iter().any(|l| d.starts_with(l));
        // The folder it stopped inside, left out now: what it did there
        // is kept with the walk's report, not counted with another's.
        if self.dirs.last().is_some_and(out)
            && let Some(partial) = self.partial.take()
        {
            self.report.add(partial);
        }
        self.dirs.retain(|d| !out(d));
        self.left_out = left_out;
    }

    fn leaves_out(&self, dir: &Path) -> bool {
        self.left_out.iter().any(|l| dir.starts_with(l))
    }

    fn stopped(&self) -> Report {
        Report {
            stopped: true,
            ..self.report.clone()
        }
    }

    /// Whether a read over the network mount it walks went unanswered
    /// and is not back: the walk asks nothing until it is.
    fn stalled(&self) -> bool {
        self.far.as_ref().is_some_and(Far::stalled)
    }

    /// Stopped at `dir`, at the file or folder `at` whose read went
    /// unanswered, to be taken up again there once it is back. Stopped
    /// there [`GIVE_UP_AFTER`] times running, `at` is given up on.
    fn unanswered(&mut self, dir: PathBuf, at: PathBuf) -> Report {
        let times = match &self.stalls {
            Some((last, n)) if *last == at => n + 1,
            _ => 1,
        };
        if times >= GIVE_UP_AFTER {
            log::warn!(
                "{}: no answer from the network mount {times} times running; given up on, \
                 left as it was",
                at.display()
            );
            self.given_up.push(at.clone());
            self.stalls = None;
        } else {
            self.stalls = Some((at.clone(), times));
        }
        self.waiting(dir, at)
    }

    /// Stopped at `dir` with nothing asked, a read still out: not
    /// counted against anything.
    fn waiting(&mut self, dir: PathBuf, at: PathBuf) -> Report {
        self.dirs.push(dir);
        Report {
            unanswered: Some(at),
            ..self.stopped()
        }
    }
}

/// `dir` made canonical, and whether it is there, under the network
/// mount's limit when `far` says it is on one; none when that read went
/// unanswered, or was not asked for one still out.
fn resolve_far(far: Option<&Far>, dir: &Path) -> Result<Option<(PathBuf, bool)>> {
    match far {
        Some(f) if f.stalled() => Ok(None),
        Some(f) => {
            let asked = dir.to_path_buf();
            match f.one(move || {
                #[cfg(any(test, feature = "fixtures"))]
                crate::fixture::held_read(&asked);
                resolve_folder(&asked)
            }) {
                Ok(resolved) => resolved.map(Some),
                Err(e) if crate::far::is_unanswered(&e) => Ok(None),
                Err(e) => Err(e.into()),
            }
        }
        None => resolve_folder(dir).map(Some),
    }
}

/// A folder's row as the pass needs it.
#[derive(Clone)]
struct Row {
    id: i64,
    size: u64,
    mtime: i64,
    sidecar: Option<Vec<u8>>,
    sidecar_hash: Option<String>,
    /// The length of the `.gcd` the row was read from; NULL in a row
    /// from before schema 37.
    sidecar_size: Option<u64>,
    missing: bool,
    /// Whether the maker's tags have been read into the row.
    style_read: bool,
    /// Whether a read of the maker's tags completed and found none it
    /// could take, under this build's readers ([`READERS`]), for the
    /// row's size and mtime: not read again until either changes.
    style_failed: bool,
    /// Whether the row's EXIF is to be read again with the file as it
    /// was: a new file's probe an I/O error cut short, or a step of the
    /// schema that marked it.
    exif_unread: bool,
    /// Whether the file's kind of mosaic has been read into the row.
    mosaic_read: bool,
    /// Whether what the frame gives a new edit (its capture's lift, its
    /// file's own render) has been read into the row (schema 22, the
    /// own render 25): a RAF's or a DNG's is read from its head.
    lift_read: bool,
    /// The camera's own stars as the raw's head gave them, 0 for none;
    /// `None` until read (a row from a build before them, schema 23).
    camera_stars: Option<u8>,
    /// The words the file's packet gives, as `camera_words` holds them;
    /// `None` until read (a row from a build before them, schema 29).
    camera_words: Option<Meta>,
    /// The frame the file is an export of ours from, as `made_from`
    /// holds it: read with the words, and saying something only where
    /// they are read.
    made_from: Option<String>,
    /// The row says its sidecar holds a develop.
    edited: bool,
    /// The develop key of its edit, as last read; `None` until a pass
    /// reads the sidecar for it (a row from before schema 9).
    develop_key: Option<i64>,
    /// The content hash the row holds.
    hash: String,
}

/// Whether a path is one the index holds: a raw or a picture, as
/// the browser lists a folder, and not a hidden file
/// ([`greycard_core::decode::is_hidden`]), such as macOS's `._NAME`
/// resource fork beside a raw on a share.
pub fn is_indexed_path(path: &Path) -> bool {
    !greycard_core::decode::is_hidden(path) && greycard_core::decode::is_frame_path(path)
}

/// Whether `path` is a regular file or a link to one, or may be: a look
/// that failed otherwise than "not there" has not said.
pub(crate) fn is_file_or_unsure(path: &Path) -> bool {
    match std::fs::metadata(path) {
        Ok(m) => m.is_file(),
        Err(e) => !greycard_edit::looked_not_there(&e),
    }
}

/// The files of one folder, sorted, not descending.
#[cfg(test)]
fn list_folder(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    list_folder_marked(dir).map(|l| l.files)
}

/// A folder as [`list_folder_marked`] found it.
struct Listed {
    files: Vec<PathBuf>,
    /// Whether the sidecars' folder is in it: where it is not, there are
    /// no carried sets to look for.
    hidden: bool,
    /// Why an entry would not read: it has no name, so a file not listed
    /// may still be there.
    cut: Option<String>,
    /// Every name in it, sidecars and all.
    names: Vec<OsString>,
}

/// [`list_folder`], with what else its listing says.
fn list_folder_marked(dir: &Path) -> std::io::Result<Listed> {
    let entries = std::fs::read_dir(dir)?;
    #[cfg(test)]
    let entries = entries.chain(
        LISTING_CUT
            .lock()
            .unwrap()
            .contains(dir)
            .then(|| Err(std::io::Error::other("cut short"))),
    );
    Ok(listed_of(entries))
}

/// The folders whose listing a test cuts short.
#[cfg(test)]
static LISTING_CUT: std::sync::LazyLock<std::sync::Mutex<HashSet<PathBuf>>> =
    std::sync::LazyLock::new(Default::default);

/// [`list_folder_marked`] of the folder's entries. One that will not
/// read is passed over, and the listing says so ([`Listed::cut`]).
fn listed_of(entries: impl Iterator<Item = std::io::Result<std::fs::DirEntry>>) -> Listed {
    let mut hidden = false;
    let mut files = Vec::new();
    let mut cut = None;
    let mut names = Vec::new();
    for e in entries {
        let e = match e {
            Ok(e) => e,
            Err(e) => {
                cut.get_or_insert_with(|| e.to_string());
                continue;
            }
        };
        names.push(e.file_name());
        hidden |= e.file_name() == greycard_edit::SIDECAR_FOLDER
            && e.file_type().is_ok_and(|t| t.is_dir());
        let path = e.path();
        if !is_indexed_path(&path) {
            continue;
        }
        // Regular files, or links to them: a named pipe's read would
        // never return. The entry's own type, from the listing, so a
        // folder over a share costs no round trip a file; only a link
        // is followed. One whose look fails, not for being gone, is
        // listed: the pass says so and keeps its row.
        let file = match e.file_type() {
            Ok(t) if t.is_symlink() => is_file_or_unsure(&path),
            Ok(t) => t.is_file(),
            Err(e) => !greycard_edit::looked_not_there(&e),
        };
        if file {
            files.push(path);
        }
    }
    files.sort();
    Listed {
        files,
        hidden,
        cut,
        names,
    }
}

/// Whether a folder is gone: not there, or something not a folder in
/// its place. A read that failed otherwise is an error, which says
/// nothing of whether it is there: the first cut took `is_dir`'s false
/// for gone, and a share that answered with an error had a folder's rows
/// marked missing.
fn is_gone(dir: &Path) -> std::io::Result<bool> {
    #[cfg(any(test, feature = "fixtures"))]
    crate::fixture::held_read(dir);
    gone_of(std::fs::metadata(dir))
}

fn gone_of(meta: std::io::Result<std::fs::Metadata>) -> std::io::Result<bool> {
    match meta {
        Ok(m) => Ok(!m.is_dir()),
        Err(e) if greycard_edit::looked_not_there(&e) => Ok(true),
        Err(e) => Err(e),
    }
}

/// Whether a folder has no entries at all, hidden ones included.
fn is_empty_dir(dir: &Path) -> std::io::Result<bool> {
    Ok(std::fs::read_dir(dir)?.next().is_none())
}

/// The folders in `dir` a tree pass goes into, not hidden and not
/// another program's package ([`greycard_core::decode::is_passed_over`]),
/// each with whether it is a link to a folder (named in the report, not
/// gone into).
fn subfolders(dir: &Path) -> std::io::Result<Vec<(PathBuf, bool)>> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir)?.filter_map(|e| e.ok()) {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if greycard_core::decode::is_passed_over(Path::new(&entry.file_name())) {
            continue;
        }
        if kind.is_symlink() && entry.path().is_dir() {
            found.push((entry.path(), true));
        } else if kind.is_dir() {
            found.push((entry.path(), false));
        }
    }
    Ok(found)
}

/// `read` of `path`, under a network mount's limit when `far` says it
/// is on one, else in place.
fn read_far<T: Send + 'static>(
    far: Option<&Far>,
    path: &Path,
    read: fn(&Path) -> std::io::Result<T>,
) -> std::io::Result<T> {
    match far {
        Some(f) => {
            let path = path.to_path_buf();
            f.one(move || read(&path))?
        }
        None => read(path),
    }
}

/// Files a pass gave up on for no answer, by their size and time when
/// they were (`None` while no stat of one has answered): left by the
/// passes after until either changes, or their root is taken out. Kept
/// for the process, not the connection, as the reads given up on are
/// (`far`): the editor's passes run on a lane whose connection goes with
/// a pass set aside, and the next pass opens one of its own.
static GIVEN_UP: std::sync::Mutex<std::collections::BTreeMap<PathBuf, Option<(u64, i64)>>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

/// [`GIVEN_UP`], locked: never held across a read.
pub(crate) fn given_up_files()
-> std::sync::MutexGuard<'static, std::collections::BTreeMap<PathBuf, Option<(u64, i64)>>> {
    GIVEN_UP.lock().unwrap_or_else(|e| e.into_inner())
}

/// A file's size and modified time, under the network mount's limit when
/// the pass has one. The only stat a pass makes of a file it has given up
/// on.
fn stat_size_mtime(path: &Path) -> std::io::Result<(u64, i64)> {
    #[cfg(any(test, feature = "fixtures"))]
    crate::fixture::held_read(path);
    let meta = std::fs::metadata(path)?;
    Ok((meta.len(), mtime_of(&meta)))
}

/// Whether the index holds rows in this folder or under it.
fn has_rows_under(conn: &Connection, folder: &[u8]) -> Result<bool> {
    let prefix = under_prefix(folder);
    Ok(conn
        .prepare_cached("SELECT 1 FROM files WHERE folder = ? OR substr(folder, 1, ?) = ? LIMIT 1")?
        .exists(params![folder, prefix.len() as i64, prefix])?)
}

/// The folder's bytes with a separator on the end: what a folder
/// under it starts with. A folder that ends in one already, `/` or a
/// drive's own root on Windows, keeps the one it has, or nothing
/// would ever be under it.
pub(crate) fn under_prefix(folder: &[u8]) -> Vec<u8> {
    let mut prefix = folder.to_vec();
    let text = path_from_bytes(folder);
    let text = text.to_string_lossy();
    if !text.ends_with(std::path::MAIN_SEPARATOR) && !text.ends_with('/') {
        prefix.extend_from_slice(&path_bytes(Path::new(std::path::MAIN_SEPARATOR_STR)));
    }
    prefix
}

/// The `meta` name that says a root's rows in packages were forgotten
/// ([`Library::forget_in_packages`]): the root's bytes in hex, so any
/// path keys it exactly.
fn packages_mark(root: &Path) -> String {
    format!("packages_forgotten {}", hex(&path_bytes(root)))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// [`hex`]'s bytes back; none for anything it did not write.
fn from_hex(hex: &str) -> Option<Vec<u8>> {
    if !hex.len().is_multiple_of(2) || !hex.is_ascii() {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
        .collect()
}

/// The `meta` name that says a root's walk ran to its end, whole
/// ([`Library::mark_walked_whole`]): keyed as [`packages_mark`] is.
fn walked_mark(root: &Path) -> String {
    format!("{WALKED_MARK}{}", hex(&path_bytes(root)))
}

const WALKED_MARK: &str = "walked_whole ";

/// The `meta` name of the folder a root's walk had reached
/// ([`Library::keeping_place`]), its value the folder's bytes in hex.
fn place_mark(root: &Path) -> String {
    format!("{PLACE_MARK}{}", hex(&path_bytes(root)))
}

const PLACE_MARK: &str = "walk_place ";

/// The `meta` name that says the walked marks were seeded from the rows
/// ([`Library::seed_walked_whole`]): there once a library.
const WALKED_SEEDED: &str = "walked_whole_seeded";

/// What one pass, a folder's or a walk's call, has learned of the
/// shares' mount points, so a walk over a large share asks the table and
/// each point once ([`Library::unmounted_above`]). A folder gone is
/// always looked at again: it is what a share unmounted midway makes.
#[derive(Debug, Default)]
pub(crate) struct MountLooks {
    /// The points recorded, as read at the pass's first ask.
    points: Option<Vec<PathBuf>>,
    /// The points found with something mounted on them.
    mounted: HashSet<PathBuf>,
    /// The points found bare and their frames not there, so a walk over
    /// a share away looks for its frames once, not once a folder.
    bare: HashSet<PathBuf>,
    /// The points whose look failed, said in the log once a pass.
    errors_said: HashSet<PathBuf>,
}

/// How many of a bare mount point's rows are looked for before its
/// record is judged ([`Library::frames_still_under`]).
const STILL_ASKED: i64 = 8;

/// The mount points of the shares passes have read, as the paths are
/// stored: part of the schema and the step from schema 19.
pub(crate) const MOUNTS_SCHEMA: &str =
    "CREATE TABLE IF NOT EXISTS mounts (point BLOB PRIMARY KEY NOT NULL);";

/// A share's root found empty with rows under it when its walk is taken
/// up: its mount point left bare, the share unmounted.
fn bare_mount_point(root: &Path) -> Error {
    Error::Io(std::io::Error::other(format!(
        "{} is empty, with frames indexed under it: a mount point with nothing \
         mounted; the walk is not taken up",
        root.display()
    )))
}

impl TreeWalk {
    /// Folder `dir` could not be read for `e`: kept among those whose
    /// error may pass, or, for a folder not there, among those that may
    /// pass if the root goes too ([`TreeWalk::gone_maybe`]).
    fn may_pass(&mut self, dir: &Path, e: &std::io::Error) {
        if gone_like(e) {
            self.gone_maybe.push(dir.to_path_buf());
        } else if may_pass(e) {
            self.report.may_pass.push(dir.to_path_buf());
        }
    }
}

/// Whether `e` says a path is not there, or its mount is gone: a folder
/// deleted, or a disk that went with it.
fn gone_like(e: &std::io::Error) -> bool {
    use std::io::ErrorKind as K;
    matches!(
        e.kind(),
        K::NotFound | K::NotConnected | K::StaleNetworkFileHandle
    )
}

/// Whether a read that failed with `e` may succeed later on its own: the
/// errors of a disk that dropped and is coming back (across a sleep, a
/// loose cable), a mount gone stale, or a read timed out. A folder locked
/// (permission denied) or not a folder is not, and is not walked again
/// for it.
pub fn may_pass(e: &std::io::Error) -> bool {
    use std::io::ErrorKind as K;
    if matches!(
        e.kind(),
        K::NotFound
            | K::NotConnected
            | K::TimedOut
            | K::StaleNetworkFileHandle
            | K::ResourceBusy
            | K::NetworkDown
            | K::HostUnreachable
            | K::ConnectionReset
            | K::ConnectionAborted
            | K::Interrupted
    ) {
        return true;
    }
    // EIO, ENXIO, and ENODEV: the same numbers on Linux and macOS.
    #[cfg(unix)]
    let passing: &[i32] = &[5, 6, 19];
    // ERROR_NOT_READY, ERROR_BAD_NETPATH, ERROR_DEV_NOT_EXIST,
    // ERROR_NETNAME_DELETED, ERROR_UNEXP_NET_ERR, and ERROR_IO_DEVICE.
    #[cfg(windows)]
    let passing: &[i32] = &[21, 53, 55, 59, 64, 1117];
    #[cfg(not(any(unix, windows)))]
    let passing: &[i32] = &[];
    e.raw_os_error().is_some_and(|n| passing.contains(&n))
}

impl crate::Error {
    /// [`may_pass`] for an error a pass ended on: only a read's.
    pub fn may_pass(&self) -> bool {
        matches!(self, crate::Error::Io(e) if may_pass(e))
    }
}

/// A folder that does not exist and that the index has nothing under
/// is a name mistyped, not a folder deleted.
fn no_such_folder(dir: &Path) -> Error {
    Error::Io(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        format!("there is no {}", dir.display()),
    ))
}

/// The folder as the index keys it, and whether it is there. A
/// folder that is gone is keyed through its parent, which has to be
/// there: what the caller does with a gone folder depends on whether
/// the index has rows under it, and a parent gone too is an error
/// either way.
fn resolve_folder(dir: &Path) -> Result<(PathBuf, bool)> {
    match canonical(dir) {
        Ok(d) => Ok((d, true)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) else {
                return Err(Error::Io(e));
            };
            let parent = if parent.as_os_str().is_empty() {
                canonical(Path::new("."))?
            } else {
                canonical(parent)?
            };
            Ok((parent.join(name), false))
        }
        Err(e) => Err(Error::Io(e)),
    }
}

impl Library {
    /// Record the mount point of `dir`, a folder on a share as `far`
    /// says, found under its limit (a few stats a pass, found afresh each
    /// time, so a share mounted somewhere new is learned) and written when
    /// it is not there yet. Only a point the caller's table still says is
    /// on a network mount: a share unmounted between the two asks leaves
    /// the local mount above it (`/home`) as the one found. What cannot be
    /// told (a read unanswered, no devices on this platform) records
    /// nothing.
    fn remember_mount(&mut self, dir: &Path, far: &Far) {
        let asked = dir.to_path_buf();
        let point = match far.one(move || crate::far::mount_point(&asked)) {
            Ok(Ok(Some(point))) => point,
            Ok(Ok(None)) => return,
            Ok(Err(e)) | Err(e) => {
                log::debug!("{}: its mount point not told: {e}", dir.display());
                return;
            }
        };
        if self.read_only || !self.network.as_ref().is_some_and(|n| (n.is)(&point)) {
            return;
        }
        let key = path_bytes(&point);
        let there = self
            .conn
            .prepare_cached("SELECT 1 FROM mounts WHERE point = ?")
            .and_then(|mut stmt| stmt.exists(params![key]));
        // Read first, so a pass over a share it knows takes no write lock.
        // Nor written by a pass left behind: what it found may be stale.
        if let Ok(true) = there {
            return;
        }
        if not_abandoned().is_err() {
            return;
        }
        if let Err(e) = self.conn.execute(
            "INSERT OR IGNORE INTO mounts (point) VALUES (?)",
            params![key],
        ) {
            log::warn!("{}: its mount point not recorded: {e}", point.display());
        }
    }

    /// The reads a look of our own over a share is made under, where the
    /// pass has none: the network's as set, or the defaults.
    fn reads(&self) -> crate::NetworkReads {
        self.network.as_ref().map(|n| n.reads).unwrap_or_default()
    }

    /// The mount point `dir` is under, of those recorded, when nothing is
    /// mounted on it now ([`crate::far::bare`]): the nearest above it, so
    /// a share mounted inside another is told by its own. Its looks made
    /// under `far`'s limit, or under one of their own where the pass has
    /// none. Unanswered, the share is away too; with a pass on the share,
    /// that is the error, and the pass stops where it was. A look that
    /// fails otherwise is taken for nothing mounted: it has not said the
    /// share is there.
    ///
    /// A point bare by its device may be a record gone stale, the share
    /// mounted one level up since, or retired and copied to a local
    /// folder at the same path: its frames are looked for first
    /// ([`Library::frames_still_under`]), and a point whose frames are
    /// there, or that has none, is forgotten, the pass going on as any.
    fn unmounted_above(
        &mut self,
        dir: &Path,
        far: Option<&Far>,
        fresh: bool,
    ) -> Result<Option<PathBuf>> {
        let points: Vec<PathBuf> = if let Some(points) = &self.mount_looks.points {
            points.clone()
        } else {
            let found = self
                .conn
                .prepare_cached("SELECT point FROM mounts")
                .and_then(|mut stmt| {
                    stmt.query_map([], |r| r.get::<_, Vec<u8>>(0))?
                        .collect::<rusqlite::Result<Vec<_>>>()
                });
            match found {
                Ok(points) => {
                    let points: Vec<PathBuf> = points.iter().map(|p| path_from_bytes(p)).collect();
                    self.mount_looks.points = Some(points.clone());
                    points
                }
                // A library opened to read, older than the table.
                Err(e) => {
                    log::debug!("the mount points not read: {e}");
                    return Ok(None);
                }
            }
        };
        let Some(point) = points
            .into_iter()
            .filter(|p| dir.starts_with(p))
            .max_by_key(|p| p.components().count())
        else {
            return Ok(None);
        };
        if !fresh && self.mount_looks.mounted.contains(&point) {
            return Ok(None);
        }
        if !fresh && self.mount_looks.bare.contains(&point) {
            return Ok(Some(point));
        }
        let pass_far = far.is_some();
        let own;
        let far = match far {
            Some(f) => f,
            None => {
                own = Far::new(self.reads(), &point);
                &own
            }
        };
        match read_far(Some(far), &point, crate::far::bare) {
            Ok(false) => {
                self.mount_looks.mounted.insert(point);
                return Ok(None);
            }
            Ok(true) => {}
            Err(e) if crate::far::is_unanswered(&e) => {
                return if pass_far {
                    Err(e.into())
                } else {
                    Ok(Some(point))
                };
            }
            Err(e) => {
                if self.mount_looks.errors_said.insert(point.clone()) {
                    log::warn!("{}: {e}; taken for nothing mounted", point.display());
                }
            }
        }
        if self.mount_looks.bare.contains(&point) {
            return Ok(Some(point));
        }
        match self.frames_still_under(&point, far)? {
            Some(false) => {
                self.mount_looks.bare.insert(point.clone());
                Ok(Some(point))
            }
            still => {
                log::info!(
                    "{}: {}; its record as a share's mount point forgotten",
                    point.display(),
                    if still.is_some() {
                        "its frames are where they were"
                    } else {
                        "no frames under it"
                    }
                );
                self.mount_looks = MountLooks::default();
                not_abandoned()?;
                if !self.read_only
                    && let Err(e) = self.conn.execute(
                        "DELETE FROM mounts WHERE point = ?",
                        params![path_bytes(&point)],
                    )
                {
                    log::warn!("{}: its record not forgotten: {e}", point.display());
                }
                Ok(None)
            }
        }
    }

    /// Whether the frames the index holds under `point` are still at
    /// their paths, by a sample of its live rows ([`STILL_ASKED`]), each
    /// from a folder of its own where there are that many, chosen at
    /// random so pass after pass does not ask the same few. A row is
    /// there when its file is at its path at its recorded size: its time
    /// is not asked, since the same file reads coarser over SMB (100 ns),
    /// after tar (seconds), on FAT (2 s), and anew after a copy, and the
    /// share switched or copied is what the look is for. Three in four of the sample there, or all of fewer than four, is
    /// the frames there: a share mounted elsewhere since, or copied whole
    /// to a local folder, one honest delete in the sample or not; a few
    /// files a copy once left in a bare mount point are not. None when
    /// it holds no live row at all. Unanswered, they are not.
    fn frames_still_under(&mut self, point: &Path, far: &Far) -> Result<Option<bool>> {
        let folder = path_bytes(point);
        // The folders under it as a range the folder index serves, as
        // `under_roots` makes it: the separator's last byte is never 0xFF.
        let prefix = under_prefix(&folder);
        let mut past = prefix.clone();
        if let Some(last) = past.last_mut() {
            *last = last.saturating_add(1);
        }
        let under = "missing_since IS NULL AND (folder = ?1 OR (folder >= ?2 AND folder < ?3))";
        let row = |r: &rusqlite::Row<'_>| {
            Ok((
                path_from_bytes(&r.get::<_, Vec<u8>>(0)?),
                r.get::<_, i64>(1)? as u64,
            ))
        };
        // A random row in each of up to that many random folders, then
        // random rows to fill the sample where there are fewer folders.
        let mut sample: Vec<(PathBuf, u64)> = self
            .conn
            .prepare_cached(&format!(
                "SELECT f.path, f.size FROM \
                 (SELECT DISTINCT folder FROM files WHERE {under} \
                     ORDER BY random() LIMIT ?4) d \
                 JOIN files f ON f.id = (SELECT id FROM files WHERE folder = d.folder \
                     AND missing_since IS NULL ORDER BY random() LIMIT 1)"
            ))?
            .query_map(params![folder, prefix, past, STILL_ASKED], row)?
            .collect::<rusqlite::Result<_>>()?;
        if (sample.len() as i64) < STILL_ASKED {
            let more: Vec<(PathBuf, u64)> = self
                .conn
                .prepare_cached(&format!(
                    "SELECT path, size FROM files WHERE {under} \
                     ORDER BY random() LIMIT ?4"
                ))?
                .query_map(params![folder, prefix, past, STILL_ASKED], row)?
                .collect::<rusqlite::Result<_>>()?;
            for r in more {
                if (sample.len() as i64) < STILL_ASKED && !sample.iter().any(|s| s.0 == r.0) {
                    sample.push(r);
                }
            }
        }
        if sample.is_empty() {
            return Ok(None);
        }
        let asked = sample.len();
        let there = far.one(move || {
            sample
                .iter()
                .filter(|(path, size)| {
                    #[cfg(any(test, feature = "fixtures"))]
                    crate::fixture::held_read(path);
                    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() == *size)
                })
                .count()
        });
        let Ok(there) = there else {
            return Ok(Some(false));
        };
        Ok(Some(if asked < 4 {
            there == asked
        } else {
            there * 4 >= asked * 3
        }))
    }

    /// [`Library::far_for`], the share's mount point recorded when it is
    /// on one. The start of a pass.
    fn far_recorded(&mut self, dir: &Path) -> Option<Far> {
        self.mount_looks = MountLooks::default();
        let far = self.far_for(dir);
        if let Some(f) = &far {
            self.remember_mount(dir, f);
        }
        far
    }

    /// Index one folder's files, not its subfolders: see the module
    /// for the rules. `progress` is called before each file. A folder
    /// that is gone, its parent still there and the index holding
    /// rows under it, marks its rows missing; one the index knows
    /// nothing of is an error, since it is a name mistyped. A folder
    /// found empty with rows under it is left as it was and counted
    /// unavailable.
    pub fn index_folder(
        &mut self,
        dir: &Path,
        progress: &mut dyn FnMut(Progress<'_>),
    ) -> Result<Report> {
        self.index_folder_until(dir, progress, &|| false)
    }

    /// [`Library::index_folder`], asking `stop` after each batch is
    /// written and ending there when it says so, with
    /// [`Report::stopped`] set: a pass over a folder the editor has
    /// since left, or one a save's `index_file` should not wait
    /// behind. The rows written stand; nothing is marked missing,
    /// and the next pass takes up where this one left off, since
    /// the files already written are unchanged to it.
    pub fn index_folder_until(
        &mut self,
        dir: &Path,
        progress: &mut dyn FnMut(Progress<'_>),
        stop: &dyn Fn() -> bool,
    ) -> Result<Report> {
        self.index_folder_giving_up(dir, progress, stop, &[])
    }

    /// [`Library::index_folder_until`] with the files in `given_up` not
    /// read: each an error in the report, its row as it was. For a pass
    /// over a folder on a share that stopped there [`GIVE_UP_AFTER`] times
    /// running, as a walk gives a file up.
    pub fn index_folder_giving_up(
        &mut self,
        dir: &Path,
        progress: &mut dyn FnMut(Progress<'_>),
        stop: &dyn Fn() -> bool,
        given_up: &[PathBuf],
    ) -> Result<Report> {
        let far = self.far_recorded(dir);
        let mut settled = HashSet::new();
        self.index_folder_far(dir, progress, stop, far.as_ref(), given_up, &mut settled)
    }

    /// Forget the files given up on under `root`, canonical as the index
    /// keys it, so the next pass reads them again: a root taken out of
    /// the library. Nothing is asked of the disk: the indexer's thread
    /// calls it for a root whose share may be gone.
    pub fn forget_given_up(&mut self, root: &Path) {
        given_up_files().retain(|p, _| !p.starts_with(root));
    }

    /// The files given up on for this pass, and those remembered from
    /// earlier passes whose size and time are unchanged. A remembered
    /// file is one stat, never a read; one that has changed is let go to
    /// be read by this pass. One given up on now is compared from the
    /// stat made here, not its row's: a file rewritten since its row was
    /// made would differ from it every pass, and be read, and stall,
    /// every pass. With no stat answering, the first that does is it.
    /// The map is not held across a stat.
    fn given_up_for_pass(
        &self,
        dir: &Path,
        files: &[PathBuf],
        given_up: &[PathBuf],
        far: Option<&Far>,
    ) -> Vec<PathBuf> {
        let listed: HashSet<&Path> = files.iter().map(PathBuf::as_path).collect();
        // A file gone from the folder's listing is no longer one to
        // leave: a pass would not see it anyway.
        let remembered: Vec<(PathBuf, Option<(u64, i64)>)> = {
            let mut all = given_up_files();
            all.retain(|p, _| p.parent() != Some(dir) || listed.contains(p.as_path()));
            all.iter()
                .filter(|(p, _)| p.parent() == Some(dir))
                .map(|(p, was)| (p.clone(), *was))
                .collect()
        };
        let mut skip: Vec<PathBuf> = given_up
            .iter()
            .filter(|p| listed.contains(p.as_path()))
            .cloned()
            .collect();
        let new: Vec<PathBuf> = skip
            .iter()
            .filter(|p| !remembered.iter().any(|(r, _)| r == *p))
            .cloned()
            .collect();
        if remembered.is_empty() && new.is_empty() {
            return skip;
        }
        // The stat is asked under a Far of its own: one that goes
        // unanswered must not hold this pass's other reads, which the
        // pass's own Far would do.
        let stat_far = far.map(Far::detached);
        let stat = |p: &Path| read_far(stat_far.as_ref(), p, stat_size_mtime).ok();
        let mut changed = Vec::new();
        let mut baselines = Vec::new();
        for (path, was) in remembered {
            match (was, stat(&path)) {
                // Changed, but given up on by this walk: still left, and
                // its baseline kept, so the passes after see the change.
                // Let go here, a leg after would take the new size and
                // time for its baseline, and the change would never be
                // read.
                (Some(was), Some(now)) if was != now && !skip.contains(&path) => changed.push(path),
                // The first stat since it was given up on: its baseline.
                (None, Some(now)) => baselines.push((path, Some(now))),
                _ => {
                    if !skip.contains(&path) {
                        skip.push(path)
                    }
                }
            }
        }
        // Given up on by this walk or folder pass: left for the rest of
        // it, and remembered for the passes after.
        let new: Vec<_> = new.into_iter().map(|p| (stat(&p), p)).collect();
        let mut all = given_up_files();
        for path in &changed {
            all.remove(path);
        }
        // Only those still there: a root taken out meanwhile is forgotten.
        for (path, now) in baselines {
            if let Some(was) = all.get_mut(&path) {
                *was = now;
                skip.push(path);
            }
        }
        for (now, path) in new {
            all.insert(path, now);
        }
        skip
    }

    /// [`Library::index_folder_until`] with its reads over a network
    /// mount's limit, when `far` says it is on one, and `settled` as
    /// [`index_paths`] has it.
    fn index_folder_far(
        &mut self,
        dir: &Path,
        progress: &mut dyn FnMut(Progress<'_>),
        stop: &dyn Fn() -> bool,
        far: Option<&Far>,
        given_up: &[PathBuf],
        settled: &mut HashSet<Vec<u8>>,
    ) -> Result<Report> {
        // A read of the folder itself that went unanswered: stopped
        // before its first file, to be done again when the share answers.
        let far_said = |e: &std::io::Error| far.is_some() && crate::far::is_unanswered(e);
        let asked = dir.to_path_buf();
        let unanswered = || Report {
            stopped: true,
            unanswered: Some(asked.clone()),
            ..Report::default()
        };
        let Some((dir, exists)) = resolve_far(far, dir)? else {
            return Ok(unanswered());
        };
        let folder = path_bytes(&dir);
        if !exists && !has_rows_under(self.conn_mut(), &folder)? {
            return Err(no_such_folder(&dir));
        }
        // Under a share's mount point with nothing mounted on it, the
        // share is away: its folders are not there to be marked, and a
        // local folder in its place is not it. Asked of every folder under
        // a point recorded, whatever the caller's table says: unmounted,
        // the table may call the folder local, or still a network mount's
        // where the share was mounted inside another. Two stats.
        match self.unmounted_above(&dir, far, !exists) {
            Ok(None) => {}
            Ok(Some(point)) => {
                return Err(Error::Io(crate::far::nothing_mounted_at(&point, &dir)));
            }
            Err(Error::Io(e)) if far_said(&e) => return Ok(unanswered()),
            Err(e) => return Err(e),
        }
        let Listed {
            files,
            hidden,
            cut,
            names,
        } = if exists {
            match read_far(far, &dir, list_folder_marked) {
                Ok(listed) => listed,
                Err(e) if far_said(&e) => return Ok(unanswered()),
                Err(e) => return Err(e.into()),
            }
        } else {
            Listed {
                files: Vec::new(),
                hidden: false,
                cut: None,
                names: Vec::new(),
            }
        };
        if let Some(e) = &cut {
            log::warn!(
                "{}: entry unreadable ({e}); no file taken for gone",
                dir.display()
            );
        }
        let empty = || match read_far(far, &dir, is_empty_dir) {
            Ok(empty) => Ok(Some(empty)),
            Err(e) if far_said(&e) => Ok(None),
            Err(e) => Err(Error::from(e)),
        };
        if exists && files.is_empty() && has_rows_under(self.conn_mut(), &folder)? {
            match empty()? {
                None => return Ok(unanswered()),
                Some(false) => {}
                Some(true) => {
                    log::info!("{}: empty on disk, left as it was", dir.display());
                    return Ok(Report {
                        unavailable: vec![dir],
                        ..Report::default()
                    });
                }
            }
        }
        let mut existing = rows_in_folder(self.conn_mut(), &folder)?;
        // A HEIF or a JPEG XL in PQ or HLG is no frame (no decode here
        // takes it), told by its head: not asked of one whose live row has its size
        // and time, since a row is a file found readable when it came,
        // so a folder's heads are read once and not every pass. A file
        // come under a missing row's name, or changed in place, is asked.
        let hdr = |p: &Path| {
            if !greycard_core::picture::may_be_hdr(p) {
                return false;
            }
            let known = existing.get(&path_bytes(p)).is_some_and(|row| {
                !row.missing
                    && read_far(far, p, |p| {
                        std::fs::metadata(p).map(|m| (m.len(), crate::mtime_of(&m)))
                    })
                    .is_ok_and(|stat| stat == (row.size, row.mtime))
            });
            !known
                && read_far(far, p, |p| Ok(greycard_core::picture::is_hdr_file(p))).unwrap_or(false)
        };
        let files: Vec<PathBuf> = files.into_iter().filter(|p| !hdr(p)).collect();
        unread_marks_beside_raws(&mut existing, &files);
        let skipped = self.given_up_for_pass(&dir, &files, given_up, far);
        let live_before: HashSet<Vec<u8>> = existing
            .iter()
            .filter(|(_, r)| !r.missing)
            .map(|(k, _)| k.clone())
            .collect();
        let gone: Files = if exists {
            Files::new()
        } else {
            existing
                .iter()
                .filter(|(_, r)| !r.missing)
                .filter_map(|(k, r)| Some((name_of(k)?, r.hash.clone())))
                .collect()
        };
        // Who shares each frame's stem, from the one listing. Not from one
        // cut short, which may lack a name a listing a frame would have.
        let names = cut.is_none().then(|| Arc::new(Names::of(&dir, names)));
        let takes = self.lightroom;
        let read = self.files_read.clone();
        let mut report = index_paths(
            self.conn_mut(),
            &dir,
            &files,
            if cut.is_some() {
                Given::Part
            } else {
                Given::Whole
            },
            existing,
            progress,
            stop,
            far,
            takes,
            &skipped,
            &read,
            settled,
            names,
        )?;
        // One half of a rename: this folder gone with its files, or
        // files come live in it.
        if !exists && !report.stopped && !gone.is_empty() {
            let pairs = self.renames.gone(vec![(dir.clone(), gone)], Instant::now());
            follow_missing(self.conn_mut(), &pairs)?;
            report.moved_folders.extend(pairs);
        } else if exists && report.added + report.returned + report.moved > 0 {
            let came = live_files(self.conn_mut(), &folder, Some(&live_before))?;
            let pairs: Vec<_> = self
                .renames
                .live(dir.clone(), came, Instant::now())
                .into_iter()
                .collect();
            follow_missing(self.conn_mut(), &pairs)?;
            report.moved_folders.extend(pairs);
        }
        if hidden && !report.stopped {
            (report.sets, report.sets_stale) = self.read_sets(&dir, far);
        }
        if !report.stopped {
            self.try_owed(&dir, far, stop, &mut report)?;
        }
        Ok(report)
    }

    /// The carried sets in `dir` not read on this connection at the
    /// size and time they have now: only those are read. One that
    /// cannot be read is said in the log and tried again by the next
    /// pass. With them, the leftovers there to clear, every pass.
    fn read_sets(
        &mut self,
        dir: &Path,
        far: Option<&Far>,
    ) -> (Vec<crate::carry::File>, Vec<PathBuf>) {
        let sets = crate::carry::sets_dir(dir);
        let listing = match read_far(far, &sets, crate::carry::listing) {
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Vec::new(), Vec::new()),
            Err(e) => {
                log::warn!("carried sets {}: {e}", sets.display());
                return (Vec::new(), Vec::new());
            }
        };
        let stale = listing.stale.iter().map(|n| sets.join(n)).collect();
        let mut found = Vec::new();
        for (name, stamp) in listing.copies {
            let path = sets.join(&name);
            if self.sets_seen.get(&path) == Some(&stamp) {
                continue;
            }
            match read_far(far, &path, crate::carry::read_file) {
                Ok(bytes) => {
                    self.sets_seen.insert(path, stamp);
                    found.push(crate::carry::File {
                        folder: dir.to_path_buf(),
                        name,
                        bytes,
                    });
                }
                Err(e) => {
                    crate::carry::say_unread(&path, &e);
                    // Not opened again until it changes.
                    if crate::carry::never_read(&e) {
                        self.sets_seen.insert(path, stamp);
                    }
                }
            }
        }
        (found, stale)
    }

    /// Index a folder and every folder under it, hidden ones (a
    /// leading dot, the sidecar folder among them) left alone and
    /// symbolic links to folders not followed but named in the
    /// report. Rows in folders under the root that are no longer
    /// there are marked missing, unless the folder they are under is
    /// empty on disk, which is a mount point with nothing mounted.
    pub fn index_tree(
        &mut self,
        root: &Path,
        progress: &mut dyn FnMut(Progress<'_>),
    ) -> Result<Report> {
        self.index_tree_until(root, progress, &|| false)
    }

    /// [`Library::index_tree`], asking `stop` after each batch as
    /// [`Library::index_folder_until`] does, and ending there with
    /// [`Report::stopped`] set: the launch pass over the roots, which
    /// gives way to a folder the window has opened or a save's row.
    /// Nothing is marked missing by a pass that stopped, since the
    /// folders it did not reach were not looked for.
    pub fn index_tree_until(
        &mut self,
        root: &Path,
        progress: &mut dyn FnMut(Progress<'_>),
        stop: &dyn Fn() -> bool,
    ) -> Result<Report> {
        let mut walk = self.tree_walk(root)?;
        self.walk_until(&mut walk, progress, stop)
    }

    /// A tree pass to be taken in steps: [`Library::walk_until`] walks
    /// it until it is asked to stop, and the next call takes up where
    /// that one stopped rather than from the root. The launch pass
    /// over a large root stops for every save while someone culls;
    /// started again from the root each time it re-walked the part it
    /// had done, a stat and a sidecar read a file, and at two or three
    /// keys a second it could make no headway at all.
    pub fn tree_walk(&mut self, root: &Path) -> Result<TreeWalk> {
        let far = self.far_recorded(root);
        // A root whose own read goes unanswered is a walk all the same,
        // stopped before it begins: the first cut made it an error, and
        // the pass was dropped where nothing passes over the share again.
        let (root, exists, unresolved) = match resolve_far(far.as_ref(), root)? {
            Some((root, exists)) => {
                if !exists && !has_rows_under(self.conn_mut(), &path_bytes(&root))? {
                    return Err(no_such_folder(&root));
                }
                (root, exists, false)
            }
            None => (root.to_path_buf(), true, true),
        };
        Ok(TreeWalk {
            dirs: vec![root.clone()],
            root,
            exists,
            visited: HashSet::new(),
            shielded: Vec::new(),
            left_out: Vec::new(),
            left_given: Vec::new(),
            report: Report::default(),
            partial: None,
            settled: None,
            far,
            unresolved,
            begun: unresolved,
            stalls: None,
            given_up: Vec::new(),
            gone_maybe: Vec::new(),
            held: None,
            place: None,
        })
    }

    /// `walk`, not begun yet, with its place kept in the library: it begins
    /// at the folder the last such walk of its root had reached when a quit
    /// cut it short, and goes round to the folders before it at its end.
    /// Every folder is looked at all the same, since any may have changed
    /// while nothing watched; only the order moves, so that a root whose
    /// walk outlasts a session is got through over several.
    pub fn keeping_place(&mut self, mut walk: TreeWalk) -> Result<TreeWalk> {
        use rusqlite::OptionalExtension;
        let from: Option<String> = self
            .conn_mut()
            .prepare_cached("SELECT value FROM meta WHERE name = ?")?
            .query_row(params![place_mark(&walk.root)], |r| r.get(0))
            .optional()?;
        let from = from
            .and_then(|hex| from_hex(&hex))
            .map(|bytes| path_from_bytes(&bytes));
        if let Some(from) = &from {
            log::info!(
                "{}: the last walk was cut short; begun at {}",
                walk.root.display(),
                from.display()
            );
        }
        walk.place = Some(Place {
            from,
            written: Instant::now(),
            every: PLACE_EVERY,
        });
        Ok(walk)
    }

    /// Write down that the walk of `root` has reached `dir`. One that
    /// cannot be written costs the next walk its place and no more.
    fn write_place(&mut self, root: &Path, dir: &Path) {
        let wrote = self
            .conn_mut()
            .prepare_cached("INSERT OR REPLACE INTO meta (name, value) VALUES (?, ?)")
            .and_then(|mut s| s.execute(params![place_mark(root), hex(&path_bytes(dir))]));
        if let Err(e) = wrote {
            log::debug!("{}: the walk's place not kept: {e}", root.display());
        }
    }

    /// Forget the place of a walk of `root` that is done. One that cannot
    /// be forgotten has the next walk begin there, and does not fail this
    /// one.
    fn forget_place(&mut self, root: &Path) {
        let forgot = self
            .conn_mut()
            .prepare_cached("DELETE FROM meta WHERE name = ?")
            .and_then(|mut s| s.execute(params![place_mark(root)]));
        if let Err(e) = forgot {
            log::error!("{}: the walk's place not forgotten: {e}", root.display());
        }
    }

    /// The files the index holds in `root` and under it, those under
    /// `left_out` not counted.
    fn files_held(&mut self, root: &Path, left_out: &[PathBuf]) -> Result<usize> {
        let mut count = |dir: &Path| -> Result<usize> {
            let (clause, params) = crate::under_roots_as(&[dir.to_path_buf()], false);
            let n: i64 = self
                .conn_mut()
                .prepare_cached(&format!(
                    "SELECT count(*) FROM files WHERE missing_since IS NULL AND ({clause})"
                ))?
                .query_row(rusqlite::params_from_iter(params), |r| r.get(0))?;
            Ok(n as usize)
        };
        let mut held = count(root)?;
        for dir in left_out {
            // One inside another is counted with it.
            if !left_out.iter().any(|l| l != dir && dir.starts_with(l)) {
                held = held.saturating_sub(count(dir)?);
            }
        }
        Ok(held)
    }

    /// Walk `walk` on until it is done, or until `stop` says so after
    /// a batch or between folders, when the report comes back with
    /// [`Report::stopped`] set and `walk` holds where it got to: the
    /// folder it was in the middle of is listed again and gone on with,
    /// the files it had settled passed over, so a folder of any size is
    /// got through however often the walk stops. A file settled and
    /// changed since is the next pass's to see, as one in a folder
    /// behind the walk is. At least one folder, or one batch of its
    /// files, is looked at a call. The report is the whole walk's so far.
    pub fn walk_until(
        &mut self,
        walk: &mut TreeWalk,
        progress: &mut dyn FnMut(Progress<'_>),
        stop: &dyn Fn() -> bool,
    ) -> Result<Report> {
        let taken_up = std::mem::replace(&mut walk.begun, true);
        // Each call a pass of its own: a walk taken up looks again.
        self.mount_looks = MountLooks::default();
        if walk.unresolved {
            let given = walk.root.clone();
            let Some((root, exists)) = resolve_far(walk.far.as_ref(), &given)? else {
                return Ok(Report {
                    stopped: true,
                    unanswered: Some(given),
                    ..walk.report.clone()
                });
            };
            // Not there, by a resolve made long after the walk was begun
            // and with no look at the root: a share's mount point gone
            // with the share (macOS takes `/Volumes/NAS` away), never a
            // root deleted. An error, with nothing marked; a root that is
            // truly gone is the next pass's to find, through its look.
            if !exists {
                return Err(no_such_folder(&root));
            }
            walk.unresolved = false;
            walk.dirs = vec![root.clone()];
            walk.root = root;
            walk.exists = exists;
            // What is left out, filtered against the root as it is now.
            let given = std::mem::take(&mut walk.left_given);
            walk.leave_out(&given);
        } else if taken_up && walk.exists && walk.far.is_some() {
            // Taken up again on a share, perhaps long after it stopped:
            // its root looked at as a new walk's is, before anything under
            // it is. Gone, or empty with rows under it (a mount point left
            // bare by a share unmounted), it is an error and nothing is
            // marked; the next pass's look finds what it is.
            let root = walk.root.clone();
            let unanswered = |walk: &TreeWalk| Report {
                stopped: true,
                unanswered: Some(root.clone()),
                ..walk.report.clone()
            };
            match resolve_far(walk.far.as_ref(), &root)? {
                None => return Ok(unanswered(walk)),
                Some((_, false)) => return Err(no_such_folder(&root)),
                Some((_, true)) => {}
            }
            match read_far(walk.far.as_ref(), &root, is_empty_dir) {
                Ok(true) if has_rows_under(self.conn_mut(), &path_bytes(&root))? => {
                    return Err(bare_mount_point(&root));
                }
                Ok(_) => {}
                Err(e) if crate::far::is_unanswered(&e) => return Ok(unanswered(walk)),
                Err(e) => return Err(e.into()),
            }
        }
        let root = walk.root.clone();
        let held = match walk.held {
            Some(held) => held,
            None => {
                let held = if self.walked_whole(&root)? {
                    self.files_held(&root, &walk.left_out)?
                } else {
                    0
                };
                *walk.held.insert(held)
            }
        };
        let mut first = true;
        while let Some(dir) = walk.dirs.pop() {
            // Between folders as well as between batches: a tree of
            // small folders never fills a batch.
            if !first && stop() {
                walk.dirs.push(dir);
                return Ok(walk.stopped());
            }
            first = false;
            // A share with a read out that did not answer is asked
            // nothing: the walk waits here for it, rather than taking
            // every folder after it for one that cannot be read.
            if walk.stalled() {
                return Ok(walk.waiting(dir.clone(), dir));
            }
            if let Some(place) = &mut walk.place
                && dir != root
                && place.written.elapsed() >= place.every
            {
                place.written = Instant::now();
                not_abandoned()?;
                self.write_place(&root, &dir);
            }
            // A folder given up on is one that cannot be read.
            if dir != root && walk.given_up.contains(&dir) {
                walk.report.errors.push((
                    dir.clone(),
                    "no answer from the network mount; given up on".into(),
                ));
                walk.report.unreadable.push(dir.clone());
                walk.visited.insert(path_bytes(&dir));
                walk.shielded.push(under_prefix(&path_bytes(&dir)));
                continue;
            }
            // A folder under the root that cannot be read (no
            // permission, a mount gone bad) is said in the report and
            // left as it was, rows and all; the rest of the tree is
            // walked. The first cut let it end the pass, and a root
            // with one locked folder in it was never indexed past it.
            let far = walk.far.clone();
            let given_up = std::mem::take(&mut walk.given_up);
            let mut settled = match walk.settled.take() {
                Some((at, settled)) if at == dir => settled,
                _ => HashSet::new(),
            };
            let walked = walk.report.seen();
            let mut progress = |p: Progress<'_>| progress(Progress { walked, held, ..p });
            let one = self.index_folder_far(
                &dir,
                &mut progress,
                stop,
                far.as_ref(),
                &given_up,
                &mut settled,
            );
            walk.given_up = given_up;
            let one = match one {
                Ok(one) => one,
                // Its read went unanswered: not a folder that cannot be
                // read, and the folders under it not ones the walk never
                // reached. Done again when the share answers.
                Err(Error::Io(e)) if far.is_some() && crate::far::is_unanswered(&e) => {
                    return Ok(walk.unanswered(dir.clone(), dir));
                }
                Err(Error::Io(e)) if dir != root => {
                    log::warn!("{}: {e}; left as it was", dir.display());
                    walk.may_pass(&dir, &e);
                    walk.report.errors.push((dir.clone(), e.to_string()));
                    walk.report.unreadable.push(dir.clone());
                    walk.visited.insert(path_bytes(&dir));
                    walk.shielded.push(under_prefix(&path_bytes(&dir)));
                    continue;
                }
                Err(e) => return Err(e),
            };
            // The files a stopped pass over this folder already did count
            // as unchanged to this one, looked at again or not: counted
            // once, as whatever the first look found them.
            let mut one = one;
            if let Some(mut partial) = walk.partial.take() {
                one.unchanged = one.unchanged.saturating_sub(partial.seen());
                one.given_up = one.given_up.saturating_sub(partial.given_up);
                // A set: a folder of thousands of files that fail lists
                // an error a file, in each leg.
                let said: HashSet<&(PathBuf, String)> = one.errors.iter().collect();
                partial.errors.retain(|e| !said.contains(e));
                one.add(partial);
            }
            if one.stopped {
                // Taken up again from this folder.
                let unanswered = one.unanswered.take();
                one.stopped = false;
                walk.partial = Some(one);
                return Ok(if let Some(at) = unanswered {
                    walk.unanswered(dir, at)
                } else {
                    walk.settled = Some((dir.clone(), settled));
                    walk.dirs.push(dir);
                    walk.stopped()
                });
            }

            // Its subfolders listed before its files are counted: a
            // listing that goes unanswered has the folder done again,
            // its files unchanged to the second look, when the share
            // answers.
            let listing = if walk.exists {
                Some(read_far(walk.far.as_ref(), &dir, subfolders))
            } else {
                None
            };
            if far.is_some()
                && listing
                    .as_ref()
                    .is_some_and(|l| l.as_ref().is_err_and(crate::far::is_unanswered))
            {
                walk.partial = Some(one);
                return Ok(walk.unanswered(dir.clone(), dir));
            }
            // Read whole: whatever stopped the walk before is behind it.
            walk.stalls = None;
            if !one.unavailable.is_empty() {
                walk.shielded.push(under_prefix(&path_bytes(&dir)));
            }
            walk.report.add(one);
            walk.visited.insert(path_bytes(&dir));
            let Some(listing) = listing else {
                continue;
            };
            let mut under = Vec::new();
            let listing = match listing {
                Ok(l) => l,
                Err(e) if dir != root => {
                    walk.may_pass(&dir, &e);
                    walk.report.errors.push((dir.clone(), e.to_string()));
                    walk.report.unreadable.push(dir.clone());
                    walk.shielded.push(under_prefix(&path_bytes(&dir)));
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            for (path, link) in listing {
                if link {
                    walk.report.skipped.push(path);
                } else if !walk.leaves_out(&path) {
                    under.push(path);
                }
            }
            // Popped from the end, so reversed to walk in name order.
            under.sort();
            // Above the folder a walk cut short had reached: on from there,
            // and those before it at the bottom, walked last.
            let before = walk
                .place
                .as_ref()
                .and_then(|p| p.from.as_ref()?.strip_prefix(&dir).ok()?.iter().next())
                .map_or(0, |next| {
                    let next = dir.join(next);
                    under.partition_point(|d| *d < next)
                });
            let later = under.split_off(before);
            walk.dirs.splice(0..0, under.into_iter().rev());
            walk.dirs.extend(later.into_iter().rev());
        }
        // A folder gone between its listing and its read is an ordinary
        // delete under a root that still reads and is not empty; under one
        // that does not, or reads empty (a mount point left by an unmount),
        // it went with the disk, and may be back. One there again when the
        // walk ends went with a disk that dropped and came back meanwhile;
        // one renamed or deleted stays gone.
        not_abandoned()?;
        let gone_maybe = std::mem::take(&mut walk.gone_maybe);
        if !gone_maybe.is_empty() {
            if matches!(read_far(walk.far.as_ref(), &root, is_empty_dir), Ok(false)) {
                walk.report.disk_dropped = gone_maybe
                    .iter()
                    .any(|dir| read_far(walk.far.as_ref(), dir, is_empty_dir).is_ok());
            } else {
                walk.report.may_pass.extend(gone_maybe);
                walk.report.disk_dropped = true;
            }
        }
        // Rows in a package below the root, which the walk never goes
        // into: indexed before it passed over packages. Forgotten once a
        // root, not marked missing, since the files are there and no
        // pass will find them again; nothing on the disk is touched.
        walk.report.forgotten += self.forget_in_packages(&root)?;
        // Folders the index holds under the root that the walk did
        // not reach and that are not there: gone, with their files.
        let prefix = under_prefix(&path_bytes(&root));
        let gone: Vec<Vec<u8>> = {
            let mut stmt = self.conn_mut().prepare_cached(
                "SELECT DISTINCT folder FROM files \
                 WHERE substr(folder, 1, ?) = ? AND missing_since IS NULL",
            )?;
            let rows = stmt.query_map(params![prefix.len() as i64, prefix], |r| {
                r.get::<_, Vec<u8>>(0)
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let now = now_secs();
        let mut went = Vec::new();
        for folder in gone {
            // The cheap questions first: a left-out folder (a share below
            // the root) is not asked of the disk at all.
            if walk.visited.contains(&folder)
                || walk.leaves_out(&path_from_bytes(&folder))
                || walk.shielded.iter().any(|s| folder.starts_with(s))
                // A share that does not answer, or a read that failed,
                // has not said it is gone.
                || !read_far(walk.far.as_ref(), &path_from_bytes(&folder), is_gone)
                    .unwrap_or(false)
            {
                continue;
            }
            // Gone with its share: under a mount point with nothing
            // mounted on it, the folder is away, not deleted.
            match self.unmounted_above(&path_from_bytes(&folder), walk.far.as_ref(), true) {
                Ok(None) => {}
                Ok(Some(point)) => {
                    log::info!(
                        "{}: nothing mounted on {}; left as it was",
                        path_from_bytes(&folder).display(),
                        point.display()
                    );
                    continue;
                }
                Err(Error::Io(e)) if crate::far::is_unanswered(&e) => continue,
                Err(e) => return Err(e),
            }
            // After the share's answer, which may have come long after it
            // was asked: a pass left behind meanwhile marks nothing.
            not_abandoned()?;
            let had = live_files(self.conn_mut(), &folder, None)?;
            let marked = self.conn_mut().execute(
                "UPDATE files SET missing_since = ? WHERE folder = ? AND missing_since IS NULL",
                params![now, folder],
            )?;
            log::info!(
                "{}: gone, {marked} files marked missing",
                path_from_bytes(&folder).display()
            );
            walk.report.missing += marked;
            went.push((path_from_bytes(&folder), had));
        }
        // All at once: a folder gone in this pass is no folder another
        // was renamed to, whatever order they were found in.
        let pairs = self.renames.gone(went, Instant::now());
        not_abandoned()?;
        follow_missing(self.conn_mut(), &pairs)?;
        walk.report.moved_folders.extend(pairs);
        // Round to its end: the next walk begins at the root. Not when the
        // disk dropped under it, which has the root walked again: the place
        // stands for that walk.
        if walk.place.is_some() && !walk.report.disk_dropped && walk.report.may_pass.is_empty() {
            self.forget_place(&root);
        }
        Ok(walk.report.clone())
    }

    /// Whether a walk of `root` (as [`crate::Roots`] keeps it) has run to its
    /// end, whole, in this library: one look in `meta`. Rows alone do
    /// not say it: a folder opened under a root writes its rows long
    /// before the root's walk reaches the rest (issue 389).
    pub fn walked_whole(&mut self, root: &Path) -> Result<bool> {
        Ok(self
            .conn_mut()
            .prepare_cached("SELECT 1 FROM meta WHERE name = ?")?
            .exists(params![walked_mark(root)])?)
    }

    /// Mark `root`'s walk run to its end, whole ([`Library::walked_whole`]).
    pub fn mark_walked_whole(&mut self, root: &Path) -> Result<()> {
        self.conn_mut()
            .prepare_cached("INSERT OR REPLACE INTO meta (name, value) VALUES (?, '1')")?
            .execute(params![walked_mark(root)])?;
        Ok(())
    }

    /// Forget the walked marks of `root` and of every folder under it:
    /// a root taken out of the library and added again is walked as one
    /// never walked. How many went. Their walks' places go with them.
    pub fn forget_walked_whole(&mut self, root: &Path) -> Result<usize> {
        let bytes = path_bytes(root);
        let prefix = hex(&under_prefix(&bytes));
        let mut forget = |mark: &str| -> Result<usize> {
            let under = format!("{mark}{prefix}");
            Ok(self
                .conn_mut()
                .prepare_cached("DELETE FROM meta WHERE name = ? OR substr(name, 1, ?) = ?")?
                .execute(params![
                    format!("{mark}{}", hex(&bytes)),
                    under.len() as i64,
                    under
                ])?)
        };
        forget(PLACE_MARK)?;
        forget(WALKED_MARK)
    }

    /// Once a library, at the first launch of a build that keeps the
    /// walked marks: each of `roots` with rows under it marked walked, so
    /// a library from before them keeps the order its walks had. Told by
    /// a `meta` name of its own, so no schema step is needed; how many
    /// were marked, `None` when it was done before.
    pub fn seed_walked_whole(&mut self, roots: &[PathBuf]) -> Result<Option<usize>> {
        const DONE: &str = "SELECT 1 FROM meta WHERE name = ?";
        // Asked before the lock is taken: every launch but one ends here.
        let done = self
            .conn_mut()
            .prepare_cached(DONE)?
            .exists(params![WALKED_SEEDED])?;
        if done {
            return Ok(None);
        }
        // And again under it: another editor may have seeded meanwhile.
        let tx = begin(self.conn_mut())?;
        if tx.prepare_cached(DONE)?.exists(params![WALKED_SEEDED])? {
            return Ok(None);
        }
        let mut marked = 0;
        for root in roots {
            if has_rows_under(&tx, &path_bytes(root))? {
                tx.prepare_cached("INSERT OR REPLACE INTO meta (name, value) VALUES (?, '1')")?
                    .execute(params![walked_mark(root)])?;
                marked += 1;
            }
        }
        tx.prepare_cached("INSERT OR REPLACE INTO meta (name, value) VALUES (?, '1')")?
            .execute(params![WALKED_SEEDED])?;
        tx.commit()?;
        Ok(Some(marked))
    }

    /// Forget the rows of every folder below `root` that lies in
    /// another program's package ([`greycard_core::decode::is_in_package`]),
    /// missing or not; how many rows went. Once a root: the rows an index
    /// made before the walks passed over packages. After that a row there
    /// is one the user opened or saved by hand, and stays; the walks just
    /// do not go in. The mark is kept in the library's `meta`, by the
    /// root, so each root is cleaned at its first finished walk, an
    /// offline one included: the forget asks nothing of the disk. A root
    /// that is itself a package keeps its rows: only what is below it is
    /// asked.
    /// The keywords and the rest keyed by a row go with it, as
    /// [`Library::forget`]'s do; the archive writes owed (`pending`) are
    /// kept, since the frame is still there and still edited, and the
    /// table is keyed by the frame's path, not its row.
    fn forget_in_packages(&mut self, root: &Path) -> Result<usize> {
        let mark = packages_mark(root);
        let done = self
            .conn_mut()
            .prepare_cached("SELECT 1 FROM meta WHERE name = ?")?
            .exists(params![mark])?;
        if done {
            return Ok(0);
        }
        let prefix = under_prefix(&path_bytes(root));
        let folders: Vec<Vec<u8>> = {
            let mut stmt = self.conn_mut().prepare_cached(
                "SELECT DISTINCT folder FROM files WHERE substr(folder, 1, ?) = ?",
            )?;
            let rows = stmt.query_map(params![prefix.len() as i64, prefix], |r| {
                r.get::<_, Vec<u8>>(0)
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let packaged: Vec<Vec<u8>> = folders
            .into_iter()
            .filter(|f| {
                path_from_bytes(f)
                    .strip_prefix(root)
                    .is_ok_and(greycard_core::decode::is_in_package)
            })
            .collect();
        not_abandoned()?;
        let tx = begin(self.conn_mut())?;
        let mut gone = 0;
        {
            let mut rows = tx.prepare_cached("DELETE FROM files WHERE folder = ?")?;
            for folder in &packaged {
                let went = rows.execute(params![folder])?;
                log::info!(
                    "{}: in another program's package, {went} rows forgotten",
                    path_from_bytes(folder).display()
                );
                gone += went;
            }
            tx.prepare_cached("INSERT OR REPLACE INTO meta (name, value) VALUES (?, '1')")?
                .execute(params![mark])?;
        }
        tx.commit()?;
        Ok(gone)
    }

    /// Bring one file's row up to date, under the same rules as its
    /// folder: after a sidecar is saved, for the row to say what the
    /// sidecar says without a pass over the folder. A file gone from
    /// its path is marked missing.
    pub fn index_file(&mut self, path: &Path) -> Result<Report> {
        let path = canonical_file(path);
        let folder = path.parent().unwrap_or(Path::new("")).to_path_buf();
        // Not there under a share's mount point with nothing mounted on
        // it: away with the share, not gone. The points read afresh: one
        // may have been recorded on another connection since.
        self.mount_looks.points = None;
        if !path.is_file()
            && let Some(point) = self.unmounted_above(&folder, None, true)?
        {
            return Err(Error::Io(crate::far::nothing_mounted_at(&point, &folder)));
        }
        let mut existing = HashMap::new();
        if let Some(row) = row_at(self.conn_mut(), &path_bytes(&path))? {
            existing.insert(path_bytes(&path), row);
        }
        // One whose stat fails for another reason than not being there
        // is passed on, for the pass to say so and keep its row.
        // A hidden file is no row, as its folder's listing has it.
        let files: Vec<PathBuf> =
            if is_file_or_unsure(&path) && !greycard_core::decode::is_hidden(&path) {
                vec![path]
            } else {
                Vec::new()
            };
        let takes = self.lightroom;
        let read = self.files_read.clone();
        index_paths(
            self.conn_mut(),
            &folder,
            &files,
            Given::Named,
            existing,
            &mut |_| {},
            &|| false,
            None,
            takes,
            &[],
            &read,
            &mut HashSet::new(),
            None,
        )
    }

    /// [`Library::index_file`] with `beat` called as the file is read:
    /// at every quarter megabyte where its reading falls back to the
    /// whole file. The file's reads are on this thread, a pass with no
    /// network reads having no threads of its own, so the decoder's
    /// beat for the thread reaches them.
    pub fn index_file_beating(
        &mut self,
        path: &Path,
        beat: std::sync::Arc<dyn Fn()>,
    ) -> Result<Report> {
        greycard_core::decode::beating_reads(beat, || self.index_file(path))
    }
}

fn row_from(r: &rusqlite::Row<'_>, from: usize) -> rusqlite::Result<Row> {
    Ok(Row {
        id: r.get(from)?,
        size: r.get::<_, i64>(from + 1)? as u64,
        mtime: r.get(from + 2)?,
        sidecar: r.get(from + 3)?,
        sidecar_hash: r.get(from + 4)?,
        missing: r.get::<_, Option<i64>>(from + 5)?.is_some(),
        style_read: r.get::<_, i64>(from + 6)? != 0,
        style_failed: r.get::<_, Option<String>>(from + 13)?.as_deref() == Some(READERS),
        exif_unread: r.get::<_, Option<i64>>(from + 14)?.is_some_and(|v| v != 0),
        edited: r.get::<_, i64>(from + 7)? != 0,
        develop_key: r.get(from + 8)?,
        hash: r.get(from + 9)?,
        mosaic_read: r.get::<_, i64>(from + 10)? != 0,
        lift_read: r.get::<_, i64>(from + 11)? != 0,
        camera_stars: r
            .get::<_, Option<i64>>(from + 12)?
            .map(|v| v.clamp(0, 5) as u8),
        camera_words: r
            .get::<_, Option<String>>(from + 15)?
            .map(|j| crate::words_of_column(&j)),
        made_from: r.get(from + 16)?,
        sidecar_size: r.get::<_, Option<i64>>(from + 17)?.map(|n| n as u64),
    })
}

/// A picture's row whose mark was never looked for (`made_from` NULL,
/// from before schema 37) with a raw of its stem among `files` now: its
/// words taken as unread for this pass, so its head is read once, the
/// mark with them, as the step from schema 36 does for the pictures
/// with such a raw then. A raw come beside an export of ours since the
/// step (moved back, copied in) leaves it no companion in the listing.
fn unread_marks_beside_raws(existing: &mut HashMap<Vec<u8>, Row>, files: &[PathBuf]) {
    let raws: HashSet<String> = files
        .iter()
        .filter(|p| greycard_core::decode::is_raw_path(p))
        .filter_map(|p| crate::pairs::stem_key(p))
        .collect();
    if raws.is_empty() {
        return;
    }
    for (key, row) in existing.iter_mut() {
        if row.made_from.is_some() || row.camera_words.is_none() || row.missing {
            continue;
        }
        let path = path_from_bytes(key);
        let picture = path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .is_some_and(|e| matches!(e.as_str(), "jpg" | "jpeg" | "tif" | "tiff" | "png" | "jxl"));
        let stem = path.file_stem().map(|s| s.to_string_lossy().to_lowercase());
        if picture && stem.is_some_and(|s| raws.contains(&s)) {
            row.camera_words = None;
        }
    }
}

fn rows_in_folder(conn: &Connection, folder: &[u8]) -> Result<HashMap<Vec<u8>, Row>> {
    let mut stmt = conn.prepare_cached(
        "SELECT path, id, size, mtime, sidecar, sidecar_hash, missing_since, style_read, \
         edited, develop_key, hash, mosaic IS NOT NULL, lift IS NOT NULL, camera_stars, \
         style_failed, exif_unread, camera_words, made_from, sidecar_size \
         FROM files WHERE folder = ?",
    )?;
    let rows = stmt.query_map(params![folder], |r| {
        Ok((r.get::<_, Vec<u8>>(0)?, row_from(r, 1)?))
    })?;
    Ok(rows.collect::<rusqlite::Result<HashMap<_, _>>>()?)
}

fn row_at(conn: &Connection, path: &[u8]) -> Result<Option<Row>> {
    use rusqlite::OptionalExtension;
    Ok(conn
        .prepare_cached(
            "SELECT id, size, mtime, sidecar, sidecar_hash, missing_since, style_read, \
             edited, develop_key, hash, mosaic IS NOT NULL, lift IS NOT NULL, camera_stars, \
             style_failed, exif_unread, camera_words, made_from, sidecar_size \
             FROM files WHERE path = ?",
        )?
        .query_row(params![path], |r| row_from(r, 0))
        .optional()?)
}

/// What a file has beside it now that the row mirrors: its `.gcd`,
/// where it is, and the XMP another tool wrote, with one hash over
/// both so a change to either has the row written again, and the
/// bytes themselves for the meta to be read from once. `None` when
/// the frame has neither.
struct SidecarNow {
    /// The `.gcd`, wherever it was found; none when the frame has only
    /// an XMP.
    path: Option<PathBuf>,
    hash: String,
    /// The `.gcd`'s mtime, else the XMP's.
    mtime: i64,
    /// The `.gcd`'s bytes, and so its length.
    json: Option<Vec<u8>>,
    /// The XMP beside the frame, as `xmp::path_of` picks it, and a
    /// culling tool's `IMG.xmp` the raw shares with its JPEG: each read
    /// once here, for the summary to take its words from.
    beside: greycard_edit_io::xmp::Beside,
}

/// What a carry came to ([`carry_sidecar`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Carry {
    /// The sidecar is at the new place.
    carried: bool,
    /// It could not go and is still to (`owed`).
    owed: bool,
    /// One was seen at the old place, not only a place that would not be
    /// looked at.
    seen: bool,
}

/// A raw found moved from `old` to `new` with no sidecar at the new
/// place: the sidecar it left behind, beside the old path or under the
/// old folder's hidden `.greycard`, carried to the new folder in the
/// same placement, so a raw dragged by hand keeps its edits and its
/// flag. The hidden placement is the one a hand move forgets, since a
/// file manager shows nothing beside the raw to take along. Nothing is
/// written over: a sidecar at the new place under either placement
/// leaves the old one where it is, and so does a name taken there by
/// the time the move is made. The XMP, a visible file beside the raw,
/// is left to the hand that moved the raw. Done in the first phase,
/// before the new place's sidecar is read, so the row's meta is the
/// carried sidecar's. What could not go is owed, and tried again
/// ([`owed`]). The asides are found in `listings`, the batch's one
/// listing of the old folder.
fn carry_sidecar(old: &Path, new: &Path, listings: &mut Listings) -> Carry {
    disk_call();
    let mut owed = Carry {
        carried: false,
        owed: true,
        seen: false,
    };
    // A place that could not be looked at may hold one.
    let from = match Sidecar::look(old) {
        Ok(Some(from)) => from,
        Ok(None) => return Carry::default(),
        Err(e) => {
            log::warn!("{}: its sidecar not looked for: {e}", old.display());
            return owed;
        }
    };
    owed.seen = true;
    let placement = if from.parent().and_then(Path::file_name)
        == Some(std::ffi::OsStr::new(greycard_edit::SIDECAR_FOLDER))
    {
        Placement::Folder
    } else {
        Placement::Beside
    };
    let to = Sidecar::path_in(new, placement);
    match Sidecar::look(new) {
        Ok(None) => {}
        // Cut off as it was written: no edit of the frame's to leave this
        // one for, nor ours to take away (`owed::Tried::Cut`).
        Ok(Some(there)) if Sidecar::copy_is(&there) == CopyIs::Broken => return owed,
        Ok(Some(there)) => {
            log::info!(
                "{}: the frame has {}; left where it is",
                from.display(),
                there.display()
            );
            return Carry::default();
        }
        Err(e) => {
            log::warn!(
                "{}: sidecar not carried from {}: {e}",
                new.display(),
                from.display()
            );
            return owed;
        }
    }
    if placement == Placement::Folder
        && let Some(folder) = new.parent()
        && let Err(e) = Sidecar::folder_under(folder)
    {
        log::warn!(
            "{}: sidecar not carried from {}: {e}",
            new.display(),
            from.display()
        );
        return owed;
    }
    // What saves put aside beside it goes along under the new name, so
    // no later frame of the old name takes it for its own.
    let asides = listings.asides_of(&from);
    match move_noreplace(&from, &to) {
        Ok(()) => {
            log::info!("{}: sidecar carried from {}", to.display(), from.display());
            listings.moved(&from, &to);
            for aside in asides {
                let there = greycard_edit::aside_at(&aside, &from, &to);
                match move_noreplace(&aside, &there) {
                    Ok(()) => listings.moved(&aside, &there),
                    Err(e) => log::warn!(
                        "{}: not carried to {}: {e}",
                        aside.display(),
                        there.display()
                    ),
                }
            }
            Carry {
                carried: true,
                ..Carry::default()
            }
        }
        Err(e) => {
            log::warn!(
                "{}: sidecar not carried from {}: {e}",
                to.display(),
                from.display()
            );
            // A name taken since the look is the frame's own edit.
            Carry {
                owed: e.kind() != std::io::ErrorKind::AlreadyExists,
                ..owed
            }
        }
    }
}

/// The names in the folders a batch carries sidecars out of, each
/// listed once a batch: a folder of raws moved by hand is a carry a
/// frame, and a listing a carry would list the folder once a frame,
/// slow on a share. Kept to what the folder holds as the batch's own
/// moves change it, so it answers as a fresh listing would. Owned by
/// one batch and dropped at its end, since another hand may change the
/// folder meanwhile; `move_noreplace` stays the judge of a name taken.
#[derive(Default)]
struct Listings(HashMap<PathBuf, Vec<OsString>>);

impl Listings {
    /// What saves put aside beside the sidecar at `sidecar`
    /// ([`greycard_edit::asides_among`]): none when its folder will not
    /// list, and a folder that would not list is asked again next time.
    fn asides_of(&mut self, sidecar: &Path) -> Vec<PathBuf> {
        let Some(folder) = sidecar.parent() else {
            return Vec::new();
        };
        if !self.0.contains_key(folder) {
            #[cfg(test)]
            LISTED.with(|l| l.set(l.get() + 1));
            let Ok(names) = std::fs::read_dir(folder)
                .and_then(|d| d.map(|e| e.map(|e| e.file_name())).collect())
            else {
                return Vec::new();
            };
            self.0.insert(folder.to_path_buf(), names);
        }
        greycard_edit::asides_among(sidecar, &self.0[folder])
    }

    /// `from` moved to `to` by this batch: gone from its folder's
    /// names and there in the other's, for each listed.
    fn moved(&mut self, from: &Path, to: &Path) {
        if let (Some(folder), Some(name)) = (from.parent(), from.file_name())
            && let Some(names) = self.0.get_mut(folder)
        {
            names.retain(|n| n != name);
        }
        if let (Some(folder), Some(name)) = (to.parent(), to.file_name())
            && let Some(names) = self.0.get_mut(folder)
        {
            names.push(name.to_os_string());
        }
    }
}

/// `from` moved to `to`, never over a file there: a hard link, which
/// fails where `to` exists, then the unlink; across devices or on a
/// file system without links, a copy into a file that must be new,
/// then the unlink.
fn move_noreplace(from: &Path, to: &Path) -> std::io::Result<()> {
    match std::fs::hard_link(from, to) {
        Ok(()) => return std::fs::remove_file(from),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Err(e),
        Err(_) => {}
    }
    copy_new(from, to, |file, bytes| {
        std::io::Write::write_all(file, bytes)?;
        greycard_core::fs::sync_file(file, to, true)
    })?;
    std::fs::remove_file(from)
}

/// `from` copied by `write` into a new file at `to`, never over one
/// there. A write that fails takes its cut-off file away again, so
/// nothing reads it as the sidecar and the name is free for a later
/// try. `write` is apart so a test can have it fail.
fn copy_new(
    from: &Path,
    to: &Path,
    write: impl FnOnce(&mut std::fs::File, &[u8]) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let bytes = Sidecar::bytes_at(from)?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(to)?;
    let written = write(&mut file, &bytes);
    // Closed first: Windows does not remove an open file.
    drop(file);
    if written.is_err()
        && let Err(e) = std::fs::remove_file(to)
    {
        log::warn!("{}: a cut-off copy not removed: {e}", to.display());
    }
    written
}

/// Folded into the hash of a frame with an XMP beside it by a pass that
/// takes Lightroom's develops: a row that holds it has had the XMP
/// looked at for one, and a row from a pass that did not look (one
/// that takes nothing, or a build before the take) is read again once.
const LOOKED: &[u8] = b"an XMP looked at for a Lightroom develop";
/// What goes into a row's hash before a culling tool's shared XMP, so
/// its bytes are never taken for the frame's own.
const SHARED: &[u8] = b"a culling tool's XMP shared with a JPEG";

/// What a probe read of a file: its EXIF, and what it says inside it
/// ([`CameraRead`]); and how the read went ([`Probe`]).
type Probed = (Exif, CameraRead, Probe);

/// How a probe went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Probe {
    /// The EXIF is the file's.
    Read,
    /// The file would not read: the EXIF is empty, and a new file's row
    /// is written with it all the same.
    Failed,
    /// An I/O error cut the read short: the EXIF is empty, and the file
    /// is read again after a wait rather than taken to say nothing.
    Cut,
}

/// What a file says inside it: the stars a camera wrote into it and the
/// words in its packet ([`greycard_edit_io::xmp::Inside`]); none at all
/// for a file that could not be read for them (no permission), which
/// says nothing, so its row is left to read them again at a later pass.
type CameraRead = Option<greycard_edit_io::xmp::Inside>;

/// What a read of a file's head found, with the mark said looked for:
/// `made_from` the frame named, or empty for none found. A row's
/// `made_from` is NULL only where no head was read for it under this
/// schema (a row from before schema 37), which a delete or a move takes
/// as a file it must read itself ([`crate::Mark::read`]).
fn looked(read: CameraRead) -> CameraRead {
    read.map(|mut inside| {
        inside.made_from.get_or_insert_with(String::new);
        inside
    })
}

/// What a file's summary knows of what it says inside it (the stars its
/// camera wrote, the words in its packet), before its sidecar is looked
/// at.
#[derive(Clone)]
enum Stars {
    /// The file was probed, and these are its stars.
    Probed(CameraRead),
    /// The file is as its row has it, so it was not probed.
    Unchanged(Row),
    /// A file new to the folder that was not probed: found moved, a
    /// move keeping its EXIF.
    Unprobed,
}

impl Stars {
    /// What the file says inside it for the summary of `path`, asked
    /// only where nothing stronger rates or names the frame
    /// (`summary_of`): a probe's where there was one, the row's where it
    /// has both the stars and the words, and read from the file's head
    /// only for a row that has not (one from before them, or a move),
    /// once.
    fn camera(&self, path: &Path) -> CameraRead {
        match self {
            Stars::Probed(inside) => return inside.clone(),
            Stars::Unchanged(row) => {
                if let Some(inside) = Self::of_row(row) {
                    return Some(inside);
                }
            }
            Stars::Unprobed => {}
        }
        disk_call();
        looked(greycard_edit_io::on_disk::inside_read(path))
    }

    /// What `row` knows of what its file says inside it: both its stars
    /// and its words, or nothing.
    fn of_row(row: &Row) -> CameraRead {
        let (stars, words) = (row.camera_stars?, row.camera_words.clone()?);
        Some(greycard_edit_io::xmp::Inside {
            stars: (stars > 0).then_some(stars),
            words,
            made_from: row.made_from.clone(),
        })
    }

    /// What the file says inside it as the row is to keep it
    /// (`camera_stars`, `camera_words`), known without a read: a
    /// probe's, or the row's own.
    fn known(&self) -> CameraRead {
        match self {
            Stars::Probed(inside) => inside.clone(),
            Stars::Unchanged(row) => Self::of_row(row),
            Stars::Unprobed => None,
        }
    }
}

/// A sidecar is small and is read whole: its hash is what says
/// whether it changed, since a save that changes one digit of a
/// rating changes neither its length nor, within one timestamp
/// tick, its mtime. The XMP beside the frame is read the same way
/// and folded into the hash, so a rating given in another tool is
/// seen by the next pass as a save here is.
///
/// What could not be looked at is said beside it (`unlooked`): the
/// `.gcd`'s places, whose look failed otherwise than "not there"
/// (`Sidecar::look`), or a `.gcd` found that would not read. The rest
/// (the XMP beside the frame) is read as for a frame with no `.gcd`; the
/// pass then keeps the meta of a row that has a `.gcd` on record as it
/// was (`write_looked`), and writes a row with none from what it found.
/// Written with no `.gcd`, a row that has one would lose the column that
/// says so, and the editor's guard against a sidecar out of reach with
/// it. The same looks at the `.gcd`'s places as `Sidecar::find`'s.
fn sidecar_of(raw: &Path, looks: bool) -> SidecarRead {
    disk_call();
    let mut unlooked = None;
    let mut path = Sidecar::look(raw).unwrap_or_else(|e| {
        unlooked = Some(format!("{}: {e}", raw.display()));
        None
    });
    let beside = greycard_edit_io::xmp::beside(raw);
    let (xmp, shared) = (beside.own.as_ref(), beside.shared.as_ref());
    if path.is_none() && xmp.is_none() && shared.is_none() {
        return SidecarRead {
            now: None,
            unlooked,
        };
    }
    let json = match path.as_deref() {
        Some(p) => match Sidecar::bytes_at(p) {
            Ok(bytes) => Some(bytes),
            Err(e) => {
                if !greycard_edit::looked_not_there(&e) {
                    unlooked = Some(format!("{}: {e}", p.display()));
                }
                path = None;
                None
            }
        },
        None => None,
    };
    let xmp_bytes = xmp.and_then(|x| x.bytes());
    if json.is_none() && xmp_bytes.is_none() && shared.is_none() {
        return SidecarRead {
            now: None,
            unlooked,
        };
    }
    let mtime = path
        .as_deref()
        .or(xmp.map(|x| x.path.as_path()))
        .or(shared.map(|s| s.path.as_path()))
        .and_then(|p| std::fs::metadata(p).ok())
        .map(|m| mtime_of(&m))
        .unwrap_or(0);
    // A frame with a `.gcd` alone hashes as it always did; the XMP,
    // when there is one, goes in after it with its length, so that a
    // byte moved from one file to the other is a change too. An XMP
    // a pass that takes looked at is marked so.
    let mut hasher = blake3::Hasher::new();
    hasher.update(json.as_deref().unwrap_or_default());
    if looks && xmp_bytes.is_some() {
        hasher.update(LOOKED);
    }
    if let Some(x) = xmp_bytes {
        hasher.update(&(x.len() as u64).to_le_bytes());
        hasher.update(x);
    }
    // A culling tool's shared XMP after both, marked, so a rating
    // given there is seen too.
    if let Some(s) = shared {
        hasher.update(SHARED);
        hasher.update(&(s.bytes.len() as u64).to_le_bytes());
        hasher.update(&s.bytes);
    }
    SidecarRead {
        now: Some(SidecarNow {
            path,
            hash: hasher.finalize().to_hex().to_string(),
            mtime,
            json,
            beside,
        }),
        unlooked,
    }
}

/// The frames of `folder` whose `.gcd` a pass could not look at, said
/// once in the log: their number and the first's error.
fn say_unlooked(folder: &Path, (n, first): &(usize, Option<String>)) {
    if let Some(first) = first {
        log::warn!(
            "{}: {n} sidecar(s) could not be looked at (the first: {first}); rows with one on \
             record keep their marks",
            folder.display()
        );
    }
}

/// What [`sidecar_of`] read, and what it could not look at.
struct SidecarRead {
    now: Option<SidecarNow>,
    /// Why the `.gcd` could not be looked at, when it could not.
    unlooked: Option<String>,
}

impl SidecarRead {
    /// The XMPs' bytes let go, once the frame is summed up or stands as
    /// it is: the row's write asks the hash and nothing of them, and a
    /// pass holds what it read of a batch of frames until it writes
    /// them.
    fn summed(&mut self) {
        if let Some(now) = &mut self.now {
            now.beside = Default::default();
        }
    }
}

impl Row {
    /// Whether the row, its file as it was, stands as it is beside
    /// `now`: it mirrors that sidecar already, and has what the file says
    /// inside it. Nothing of either is then summed up again, so no XMP is
    /// parsed, or warned of, and no raw opened for the orientation an XMP
    /// is measured against. Not asked of a file whose EXIF or maker's tags
    /// were read again, which may write the row's keys anew.
    fn stands(&self, now: Option<&SidecarNow>) -> bool {
        self.same_sidecar(now) && Stars::of_row(self).is_some()
    }

    /// Whether the sidecar beside the frame is the one the row mirrors,
    /// so nothing of it need be read again. An edited row with no
    /// develop key yet (from before schema 9) is read again whatever
    /// its hash, once, to fill it, and so is one with a `.gcd` and no
    /// length of it (from before schema 37).
    fn same_sidecar(&self, now: Option<&SidecarNow>) -> bool {
        if now.is_some() && self.edited && self.develop_key.is_none() {
            return false;
        }
        if let Some(json) = now.and_then(|s| s.json.as_ref())
            && self.sidecar_size != Some(json.len() as u64)
        {
            return false;
        }
        match now {
            None => self.sidecar.is_none() && self.sidecar_hash.is_none(),
            Some(s) => {
                self.sidecar.as_deref() == s.path.as_deref().map(path_bytes).as_deref()
                    && self.sidecar_hash.as_deref() == Some(s.hash.as_str())
            }
        }
    }
}

/// A write transaction, taken as one from the start. A deferred
/// transaction begins as a read and asks for the write lock at its
/// first write, and SQLite answers that upgrade with "busy" at once
/// rather than waiting, so two passes on two folders, or a pass and
/// the editor's `index_file`, collided instead of taking turns.
/// Immediate takes the lock up front, under the connection's busy
/// timeout. Every write of more than one statement begins here.
pub(crate) fn begin(conn: &mut Connection) -> Result<Transaction<'_>> {
    Ok(conn.transaction_with_behavior(TransactionBehavior::Immediate)?)
}

/// What the first phase found out about a file, for the second to
/// write.
enum Plan {
    /// The row's size and mtime match the file's; with the read of the
    /// maker's tags when the row had not had them read, and of its kind
    /// of mosaic when the row had not had that read, and the lift when
    /// the row had not had that read, and its EXIF probed again when
    /// the row was marked unread: none when the file refused it, the
    /// row's EXIF then kept.
    Same(
        Row,
        Option<Read<StyleTags>>,
        Option<Read<FileMosaic>>,
        Option<FrameStart>,
        Option<Option<Exif>>,
    ),
    /// The file changed on disk: hashed and probed again.
    Changed { row: Row, hash: String, exif: Exif },
    /// No row at this path when the folder's rows were read: hashed,
    /// and probed unless a move looked likely, since a move keeps
    /// its EXIF. `unread` when an I/O error cut its probe short: the
    /// row is written, marked for its EXIF to be read again.
    Fresh {
        hash: String,
        exif: Option<Exif>,
        unread: bool,
    },
}

/// One file looked at, with everything the disk had to say of it:
/// the file itself, its sidecar and XMP as they were then and what the
/// row mirrors of them, and for a file new to the folder the gone row
/// it most likely moved from. The second phase asks the disk nothing
/// more, so a share that stops answering mid-pass stops it in the first
/// phase, holding no lock. A save made between the phases has already
/// written its own row (`index_file`), and the second phase leaves that
/// row's meta as the save wrote it; a save after the commit writes it
/// itself.
struct Looked<'a> {
    path: &'a Path,
    key: Vec<u8>,
    size: u64,
    mtime: i64,
    plan: Plan,
    sidecar: Option<SidecarNow>,
    /// None where the row stands as it is ([`Row::stands`]).
    summary: Option<Summary>,
    /// A row with this file's hash whose file is gone from a folder
    /// still in use: the move's other end, as the first phase found it.
    moved: Option<(i64, Vec<u8>)>,
    /// The `.gcd` could not be looked at ([`sidecar_of`]): a row with
    /// one on record keeps its meta as it was.
    unlooked: bool,
    /// What came of carrying the sidecar it left at the move's other end.
    carry: Carry,
}

#[cfg(test)]
thread_local! {
    /// While set, the second phase of a batch is under way and holds
    /// the write lock: a disk call counted then is one made under it.
    static UNDER_LOCK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Disk calls made by a pass on this thread: all of them, and
    /// those under the write lock.
    static DISK_CALLS: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
    /// While set, `probe` is under way: its disk calls are the one kind
    /// the second phase may make.
    static IN_PROBE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Folders listed for the asides of the sidecars carried on this
    /// thread.
    static LISTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A test's count of a disk call the pass makes. Under the write lock
/// one outside `probe` is a panic, so a disk call added to the second
/// phase later fails the tests rather than slipping past the count.
#[inline]
fn disk_call() {
    #[cfg(test)]
    {
        let locked = UNDER_LOCK.with(|u| u.get());
        assert!(
            !locked || IN_PROBE.with(|p| p.get()),
            "a disk call under the write lock outside probe"
        );
        DISK_CALLS.with(|c| {
            let (all, under) = c.get();
            c.set((all + 1, under + usize::from(locked)));
        });
    }
}

/// How often a running pass says in the log what the buffers a raw's
/// length hold (`greycard_core::decode::file_buffers_said`).
const BUFFERS_EVERY: Duration = Duration::from_secs(2);

/// The line on the buffers a raw's length, at most once every
/// [`BUFFERS_EVERY`] whatever passes are running, and the first at a
/// pass's first file.
fn said_buffers() {
    static LAST: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.is_none_or(|t| t.elapsed() >= BUFFERS_EVERY) {
        *last = Some(Instant::now());
        drop(last);
        log::info!("index: {}", greycard_core::decode::file_buffers_said());
        greycard_core::decode::expire_pooled();
    }
}

/// A file's first phase read ahead on a thread of its own: whatever
/// the pass would read of it, given what its row says. A fresh file is
/// probed with its hash, though a move would not need it: a probe
/// wasted on a rare move costs less than a second round trip on every
/// file. Each field the pass takes is taken out, so it is used once.
struct Ahead {
    stat: Stat,
    hash: Option<std::result::Result<String, String>>,
    /// The probe and its lines for the report.
    exif: Option<(Probed, Vec<(PathBuf, String)>)>,
    /// The maker's tags read ahead, when they were, and how the read
    /// went; one that failed the pass does not make again.
    style: Option<Read<StyleTags>>,
    mosaic: Option<Read<FileMosaic>>,
    /// The frame's start read ahead, for a row that had not had it read.
    lift: Option<FrameStart>,
    /// The sidecar read ahead, and what of it could not be looked at
    /// ([`sidecar_of`]).
    sidecar: SidecarRead,
    /// None where the row stands as it is ([`Row::stands`]).
    summary: Option<Summary>,
    /// What the reads ahead read of a raw with an XMP beside it, for
    /// a Lightroom take to read again from rather than the share
    /// ([`greycard_core::kept`]): the XMP, the folder's names, and the
    /// raw's pieces. None for a pass that takes nothing, or a file with
    /// no XMP of its own.
    kept: Option<greycard_core::kept::Kept>,
}

fn read_ahead(path: &Path, hint: Option<Row>, looks: bool) -> Ahead {
    #[cfg(any(test, feature = "fixtures"))]
    crate::fixture::held_read(path);
    let mut kept = greycard_core::kept::Kept::default();
    let mut ahead = kept.keep(|| read_ahead_kept(path, hint, looks));
    let own = ahead
        .sidecar
        .now
        .as_ref()
        .is_some_and(|s| s.beside.own.is_some());
    ahead.sidecar.summed();
    if looks && own {
        // Held until the pass takes this file, behind the reads before
        // it: not counted at the gate on the buffers a raw's length, or
        // the read the pass waits on could wait behind it.
        kept.set_aside();
        ahead.kept = Some(kept);
    }
    ahead
}

/// A file's size and mtime, or why they could not be had.
type Stat = std::result::Result<(u64, i64), NoStat>;

/// A stat that failed, as the report says it, and whether it was for
/// the file not being there.
#[derive(Clone)]
struct NoStat {
    said: String,
    not_there: bool,
}

/// `path`'s stat. What is not a regular file is no frame, and is not
/// read (a pipe's read would never return): one listed for want of an
/// answer may turn out to be one.
fn stat_of(path: &Path) -> Stat {
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() => Ok((m.len(), mtime_of(&m))),
        Ok(_) => Err(NoStat {
            not_there: true,
            said: "not a file".into(),
        }),
        Err(e) => Err(NoStat {
            not_there: greycard_edit::looked_not_there(&e),
            said: e.to_string(),
        }),
    }
}

/// [`read_ahead`]'s reads, kept as they are made.
fn read_ahead_kept(path: &Path, hint: Option<Row>, looks: bool) -> Ahead {
    let stat = stat_of(path);
    let mut ahead = Ahead {
        stat: stat.clone(),
        hash: None,
        exif: None,
        style: None,
        mosaic: None,
        lift: None,
        sidecar: SidecarRead {
            now: None,
            unlooked: None,
        },
        summary: None,
        kept: None,
    };
    let Ok((size, mtime)) = stat else {
        return ahead;
    };
    // The row the file is as it was in, when it is.
    let same = hint.filter(|h| h.size == size && h.mtime == mtime);
    match &same {
        Some(h) => {
            ahead.style = h.style_wanted(path).then(|| read_style(path));
            ahead.mosaic = h.mosaic_wanted(path).then(|| read_mosaic(path));
            ahead.lift = (!h.lift_read).then(|| read_lift(path));
            if h.exif_wanted(path) {
                let mut report = Report::default();
                let probed = probe(path, &mut report);
                ahead.exif = Some((probed, report.errors));
            }
        }
        None => {
            let hash = hash::hash_file(path).map_err(|e| e.to_string());
            if hash.is_ok() {
                let mut report = Report::default();
                let probed = probe(path, &mut report);
                ahead.exif = Some((probed, report.errors));
            }
            ahead.hash = Some(hash);
        }
    }
    ahead.sidecar = sidecar_of(path, looks);
    let reread = ahead.style.is_some() || ahead.exif.is_some();
    if same
        .as_ref()
        .is_some_and(|row| !reread && row.stands(ahead.sidecar.now.as_ref()))
    {
        return ahead;
    }
    let stars = match (same, &ahead.exif) {
        (Some(row), Some((probed, _))) if probed.2 != Probe::Read => Stars::Unchanged(row),
        (_, Some((probed, _))) => Stars::Probed(probed.1.clone()),
        (Some(row), None) => Stars::Unchanged(row),
        // Not hashed: the pass goes no further with it.
        (None, None) => Stars::Probed(Some(Default::default())),
    };
    ahead.summary = Some(summary_with(ahead.sidecar.now.as_ref(), path, &stars));
    ahead
}

/// What the files given to a pass are of their folder.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Given {
    /// All of them: a row's file not among them is gone.
    Whole,
    /// Those its listing could name, an entry having failed to read: a
    /// file not among them may be there.
    Part,
    /// The ones asked for, `existing` holding their rows alone.
    Named,
}

/// The pass over `files`, which are all in `folder`, against
/// `existing`, the folder's rows by path; what is left of `existing`
/// at the end is marked missing, but for a folder listed in part
/// ([`Given::Part`]).
///
/// Two phases a batch. The first stats, hashes and probes the files
/// with no transaction open, which is where the time goes — a cold
/// raw is tens of milliseconds — and the second writes the batch's
/// rows in one short write transaction. The first cut held the
/// write lock through the probing and took the next transaction the
/// moment it committed, and a second writer polling for the lock
/// never once found it free and gave up at its timeout. `existing`
/// was read before the pass and another writer may have added a row
/// since, so a path it did not hold is looked up again inside the
/// transaction before anything is inserted.
///
/// `settled` are files a pass over the folder that was stopped settled
/// the rows of: each still listed, its row live, is counted unchanged and
/// not looked at. The files this pass settles are added to it.
///
/// `names` is the folder's listing, for who shares a frame's stem: the
/// pass's reads ask it and not the disk, a file a frame. A sidecar the
/// pass or a save writes meanwhile changes nothing it is asked, only a
/// picture come or gone does, and the row is then the next pass's to put
/// right by its hash. What writes beside a frame, a Lightroom take or a
/// sidecar carried, asks the disk. None: every read asks the disk.
// The connection, the folder's files and rows, progress, stop, and the
// channel the far reads are asked on.
#[allow(clippy::too_many_arguments)]
fn index_paths(
    conn: &mut Connection,
    folder: &Path,
    files: &[PathBuf],
    given: Given,
    mut existing: HashMap<Vec<u8>, Row>,
    progress: &mut dyn FnMut(Progress<'_>),
    stop: &dyn Fn() -> bool,
    far: Option<&Far>,
    takes: Option<Placement>,
    given_up: &[PathBuf],
    read: &std::sync::atomic::AtomicUsize,
    settled: &mut HashSet<Vec<u8>>,
    names: Option<Arc<Names>>,
) -> Result<Report> {
    let looks = takes.is_some();
    let mut report = Report::default();
    // Out of `existing`, so none is marked missing at the end.
    let passed_over: HashSet<&Path> = files
        .iter()
        .filter(|p| {
            let key = path_bytes(p);
            settled.contains(&key)
                && existing.get(&key).is_some_and(|row| !row.missing)
                && existing.remove(&key).is_some()
        })
        .map(PathBuf::as_path)
        .collect();
    let total = files.len();
    let folder_bytes = path_bytes(folder);
    let folder_text = path_text(folder);
    let mut looked: Vec<Looked<'_>> = Vec::with_capacity(BATCH);
    let mut disk = Disk {
        folder: &folder_bytes,
        listed: (given == Given::Whole).then(|| files.iter().map(|p| path_bytes(p)).collect()),
        in_use: HashMap::new(),
        far,
        unanswered: None,
    };
    // Over a network mount the first phase's reads of each file are
    // made ahead, several at once and each under the limit, with what
    // the row says to decide what to read; the pass below takes them in
    // order and reads in place only what they could not know.
    let mut ahead = far.map(|f| {
        let items: Vec<(PathBuf, Option<Row>)> = files
            .iter()
            .filter(|p| !passed_over.contains(p.as_path()) && !given_up.contains(p))
            .map(|p| (p.clone(), existing.get(&path_bytes(p)).cloned()))
            .collect();
        let names = names.clone();
        let read: Arc<dyn Fn((PathBuf, Option<Row>)) -> Ahead + Send + Sync> =
            Arc::new(move |(path, hint)| {
                Names::among(names.as_ref(), || read_ahead(&path, hint, looks))
            });
        f.many(items, read)
    });
    let mut since = Instant::now();
    let mut listings = Listings::default();
    // A read over the share that went unanswered, and is not back: the
    // pass stops at the file it was on, as it stops for `stop`, and is
    // done again from there when the share answers. A read that failed
    // otherwise is the file's error, as on a local disk.
    let far_said = |e: &std::io::Error| far.is_some() && crate::far::is_unanswered(e);
    let mut unanswered: Option<PathBuf> = None;
    // Over a network mount a Lightroom take is made on a thread of its
    // own while the pass goes on to the next files, a few out at once,
    // and its answer is laid on the file's place in the batch before
    // the batch is written: what the batch's write waits for is the
    // takes, not their reads one after another. Takes and reads ahead
    // share the share's few reads at once.
    let mut takes_out = far.map(TakesOut::new);
    // The frames whose `.gcd` could not be looked at, and the first's
    // error: said once for the folder ([`say_unlooked`]).
    let mut unlooked_seen: (usize, Option<String>) = (0, None);
    for (done, path) in files.iter().enumerate() {
        if passed_over.contains(path.as_path()) {
            report.unchanged += 1;
            continue;
        }
        said_buffers();
        let before = Before {
            errors: report.errors.len(),
            carried: report.carried,
        };
        progress(Progress {
            done,
            total,
            path,
            written: report.added
                + report.moved
                + report.changed
                + report.meta_refreshed
                + report.returned
                + report.styled,
            placed: report.added + report.moved + report.returned + report.missing,
            read: read.load(std::sync::atomic::Ordering::Relaxed),
            walked: 0,
            held: 0,
        });
        let key = path_bytes(path);
        // Given up on by the walk: an error, its row as it was, and not
        // asked again (nor read ahead).
        if given_up.contains(path) {
            existing.remove(&key);
            report.given_up += 1;
            report.errors.push((
                path.clone(),
                "no answer from the network mount; given up on".into(),
            ));
            continue;
        }
        let mut early = match ahead.as_mut().and_then(Iterator::next) {
            None => None,
            Some(Ok(a)) => Some(a),
            Some(Err(e)) if far_said(&e) => {
                unanswered = Some(path.clone());
                break;
            }
            Some(Err(e)) => {
                // Not answered: its row is kept as it is, not marked
                // missing, and the next pass asks again.
                existing.remove(&key);
                report.errors.push((path.clone(), e.to_string()));
                continue;
            }
        };
        let stat = match early.as_ref() {
            Some(a) => a.stat.clone(),
            None => {
                disk_call();
                stat_of(path)
            }
        };
        let (size, mtime) = match stat {
            Ok(s) => s,
            Err(e) => {
                // Only one not there leaves its row to be marked
                // missing: any other error says nothing of that.
                if !e.not_there {
                    existing.remove(&key);
                }
                report.errors.push((path.clone(), e.said));
                continue;
            }
        };
        read.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let hashed = |report: &mut Report, early: &mut Option<Ahead>| {
            let got = match early.as_mut().and_then(|a| a.hash.take()) {
                Some(got) => got,
                None => {
                    disk_call();
                    hash::hash_file(path).map_err(|e| e.to_string())
                }
            };
            match got {
                Ok(h) => Some(h),
                Err(e) => {
                    report.errors.push((path.clone(), e));
                    None
                }
            }
        };
        let probed = |report: &mut Report, early: &mut Option<Ahead>| match early
            .as_mut()
            .and_then(|a| a.exif.take())
        {
            Some((probed, errors)) => {
                report.errors.extend(errors);
                probed
            }
            None => probe(path, report),
        };
        let mut moved = None;
        let mut carry = Carry::default();
        // What the camera's stars are for this file's summary: the
        // probe's, where it was probed.
        let mut stars = Stars::Unprobed;
        let plan = match existing.remove(&key) {
            Some(row) if row.size == size && row.mtime == mtime => {
                // A read ahead that failed is not made again here: on
                // a share that would be a second read for nothing.
                let style = match early.as_mut().and_then(|a| a.style.take()) {
                    Some(read) => Some(read),
                    None => row.style_wanted(path).then(|| read_style(path)),
                };
                let mosaic = match early.as_mut().and_then(|a| a.mosaic.take()) {
                    Some(mosaic) => Some(mosaic),
                    None => row.mosaic_wanted(path).then(|| read_mosaic(path)),
                };
                let lift = match early.as_mut().and_then(|a| a.lift.take()) {
                    Some(lift) => Some(lift),
                    None => (!row.lift_read).then(|| read_lift(path)),
                };
                // A row marked unread probed again; one an I/O error
                // cuts short again waits longer before the next, and one
                // the file will not give keeps the EXIF it has.
                let exif = match early.as_mut().and_then(|a| a.exif.take()) {
                    Some((probed, errors)) => {
                        report.errors.extend(errors);
                        Some(probed)
                    }
                    None => row.exif_wanted(path).then(|| probe(path, &mut report)),
                };
                stars = Stars::Unchanged(row.clone());
                let exif = exif.and_then(|(exif, camera, how)| match how {
                    Probe::Read => {
                        stars = Stars::Probed(camera);
                        Some(Some(exif))
                    }
                    Probe::Failed => Some(None),
                    Probe::Cut => {
                        io_failed(path);
                        None
                    }
                });
                Plan::Same(row, style, mosaic, lift, exif)
            }
            Some(row) => {
                let Some(hash) = hashed(&mut report, &mut early) else {
                    continue;
                };
                let (exif, camera, how) = probed(&mut report, &mut early);
                if how == Probe::Cut {
                    continue;
                }
                stars = Stars::Probed(camera);
                Plan::Changed { row, hash, exif }
            }
            None => {
                let Some(hash) = hashed(&mut report, &mut early) else {
                    continue;
                };
                let found = gone_by_hash(conn, &hash, &mut disk)?;
                // A move keeps its EXIF, so a file found moved is not
                // probed; over a network mount it was probed ahead
                // anyway, and that is kept, so a move that turns out
                // not to be one under the lock asks the share nothing
                // there.
                // A probe an I/O error cut short still writes the row,
                // so the frame shows, marked for its EXIF to be read
                // again once the wait after the error is out.
                let mut unread = false;
                let exif = if found.is_some() && early.is_none() {
                    None
                } else {
                    let (exif, camera, how) = probed(&mut report, &mut early);
                    if how == Probe::Cut {
                        io_failed(path);
                        unread = true;
                    } else {
                        stars = Stars::Probed(camera);
                    }
                    Some(exif)
                };
                // A read that did not answer decides nothing: taken for a
                // file gone or a folder empty, it would make a move a
                // copy, and the next pass would find the copy current.
                // The file is left to the next pass, which asks again.
                if let Some((e, far_said)) = disk.unanswered.take() {
                    if far_said {
                        unanswered = Some(path.clone());
                        break;
                    }
                    report.errors.push((path.clone(), e));
                    continue;
                }
                if let Some((_, old)) = &found {
                    let (old, new) = (path_from_bytes(old), path.clone());
                    carry = match far {
                        Some(f) => {
                            let mut held = std::mem::take(&mut listings);
                            let answer = f.one(move || {
                                #[cfg(any(test, feature = "fixtures"))]
                                crate::fixture::held_read(&old);
                                let carry = carry_sidecar(&old, &new, &mut held);
                                (carry, held)
                            });
                            match answer {
                                Ok((carry, held)) => {
                                    listings = held;
                                    carry
                                }
                                // Not recorded as a move, or its sidecar
                                // would be left at the old path for good:
                                // the next pass finds the move again and
                                // carries what is still to carry.
                                Err(e) if far_said(&e) => {
                                    unanswered = Some(path.clone());
                                    break;
                                }
                                Err(e) => {
                                    report.errors.push((path.clone(), e.to_string()));
                                    continue;
                                }
                            }
                        }
                        None => carry_sidecar(&old, path, &mut listings),
                    };
                    if carry.carried {
                        report.carried += 1;
                    }
                }
                moved = found;
                Plan::Fresh { hash, exif, unread }
            }
        };
        // The sidecar as it is now: read ahead, unless one was carried
        // here since, or its summary was left to a row that is not there.
        let same = matches!(plan, Plan::Same(..));
        let early = early
            .take()
            .filter(|a| !carry.carried && (same || a.summary.is_some()));
        let (sidecar, summary, kept) = match early {
            Some(a) => (a.sidecar, a.summary, a.kept),
            None => {
                let stars = stars.clone();
                // The row as it is, where its file is and nothing of the
                // file was read again.
                let same = match &plan {
                    Plan::Same(row, None, _, _, None) => Some(row.clone()),
                    _ => None,
                };
                let names = names.clone();
                let read = move |p: &Path| {
                    let mut sidecar = Names::among(names.as_ref(), || sidecar_of(p, looks));
                    let now = sidecar.now.as_ref();
                    let stands = same.is_some_and(|row| row.stands(now));
                    let summary = (!stands).then(|| summary_with(now, p, &stars));
                    sidecar.summed();
                    (sidecar, summary)
                };
                let (sidecar, summary) = match far {
                    Some(f) => {
                        let p = path.clone();
                        match f.one(move || read(&p)) {
                            Ok(got) => got,
                            Err(e) if far_said(&e) => {
                                unanswered = Some(path.clone());
                                break;
                            }
                            Err(e) => {
                                report.errors.push((path.clone(), e.to_string()));
                                continue;
                            }
                        }
                    }
                    None => read(path),
                };
                (sidecar, summary, None)
            }
        };
        // A `.gcd` that could not be looked at: counted, said once for
        // the folder at the end, and the row written with its meta kept
        // where it has a `.gcd` on record (`write_looked`).
        let SidecarRead {
            now: sidecar,
            unlooked,
        } = sidecar;
        if let Some(why) = &unlooked {
            unlooked_seen.0 += 1;
            unlooked_seen.1.get_or_insert_with(|| why.clone());
        }
        // A raw with no edit of ours (no `.gcd`, or one with meta alone)
        // and a Lightroom develop beside it: taken as an open takes it,
        // and written, after any carry above, so the row says what an
        // open will find and the next pass finds an edit and takes
        // nothing. An XMP the row has looked at already
        // (its hash, [`LOOKED`]) is not looked at again until it
        // changes.
        let looked_at = match &plan {
            Plan::Same(row, ..) => row.same_sidecar(sidecar.as_ref()),
            _ => false,
        };
        // No take over a `.gcd` that could not be looked at: it would
        // write over what may be there. Nor for a frame whose own `.gcd`
        // is still to come, found so now or on record, under the path its
        // row has until this pass writes it: the take would stand in its
        // place for good.
        let (sidecar, summary) = if let Some(placement) = takes
            && unlooked.is_none()
            && !carry.owed
            && !looked_at
            && summary
                .as_ref()
                .is_some_and(|s| !s.edited && s.versions.is_empty())
            && !owed::owes(
                conn,
                moved.as_ref().map_or(&key, |(_, old)| old),
                match &plan {
                    Plan::Changed { row, hash, exif } if *hash != row.hash => Some(exif),
                    _ => None,
                },
            )? {
            let names = names.clone();
            let take = move |p: &Path| {
                disk_call();
                // Whether there is anything to take, by the listing; the
                // take itself writes, and asks the disk.
                let waits = || greycard_edit_io::lightroom::beside::waits(p);
                if !Names::among(names.as_ref(), waits) {
                    return None;
                }
                // The setting for new edits does not matter here: a
                // Lightroom take starts its line at the schema's
                // default (`on_disk::starting_of`) whatever the fresh
                // sidecar held, as the window's own take does.
                // Nor does the lift: nothing of a line with no state is
                // kept, and the raw is not opened for it.
                greycard_edit_io::on_disk::load_sidecar_said(
                    p,
                    Some(placement),
                    &greycard_edit_io::on_disk::Fresh::default(),
                    greycard_edit_io::on_disk::frame_shape,
                    greycard_edit_io::on_disk::Lift::Left,
                );
                // A `.gcd` that could not be looked at after the take:
                // the row as the pass read it before.
                let mut read = sidecar_of(p, true);
                if read.unlooked.is_some() {
                    return None;
                }
                // A take that wrote no `.gcd` leaves the camera's stars
                // where they were.
                let summary = summary_with(read.now.as_ref(), p, &stars);
                read.summed();
                Some((read.now, summary))
            };
            match (far, takes_out.as_mut()) {
                (Some(f), Some(out)) => {
                    let p = path.clone();
                    let mut kept = kept.unwrap_or_default();
                    out.out.push_back(TakeOut {
                        at: looked.len(),
                        before,
                        take: f.later(move || {
                            #[cfg(any(test, feature = "fixtures"))]
                            crate::fixture::held_read(&p);
                            kept.keep(|| take(&p))
                        }),
                    });
                    (sidecar, summary)
                }
                _ => match take(path) {
                    Some((sidecar, summary)) => (sidecar, Some(summary)),
                    None => (sidecar, summary),
                },
            }
        } else {
            (sidecar, summary)
        };
        looked.push(Looked {
            path,
            key,
            size,
            mtime,
            plan,
            sidecar,
            summary,
            moved,
            unlooked: unlooked.is_some(),
            carry,
        });
        // The takes out and the reads ahead the pass waits on next, a
        // read at the least while files are left, no more than the reads
        // at once: the oldest take answered until they are.
        if let (Some(f), Some(out)) = (far, takes_out.as_mut()) {
            let reading = ahead.as_ref().map_or(0, |a| a.waited_on());
            let mut stopped = None;
            while out.out.len() + reading > f.at_once() && !out.out.is_empty() {
                if let Err(stop) = out.answer_oldest(&mut looked) {
                    stopped = Some(stop);
                    break;
                }
            }
            if let Some(stop) = stopped {
                stop_at(stop, &mut looked, &mut report, &mut unanswered);
                break;
            }
        }
        if looked.len() >= BATCH || since.elapsed() >= BATCH_TIME {
            if let Some(out) = takes_out.as_mut()
                && let Err(stop) = out.all_answered(&mut looked)
            {
                stop_at(stop, &mut looked, &mut report, &mut unanswered);
                break;
            }
            write_batch(
                conn,
                &folder_bytes,
                &folder_text,
                &mut looked,
                &mut existing,
                &mut report,
                settled,
            )?;
            since = Instant::now();
            listings = Listings::default();
            if stop() {
                report.stopped = true;
                say_unlooked(folder, &unlooked_seen);
                return Ok(report);
            }
        }
    }
    say_unlooked(folder, &unlooked_seen);
    if let Some(out) = takes_out.as_mut()
        && let Err(stop) = out.all_answered(&mut looked)
    {
        stop_at(stop, &mut looked, &mut report, &mut unanswered);
    }
    write_batch(
        conn,
        &folder_bytes,
        &folder_text,
        &mut looked,
        &mut existing,
        &mut report,
        settled,
    )?;
    if let Some(at) = unanswered {
        // Nothing marked missing: the files after it were not looked for.
        report.stopped = true;
        report.unanswered = Some(at);
        return Ok(report);
    }
    // What was not on disk. By id and path both: another writer may
    // have moved the row on since the folder's rows were read. A hidden
    // file's row, from before the listing passed over them, was never
    // a frame: it goes rather than waits under missing.
    let hidden = |key: &[u8]| greycard_core::decode::is_hidden(&path_from_bytes(key));
    if given == Given::Part {
        // One not listed may be the entry that would not read.
        existing.retain(|key, _| hidden(key));
    }
    if existing.iter().any(|(k, r)| !r.missing || hidden(k)) {
        not_abandoned()?;
        let tx = begin(conn)?;
        let now = now_secs();
        for (key, row) in &existing {
            if hidden(key) {
                tx.prepare_cached("DELETE FROM files WHERE id = ? AND path = ?")?
                    .execute(params![row.id, key])?;
                tx.prepare_cached("DELETE FROM pending WHERE frame = ?")?
                    .execute(params![key])?;
                continue;
            }
            if row.missing {
                continue;
            }
            report.missing += tx
                .prepare_cached(
                    "UPDATE files SET missing_since = ? WHERE id = ? AND path = ? \
                     AND missing_since IS NULL",
                )?
                .execute(params![now, row.id, key])?;
        }
        tx.commit()?;
    }
    Ok(report)
}

/// What a Lightroom take hands the pass: the sidecar and its summary
/// as the take left them, none when it took nothing.
type Taken = Option<(Option<SidecarNow>, Summary)>;

/// A Lightroom take out on its thread over a network mount, for the
/// file at `at` in the batch, and the report as it was before the file
/// was looked at.
struct TakeOut {
    at: usize,
    before: Before,
    take: crate::far::Later<Taken>,
}

/// What the report held before a file was looked at: how long its
/// errors were, and how many sidecars it had carried.
#[derive(Clone, Copy)]
struct Before {
    errors: usize,
    carried: usize,
}

/// Where a pass stops for a take that did not answer: the file's place
/// in the batch, and the report as it was before it.
struct Unanswered {
    at: usize,
    before: Before,
}

/// The pass's takes out, oldest first. Any left when it is dropped, by
/// a pass that stopped or failed, are let go as reads given up on
/// ([`Far::abandon`]), so the share is asked nothing new until each is
/// back, as for any read that did not answer.
struct TakesOut<'a> {
    far: &'a Far,
    out: std::collections::VecDeque<TakeOut>,
}

impl<'a> TakesOut<'a> {
    fn new(far: &'a Far) -> Self {
        TakesOut {
            far,
            out: std::collections::VecDeque::new(),
        }
    }

    /// The oldest take's answer laid on its file in `looked`: the
    /// sidecar the take wrote in place of the one read ahead. A take
    /// that failed otherwise leaves what was read ahead, the XMP looked
    /// at, as a take that took nothing does. One that did not answer is
    /// where the pass stops: nothing is laid, and the takes after it are
    /// let go, as are the files they were for.
    fn answer_oldest(&mut self, looked: &mut [Looked<'_>]) -> std::result::Result<(), Unanswered> {
        let Some(take) = self.out.pop_front() else {
            return Ok(());
        };
        match self.far.answer(take.take) {
            Ok(Some((sidecar, summary))) => {
                let file = &mut looked[take.at];
                file.sidecar = sidecar;
                file.summary = Some(summary);
                Ok(())
            }
            Ok(None) => Ok(()),
            // Not written with the row's word that its XMP was looked
            // at, or it would never be taken.
            Err(e) if crate::far::is_unanswered(&e) => {
                self.let_go();
                Err(Unanswered {
                    at: take.at,
                    before: take.before,
                })
            }
            Err(_) => Ok(()),
        }
    }

    /// Every take out answered, in order, before the batch is written;
    /// the first that did not answer stops it.
    fn all_answered(&mut self, looked: &mut [Looked<'_>]) -> std::result::Result<(), Unanswered> {
        while !self.out.is_empty() {
            self.answer_oldest(looked)?;
        }
        Ok(())
    }

    /// Every take out given up on. One that answers later has written
    /// its sidecar, which the pass taken up reads.
    fn let_go(&mut self) {
        for take in self.out.drain(..) {
            self.far.abandon(take.take);
        }
    }
}

impl Drop for TakesOut<'_> {
    fn drop(&mut self) {
        self.let_go();
    }
}

/// The pass stopped at a file whose take did not answer: the batch
/// kept up to it, and the report as it was before it, so the files from
/// it on are looked at, and said, once, when the pass is taken up
/// there.
fn stop_at(
    stop: Unanswered,
    looked: &mut Vec<Looked<'_>>,
    report: &mut Report,
    unanswered: &mut Option<PathBuf>,
) {
    *unanswered = Some(looked[stop.at].path.to_path_buf());
    looked.truncate(stop.at);
    report.errors.truncate(stop.before.errors);
    report.carried = stop.before.carried;
}

std::thread_local! {
    /// Whether the pass on this thread has been left behind by its caller:
    /// see [`abandonable`].
    static ABANDONED: std::cell::RefCell<Option<Box<dyn Fn() -> bool>>> =
        const { std::cell::RefCell::new(None) };
}

/// `job` run on this thread with `abandoned` asked before each batch of
/// rows is written, before a folder's rows are marked missing, and before
/// a walk's sweep of the folders gone: once it says so, the pass ends
/// there with [`Error::Abandoned`], having written nothing more. For a
/// pass whose thread was stuck on a share gone away and is woken long
/// after its caller left it behind and walked the root afresh: what it
/// read then is stale, and its rows and its missing marks would undo the
/// fresh walk's.
pub fn abandonable<R>(abandoned: Box<dyn Fn() -> bool>, job: impl FnOnce() -> R) -> R {
    struct Restore(Option<Box<dyn Fn() -> bool>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let was = self.0.take();
            ABANDONED.with(|a| *a.borrow_mut() = was);
        }
    }
    let _restore = Restore(ABANDONED.with(|a| a.replace(Some(abandoned))));
    job()
}

/// [`Error::Abandoned`] when the pass on this thread was left behind.
fn not_abandoned() -> Result<()> {
    if ABANDONED.with(|a| a.borrow().as_ref().is_some_and(|f| f())) {
        return Err(Error::Abandoned);
    }
    Ok(())
}

/// The second phase: the batch's rows, in one write transaction, and its
/// files added to `settled` once they are written.
fn write_batch(
    conn: &mut Connection,
    folder_bytes: &[u8],
    folder_text: &str,
    looked: &mut Vec<Looked<'_>>,
    existing: &mut HashMap<Vec<u8>, Row>,
    report: &mut Report,
    settled: &mut HashSet<Vec<u8>>,
) -> Result<()> {
    if looked.is_empty() {
        return Ok(());
    }
    let keys: Vec<Vec<u8>> = looked.iter().map(|l| l.key.clone()).collect();
    not_abandoned()?;
    let tx = begin(conn)?;
    #[cfg(test)]
    UNDER_LOCK.with(|u| u.set(true));
    let wrote = write_looked(&tx, folder_bytes, folder_text, looked, existing, report);
    #[cfg(test)]
    UNDER_LOCK.with(|u| u.set(false));
    wrote?;
    tx.commit()?;
    settled.extend(keys);
    Ok(())
}

/// The second phase's writes, under the lock, from what the first phase
/// found. The disk is asked nothing here but a probe, in two places, both
/// for a new file the first phase took for a move's other end and so did
/// not probe (a move keeps its EXIF), when another writer changed things
/// between the phases: a row it added at this path for a file of another
/// size or time, or the move's row it took (`still_gone` fails), leaving
/// the file a new one. Any other disk call under the lock fails the
/// tests (`disk_call`).
fn write_looked(
    tx: &Transaction<'_>,
    folder_bytes: &[u8],
    folder_text: &str,
    looked: &mut Vec<Looked<'_>>,
    existing: &mut HashMap<Vec<u8>, Row>,
    report: &mut Report,
) -> Result<()> {
    for Looked {
        path,
        key,
        size,
        mtime,
        plan,
        sidecar,
        summary,
        moved,
        unlooked,
        carry,
    } in looked.drain(..)
    {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
        // Nothing summed up, the row standing as it is: its meta is kept.
        let stands = summary.is_none();
        let summary = summary.unwrap_or_default();
        let seen = Seen {
            sidecar: sidecar.as_ref(),
            summary: &summary,
        };
        match plan {
            Plan::Same(row, style, mosaic, lift, exif) => {
                let snapshot = row.clone();
                let row = current(tx, &key, row)?;
                // Its `.gcd` on record and not to be looked at: the meta
                // as it was.
                let keep = stands || (unlooked && row.sidecar.is_some());
                let mut reframed = false;
                // EXIF read again: every column the probe fills, and
                // nothing of the hash, the focus, or the whole file's
                // hash, which the file being as it was keeps.
                // One the file would not give: the EXIF the row has
                // stays, and the mark goes, so it is not read for ever.
                match exif.filter(|_| row.exif_unread) {
                    Some(Some(exif)) => {
                        reframed = camera_frame_now(tx, row.id)? != exif.style.camera_frame_text();
                        write_exif(tx, row.id, &exif)?;
                        report.styled += 1;
                    }
                    Some(None) => {
                        tx.prepare_cached("UPDATE files SET exif_unread = NULL WHERE id = ?")?
                            .execute(params![row.id])?;
                    }
                    None => {}
                }
                match style.filter(|_| !row.style_read) {
                    Some(Read::Got(style)) => {
                        reframed |= write_style(tx, row.id, &style)?;
                        report.styled += 1;
                    }
                    // Not read again until the file changes or the
                    // readers do.
                    Some(Read::Nothing) => {
                        tx.prepare_cached("UPDATE files SET style_failed = ? WHERE id = ?")?
                            .execute(params![READERS, row.id])?;
                    }
                    Some(Read::Io) | None => {}
                }
                // A read that completed and found nothing is `unknown`,
                // not read again until the file changes; one an I/O
                // error cut short leaves the row unread.
                let mosaic = match mosaic.filter(|_| !row.mosaic_read) {
                    Some(Read::Got(m)) => Some(Some(m)),
                    Some(Read::Nothing) => Some(None),
                    Some(Read::Io) | None => None,
                };
                if let Some(mosaic) = mosaic {
                    tx.prepare_cached("UPDATE files SET mosaic = ? WHERE id = ?")?
                        .execute(params![FileMosaic::text(mosaic), row.id])?;
                }
                if let Some(start) = lift.filter(|_| !row.lift_read) {
                    tx.prepare_cached("UPDATE files SET lift = ?, own_render = ? WHERE id = ?")?
                        .execute(params![lift_column(start), start.own_render, row.id])?;
                }
                // A camera's frame read anew changes the key of an edit
                // with no crop: the row's keys are written again.
                if reframed && !keep && seen.sidecar.is_some() && !wrote_since(&snapshot, &row) {
                    write_meta(tx, row.id, seen)?;
                }
                // A row from before the camera's stars, or before the
                // words in the file's packet, read for them here
                // (`Stars::camera`): its meta as this pass summed it up,
                // knowing them, and both kept. A file that would not
                // read for them stays unread.
                let stars_read = row.camera_stars.is_none() && seen.summary.camera_stars.is_some();
                let words_read = row.camera_words.is_none() && seen.summary.camera_words.is_some();
                // A mark never looked for, read now (a raw come beside
                // the picture, `unread_marks_beside_raws`).
                let mark_read = row.made_from.is_none() && seen.summary.made_from.is_some();
                if (stars_read || words_read || mark_read) && !keep && !wrote_since(&snapshot, &row)
                {
                    write_meta(tx, row.id, seen)?;
                }
                settle_same(tx, &snapshot, row, seen, keep, report)?;
            }
            Plan::Changed { row, hash, exif } => {
                let snapshot = row.clone();
                let row = current(tx, &key, row)?;
                let reframed = camera_frame_now(tx, row.id)? != exif.style.camera_frame_text();
                // The file's own hash and EXIF whatever its `.gcd` says,
                // so it is not hashed again at every pass; its meta as it
                // was when the `.gcd` on record could not be looked at.
                update_file(tx, row.id, size, mtime, &hash, &exif)?;
                let keep = unlooked && row.sidecar.is_some();
                // With no `.gcd`, the meta is partly the file's own (its
                // camera's stars, the words in its packet another
                // program rewrote), so it is written again with it.
                // One whose file would not read for it (a share gone
                // between the probe and the read) is not written with
                // nothing in their place: its words are marked unread,
                // and a later pass reads them and writes it then.
                let no_gcd = seen.sidecar.is_none_or(|s| s.path.is_none());
                let inside_read = seen.summary.camera_words.is_some();
                if no_gcd && !inside_read && !keep {
                    tx.prepare_cached(
                        "UPDATE files SET camera_words = NULL, made_from = NULL WHERE id = ?",
                    )?
                    .execute(params![row.id])?;
                }
                // The mark is the file's own, as its hash is, whatever
                // its `.gcd` says or whether its meta is written below:
                // a file written over is ours, or no longer, at once.
                if inside_read {
                    tx.prepare_cached("UPDATE files SET made_from = ? WHERE id = ?")?
                        .execute(params![seen.summary.made_from, row.id])?;
                }
                if !keep
                    && !wrote_since(&snapshot, &row)
                    && (reframed || (no_gcd && inside_read) || !row.same_sidecar(seen.sidecar))
                {
                    write_meta(tx, row.id, seen)?;
                }
                rehashed(report, path, &row.hash, &hash);
                report.changed += 1;
                report.changed_files.push(path.to_path_buf());
            }
            Plan::Fresh { hash, exif, unread } => {
                if let Some(row) = row_at(tx, &key)? {
                    // Added by another writer since the folder's rows
                    // were read: its row is current, its meta included,
                    // as newer than the sidecar the first phase read.
                    if row.size == size && row.mtime == mtime {
                        if row.missing {
                            tx.prepare_cached(
                                "UPDATE files SET missing_since = NULL WHERE id = ?",
                            )?
                            .execute(params![row.id])?;
                            report.returned += 1;
                        }
                        report.unchanged += 1;
                    } else {
                        let (exif, unread) = match exif {
                            Some(exif) => (exif, unread),
                            None => probed_here(path, report),
                        };
                        update_file(tx, row.id, size, mtime, &hash, &exif)?;
                        mark_exif_unread(tx, row.id, unread)?;
                        rehashed(report, path, &row.hash, &hash);
                        report.changed += 1;
                        report.changed_files.push(path.to_path_buf());
                    }
                } else if let Some((id, old_path)) =
                    moved.filter(|(id, old)| still_gone(tx, *id, old, &hash).unwrap_or(false))
                {
                    tx.prepare_cached(
                        "UPDATE files SET path = ?, folder = ?, folder_text = ?, name = ?, \
                         size = ?, mtime = ?, missing_since = NULL WHERE id = ?",
                    )?
                    .execute(params![
                        key,
                        folder_bytes,
                        folder_text,
                        name,
                        size as i64,
                        mtime,
                        id
                    ])?;
                    // The moved row's meta kept when its `.gcd` on record
                    // could not be looked at in the new place.
                    let had_gcd = || -> Result<bool> {
                        Ok(tx
                            .prepare_cached("SELECT sidecar IS NOT NULL FROM files WHERE id = ?")?
                            .query_row(params![id], |r| r.get(0))?)
                    };
                    if !(unlooked && had_gcd()?) {
                        write_meta(tx, id, seen)?;
                    }
                    if carry.owed {
                        let from = path_from_bytes(&old_path);
                        owed::record(tx, id, &hash, &from, carry.seen)?;
                    }
                    // A rename within the folder: the old row is this
                    // one, and is not to be marked missing.
                    existing.remove(&old_path);
                    log::info!(
                        "{}: moved from {}",
                        path.display(),
                        path_from_bytes(&old_path).display()
                    );
                    report.moved += 1;
                    report
                        .moved_files
                        .push((path_from_bytes(&old_path), path_from_bytes(&key)));
                } else {
                    let (exif, unread) = match exif {
                        Some(exif) => (exif, unread),
                        None => probed_here(path, report),
                    };
                    let (bracket, shot) = exif.style.sequence_columns();
                    tx.prepare_cached(
                        "INSERT INTO files (path, folder, folder_text, name, size, mtime, hash, \
                         make, model, camera, lens, iso, focal, aperture, shutter, taken, \
                         maker, style, style_fixed, peripheral, style_read, mosaic, \
                         camera_frame, lift, own_render, exif_unread, style_recipe, bracket, shot, \
                         gps_lat, gps_lon, gps_alt, style_settings, exposure_bias, program, \
                         metering, flash, white_balance, light_source, artist, copyright) \
                         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?, ?, ?, \
                         ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    )?
                    .execute(params![
                        key,
                        folder_bytes,
                        folder_text,
                        name,
                        size as i64,
                        mtime,
                        hash,
                        exif.make,
                        exif.model,
                        exif.camera,
                        exif.lens,
                        exif.iso,
                        exif.focal,
                        exif.aperture,
                        exif.shutter,
                        exif.taken,
                        exif.style.maker,
                        exif.style.style,
                        exif.style.fixed,
                        exif.style.peripheral,
                        FileMosaic::text(exif.mosaic),
                        exif.style.camera_frame_text(),
                        lift_column(exif.start),
                        exif.start.own_render,
                        unread.then_some(1),
                        exif.style.recipe,
                        bracket,
                        shot,
                        crate::gps_columns(exif.gps).0,
                        crate::gps_columns(exif.gps).1,
                        crate::gps_columns(exif.gps).2,
                        exif.style.settings,
                        exif.taking.bias,
                        exif.taking.program,
                        exif.taking.metering,
                        exif.taking.flash,
                        exif.taking.white_balance,
                        exif.taking.light_source,
                        exif.artist,
                        exif.copyright,
                    ])?;
                    let id = tx.last_insert_rowid();
                    write_meta(tx, id, seen)?;
                    report.added += 1;
                }
            }
        }
    }
    Ok(())
}

/// A changed file's hash, said in the report when it is not the one the
/// row had.
fn rehashed(report: &mut Report, path: &Path, old: &str, new: &str) {
    if old != new {
        report.rehashed.push(Rehash {
            path: path.to_path_buf(),
            old: old.to_string(),
            new: new.to_string(),
        });
    }
}

/// The sidecar as the first phase read it, and what the row mirrors of
/// it.
#[derive(Clone, Copy)]
struct Seen<'a> {
    sidecar: Option<&'a SidecarNow>,
    summary: &'a Summary,
}

/// Whether another writer (a save's `index_file`) wrote the row's meta
/// since the folder's rows were read: its sidecar is not the snapshot's.
/// Its meta is newer than what the first phase read, and stays.
fn wrote_since(snapshot: &Row, now: &Row) -> bool {
    snapshot.sidecar != now.sidecar || snapshot.sidecar_hash != now.sidecar_hash
}

/// Whether the row the first phase took for a move's other end is still
/// that: the same hash, at the old path, and not taken by another
/// writer since. Asks the index alone.
fn still_gone(tx: &Transaction<'_>, id: i64, old: &[u8], hash: &str) -> Result<bool> {
    use rusqlite::OptionalExtension;
    Ok(tx
        .prepare_cached("SELECT 1 FROM files WHERE id = ? AND path = ? AND hash = ?")?
        .query_row(params![id, old, hash], |_| Ok(()))
        .optional()?
        .is_some())
}

/// A row whose file is as it was: back if it was missing, and its
/// meta refreshed if its sidecar is not the one it knew.
fn settle_same(
    tx: &Transaction<'_>,
    snapshot: &Row,
    row: Row,
    seen: Seen<'_>,
    keep: bool,
    report: &mut Report,
) -> Result<()> {
    if row.missing {
        tx.prepare_cached("UPDATE files SET missing_since = NULL WHERE id = ?")?
            .execute(params![row.id])?;
        report.returned += 1;
    }
    if keep || wrote_since(snapshot, &row) || row.same_sidecar(seen.sidecar) {
        report.unchanged += 1;
    } else {
        write_meta(tx, row.id, seen)?;
        report.meta_refreshed += 1;
    }
    Ok(())
}

/// A changed file's row: its new size, mtime, hash and EXIF. The whole
/// file's hash a backup took is the old file's, and goes.
fn update_file(
    tx: &Transaction<'_>,
    id: i64,
    size: u64,
    mtime: i64,
    hash: &str,
    exif: &Exif,
) -> Result<()> {
    owed::rehashed(tx, id, hash, exif)?;
    tx.prepare_cached(
        "UPDATE files SET size = ?, mtime = ?, hash = ?, make = ?, model = ?, \
         camera = ?, lens = ?, iso = ?, focal = ?, aperture = ?, shutter = ?, \
         taken = ?, maker = ?, style = ?, style_fixed = ?, peripheral = ?, style_read = 1, \
         style_failed = NULL, camera_frame = ?, style_recipe = ?, mosaic = ?, lift = ?, \
         own_render = ?, focus = NULL, missing_since = NULL, bracket = ?, shot = ?, \
         gps_lat = ?, gps_lon = ?, gps_alt = ?, style_settings = ?, \
         exposure_bias = ?, program = ?, metering = ?, flash = ?, \
         white_balance = ?, light_source = ?, artist = ?, copyright = ?, \
         whole_hash = NULL, exif_unread = NULL WHERE id = ?",
    )?
    .execute(params![
        size as i64,
        mtime,
        hash,
        exif.make,
        exif.model,
        exif.camera,
        exif.lens,
        exif.iso,
        exif.focal,
        exif.aperture,
        exif.shutter,
        exif.taken,
        exif.style.maker,
        exif.style.style,
        exif.style.fixed,
        exif.style.peripheral,
        exif.style.camera_frame_text(),
        exif.style.recipe,
        FileMosaic::text(exif.mosaic),
        lift_column(exif.start),
        exif.start.own_render,
        exif.style.sequence_columns().0,
        exif.style.sequence_columns().1,
        crate::gps_columns(exif.gps).0,
        crate::gps_columns(exif.gps).1,
        crate::gps_columns(exif.gps).2,
        exif.style.settings,
        exif.taking.bias,
        exif.taking.program,
        exif.taking.metering,
        exif.taking.flash,
        exif.taking.white_balance,
        exif.taking.light_source,
        exif.artist,
        exif.copyright,
        id
    ])?;
    Ok(())
}

/// A file's probe made in the writer, for a row the first phase did
/// not probe; whether an I/O error cut it short, the row then marked
/// to be read again.
fn probed_here(path: &Path, report: &mut Report) -> (Exif, bool) {
    let (exif, _, how) = probe(path, report);
    if how == Probe::Cut {
        io_failed(path);
    }
    (exif, how == Probe::Cut)
}

/// The row marked for its EXIF to be read again, when `unread`.
fn mark_exif_unread(tx: &Transaction<'_>, id: i64, unread: bool) -> Result<()> {
    if unread {
        tx.prepare_cached("UPDATE files SET exif_unread = 1 WHERE id = ?")?
            .execute(params![id])?;
    }
    Ok(())
}

/// An unchanged file's EXIF read again into its row: what the probe
/// fills, the mark cleared, its hash, focus, and whole file's hash kept.
fn write_exif(tx: &Transaction<'_>, id: i64, exif: &Exif) -> Result<()> {
    tx.prepare_cached(
        "UPDATE files SET make = ?, model = ?, camera = ?, lens = ?, iso = ?, focal = ?, \
         aperture = ?, shutter = ?, taken = ?, maker = ?, style = ?, style_fixed = ?, \
         peripheral = ?, style_read = 1, style_failed = NULL, camera_frame = ?, \
         style_recipe = ?, mosaic = ?, lift = ?, own_render = ?, bracket = ?, shot = ?, \
         gps_lat = ?, gps_lon = ?, gps_alt = ?, style_settings = ?, \
         exposure_bias = ?, program = ?, metering = ?, flash = ?, \
         white_balance = ?, light_source = ?, artist = ?, copyright = ?, \
         exif_unread = NULL WHERE id = ?",
    )?
    .execute(params![
        exif.make,
        exif.model,
        exif.camera,
        exif.lens,
        exif.iso,
        exif.focal,
        exif.aperture,
        exif.shutter,
        exif.taken,
        exif.style.maker,
        exif.style.style,
        exif.style.fixed,
        exif.style.peripheral,
        exif.style.camera_frame_text(),
        exif.style.recipe,
        FileMosaic::text(exif.mosaic),
        lift_column(exif.start),
        exif.start.own_render,
        exif.style.sequence_columns().0,
        exif.style.sequence_columns().1,
        crate::gps_columns(exif.gps).0,
        crate::gps_columns(exif.gps).1,
        crate::gps_columns(exif.gps).2,
        exif.style.settings,
        exif.taking.bias,
        exif.taking.program,
        exif.taking.metering,
        exif.taking.flash,
        exif.taking.white_balance,
        exif.taking.light_source,
        exif.artist,
        exif.copyright,
        id
    ])?;
    Ok(())
}

/// The row's camera frame as its column holds it.
fn camera_frame_now(tx: &Transaction<'_>, id: i64) -> Result<Option<String>> {
    Ok(tx
        .prepare_cached("SELECT camera_frame FROM files WHERE id = ?")?
        .query_row(params![id], |r| r.get(0))?)
}

/// The maker's tags into a row that had not had them read; whether the
/// camera's frame is another than the row held.
fn write_style(tx: &Transaction<'_>, id: i64, style: &StyleTags) -> Result<bool> {
    let reframed = camera_frame_now(tx, id)? != style.camera_frame_text();
    tx.prepare_cached(
        "UPDATE files SET maker = ?, style = ?, style_fixed = ?, peripheral = ?, \
         camera_frame = ?, style_recipe = ?, bracket = ?, shot = ?, style_settings = ?, \
         style_read = 1, style_failed = NULL WHERE id = ?",
    )?
    .execute(params![
        style.maker,
        style.style,
        style.fixed,
        style.peripheral,
        style.camera_frame_text(),
        style.recipe,
        style.sequence_columns().0,
        style.sequence_columns().1,
        style.settings,
        id
    ])?;
    Ok(reframed)
}

/// What one pass knows about the disk, so that a question is asked
/// of it once: the paths listed in the folder being indexed, which
/// are on disk without a stat, and whether each folder asked about
/// is there with something in it. A pass over one file
/// (`index_file`) has no listing — its one path would say every
/// other file in the folder is gone, and a copy would take the
/// original's row — and stats instead.
struct Disk<'a> {
    folder: &'a [u8],
    listed: Option<HashSet<Vec<u8>>>,
    in_use: HashMap<Vec<u8>, bool>,
    /// A network mount's reads.
    far: Option<&'a Far>,
    /// A network mount's read that did not answer, while the file in
    /// hand was looked for as a move: the file is left to the next pass.
    /// With it, whether it was a read given up on at the limit (or not
    /// asked for one), which stops the pass.
    unanswered: Option<(String, bool)>,
}

impl Disk<'_> {
    /// Whether a row's file is on disk: for a row in the folder being
    /// indexed whole, by the listing; for any other, by a stat, one that
    /// failed otherwise than "not there" taken for there, so no move is
    /// claimed from it.
    fn has(&mut self, row_folder: &[u8], row_path: &[u8]) -> bool {
        match &self.listed {
            Some(listed) if row_folder == self.folder => listed.contains(row_path),
            _ => {
                disk_call();
                let path = path_from_bytes(row_path);
                let look = move || match std::fs::metadata(&path) {
                    Ok(_) => true,
                    Err(e) => !greycard_edit::looked_not_there(&e),
                };
                let Some(f) = self.far else {
                    return look();
                };
                match f.one(look) {
                    Ok(there) => there,
                    // Taken for there, which claims no move; the caller
                    // drops the file for this pass.
                    Err(e) => {
                        let far_said = crate::far::is_unanswered(&e);
                        self.unanswered.get_or_insert((e.to_string(), far_said));
                        true
                    }
                }
            }
        }
    }

    /// Whether a folder is there with something in it, asked of the
    /// disk once a folder a pass.
    fn folder_in_use(&mut self, folder: &[u8]) -> bool {
        if let Some(&known) = self.in_use.get(folder) {
            return known;
        }
        disk_call();
        let dir = path_from_bytes(folder);
        let look = move || dir.is_dir() && !is_empty_dir(&dir).unwrap_or(true);
        let in_use = match self.far {
            Some(f) => match f.one(look) {
                Ok(in_use) => in_use,
                // Not kept for the pass: the caller drops the file, and
                // the next file asks again.
                Err(e) => {
                    let far_said = crate::far::is_unanswered(&e);
                    self.unanswered.get_or_insert((e.to_string(), far_said));
                    return false;
                }
            },
            None => look(),
        };
        self.in_use.insert(folder.to_vec(), in_use);
        in_use
    }
}

/// Files by name and content hash: what the two halves of a rename
/// are matched by.
type Files = HashSet<(OsString, String)>;

/// For each folder found renamed, old and new, the rows still missing
/// in the old one taken to the new one at their names, where no row
/// is: the files that were away when the folder was renamed. A folder
/// gone keeps its rows, since an unmounted drive looks the same, but
/// a rename matched by its files is not that, and a file of it found
/// later in the new folder, under any name, is then a move's other
/// end: its row kept, its sidecar carried, and the move said, so a
/// stack or a collection that holds it follows. A row whose name the
/// new folder has a row at stays where it is, missing. How many went.
fn follow_missing(conn: &mut Connection, pairs: &[(PathBuf, PathBuf)]) -> Result<usize> {
    use rusqlite::OptionalExtension;
    if pairs.is_empty() {
        return Ok(0);
    }
    let tx = begin(conn)?;
    let mut n = 0;
    for (from, to) in pairs {
        let rows = tx
            .prepare_cached(
                "SELECT id, path FROM files WHERE folder = ? AND missing_since IS NOT NULL",
            )?
            .query_map(params![path_bytes(from)], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (id, path) in rows {
            let Some(name) = name_of(&path) else {
                continue;
            };
            let key = path_bytes(&to.join(&name));
            let taken = tx
                .prepare_cached("SELECT 1 FROM files WHERE path = ?")?
                .query_row(params![key], |_| Ok(()))
                .optional()?
                .is_some();
            if taken {
                continue;
            }
            tx.prepare_cached(
                "UPDATE files SET path = ?, folder = ?, folder_text = ?, name = ? WHERE id = ?",
            )?
            .execute(params![
                key,
                path_bytes(to),
                path_text(to),
                name.to_string_lossy(),
                id
            ])?;
            n += 1;
        }
    }
    tx.commit()?;
    if n > 0 {
        log::info!("{n} files away from a renamed folder now wait in its new place");
    }
    Ok(n)
}

fn name_of(path: &[u8]) -> Option<OsString> {
    path_from_bytes(path).file_name().map(OsString::from)
}

/// The live rows of `folder` by name and hash, those of paths in
/// `except` left out.
fn live_files(
    conn: &Connection,
    folder: &[u8],
    except: Option<&HashSet<Vec<u8>>>,
) -> Result<Files> {
    let mut stmt = conn.prepare_cached(
        "SELECT path, hash FROM files WHERE folder = ? AND missing_since IS NULL",
    )?;
    let rows = stmt.query_map(params![folder], |r| {
        Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, String>(1)?))
    })?;
    let mut out = Files::new();
    for row in rows {
        let (path, hash) = row?;
        if except.is_some_and(|e| e.contains(&path)) {
            continue;
        }
        if let Some(name) = name_of(&path) {
            out.insert((name, hash));
        }
    }
    Ok(out)
}

/// How long one half of a rename waits for the other: the watcher
/// turns a rename into two passes, the old folder's and the new one's,
/// in either order and not always at once.
const RENAME_WAIT: Duration = Duration::from_secs(600);

/// The most halves of each kind kept waiting; the oldest go first.
const RENAME_MOST: usize = 64;

/// One half of a rename: a folder and its files.
#[derive(Debug)]
struct Half {
    folder: PathBuf,
    files: Files,
    at: Instant,
}

/// Folders lately gone and folders whose rows lately came live (added,
/// or back from missing), each waiting a few minutes for the other
/// half of a rename. A folder gone is renamed to the one come live
/// sharing more than half of each one's files by name and hash, the
/// best such alone. A tie is no rename, and the halves it weighed
/// against the asking one are dropped: a copy made twice is not later
/// taken for the one renamed. Each half is matched once.
#[derive(Debug, Default)]
pub(crate) struct Renames {
    gone: Vec<Half>,
    live: Vec<Half>,
}

impl Renames {
    /// Folders `gone`, each with its files, gone in one pass: the
    /// renames they complete, old folder and new. None of them is a
    /// folder another was renamed to, whatever order they come in;
    /// they are matched in the order of their paths.
    pub(crate) fn gone(
        &mut self,
        mut gone: Vec<(PathBuf, Files)>,
        now: Instant,
    ) -> Vec<(PathBuf, PathBuf)> {
        gone.retain(|(_, files)| !files.is_empty());
        if gone.is_empty() {
            return Vec::new();
        }
        self.prune(now);
        self.live
            .retain(|h| !gone.iter().any(|(f, _)| *f == h.folder));
        gone.sort_by(|a, b| a.0.cmp(&b.0));
        let mut out = Vec::new();
        for (folder, files) in gone {
            let at = add(&mut self.gone, folder, files, now);
            let g = &self.gone[at];
            match best(&self.live, |l| renamed(g, l)) {
                Best::One(to) => {
                    let (g, l) = (self.gone.remove(at), self.live.remove(to));
                    out.push(said(g, l));
                }
                Best::Tie(tied) => drop_all(&mut self.live, &tied),
                Best::None => {}
            }
        }
        out
    }

    /// Files `files` come live in folder `folder`: the rename it
    /// completes, or none and it waits.
    pub(crate) fn live(
        &mut self,
        folder: PathBuf,
        files: Files,
        now: Instant,
    ) -> Option<(PathBuf, PathBuf)> {
        if files.is_empty() {
            return None;
        }
        self.prune(now);
        // Back, it is no folder gone.
        self.gone.retain(|h| h.folder != folder);
        let at = add(&mut self.live, folder, files, now);
        let l = &self.live[at];
        match best(&self.gone, |g| renamed(g, l)) {
            Best::One(from) => {
                let (g, l) = (self.gone.remove(from), self.live.remove(at));
                Some(said(g, l))
            }
            Best::Tie(tied) => {
                drop_all(&mut self.gone, &tied);
                None
            }
            Best::None => None,
        }
    }

    fn prune(&mut self, now: Instant) {
        for halves in [&mut self.gone, &mut self.live] {
            halves.retain(|h| now.saturating_duration_since(h.at) < RENAME_WAIT);
        }
    }
}

/// `files` added to `folder`'s half, or a half of its own, the oldest
/// dropped past [`RENAME_MOST`]: its place.
fn add(halves: &mut Vec<Half>, folder: PathBuf, files: Files, now: Instant) -> usize {
    if let Some(i) = halves.iter().position(|h| h.folder == folder) {
        halves[i].files.extend(files);
        halves[i].at = now;
        return i;
    }
    if halves.len() >= RENAME_MOST {
        halves.remove(0);
    }
    halves.push(Half {
        folder,
        files,
        at: now,
    });
    halves.len() - 1
}

/// The halves at `at` taken out of `halves`.
fn drop_all(halves: &mut Vec<Half>, at: &[usize]) {
    let mut i = 0;
    halves.retain(|_| {
        i += 1;
        !at.contains(&(i - 1))
    });
}

/// How many files folder `gone` and folder `live` share, when it is
/// more than half of each one's: a rename of the one to the other.
fn renamed(gone: &Half, live: &Half) -> Option<usize> {
    if gone.folder == live.folder {
        return None;
    }
    let n = gone
        .files
        .iter()
        .filter(|f| live.files.contains(*f))
        .count();
    (2 * n > gone.files.len() && 2 * n > live.files.len()).then_some(n)
}

/// What [`best`] found.
enum Best {
    One(usize),
    /// Two or more at the highest score, by their places.
    Tie(Vec<usize>),
    None,
}

/// The half of `among` with the highest `score`.
fn best(among: &[Half], score: impl Fn(&Half) -> Option<usize>) -> Best {
    let mut top = 0;
    let mut at: Vec<usize> = Vec::new();
    for (i, h) in among.iter().enumerate() {
        let Some(n) = score(h) else {
            continue;
        };
        if n > top {
            (top, at) = (n, vec![i]);
        } else if n == top {
            at.push(i);
        }
    }
    match at.len() {
        0 => Best::None,
        1 => Best::One(at[0]),
        _ => Best::Tie(at),
    }
}

fn said(gone: Half, live: Half) -> (PathBuf, PathBuf) {
    log::info!(
        "{}: renamed to {}",
        gone.folder.display(),
        live.folder.display()
    );
    (gone.folder, live.folder)
}

/// A row with this hash whose file is gone from a folder that is
/// still there with other things in it: a move's other end. Its id
/// and its old path. A row whose folder is gone, or is there but
/// empty, is not one — its drive may simply not be mounted, its
/// mount point left behind — and the file in hand is a copy. A
/// folder of four thousand links to twenty raws asks this of two
/// hundred rows a file, so the cheap question comes first and the
/// folder's answer is kept for the pass.
fn gone_by_hash(
    tx: &Connection,
    hash: &str,
    disk: &mut Disk<'_>,
) -> Result<Option<(i64, Vec<u8>)>> {
    let mut stmt =
        tx.prepare_cached("SELECT id, path, folder FROM files WHERE hash = ? ORDER BY id")?;
    let candidates = stmt.query_map(params![hash], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, Vec<u8>>(1)?,
            r.get::<_, Vec<u8>>(2)?,
        ))
    })?;
    for candidate in candidates {
        let (id, old, old_folder) = candidate?;
        if disk.has(&old_folder, &old) {
            continue;
        }
        if disk.folder_in_use(&old_folder) {
            return Ok(Some((id, old)));
        }
    }
    Ok(None)
}

/// The row as it is now under the lock, rather than as the folder's
/// rows were read before the pass: another writer — the editor
/// saving a rating and calling `index_file` between the phases — may
/// have written it since, and the row keeps the meta it wrote, which
/// is newer than the sidecar the first phase read. A row gone meanwhile (a prune)
/// is settled as the snapshot, and its updates by id touch nothing.
fn current(tx: &Transaction<'_>, key: &[u8], snapshot: Row) -> Result<Row> {
    Ok(row_at(tx, key)?.unwrap_or(snapshot))
}

/// The file's EXIF, a raw's through its decoder and a picture's
/// from its chunk; a file that will not say is an empty EXIF and a
/// line in the report. A decoder that panics on the file's data is
/// the same case, caught here so one file never ends the folder.
fn probe(path: &Path, report: &mut Report) -> Probed {
    #[cfg(test)]
    let was = IN_PROBE.with(|p| p.replace(true));
    let probed = probe_now(path, report);
    #[cfg(test)]
    IN_PROBE.with(|p| p.set(was));
    probed
}

/// The files whose probe a test fails: cut short by an I/O error when
/// true, refused by the decoder when false.
#[cfg(test)]
static PROBE_CUT: std::sync::LazyLock<std::sync::Mutex<HashMap<PathBuf, bool>>> =
    std::sync::LazyLock::new(Default::default);

fn probe_now(path: &Path, report: &mut Report) -> Probed {
    disk_call();
    #[cfg(test)]
    let cut_here = PROBE_CUT.lock().unwrap().get(path).copied();
    let probed = std::panic::catch_unwind(|| {
        #[cfg(test)]
        {
            match cut_here {
                Some(true) => {
                    return Err(greycard_core::Error::Io(std::io::Error::other("cut short")));
                }
                Some(false) => return Err(greycard_core::Error::Decode("refused".into())),
                None => {}
            }
        }
        if greycard_core::picture::is_picture_path(path) {
            greycard_core::picture::probe_path(path).map(|p| {
                // The packet a JPEG or a TIFF embeds, for the words
                // another program wrote into it: a few pieces of the
                // file's head. One that would not read is none, and read
                // again at a later pass.
                let rating = greycard_core::decode::camera_rating_read(path)
                    .inspect_err(|e| log::warn!("{}: its packet not read: {e}", path.display()))
                    .ok();
                (p, Some(FileMosaic::NotMosaic), StyleTags::default(), rating)
            })
        } else {
            // The kind of mosaic on the same decoder as the EXIF: the
            // image's description, no samples. A description that will
            // not read costs the mosaic alone (stored unknown), and the
            // maker's tags that will not read the style alone; the
            // EXIF stands. All three from the pieces of the file they
            // are in.
            greycard_core::decode::index_read_path(path).map(|(p, m, style, frame, rating, seq)| {
                use greycard_core::decode::MosaicRead;
                let mosaic = match m {
                    MosaicRead::Mosaic(m) => Some(FileMosaic::Mosaic(m)),
                    MosaicRead::NotMosaic => Some(FileMosaic::NotMosaic),
                    MosaicRead::Unknown => None,
                };
                // A new row with tags that will not read has none, and
                // the frame and the sequence if those read.
                let sequence = seq.as_ref().ok().copied().flatten();
                let style = style_tags(path, style, frame, seq)
                    .got()
                    .unwrap_or(StyleTags {
                        camera_frame: frame,
                        sequence,
                        ..StyleTags::default()
                    });
                (p, mosaic, style, Some(rating))
            })
        }
    });
    let mut cut = false;
    let failed = match probed {
        Ok(Ok((p, mosaic, style, rating))) => {
            let exif = Exif {
                style,
                mosaic,
                ..Exif::from_probe(&p)
            };
            return (
                exif,
                looked(rating.map(|r| greycard_edit_io::xmp::inside(&r))),
                Probe::Read,
            );
        }
        Ok(Err(e)) => {
            cut = matches!(e, greycard_core::Error::Io(_));
            e.to_string()
        }
        Err(panic) => {
            let what = panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_else(|| "the decoder gave up".to_string());
            format!("the decoder panicked: {what}")
        }
    };
    log::warn!("{}: {failed}", path.display());
    report.errors.push((path.to_path_buf(), failed));
    // A raw the decoder will not read is a frame all the same, and its
    // camera's stars are read on their own.
    if cut {
        return (Exif::default(), None, Probe::Cut);
    }
    (
        Exif::default(),
        looked(greycard_edit_io::on_disk::inside_read(path)),
        Probe::Failed,
    )
}

/// A raw's maker tags, as the index keeps them, for a row whose tags
/// are not read; the default for a picture, which has no camera JPEG to
/// be fitted against. `None` for a file the reader cannot read: not an
/// error in the report, and nothing written, so the row keeps what it
/// held and stays unread, and the next pass over its folder reads its
/// head again. The log says so once a session for each file
/// ([`tags_unread`]), and at debug after.
fn read_style(path: &Path) -> Read<StyleTags> {
    disk_call();
    #[cfg(test)]
    {
        *STYLE_READS
            .lock()
            .unwrap()
            .entry(path.to_path_buf())
            .or_default() += 1;
    }
    if !greycard_core::decode::is_raw_path(path) {
        return Read::Got(StyleTags::default());
    }
    let frame = match greycard_core::decode::camera_frame_path(path) {
        Ok(frame) => frame,
        Err(e) => {
            tags_unread(path, &format!("the camera's frame: {e}"));
            return Read::failed(path, &e);
        }
    };
    let sequence = greycard_core::decode::sequence_path(path);
    style_tags(
        path,
        greycard_core::decode::CameraStyle::read(path),
        frame,
        sequence,
    )
}

/// A file's maker's tags would not read: a warning the first time this
/// session, and at debug after, since a row an I/O error left unread is
/// read again at a later pass.
fn tags_unread(path: &Path, why: &str) {
    static SAID: std::sync::LazyLock<std::sync::Mutex<HashSet<PathBuf>>> =
        std::sync::LazyLock::new(Default::default);
    let first = SAID
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(path.to_path_buf());
    if first {
        log::warn!("{}: {why}", path.display());
    } else {
        log::debug!("{}: {why}", path.display());
    }
}

/// A raw's maker's tags as the index keeps them, the camera's frame
/// and the sequence with them; `None` for a reader's failure, a line in
/// the log: a row read again keeps what it held, unread. A sequence
/// that will not read for the file's I/O fails the whole read, as the
/// frame's does; one the note will not give is none, at debug, and the
/// style is kept all the same.
fn style_tags(
    path: &Path,
    read: greycard_core::Result<Option<greycard_core::decode::CameraStyle>>,
    frame: Option<greycard_core::raw::CameraFrame>,
    sequence: greycard_core::Result<Option<greycard_core::decode::Sequence>>,
) -> Read<StyleTags> {
    let sequence = match sequence {
        Ok(sequence) => sequence,
        Err(e) if matches!(e, greycard_core::Error::Io(_)) => {
            tags_unread(path, &format!("its sequence: {e}"));
            return Read::failed(path, &e);
        }
        Err(e) => {
            log::debug!("{}: its sequence: {e}", path.display());
            None
        }
    };
    match read {
        Ok(Some(style)) => Read::Got(StyleTags::from_style(&style, frame, sequence)),
        Ok(None) => Read::Got(StyleTags {
            camera_frame: frame,
            sequence,
            ..StyleTags::default()
        }),
        Err(e) => {
            tags_unread(path, &format!("the maker's tags: {e}"));
            Read::failed(path, &e)
        }
    }
}

/// A file's start alone (`Exif::start`), for a row from before the
/// index kept it: a RAF's lift read from its head, or a DNG's own
/// render from its IFDs, once; any other file has none and is not
/// opened.
fn read_lift(path: &Path) -> FrameStart {
    let is = |ext: &str| {
        path.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(ext))
    };
    if !is("raf") && !is("dng") {
        return FrameStart::default();
    }
    disk_call();
    #[cfg(test)]
    {
        *LIFT_READS
            .lock()
            .unwrap()
            .entry(path.to_path_buf())
            .or_default() += 1;
    }
    greycard_edit_io::on_disk::frame_start(path)
}

/// The `lift` column of a frame's start: the stops, or 0 for none, so a
/// row read is never taken for one not read (NULL).
fn lift_column(start: FrameStart) -> f64 {
    start.lift.map_or(0.0, f64::from)
}

/// How many times a pass read each file for its maker's tags alone.
#[cfg(test)]
static STYLE_READS: std::sync::LazyLock<std::sync::Mutex<HashMap<PathBuf, usize>>> =
    std::sync::LazyLock::new(Default::default);

/// How many times a pass read each file's head for its lift alone; by
/// path, so tests running at once each count only their own files.
#[cfg(test)]
static LIFT_READS: std::sync::LazyLock<std::sync::Mutex<HashMap<PathBuf, usize>>> =
    std::sync::LazyLock::new(Default::default);

/// [`LIFT_READS`] for these files, together.
#[cfg(test)]
fn lift_reads(paths: &[&Path]) -> usize {
    let reads = LIFT_READS.lock().unwrap();
    paths.iter().filter_map(|p| reads.get(*p)).sum()
}

/// A file's kind of mosaic alone, for a row from before the index kept
/// it (schema 10): a picture is none; a raw's is its image's
/// description, read without a sample; `None`, said in the log, for
/// one that would not say. Not an error in the report, as the style's
/// is not.
fn read_mosaic(path: &Path) -> Read<FileMosaic> {
    disk_call();
    if greycard_core::picture::is_picture_path(path) {
        return Read::Got(FileMosaic::NotMosaic);
    }
    match std::panic::catch_unwind(|| greycard_core::decode::mosaic_path(path)) {
        Ok(Ok(m)) => {
            io_read(path);
            Read::Got(m.map_or(FileMosaic::NotMosaic, FileMosaic::Mosaic))
        }
        Ok(Err(e)) => {
            log::warn!("{}: its mosaic: {e}", path.display());
            Read::failed(path, &e)
        }
        Err(_) => {
            log::warn!("{}: its mosaic: the decoder panicked", path.display());
            Read::Nothing
        }
    }
}

/// How a read of one thing of a file went.
#[derive(Debug, Clone, PartialEq)]
enum Read<T> {
    Got(T),
    /// The read completed, and the file did not say (a decoder that
    /// does not know it, a damaged maker note): remembered against the
    /// row's size and mtime, and not made again until the file or the
    /// readers change.
    Nothing,
    /// Cut short by an I/O error: nothing remembered in the row, and
    /// made again at a later pass, after a wait ([`io_wanted`]).
    Io,
}

impl<T> Read<T> {
    /// A failed read of `path` by its error: an I/O error is the
    /// disk's, any other the file's.
    fn failed(path: &Path, e: &greycard_core::Error) -> Self {
        if matches!(e, greycard_core::Error::Io(_)) {
            io_failed(path);
            Read::Io
        } else {
            io_read(path);
            Read::Nothing
        }
    }

    fn got(self) -> Option<T> {
        match self {
            Read::Got(t) => Some(t),
            _ => None,
        }
    }
}

/// The version of the readers a failed read of the maker's tags is
/// remembered under (`style_failed`): this build's, so a release whose
/// readers learned a file reads it again, once.
const READERS: &str = env!("CARGO_PKG_VERSION");

/// The files whose reads an I/O error cut short this session: how many
/// times running, and when the last was. Asked again after a wait that
/// doubles with each, from [`IO_FIRST_WAIT`] to [`IO_LONGEST_WAIT`], so
/// a file that will not read is not asked at every pass a sync client's
/// touches start. A share that stops answering does not come here: its
/// reads go unanswered, and the pass gives the share up until it is
/// back (`far`).
static IO_FAILED: std::sync::LazyLock<std::sync::Mutex<HashMap<PathBuf, (u32, Instant)>>> =
    std::sync::LazyLock::new(Default::default);

const IO_FIRST_WAIT: Duration = Duration::from_secs(60);
const IO_LONGEST_WAIT: Duration = Duration::from_secs(3600);

fn io_failed(path: &Path) {
    let mut failed = IO_FAILED.lock().unwrap_or_else(|e| e.into_inner());
    let entry = failed
        .entry(path.to_path_buf())
        .or_insert((0, Instant::now()));
    *entry = (entry.0.saturating_add(1), Instant::now());
}

fn io_read(path: &Path) {
    IO_FAILED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(path);
}

/// Whether `path` may be read again: never cut short by an I/O error
/// this session, or waited for long enough since.
fn io_wanted(path: &Path) -> bool {
    let failed = IO_FAILED.lock().unwrap_or_else(|e| e.into_inner());
    failed.get(path).is_none_or(|(times, last)| {
        let wait = IO_FIRST_WAIT
            .saturating_mul(1u32 << times.saturating_sub(1).min(6))
            .min(IO_LONGEST_WAIT);
        last.elapsed() >= wait
    })
}

impl Row {
    /// Whether a pass reads the file's maker's tags into the row: not
    /// read yet, not found wanting under these readers, and not waiting
    /// out an I/O error.
    fn style_wanted(&self, path: &Path) -> bool {
        !self.style_read && !self.style_failed && io_wanted(path)
    }

    /// Whether a pass reads the file's kind of mosaic into the row.
    fn mosaic_wanted(&self, path: &Path) -> bool {
        !self.mosaic_read && io_wanted(path)
    }

    /// Whether a pass reads the file's EXIF into the row again, the
    /// file unchanged: marked unread, and not waiting out an I/O error.
    fn exif_wanted(&self, path: &Path) -> bool {
        self.exif_unread && io_wanted(path)
    }
}

/// The sidecar's meta section and nothing else of it: the edit and
/// its history are not read, and a sidecar whose edit this build
/// cannot read still gives up its stars.
pub fn read_meta(sidecar: &Path) -> Meta {
    match Sidecar::bytes_at(sidecar) {
        Ok(json) => meta_from_json(&json, sidecar),
        Err(e) => {
            log::warn!("{}: {e}", sidecar.display());
            Meta::default()
        }
    }
}

fn meta_from_json(json: &[u8], sidecar: &Path) -> Meta {
    parsed(Some(json), sidecar).meta
}

/// What a row mirrors of a sidecar: its meta, whether it holds a
/// develop, and the quarter turns its picture is shown at.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Summary {
    pub(crate) meta: Meta,
    pub(crate) edited: bool,
    /// Packed as [`crate::pack_turns`] packs them.
    pub(crate) turns: u8,
    /// The sidecar records an export.
    pub(crate) exported: bool,
    /// The `.gcd` would not read whole, or a newer build wrote it: a
    /// delete asks it of its exports itself (`sidecar_unsure`).
    pub(crate) sidecar_unsure: bool,
    /// Crop and learned-denoise flags from the parsed edit (default if unread).
    pub(crate) marks: crate::EditMarks,
    /// The edit's learned blend when the sidecar has an edit to read it
    /// from, judged against the frame's ISO when the row is written
    /// (`edited` leaves it out).
    pub(crate) blend: Option<f32>,
    /// The develop key of the edit, when there is an edit to read it
    /// from, made with the lens database as named
    /// ([`crate::lens_database`]); 0 for a develop whose edit could
    /// not be read, so the row is not read again for it every pass.
    pub(crate) develop_key: Option<u64>,
    /// The edit stores no crop, so the camera's frame, where the row
    /// has one, frames it and is taken into the key at the write
    /// (`greycard_edit::key::framed_key`).
    pub(crate) uncropped: bool,
    /// The edit's aspect is a ratio: over no crop and a centered camera
    /// frame it frames as with none, and its key stays the edit's own.
    pub(crate) by_ratio: bool,
    /// The sidecar's versions beside the file's own, in its order: what
    /// the `versions` table mirrors of each.
    pub(crate) versions: Vec<VersionSummary>,
    /// The camera's own stars, 0 for none, as the row keeps them
    /// (`camera_stars`): a probe's, the row's, or read for this summary;
    /// `None` where none of those had them (a raw that would not read),
    /// for a later pass to read again.
    pub(crate) camera_stars: Option<u8>,
    /// The words the file's packet gives, as the row keeps them
    /// (`camera_words`), known as the stars are and `None` where they
    /// are.
    pub(crate) camera_words: Option<Meta>,
    /// The frame the file is an export of ours from, read with the words
    /// and kept with them (`made_from`): written where `camera_words` is.
    pub(crate) made_from: Option<String>,
    /// The position another tool gave in the frame's XMP
    /// (`greycard_edit_io::xmp::Own::gps`): the frame's over the
    /// camera's while the sidecar says none.
    pub(crate) xmp_gps: Option<Position>,
}

/// What a row of the `versions` table mirrors of one version in a
/// sidecar: its id, name and time made, and its own marks and key,
/// read under the rules version 0's are.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct VersionSummary {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) made: u64,
    pub(crate) edited: bool,
    pub(crate) exported: bool,
    /// Crop and learned-denoise flags from the version's edit.
    pub(crate) marks: crate::EditMarks,
    /// The version's learned blend, judged at the write as version 0's.
    pub(crate) blend: Option<f32>,
    pub(crate) develop_key: Option<u64>,
    /// As [`Summary::uncropped`], of the version's edit.
    pub(crate) uncropped: bool,
    /// As [`Summary::by_ratio`], of the version's edit.
    pub(crate) by_ratio: bool,
}

/// The `.gcd`'s JSON read for what the row mirrors of it, before the
/// XMP beside the frame has its say.
#[derive(Default)]
struct Parsed {
    meta: Meta,
    turn: u8,
    /// What the sidecar last took from an XMP, so the same XMP is not
    /// taken again.
    mark: Option<greycard_edit_io::xmp::Adopted>,
    /// The same for a culling tool's `IMG.xmp` shared with a JPEG.
    shared_mark: Option<greycard_edit_io::xmp::Culled>,
    /// The edit, brought up to this build's shape; none when there is
    /// no `current` in the file.
    current: Option<greycard_edit::Edit>,
    /// A snapshot is kept. History alone is not a develop: a reset
    /// leaves its steps behind.
    stepped: bool,
    /// An export is recorded on the current state or on a step of the
    /// history.
    exported: bool,
    /// The file, or its edit, could not be read: there is something
    /// in it, whatever it is.
    unreadable: bool,
    /// The file would not parse, or a newer build wrote it past what
    /// this one knows: what it records of exports is not to be taken
    /// from what this build read of it.
    unsure: bool,
    /// Each version's line, read as version 0's is.
    versions: Vec<ParsedVersion>,
}

/// One version of a sidecar as [`parsed`] reads it.
struct ParsedVersion {
    id: String,
    name: String,
    made: u64,
    current: Option<greycard_edit::Edit>,
    stepped: bool,
    exported: bool,
    unreadable: bool,
}

/// A line's `current` brought up to this build's shape: none when the
/// line has none, and an edit that will not read said in the log.
fn line_edit(
    line: &serde_json::Value,
    sidecar: &Path,
    which: &str,
) -> (Option<greycard_edit::Edit>, bool) {
    match line.get("current").cloned().map(|c| {
        greycard_edit::migrate(c)
            .and_then(|c| Ok(serde_json::from_value::<greycard_edit::Edit>(c)?))
    }) {
        None => (None, false),
        Some(Ok(edit)) => (Some(edit), false),
        Some(Err(e)) => {
            log::warn!("{}: {which} was not read: {e}", sidecar.display());
            (None, true)
        }
    }
}

/// The sidecar's versions, loosely as the edit crate reads them: a
/// `versions` that is not a list is none, and an entry with no id, or
/// an id already read, is left out.
fn parsed_versions(value: &serde_json::Value, sidecar: &Path, edits: bool) -> Vec<ParsedVersion> {
    let Some(items) = value.get("versions").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out: Vec<ParsedVersion> = Vec::with_capacity(items.len());
    for item in items {
        let Some(id) = item
            .get("id")
            .and_then(|i| i.as_str())
            .filter(|i| !i.trim().is_empty())
        else {
            continue;
        };
        if out.iter().any(|v| v.id == id) {
            continue;
        }
        let line = item.get("line").unwrap_or(&serde_json::Value::Null);
        let (current, unreadable) = if edits {
            line_edit(line, sidecar, &format!("version {id}'s edit"))
        } else {
            (has_edit(line), false)
        };
        out.push(ParsedVersion {
            id: id.to_string(),
            name: item
                .get("name")
                .and_then(|n| n.as_str())
                .unwrap_or_default()
                .to_string(),
            made: item.get("made").and_then(|m| m.as_u64()).unwrap_or(0),
            current,
            stepped: line
                .get("snapshots")
                .and_then(|v| v.as_array())
                .is_some_and(|a| !a.is_empty()),
            exported: records_export(line),
            unreadable,
        });
    }
    out
}

/// The meta is read as `meta` alone, loosely, so a sidecar whose edit
/// this build cannot read still gives up its stars. The edit is read
/// for two things only: whether it is a develop at all, and which way
/// up it shows the picture. `current` is brought up to this build's
/// shape and parsed for that; the history and the snapshots are not
/// parsed, only counted.
fn parsed(json: Option<&[u8]>, sidecar: &Path) -> Parsed {
    let Some(json) = json else {
        return Parsed::default();
    };
    match serde_json::from_slice(json) {
        Ok(value) => parsed_value(&value, sidecar, true),
        Err(e) => {
            log::warn!("{}: {e}", sidecar.display());
            Parsed {
                unreadable: true,
                unsure: true,
                ..Parsed::default()
            }
        }
    }
}

/// A line's edit as [`parsed`] stands one in when the edits are left to
/// the full read ([`summary_of`]): an empty one where the line has a
/// `current`, for that read to fill in, and none where it has not.
fn has_edit(line: &serde_json::Value) -> Option<greycard_edit::Edit> {
    line.get("current").map(|_| greycard_edit::Edit::default())
}

/// [`parsed`] of the JSON `value`, each line's edit read with `edits`,
/// and stood in for otherwise ([`has_edit`]).
fn parsed_value(value: &serde_json::Value, sidecar: &Path, edits: bool) -> Parsed {
    let meta: Meta = value
        .get("meta")
        .cloned()
        .and_then(|m| serde_json::from_value(m).ok())
        .unwrap_or_default();
    let mark: Option<greycard_edit_io::xmp::Adopted> = value
        .get("xmp")
        .cloned()
        .and_then(|m| serde_json::from_value(m).ok());
    let shared_mark: Option<greycard_edit_io::xmp::Culled> = value
        .get("xmp_shared")
        .cloned()
        .and_then(|m| serde_json::from_value(m).ok());
    let count = |key: &str| {
        value
            .get(key)
            .and_then(|v| v.as_array())
            .map_or(0, Vec::len)
    };
    let (current, unreadable) = if edits {
        line_edit(value, sidecar, "the edit")
    } else {
        (has_edit(value), false)
    };
    Parsed {
        meta,
        turn: value
            .get("turn")
            .and_then(|t| t.as_u64())
            .map_or(0, |t| (t % 4) as u8),
        mark,
        shared_mark,
        current,
        stepped: count("snapshots") > 0,
        exported: records_export(value),
        unreadable,
        unsure: past_known(value),
        versions: parsed_versions(value, sidecar, edits),
    }
}

/// Whether a newer build wrote the sidecar `value`: a floor past the one
/// this build knows ([`greycard_edit::Floors::KNOWN`]).
fn past_known(value: &serde_json::Value) -> bool {
    let floor = |k: &str| {
        value
            .get("floors")
            .and_then(|f| f.get(k))
            .and_then(|v| v.as_u64())
            .unwrap_or(0)
    };
    floor("read").max(floor("write")) > u64::from(greycard_edit::Floors::KNOWN)
}

/// Whether a sidecar's JSON records an export: the frame's
/// `last_export`, or, for a sidecar from before it, `exported` on the
/// current state or on a step of `history` (the redo stack is not
/// written).
fn records_export(value: &serde_json::Value) -> bool {
    let some =
        |v: Option<&serde_json::Value>| v.and_then(|v| v.as_array()).is_some_and(|a| !a.is_empty());
    value.get("last_export").is_some_and(|v| v.is_object())
        || some(value.get("exported"))
        || value
            .get("history")
            .and_then(|v| v.as_array())
            .is_some_and(|steps| steps.iter().any(|s| some(s.get("exported"))))
}

/// [`summary_of`] with what the file says inside it as `stars` has it,
/// and the row's `camera_stars` and `camera_words` settled whatever is
/// beside the frame: known without a read, or read from the file's head
/// here, once, for a row that has not had them (one from before them),
/// so no row is left for a load to read for them. A read that fails
/// leaves them unsettled, for a later pass to read again.
fn summary_with(now: Option<&SidecarNow>, raw: &Path, stars: &Stars) -> Summary {
    let read = std::cell::OnceCell::new();
    let camera = || read.get_or_init(|| stars.camera(raw)).clone();
    let mut summary = summary_of(now, raw, camera);
    if summary.camera_words.is_none()
        && let Some(known) = stars.known().or_else(camera)
    {
        summary.camera_stars = Some(known.stars.unwrap_or(0));
        summary.camera_words = Some(known.words);
        summary.made_from = known.made_from;
    }
    // The mark is a picture's: a raw that carries one (a DNG of ours)
    // is still a raw, and never an export to be kept from a pair.
    if greycard_core::decode::is_raw_path(raw) {
        summary.made_from = None;
    }
    summary
}

/// What the row mirrors of what `raw` has beside it: the `.gcd`'s
/// meta and turn with the XMP's word taken over them exactly as the
/// editor takes it when it opens the frame (`xmp::adopt`: an XMP the
/// sidecar has not already taken from, by its mark, has its fields
/// laid over the meta and its orientation over the turn), whether the
/// sidecar holds a develop, and the quarter turns the picture is
/// shown at. `now` is `None` for a frame with nothing beside it.
///
/// A develop is a step in the history, a snapshot, or a current edit
/// that is not the frame's default (a picture's is not a raw's); a
/// `.gcd` this build cannot read counts as one, since there is
/// something in it. The XMP's orientation goes onto the frame's turn,
/// not into its edit, as it does in the editor: it moves the turns the
/// picture is shown at, and a frame only turned in another tool does
/// not count as developed. `camera` gives what the file says inside it
/// (the stars its camera wrote, the words in its packet), asked only for
/// a frame with no `.gcd` whose XMP, if any, leaves the rating or the
/// words to it (`xmp::inside_under`), or one with a `.gcd` and no XMP
/// beside it that leaves a word open (`xmp::inside_over_ours`).
fn summary_of(
    now: Option<&SidecarNow>,
    raw: &Path,
    camera: impl FnOnce() -> CameraRead,
) -> Summary {
    // What a read here found inside the file, for the row to keep.
    let got = std::cell::RefCell::new(None);
    let camera = || {
        let read = camera();
        got.replace(read.clone());
        read
    };
    let kept = |got: Option<greycard_edit_io::xmp::Inside>| match got {
        Some(inside) => (
            Some(inside.stars.unwrap_or(0)),
            Some(inside.words),
            inside.made_from,
        ),
        None => (None, None, None),
    };
    let Some(now) = now else {
        let mut meta = Meta::default();
        if let Some(inside) = camera() {
            if let Some(stars) = inside.stars {
                meta.set_rating(stars);
            }
            meta.fill_words(&inside.words);
        }
        let (camera_stars, camera_words, made_from) = kept(got.into_inner());
        return Summary {
            meta,
            camera_stars,
            camera_words,
            made_from,
            ..Summary::default()
        };
    };
    let said = now
        .path
        .clone()
        .or_else(|| now.beside.own.as_ref().map(|x| x.path.clone()))
        .unwrap_or_else(|| raw.to_path_buf());
    // The edit as the editor reads it (§724): every state shown under
    // the file's turn from the turn it was placed under, by the shape
    // the file writes or the frame's own header, read unmapped and only
    // for a state that waits on it. The JSON is parsed
    // once: what the row counts is looked at in it, and the edit crate
    // reads the same value. A file whose edit this build cannot read is
    // read again loosely and summed up from its parts, the meta kept.
    let full = now
        .json
        .as_deref()
        .and_then(|j| serde_json::from_slice::<serde_json::Value>(j).ok())
        .and_then(|value| {
            let loose = parsed_value(&value, &said, false);
            // A line nobody developed holds no state and writes none
            // (§724): its edit is the frame's start, by what the file is,
            // and the row says of it what it says of a frame with no
            // sidecar. One a build before version 10 wrote untouched at
            // that start holds none from here, its blend kept.
            Some((
                loose,
                Sidecar::from_value(value, &Sidecar::start_of(raw)).ok()?,
            ))
        });
    // A `.gcd` read whole, which alone may have words filled under it.
    let whole = full.is_some();
    let (p, mut sidecar) = match full {
        Some((mut p, mut read)) => {
            read.settle_shape(|turn| {
                disk_call();
                greycard_edit_io::on_disk::frame_shape(raw, turn)
            });
            if p.current.is_some() {
                p.current = Some(read.current().clone());
            }
            for v in &mut p.versions {
                if v.current.is_some() {
                    // A version the edit crate passed over has something
                    // in it this build does not read.
                    v.current = read.line(Some(&v.id)).map(|l| l.current().clone());
                    v.unreadable |= v.current.is_none();
                }
            }
            (p, read)
        }
        None => {
            let p = parsed(now.json.as_deref(), &said);
            let default = if greycard_core::picture::is_picture_path(raw) {
                greycard_edit::Edit::for_picture()
            } else {
                greycard_edit::Edit::default()
            };
            let sidecar = Sidecar {
                line: greycard_edit::Line::of(p.current.clone().unwrap_or(default), p.turn)
                    .expect("a fresh edit waits on no shape"),
                meta: p.meta.clone(),
                turn: p.turn,
                xmp: p.mark.clone(),
                xmp_shared: p.shared_mark.clone(),
                ..Sidecar::default()
            };
            (p, sidecar)
        }
    };
    let mut took = greycard_edit_io::xmp::Adoption::default();
    if now.beside.own.is_some() || now.beside.shared.is_some() {
        // The camera's tag is asked for only when the packet says
        // something about the orientation, as the editor asks. What
        // the pass found beside the frame is the adoption's, so no
        // XMP is read and parsed twice.
        took = greycard_edit_io::xmp::adopt_beside(
            &now.beside,
            &mut sidecar,
            || {
                disk_call();
                greycard_core::decode::orientation_path(raw)
                    .inspect_err(|e| log::warn!("{}: orientation: {e}", raw.display()))
                    .ok()
            },
            |turn| {
                disk_call();
                greycard_edit_io::on_disk::frame_shape(raw, turn)
            },
        );
    }
    // What the file says inside it under the packets' word, as an open
    // lays it, on a frame with no `.gcd`.
    // Over a `.gcd` read whole with no XMP beside the frame, only what
    // the `.gcd` never said.
    if now.path.is_none() {
        greycard_edit_io::xmp::inside_under(&mut sidecar, took, camera);
    } else if whole && greycard_core::decode::may_hold_words(raw) {
        greycard_edit_io::xmp::inside_over_ours(&mut sidecar, took, camera);
    }
    // Read another tool's GPS from the XMP `Own` holds, reusing the
    // adoption's parse when there was one.
    let xmp_gps = now
        .beside
        .own
        .as_ref()
        .filter(|_| sidecar.meta.position.is_none())
        .and_then(greycard_edit_io::xmp::Own::gps);
    // The blend is judged at the write, where the row's ISO is.
    let edited = p.stepped || p.unreadable || crate::is_developed(&sidecar, None, raw, None);
    // The key is of any edit in the file, so a frame counted as edited
    // at the write (by its blend) has one too; a develop with no edit
    // to read gets the mark that says so.
    // Keyed with the headroom's version where the raw may decode with
    // one, the DNG decode's for a DNG, the Sony decode's for an ARW, and
    // the picture decode's for a picture file, as the engine keys what
    // it keeps (`decode_key`). A state whose masks wait on the frame's
    // shape is no picture to key.
    let develop_key = if p.current.is_some()
        && let Some(current) = sidecar.ready()
    {
        Some(greycard_edit::key::decode_key(
            greycard_edit_io::key::develop_key(current, crate::lens_database().as_deref()),
            raw,
        ))
    } else if edited {
        Some(0)
    } else {
        None
    };
    // Each version by the rules version 0 is read by.
    let lenses = crate::lens_database();
    // A `.gcd` whose exports this build may not all see: one that would
    // not parse, a newer build's, or one with an edit it could not read.
    let sidecar_unsure =
        now.path.is_some() && (p.unsure || p.unreadable || p.versions.iter().any(|v| v.unreadable));
    let versions = p
        .versions
        .into_iter()
        .map(|mut v| {
            // Each version as the editor shows it, as version 0 is.
            // One whose masks wait on the frame's shape is no picture to
            // key, and something is in it.
            // Derive edit marks before `line.ready()` drops edits whose masks still wait on
            // frame geometry, matching version 0 and `frame_edit_marks`.
            let marks = if v.current.is_some() {
                sidecar
                    .line(Some(&v.id))
                    .map(|line| crate::EditMarks::of(line.current()))
                    .or_else(|| v.current.as_ref().map(crate::EditMarks::of))
                    .unwrap_or_default()
            } else {
                crate::EditMarks::default()
            };
            if v.current.is_some()
                && let Some(line) = sidecar.line(Some(&v.id))
            {
                v.current = line.ready().cloned();
                v.unreadable |= v.current.is_none();
            }
            let edited = v.stepped
                || v.unreadable
                || v.current.as_ref().is_some_and(|c| {
                    !crate::is_untouched(c, sidecar.noted_start(Some(&v.id)), raw, None)
                });
            VersionSummary {
                develop_key: match &v.current {
                    Some(c) => Some(greycard_edit::key::decode_key(
                        greycard_edit_io::key::develop_key(c, lenses.as_deref()),
                        raw,
                    )),
                    None => edited.then_some(0),
                },
                blend: v.current.as_ref().map(|c| c.noise.learned_strength),
                marks,
                uncropped: v
                    .current
                    .as_ref()
                    .is_some_and(|c| c.geometry.crop.is_none()),
                by_ratio: v.current.as_ref().is_some_and(|c| {
                    matches!(
                        c.geometry.aspect,
                        greycard_edit::geometry::Aspect::Ratio { .. }
                    )
                }),
                id: v.id,
                name: v.name,
                made: v.made,
                edited,
                exported: v.exported,
            }
        })
        .collect();
    let (camera_stars, camera_words, made_from) = kept(got.into_inner());
    let marks = if p.current.is_some() {
        crate::EditMarks::of(sidecar.current())
    } else {
        crate::EditMarks::default()
    };
    // Said of an edit read; the mark of one unread takes no frame.
    let uncropped = p.current.is_some() && sidecar.current().geometry.crop.is_none();
    let by_ratio = matches!(
        sidecar.current().geometry.aspect,
        greycard_edit::geometry::Aspect::Ratio { .. }
    );
    Summary {
        meta: sidecar.meta,
        edited,
        exported: p.exported,
        sidecar_unsure,
        marks,
        blend: p.current.as_ref().map(|c| c.noise.learned_strength),
        turns: crate::pack_turns(sidecar.line.current().geometry.shown_turns(sidecar.turn)),
        develop_key,
        uncropped,
        by_ratio,
        versions,
        camera_stars,
        camera_words,
        made_from,
        xmp_gps,
    }
}

/// [`summary_of`] over a `.gcd`'s bytes alone, with no XMP beside the
/// frame; `raw` says whose default the edit is measured against, a
/// raw's when `None`.
#[cfg(test)]
pub(crate) fn summary_from_json(json: &[u8], sidecar: &Path, raw: Option<&Path>) -> Summary {
    let now = SidecarNow {
        path: Some(sidecar.to_path_buf()),
        hash: String::new(),
        mtime: 0,
        json: Some(json.to_vec()),
        beside: Default::default(),
    };
    summary_of(Some(&now), raw.unwrap_or(Path::new("frame.cr3")), || {
        Some(Default::default())
    })
}

/// The row's meta from its sidecar as the first phase summed it up, or
/// the empty meta when it has none, and the sidecar's hash so the next
/// pass can tell.
fn write_meta(tx: &Transaction<'_>, id: i64, seen: Seen<'_>) -> Result<()> {
    let (sidecar, summary) = (seen.sidecar, seen.summary);
    let meta = &summary.meta;
    // Use the sidecar's position, or another tool's XMP when the
    // sidecar sets none.
    let position = match meta.position {
        Some(MetaPlace::At(p)) => Some(p),
        Some(MetaPlace::Withheld) => None,
        None => summary.xmp_gps,
    };
    let (sidecar_lat, sidecar_lon, sidecar_alt) = crate::gps_columns(position);
    let (iso, camera): (Option<u32>, _) = tx.query_row(
        "SELECT iso, camera_frame FROM files WHERE id = ?",
        params![id],
        |r| {
            Ok((
                r.get::<_, Option<i64>>(0)?.map(|v| v as u32),
                crate::camera_frame_of_column(r.get(1)?),
            ))
        },
    )?;
    let edited = summary.edited
        || summary
            .blend
            .is_some_and(|b| !crate::blend_is_default(b, iso));
    // An edited row always has a key, so it is not read again for one:
    // the edit's, or the mark for an edit that could not be read.
    let develop_key = summary
        .develop_key
        .map(|k| framed(k, summary.uncropped, summary.by_ratio, camera.as_ref()))
        .or(edited.then_some(0))
        .map(|k| k as i64);
    tx.prepare_cached(
        "UPDATE files SET sidecar = ?, sidecar_hash = ?, sidecar_mtime = ?, sidecar_size = ?, \
         sidecar_unsure = ?, rating = ?, \
         flag = ?, label = ?, keywords = ?, edited = ?, turns = ?, exported = ?, \
         develop_key = ?, shift = ?, camera_stars = COALESCE(?, camera_stars), \
         camera_words = COALESCE(?, camera_words), \
         made_from = CASE WHEN ? THEN ? ELSE made_from END, edit_marks = ?, \
         sidecar_lat = ?, sidecar_lon = ?, sidecar_alt = ?, sidecar_pos_removed = ? WHERE id = ?",
    )?
    .execute(params![
        sidecar.and_then(|s| s.path.as_deref().map(path_bytes)),
        sidecar.map(|s| s.hash.as_str()),
        sidecar.map(|s| s.mtime),
        sidecar
            .and_then(|s| s.json.as_ref())
            .map(|j| j.len() as i64),
        i64::from(summary.sidecar_unsure),
        i64::from(meta.rating),
        filter::flag_name(meta.flag),
        filter::label_name(meta.label),
        serde_json::to_string(&meta.keywords).unwrap_or_else(|_| "[]".into()),
        i64::from(edited),
        i64::from(summary.turns),
        i64::from(summary.exported),
        develop_key,
        meta.time_shift,
        summary.camera_stars.map(i64::from),
        summary
            .camera_words
            .as_ref()
            .map(|w| serde_json::to_string(w).unwrap_or_else(|_| "{}".into())),
        // The mark goes where the words it was read with go.
        summary.camera_words.is_some(),
        summary.made_from,
        summary.marks.pack(),
        sidecar_lat,
        sidecar_lon,
        sidecar_alt,
        meta.position == Some(MetaPlace::Withheld),
        id
    ])?;
    tx.prepare_cached("DELETE FROM keywords WHERE file = ?")?
        .execute(params![id])?;
    let mut insert =
        tx.prepare_cached("INSERT OR IGNORE INTO keywords (file, word) VALUES (?, ?)")?;
    for word in &meta.keywords {
        insert.execute(params![id, word])?;
    }
    write_versions(tx, id, &summary.versions, iso, camera.as_ref())
}

/// A key as the row stores it: the edit's own, with the row's camera
/// frame taken in where it frames the edit; the mark of an edit that
/// could not be read (0) as it is.
fn framed(
    key: u64,
    uncropped: bool,
    by_ratio: bool,
    camera: Option<&greycard_core::raw::CameraFrame>,
) -> u64 {
    if key == 0 {
        return 0;
    }
    greycard_edit::key::framed_key(key, uncropped, by_ratio, camera)
}

/// The row's versions as the sidecar holds them, in its order: the
/// table's rows of the file replaced whole, so a version deleted from
/// the sidecar drops its row.
fn write_versions(
    tx: &Transaction<'_>,
    id: i64,
    versions: &[VersionSummary],
    iso: Option<u32>,
    camera: Option<&greycard_core::raw::CameraFrame>,
) -> Result<()> {
    tx.prepare_cached("DELETE FROM versions WHERE file = ?")?
        .execute(params![id])?;
    let mut insert = tx.prepare_cached(
        "INSERT OR IGNORE INTO versions (file, version, name, made, position, edited, \
         exported, develop_key, edit_marks) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )?;
    for (position, v) in versions.iter().enumerate() {
        let edited = v.edited || v.blend.is_some_and(|b| !crate::blend_is_default(b, iso));
        insert.execute(params![
            id,
            v.id,
            v.name,
            v.made.min(i64::MAX as u64) as i64,
            position as i64,
            i64::from(edited),
            i64::from(v.exported),
            v.develop_key
                .map(|k| framed(k, v.uncropped, v.by_ratio, camera) as i64),
            v.marks.pack(),
        ])?;
    }
    Ok(())
}

#[cfg(test)]
mod owed_tests;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::fixture::{A7, R5, R6, write_frame};
    use crate::{ArchiveWrite, Entry, Filter, Library, PendingCount};
    use greycard_edit::meta::{Flag, Label};
    use std::time::SystemTime;

    /// The position's columns dropped, for a test that takes a library
    /// back to an older schema: the generated ones read the camera's
    /// GPS, so they go before it can.
    const DROP_POSITION: &str = "ALTER TABLE files DROP COLUMN pos_lat; \
         ALTER TABLE files DROP COLUMN pos_lon; ALTER TABLE files DROP COLUMN pos_alt; \
         ALTER TABLE files DROP COLUMN sidecar_lat; ALTER TABLE files DROP COLUMN sidecar_lon; \
         ALTER TABLE files DROP COLUMN sidecar_alt; ALTER TABLE files DROP COLUMN sidecar_pos_removed;";

    /// A scratch folder of this run's own.
    pub(crate) fn scratch(what: &str) -> greycard_core::testing::Scratch {
        let made = greycard_core::testing::Scratch::new(&format!("library-{what}")).keep();
        // Canonical, so paths the tests build under it compare equal
        // to the ones the index stores: on macOS the temporary
        // directory is a link (`/var` to `/private/var`).
        greycard_core::testing::Scratch::at(crate::canonical(&made).unwrap())
    }

    /// Three frames and their sidecars: the R5 rated and picked
    /// beside the file, the R6 labeled under the hidden folder,
    /// the A7 bare.
    fn shoot(dir: &Path) -> (PathBuf, PathBuf, PathBuf) {
        let (r5, r6, a7) = (dir.join("r5.tif"), dir.join("r6.tif"), dir.join("a7.tif"));
        write_frame(&r5, &R5, 1);
        write_frame(&r6, &R6, 2);
        write_frame(&a7, &A7, 3);
        let mut s = Sidecar::default();
        s.meta.rating = 4;
        s.meta.flag = Flag::Pick;
        s.meta.set_keywords(vec!["Wedding".into(), "Harbor".into()]);
        s.save(&r5).unwrap();
        let mut s = Sidecar::default();
        s.meta.rating = 2;
        s.meta.label = Label::Red;
        s.save_unchecked(&r6, Placement::Folder).unwrap();
        (r5, r6, a7)
    }

    fn names(lib: &Library, filter: &str) -> Vec<String> {
        lib.query(&Filter::parse(filter).unwrap())
            .unwrap()
            .iter()
            .map(Entry::name)
            .collect()
    }

    fn quiet() -> impl FnMut(Progress<'_>) {
        |_| {}
    }

    /// `hold` on every read ahead under `dir` until the result is dropped
    /// ([`crate::fixture::hold_reads`]).
    pub(super) fn hold(dir: &Path, hold: crate::fixture::ReadHold) -> crate::fixture::HeldReads {
        crate::fixture::hold_reads(dir, hold)
    }

    /// A library that reads everything under `dir` as a network mount.
    /// The decoder's first probe in a process is slow, its tables read,
    /// so a pass on another library has it done before a test's short
    /// limit counts.
    fn over_network(dir: &Path, limit: Duration, at_once: usize) -> Library {
        Library::open_in_memory()
            .unwrap()
            .index_folder(dir, &mut quiet())
            .unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        let dir = canonical(dir).unwrap();
        lib.set_network(
            move |p| p.starts_with(&dir),
            crate::NetworkReads { limit, at_once },
        );
        lib
    }

    /// A pass over a network mount, its reads made ahead several at
    /// once, writes the rows a pass over a local disk writes: the
    /// EXIF, the sidecars' meta, a change, and a move with its sidecar
    /// carried.
    #[test]
    fn a_pass_over_a_network_mount_writes_what_a_local_one_does() {
        let near = scratch("net-near");
        let far = scratch("net-far");
        shoot(&near);
        shoot(&far);
        let mut local = Library::open_in_memory().unwrap();
        let mut remote = over_network(&far, Duration::from_secs(20), 2);
        let both = |local: &mut Library, remote: &mut Library| {
            let a = local.index_folder(&near, &mut quiet()).unwrap();
            let b = remote.index_folder(&far, &mut quiet()).unwrap();
            let counts = |r: &Report| {
                (
                    r.added,
                    r.moved,
                    r.carried,
                    r.changed,
                    r.unchanged,
                    r.meta_refreshed,
                    r.missing,
                    r.errors.len(),
                )
            };
            assert_eq!(counts(&a), counts(&b), "{a:?}\n{b:?}");
            for name in ["r5.tif", "r6.tif", "a7.tif", "moved.tif"] {
                let a = local.by_path(&near.join(name)).unwrap();
                let b = remote.by_path(&far.join(name)).unwrap();
                assert_eq!(a.is_some(), b.is_some(), "{name}");
                if let (Some(a), Some(b)) = (a, b) {
                    assert_eq!(a.hash, b.hash, "{name}");
                    assert_eq!(a.exif, b.exif, "{name}");
                    assert_eq!(a.meta, b.meta, "{name}");
                    assert_eq!(a.missing, b.missing, "{name}");
                    assert_eq!(a.sidecar.is_some(), b.sidecar.is_some(), "{name}");
                }
            }
        };
        both(&mut local, &mut remote);
        for dir in [&near, &far] {
            write_frame(&dir.join("a7.tif"), &A7, 9);
            std::fs::rename(dir.join("r5.tif"), dir.join("moved.tif")).unwrap();
        }
        both(&mut local, &mut remote);
        assert_eq!(
            remote
                .by_path(&far.join("moved.tif"))
                .unwrap()
                .unwrap()
                .meta
                .rating,
            4,
            "the sidecar came with the move"
        );
        greycard_core::testing::remove_dir_retry(&near);
        greycard_core::testing::remove_dir_retry(&far);
    }

    /// Until the reads given up on under `dir` have come back, which a
    /// pass over it waits for before it asks the share anything.
    fn settled(dir: &Path) {
        let until = Instant::now() + Duration::from_secs(5);
        while Far::new(crate::NetworkReads::default(), dir).stalled() {
            assert!(Instant::now() < until, "the stuck read came back");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// A move whose sidecar carry does not answer is not recorded: the
    /// old row and the sidecar stay where they were, and the next pass
    /// finds the move again and finishes it. Recorded, the sidecar would
    /// be left at the old path with nothing to look for it there.
    #[test]
    fn a_carry_that_stalls_leaves_the_move_to_the_next_pass() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        let dir = scratch("net-carry");
        let (r5, _, _) = shoot(&dir);
        let r5 = canonical(&r5).unwrap();
        let mut lib = over_network(&dir, Duration::from_secs(1), 2);
        assert_eq!(lib.index_folder(&dir, &mut quiet()).unwrap().added, 3);
        let moved = dir.join("moved.tif");
        std::fs::rename(&r5, &moved).unwrap();
        let asleep = Arc::new(AtomicBool::new(true));
        let (a, old) = (asleep.clone(), r5.clone());
        let _holding = hold(
            &dir,
            Arc::new(move |p: &Path| {
                while a.load(SeqCst) && p == old {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }),
        );
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.moved, 0, "{report:?}");
        assert_eq!(report.carried, 0, "{report:?}");
        // Stopped at the move, to be done again when the share answers.
        assert!(report.unanswered.is_some(), "{report:?}");
        assert!(lib.by_path(&moved).unwrap().is_none(), "no copy's row");
        assert!(lib.by_path(&r5).unwrap().is_some(), "the old row kept");
        assert!(Sidecar::find(&r5).is_some(), "the sidecar where it was");
        // Awake: the next pass makes the move, the sidecar with it.
        asleep.store(false, SeqCst);
        settled(&dir);
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.moved, 1, "{report:?}");
        assert!(report.errors.is_empty(), "{report:?}");
        let row = lib.by_path(&moved).unwrap().unwrap();
        assert_eq!(row.meta.rating, 4);
        assert!(lib.by_path(&r5).unwrap().is_none());
        assert!(Sidecar::find(&r5).is_none());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A read over a network mount that does not answer within the limit
    /// stops the pass there, as a stop between batches does: the files
    /// before it are written, its row and the rows after it are kept as
    /// they were, nothing marked missing, and the pass taken up again once
    /// the read is back reads the rest. The first cut recorded the rest as
    /// not read and finished, and nothing but some later pass read them.
    #[test]
    fn a_read_that_stalls_past_the_limit_stops_the_pass_until_it_answers() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        let dir = scratch("net-stall");
        let (_, r6, a7) = shoot(&dir);
        let r6 = canonical(&r6).unwrap();
        let mut lib = over_network(&dir, Duration::from_secs(1), 2);
        // The file asleep, if any, and whether the share is asleep.
        let stalled = Arc::new(std::sync::Mutex::new(r6.clone()));
        let asleep = Arc::new(AtomicBool::new(true));
        let (s, a) = (stalled.clone(), asleep.clone());
        let _holding = hold(
            &dir,
            Arc::new(move |p: &Path| {
                while a.load(SeqCst) && *s.lock().unwrap() == p {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }),
        );
        let started = Instant::now();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "the pass did not wait past the limit"
        );
        // a7 and r5 before it, in name order; r6 did not answer.
        assert!(report.stopped && report.unanswered.is_some(), "{report:?}");
        assert_eq!(report.added, 2, "{report:?}");
        assert!(report.errors.is_empty(), "{report:?}");
        assert!(lib.by_path(&r6).unwrap().is_none());
        assert!(crate::reads_out(&dir));
        // Awake: the read comes back, and the pass taken up reads it.
        asleep.store(false, SeqCst);
        settled(&dir);
        assert!(!crate::reads_out(&dir));
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.added, 1, "{report:?}");
        assert!(!report.stopped && report.errors.is_empty(), "{report:?}");
        // Changed on disk and asleep again, the first file read: its
        // row is kept, neither changed nor missing, and so are the rows
        // after it, which are not asked.
        write_frame(&a7, &A7, 9);
        *stalled.lock().unwrap() = canonical(&a7).unwrap();
        asleep.store(true, SeqCst);
        let before = lib.by_path(&a7).unwrap().unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert!(report.unanswered.is_some(), "{report:?}");
        assert_eq!(report.missing, 0, "{report:?}");
        assert_eq!(report.changed, 0, "{report:?}");
        assert_eq!(lib.by_path(&a7).unwrap().unwrap(), before);
        assert!(!lib.by_path(&r6).unwrap().unwrap().missing);
        asleep.store(false, SeqCst);
        settled(&dir);
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.changed, 1, "{report:?}");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A tree on a share with many folders, one file deep in it asleep
    /// past the limit once: the walk stops there and holds its place, the
    /// folders after it neither read nor counted unreadable nor marked
    /// missing, and taken up again once the read is back it indexes every
    /// folder, the one it stopped in with its files counted once. The
    /// first cut took every folder after the stall for one that could not
    /// be read and finished, the tree left indexed in part (issue 231).
    #[test]
    fn a_walk_over_a_share_that_stalls_once_goes_on_where_it_was() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        let root = scratch("net-tree");
        let days: Vec<PathBuf> = (0..12).map(|d| root.join(format!("day{d:02}"))).collect();
        for (d, day) in days.iter().enumerate() {
            std::fs::create_dir_all(day.join("picks")).unwrap();
            for i in 0..3 {
                write_frame(&day.join(format!("f{i}.tif")), &R5, (d * 10 + i) as u16);
            }
            write_frame(&day.join("picks").join("p.tif"), &R6, d as u16);
        }
        let asleep_file = canonical(&days[4].join("f1.tif")).unwrap();
        let mut lib = over_network(&root, Duration::from_secs(2), 2);
        let asleep = Arc::new(AtomicBool::new(true));
        let a = asleep.clone();
        let _holding = hold(
            &root,
            Arc::new(move |p: &Path| {
                while a.load(SeqCst) && p == asleep_file {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }),
        );
        let mut walk = lib.tree_walk(&root).unwrap();
        let first = lib.walk_until(&mut walk, &mut quiet(), &|| false).unwrap();
        assert!(first.stopped && first.unanswered.is_some(), "{first:?}");
        assert!(first.unreadable.is_empty(), "{first:?}");
        assert!(first.errors.is_empty(), "{first:?}");
        assert_eq!(first.missing, 0, "{first:?}");
        let rows = |lib: &Library| {
            days.iter()
                .flat_map(|d| {
                    [
                        d.join("f0.tif"),
                        d.join("f1.tif"),
                        d.join("f2.tif"),
                        d.join("picks").join("p.tif"),
                    ]
                })
                .filter(|p| lib.by_path(p).unwrap().is_some())
                .count()
        };
        let partway = rows(&lib);
        assert!(partway < 48, "{partway} rows");
        // Asked again while the read is still out, it asks nothing.
        let again = lib.walk_until(&mut walk, &mut quiet(), &|| false).unwrap();
        assert!(again.unanswered.is_some(), "{again:?}");
        assert_eq!(rows(&lib), partway);
        // The share answers: the walk goes on from where it stopped.
        asleep.store(false, SeqCst);
        settled(&root);
        let done = lib.walk_until(&mut walk, &mut quiet(), &|| false).unwrap();
        assert!(!done.stopped && done.unanswered.is_none(), "{done:?}");
        assert!(
            done.errors.is_empty() && done.unreadable.is_empty(),
            "{done:?}"
        );
        assert_eq!(rows(&lib), 48);
        assert_eq!(done.added, 48, "each file counted once: {done:?}");
        assert_eq!(done.unchanged, 0, "{done:?}");
        assert_eq!(done.missing, 0, "{done:?}");
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// A file whose read outlasts the limit every time (a bad sector the
    /// server retries) stops the walk at it [`GIVE_UP_AFTER`] times
    /// running and is then given up on: an error, its row left as it
    /// was, and the walk goes on past it to the end.
    #[test]
    fn a_file_that_never_answers_in_time_is_given_up_and_the_walk_goes_on() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

        let root = scratch("net-bad-sector");
        let days: Vec<PathBuf> = (0..3).map(|d| root.join(format!("day{d}"))).collect();
        for (d, day) in days.iter().enumerate() {
            std::fs::create_dir_all(day).unwrap();
            for i in 0..3 {
                write_frame(&day.join(format!("f{i}.tif")), &R5, (d * 10 + i) as u16);
            }
        }
        let bad = canonical(&days[1].join("f1.tif")).unwrap();
        let mut lib = over_network(&root, Duration::from_secs(2), 2);
        // Held until let go, not slept past the limit: a sleep's margin
        // over it is one a loaded machine's late waiter can eat.
        let asleep = Arc::new(AtomicBool::new(true));
        let (a, b) = (asleep.clone(), bad.clone());
        let _holding = hold(
            &root,
            Arc::new(move |p: &Path| {
                while a.load(SeqCst) && p == b {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }),
        );
        let mut walk = lib.tree_walk(&root).unwrap();
        for time in 1..=GIVE_UP_AFTER {
            let r = lib.walk_until(&mut walk, &mut quiet(), &|| false).unwrap();
            assert_eq!(
                r.unanswered.as_deref(),
                Some(bad.as_path()),
                "{time}: {r:?}"
            );
            // Back, then asleep again before the next pass asks it.
            asleep.store(false, SeqCst);
            settled(&root);
            asleep.store(true, SeqCst);
        }
        let done = lib.walk_until(&mut walk, &mut quiet(), &|| false).unwrap();
        asleep.store(false, SeqCst);
        assert!(!done.stopped && done.unanswered.is_none(), "{done:?}");
        assert_eq!(done.added, 8, "{done:?}");
        assert_eq!(done.errors.len(), 1, "{done:?}");
        assert_eq!(done.errors[0].0, bad);
        assert_eq!(done.missing, 0, "{done:?}");
        assert!(lib.by_path(&bad).unwrap().is_none());
        settled(&root);
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// A file given up on for no answer is left alone by the passes
    /// after it: one stat to see whether its size or time changed, no
    /// read, and counted as given up in the report. Touched, the next
    /// pass reads it; its root taken out and added again, it is asked as
    /// it is.
    #[test]
    fn a_given_up_file_is_left_until_it_changes_or_is_read_again() {
        use std::sync::atomic::Ordering::Relaxed;

        let dir = scratch("net-given-up-kept");
        let bad = dir.join("bad.tif");
        let other = dir.join("other.tif");
        write_frame(&bad, &R5, 1);
        write_frame(&other, &R6, 2);
        let mut lib = over_network(&dir, Duration::from_secs(1), 2);
        let bad = canonical(&bad).unwrap();
        // The pass that gave it up: not read, its row left as it was.
        let report = lib
            .index_folder_giving_up(&dir, &mut quiet(), &|| false, std::slice::from_ref(&bad))
            .unwrap();
        assert_eq!(
            (report.given_up, report.added, report.errors.len()),
            (1, 1, 1),
            "{report:?}"
        );
        // The next pass leaves it: the one file read is the other's stat.
        let read = lib.files_read.load(Relaxed);
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(
            (report.given_up, report.added, report.unchanged),
            (1, 0, 1),
            "{report:?}"
        );
        assert_eq!(lib.files_read.load(Relaxed) - read, 1, "not read again");
        assert!(lib.by_path(&bad).unwrap().is_none());
        // Touched, with a different size: read again on the next pass.
        let data: Vec<u16> = (0..8 * 8 * 3).map(|i| i as u16).collect();
        crate::fixture::write_frame_of(&bad, &R5, 8, 8, &data);
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!((report.given_up, report.added), (0, 1), "{report:?}");
        // Given up again, it is left again; its root taken out of the
        // library (the indexer forgets it so) and added again, it is read.
        let report = lib
            .index_folder_giving_up(&dir, &mut quiet(), &|| false, std::slice::from_ref(&bad))
            .unwrap();
        assert_eq!(report.given_up, 1, "{report:?}");
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!((report.given_up, report.unchanged), (1, 1), "{report:?}");
        lib.forget_given_up(&dir);
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!((report.given_up, report.unchanged), (0, 2), "{report:?}");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A walk over a share gives a file up for its own pass; the next
    /// walk, made from the root as the timer's is, leaves it too, by its
    /// size and time once a stat of it answers.
    #[test]
    fn the_walk_after_one_that_gave_a_file_up_leaves_it() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

        let root = scratch("net-given-up-next-walk");
        let day = root.join("day");
        std::fs::create_dir_all(&day).unwrap();
        let bad = day.join("bad.tif");
        write_frame(&bad, &R5, 1);
        write_frame(&day.join("other.tif"), &R6, 2);
        let mut lib = over_network(&root, Duration::from_millis(500), 2);
        // Its row from before it went bad, as a share's indexed files have.
        lib.index_folder(&day, &mut quiet()).unwrap();
        let bad = canonical(&bad).unwrap();
        // Held until let go, not slept past the limit: a sleep's margin
        // over it is one a loaded machine's late waiter can eat.
        let asleep = Arc::new(AtomicBool::new(true));
        let (a, b) = (asleep.clone(), bad.clone());
        let _holding = hold(
            &root,
            Arc::new(move |p: &Path| {
                while a.load(SeqCst) && p == b {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }),
        );
        let mut walk = lib.tree_walk(&root).unwrap();
        for time in 1..=GIVE_UP_AFTER {
            let r = lib.walk_until(&mut walk, &mut quiet(), &|| false).unwrap();
            assert_eq!(
                r.unanswered.as_deref(),
                Some(bad.as_path()),
                "{time}: {r:?}"
            );
            // Back, then asleep again before the next pass asks it.
            asleep.store(false, SeqCst);
            settled(&root);
            asleep.store(true, SeqCst);
        }
        let done = lib.walk_until(&mut walk, &mut quiet(), &|| false).unwrap();
        assert_eq!((done.given_up, done.added), (1, 0), "{done:?}");
        // A fresh walk, as the next tick makes, does not ask it again.
        asleep.store(false, SeqCst);
        settled(&root);
        let mut next = lib.tree_walk(&root).unwrap();
        let again = lib.walk_until(&mut next, &mut quiet(), &|| false).unwrap();
        assert!(!again.stopped && again.unanswered.is_none(), "{again:?}");
        assert_eq!((again.given_up, again.added), (1, 0), "{again:?}");
        assert_eq!(again.errors.len(), 1, "{again:?}");
        // Its root taken out and added again, the walk reads it.
        lib.forget_given_up(&root);
        let mut asked = lib.tree_walk(&root).unwrap();
        let report = lib.walk_until(&mut asked, &mut quiet(), &|| false).unwrap();
        assert_eq!((report.given_up, report.unchanged), (0, 2), "{report:?}");
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// A file rewritten since its row was made, then given up on, is
    /// left by the next pass too: what it is compared with is its size
    /// and time when it was given up on, not its row's, which would have
    /// it read, and stall, every pass.
    #[test]
    fn a_given_up_file_newer_than_its_row_is_left_too() {
        use std::sync::atomic::Ordering::Relaxed;

        let dir = scratch("net-given-up-stale-row");
        let bad = dir.join("bad.tif");
        write_frame(&bad, &R5, 1);
        write_frame(&dir.join("other.tif"), &R6, 2);
        let mut lib = over_network(&dir, Duration::from_secs(1), 2);
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let bad = canonical(&bad).unwrap();
        let data: Vec<u16> = (0..8 * 8 * 3).map(|i| i as u16).collect();
        crate::fixture::write_frame_of(&bad, &R5, 8, 8, &data);
        let report = lib
            .index_folder_giving_up(&dir, &mut quiet(), &|| false, std::slice::from_ref(&bad))
            .unwrap();
        assert_eq!(report.given_up, 1, "{report:?}");
        let read = lib.files_read.load(Relaxed);
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!((report.given_up, report.changed), (1, 0), "{report:?}");
        assert_eq!(lib.files_read.load(Relaxed) - read, 1, "not read again");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A file that changes while the walk that gave it up is still taken
    /// up, leg after leg, is read by the next pass: the walk's legs leave
    /// it and keep the size and time it was given up at.
    #[test]
    fn a_given_up_file_changed_during_its_walk_is_read_by_the_next_pass() {
        let dir = scratch("net-given-up-changed-in-walk");
        let bad = dir.join("bad.tif");
        write_frame(&bad, &R5, 1);
        write_frame(&dir.join("other.tif"), &R6, 2);
        let mut lib = over_network(&dir, Duration::from_secs(1), 2);
        let bad = canonical(&bad).unwrap();
        let leg = |lib: &mut Library| {
            lib.index_folder_giving_up(&dir, &mut quiet(), &|| false, std::slice::from_ref(&bad))
                .unwrap()
        };
        assert_eq!(leg(&mut lib).given_up, 1);
        let data: Vec<u16> = (0..8 * 8 * 3).map(|i| i as u16).collect();
        crate::fixture::write_frame_of(&bad, &R5, 8, 8, &data);
        // Two more legs of the same walk: still left.
        assert_eq!(leg(&mut lib).given_up, 1);
        assert_eq!(leg(&mut lib).given_up, 1);
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!((report.given_up, report.added), (0, 1), "{report:?}");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A file given up on by a pass on one connection is left by a pass
    /// on another: the editor's passes run on a lane whose connection
    /// goes with a pass set aside, and the next pass opens its own.
    #[test]
    fn a_given_up_file_is_left_by_the_next_connection_too() {
        let dir = scratch("net-given-up-next-connection");
        let bad = dir.join("bad.tif");
        write_frame(&bad, &R5, 1);
        write_frame(&dir.join("other.tif"), &R6, 2);
        let bad = canonical(&bad).unwrap();
        let mut lib = over_network(&dir, Duration::from_secs(1), 2);
        let report = lib
            .index_folder_giving_up(&dir, &mut quiet(), &|| false, std::slice::from_ref(&bad))
            .unwrap();
        assert_eq!(report.given_up, 1, "{report:?}");
        // A pass on another connection leaves it too.
        let mut next = over_network(&dir, Duration::from_secs(1), 2);
        let report = next.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!((report.given_up, report.added), (1, 1), "{report:?}");
        // Taken out of the library, its root's files are asked again.
        lib.forget_given_up(&dir);
        let report = next.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!((report.given_up, report.added), (0, 1), "{report:?}");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A stat of a given-up file stuck on one share holds that share's
    /// stats alone: a given-up file under another root is still asked
    /// whether it changed, and changed, read.
    #[test]
    fn a_stuck_given_up_stat_holds_its_own_share_alone() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

        let (one, two) = (
            scratch("net-given-up-stuck-one"),
            scratch("net-given-up-stuck-two"),
        );
        for dir in [&one, &two] {
            write_frame(&dir.join("bad.tif"), &R5, 1);
            write_frame(&dir.join("other.tif"), &R6, 2);
        }
        let (bad_one, bad_two) = (one.join("bad.tif"), two.join("bad.tif"));
        let limit = Duration::from_millis(300);
        let mut lib_two = over_network(&two, limit, 2);
        let report = lib_two
            .index_folder_giving_up(
                &two,
                &mut quiet(),
                &|| false,
                std::slice::from_ref(&bad_two),
            )
            .unwrap();
        assert_eq!(report.given_up, 1, "{report:?}");
        let mut lib_one = over_network(&one, limit, 2);
        // The first share's stat of its given-up file does not answer.
        let asleep = Arc::new(AtomicBool::new(true));
        let (a, b) = (asleep.clone(), bad_one.clone());
        let _holding = hold(
            &one,
            Arc::new(move |p: &Path| {
                let until = Instant::now() + Duration::from_secs(10);
                while a.load(SeqCst) && p == b && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }),
        );
        let report = lib_one
            .index_folder_giving_up(
                &one,
                &mut quiet(),
                &|| false,
                std::slice::from_ref(&bad_one),
            )
            .unwrap();
        assert_eq!(report.given_up, 1, "{report:?}");
        let stats_of = |dir: &Path| Far::new(crate::NetworkReads::default(), dir).detached();
        assert!(stats_of(&one).stalled() && !stats_of(&two).stalled());
        // The other share's file, changed, is read while that stat is out.
        let data: Vec<u16> = (0..8 * 8 * 3).map(|i| i as u16).collect();
        crate::fixture::write_frame_of(&bad_two, &R5, 8, 8, &data);
        let report = lib_two.index_folder(&two, &mut quiet()).unwrap();
        assert_eq!((report.given_up, report.added), (0, 1), "{report:?}");
        asleep.store(false, SeqCst);
        greycard_core::testing::remove_dir_retry(&one);
        greycard_core::testing::remove_dir_retry(&two);
    }

    /// A folder's pass stopped partway and taken up again says a file
    /// given up on once, not once a leg.
    #[test]
    fn a_given_up_file_is_said_once_when_its_folder_is_taken_up() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

        let root = scratch("net-given-up-taken-up");
        let day = root.join("day");
        std::fs::create_dir_all(&day).unwrap();
        for (name, seed) in [("bad.tif", 1), ("other.tif", 2), ("slow.tif", 3)] {
            write_frame(&day.join(name), &R5, seed);
        }
        let (bad, slow) = (day.join("bad.tif"), day.join("slow.tif"));
        let mut lib = over_network(&root, Duration::from_millis(500), 2);
        lib.index_folder_giving_up(&day, &mut quiet(), &|| false, std::slice::from_ref(&bad))
            .unwrap();
        let asleep = Arc::new(AtomicBool::new(true));
        let a = asleep.clone();
        let _holding = hold(
            &root,
            Arc::new(move |p: &Path| {
                let until = Instant::now() + Duration::from_secs(10);
                while a.load(SeqCst) && p == slow && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }),
        );
        let mut walk = lib.tree_walk(&root).unwrap();
        let first = lib.walk_until(&mut walk, &mut quiet(), &|| false).unwrap();
        assert!(first.stopped && first.unanswered.is_some(), "{first:?}");
        asleep.store(false, SeqCst);
        settled(&root);
        let done = lib.walk_until(&mut walk, &mut quiet(), &|| false).unwrap();
        assert!(!done.stopped, "{done:?}");
        assert_eq!((done.given_up, done.errors.len()), (1, 1), "{done:?}");
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// A walk begun while a read on its share is still out, and one whose
    /// root's own read goes past the limit, is a walk stopped before it
    /// began, not an error: taken up once the share answers, it indexes
    /// the tree. The first cut failed it, and the pass was dropped.
    #[test]
    fn a_walk_whose_first_read_goes_unanswered_is_begun_when_it_answers() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        let root = scratch("net-root-asleep");
        let day = root.join("day");
        std::fs::create_dir_all(&day).unwrap();
        for i in 0..3 {
            write_frame(&day.join(format!("f{i}.tif")), &R5, i);
        }
        let mut lib = over_network(&root, Duration::from_secs(2), 2);
        let asleep = Arc::new(AtomicBool::new(true));
        let (a, asleep_at) = (asleep.clone(), canonical(&root).unwrap());
        let _holding = hold(
            &root,
            Arc::new(move |p: &Path| {
                while a.load(SeqCst) && p == asleep_at {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }),
        );
        // The root's own read past the limit.
        let mut walk = lib.tree_walk(&root).unwrap();
        assert!(crate::reads_out(&root));
        // Begun while that read is out: asked nothing.
        let mut second = lib.tree_walk(&root).unwrap();
        let r = lib
            .walk_until(&mut second, &mut quiet(), &|| false)
            .unwrap();
        assert!(r.stopped && r.unanswered.is_some(), "{r:?}");
        let r = lib.walk_until(&mut walk, &mut quiet(), &|| false).unwrap();
        assert!(r.stopped && r.unanswered.is_some(), "{r:?}");
        asleep.store(false, SeqCst);
        settled(&root);
        let done = lib.walk_until(&mut walk, &mut quiet(), &|| false).unwrap();
        assert!(!done.stopped, "{done:?}");
        assert_eq!(done.added, 3, "{done:?}");
        let again = lib
            .walk_until(&mut second, &mut quiet(), &|| false)
            .unwrap();
        assert!(!again.stopped, "{again:?}");
        assert_eq!(again.unchanged, 3, "{again:?}");
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// A walk begun unresolved whose root is not there when the share
    /// answers (its mount point taken away with it) is an error, and
    /// marks nothing missing: not the root's frames, nor any folder's.
    #[test]
    fn a_walk_whose_root_went_while_it_waited_marks_nothing_missing() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        let dir = scratch("net-root-went");
        let root = dir.join("nas");
        for d in ["", "day1", "day2"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
            write_frame(&root.join(d).join("f.tif"), &R5, d.len() as u16);
        }
        let mut lib = over_network(&root, Duration::from_secs(2), 2);
        assert_eq!(lib.index_tree(&root, &mut quiet()).unwrap().added, 3);
        let asleep = Arc::new(AtomicBool::new(true));
        let (a, asleep_at) = (asleep.clone(), root.clone());
        let _holding = hold(
            &root,
            Arc::new(move |p: &Path| {
                while a.load(SeqCst) && p == asleep_at {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }),
        );
        let mut walk = lib.tree_walk(&root).unwrap();
        // The share goes, and its mount point with it; its parent stays.
        let away = dir.join("away");
        std::fs::rename(&root, &away).unwrap();
        asleep.store(false, SeqCst);
        settled(&root);
        assert!(lib.walk_until(&mut walk, &mut quiet(), &|| false).is_err());
        for d in ["", "day1", "day2"] {
            let row = lib.by_path(&root.join(d).join("f.tif")).unwrap().unwrap();
            assert!(!row.missing, "{d}");
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A walk on a share stopped among its root's own files, its root
    /// gone (the mount point with the share) before it is taken up: an
    /// error, and nothing marked missing.
    #[test]
    fn a_walk_stopped_in_its_root_that_went_marks_nothing_missing() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        let dir = scratch("net-root-went-mid");
        let root = dir.join("nas");
        std::fs::create_dir_all(root.join("day")).unwrap();
        for i in 0..3 {
            write_frame(&root.join(format!("f{i}.tif")), &R5, i);
        }
        write_frame(&root.join("day").join("g.tif"), &R6, 9);
        let mut lib = over_network(&root, Duration::from_secs(2), 2);
        assert_eq!(lib.index_tree(&root, &mut quiet()).unwrap().added, 4);
        // Changed, so the next pass reads them again.
        for i in 0..3 {
            write_frame(&root.join(format!("f{i}.tif")), &R5, 10 + i);
        }
        let asleep = Arc::new(AtomicBool::new(true));
        let (a, asleep_at) = (asleep.clone(), root.join("f1.tif"));
        let _holding = hold(
            &root,
            Arc::new(move |p: &Path| {
                while a.load(SeqCst) && p == asleep_at {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }),
        );
        let mut walk = lib.tree_walk(&root).unwrap();
        let r = lib.walk_until(&mut walk, &mut quiet(), &|| false).unwrap();
        assert!(r.unanswered.is_some(), "{r:?}");
        std::fs::rename(&root, dir.join("away")).unwrap();
        asleep.store(false, SeqCst);
        settled(&root);
        assert!(lib.walk_until(&mut walk, &mut quiet(), &|| false).is_err());
        for f in ["f0.tif", "f1.tif", "f2.tif"] {
            assert!(!lib.by_path(&root.join(f)).unwrap().unwrap().missing, "{f}");
        }
        assert!(
            !lib.by_path(&root.join("day").join("g.tif"))
                .unwrap()
                .unwrap()
                .missing
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A walk on a share stopped in a folder under its root, the share
    /// unmounted before it is taken up and its mount point left a bare,
    /// empty folder: the take-up looks at the root, finds it empty with
    /// rows under it, and is an error; nothing is marked missing. Found by
    /// review: the folders queued resolved as gone with their parent
    /// there, and six frames of eight were marked missing.
    #[test]
    fn a_walk_taken_up_over_a_bare_mount_point_marks_nothing_missing() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        let dir = scratch("net-bare-mount");
        let root = dir.join("nas");
        let days: Vec<PathBuf> = (0..4).map(|d| root.join(format!("day{d}"))).collect();
        for (d, day) in days.iter().enumerate() {
            std::fs::create_dir_all(day).unwrap();
            for i in 0..2 {
                write_frame(&day.join(format!("f{i}.tif")), &R5, (d * 10 + i) as u16);
            }
        }
        let mut lib = over_network(&root, Duration::from_secs(2), 2);
        assert_eq!(lib.index_tree(&root, &mut quiet()).unwrap().added, 8);
        for i in 0..2 {
            write_frame(&days[1].join(format!("f{i}.tif")), &R5, 50 + i);
        }
        let asleep = Arc::new(AtomicBool::new(true));
        let (a, at) = (asleep.clone(), canonical(&days[1].join("f1.tif")).unwrap());
        let _holding = hold(
            &root,
            Arc::new(move |p: &Path| {
                while a.load(SeqCst) && p == at {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }),
        );
        let mut walk = lib.tree_walk(&root).unwrap();
        let r = lib.walk_until(&mut walk, &mut quiet(), &|| false).unwrap();
        assert!(r.unanswered.is_some(), "{r:?}");
        // The share unmounted: its mount point left a bare local folder.
        std::fs::rename(&root, dir.join("away")).unwrap();
        std::fs::create_dir_all(&root).unwrap();
        asleep.store(false, SeqCst);
        settled(&root);
        assert!(lib.walk_until(&mut walk, &mut quiet(), &|| false).is_err());
        let missing: Vec<PathBuf> = days
            .iter()
            .flat_map(|d| [d.join("f0.tif"), d.join("f1.tif")])
            .filter(|p| lib.by_path(p).unwrap().is_some_and(|r| r.missing))
            .collect();
        assert!(missing.is_empty(), "{missing:?}");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A folder pass on a share over a folder deleted from a parent that
    /// holds something marks its frames missing.
    #[test]
    fn a_folder_pass_on_a_share_marks_a_folder_deleted_missing() {
        let dir = scratch("net-folder-gone");
        let root = dir.join("nas");
        let (day, other) = (root.join("day"), root.join("other"));
        for (d, f) in [(&day, "f.tif"), (&other, "g.tif")] {
            std::fs::create_dir_all(d).unwrap();
            write_frame(&d.join(f), &R5, f.len() as u16);
        }
        let mut lib = over_network(&root, Duration::from_secs(2), 2);
        assert_eq!(lib.index_tree(&root, &mut quiet()).unwrap().added, 2);
        std::fs::rename(&other, dir.join("kept")).unwrap();
        let r = lib.index_folder(&other, &mut quiet()).unwrap();
        assert_eq!(r.missing, 1, "{r:?}");
        assert!(!lib.by_path(&day.join("f.tif")).unwrap().unwrap().missing);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The device a test's local folders are on.
    const LOCAL_DEVICE: u64 = 0xfeed_0001;
    /// The device a test's share is on while it is mounted.
    const SHARE_DEVICE: u64 = 0xfeed_0002;

    /// A share for a test, mounted at `point` under the scratch folder
    /// `dir`: while it is mounted the folders under `point` are on a
    /// device of their own and the caller's table says they are a
    /// share's; unmounted, its folders are put away and `point` is left
    /// a bare local folder, on its parent's device, local to the table.
    struct Mount {
        point: PathBuf,
        away: PathBuf,
        mounted: Arc<std::sync::atomic::AtomicBool>,
        _devices: crate::fixture::FakedDevices,
    }

    impl Mount {
        fn new(dir: &Path, point: &Path) -> Mount {
            use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
            let mounted = Arc::new(AtomicBool::new(true));
            let (m, on) = (mounted.clone(), point.to_path_buf());
            let devices = crate::fixture::fake_devices(
                dir,
                Arc::new(move |p: &Path| {
                    if m.load(SeqCst) && p.starts_with(&on) {
                        SHARE_DEVICE
                    } else {
                        LOCAL_DEVICE
                    }
                }),
            );
            Mount {
                point: point.to_path_buf(),
                away: dir.join("away"),
                mounted,
                _devices: devices,
            }
        }

        /// A library whose table says the share's folders are on a
        /// network mount while it is mounted, as the editor's does.
        fn library(&self, db: &Path) -> Library {
            use std::sync::atomic::Ordering::SeqCst;
            let mut lib = Library::open(db).unwrap();
            let (m, on) = (self.mounted.clone(), self.point.clone());
            lib.set_network(
                move |p| m.load(SeqCst) && p.starts_with(&on),
                Default::default(),
            );
            lib
        }

        /// Unmounted: the share's folders away, its mount point a bare
        /// local folder, with `stray` written into it if given (a copy
        /// made while the share was away).
        fn unmount(&self, stray: Option<&str>) {
            greycard_core::testing::rename_retry(&self.point, &self.away);
            std::fs::create_dir_all(&self.point).unwrap();
            if let Some(name) = stray {
                write_frame(&self.point.join(name), &A7, 99);
            }
            self.mounted
                .store(false, std::sync::atomic::Ordering::SeqCst);
        }

        /// Mounted again over the bare folder, whatever was put in it.
        fn remount(&self) {
            for entry in std::fs::read_dir(&self.point).unwrap() {
                std::fs::remove_file(entry.unwrap().path()).unwrap();
            }
            std::fs::remove_dir(&self.point).unwrap();
            greycard_core::testing::rename_retry(&self.away, &self.point);
            self.mounted
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    /// The rows marked missing among `paths`.
    fn missing_among(lib: &Library, paths: &[PathBuf]) -> Vec<PathBuf> {
        paths
            .iter()
            .filter(|p| lib.by_path(p).unwrap().is_some_and(|r| r.missing))
            .cloned()
            .collect()
    }

    /// Two days of frames under `root`: `day0` with two, `day1` with one.
    fn two_days(root: &Path) -> Vec<PathBuf> {
        let frames = vec![
            root.join("day0").join("f0.tif"),
            root.join("day0").join("f1.tif"),
            root.join("day1").join("f0.tif"),
        ];
        for (i, f) in frames.iter().enumerate() {
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            write_frame(f, &R5, i as u16);
        }
        frames
    }

    fn is_nothing_mounted<T: std::fmt::Debug>(r: Result<T>) -> bool {
        matches!(r, Err(Error::Io(ref e)) if crate::far::nothing_mounted(e))
    }

    /// A share unmounted with its mount point left a bare local folder:
    /// the folder passes the watcher and the window ask for, over a
    /// folder of the share and over the mount point itself, and a save's
    /// row, are refused and mark nothing missing. Before, the caller's
    /// table took the folders for local ones once the share was gone, and
    /// a day folder resolved as gone with its parent there: its frames
    /// were marked missing.
    #[test]
    fn a_folder_pass_under_a_bare_mount_point_marks_nothing_missing() {
        let dir = scratch("bare-mount-folder");
        let nas = dir.join("nas");
        let frames = two_days(&nas);
        let share = Mount::new(&dir, &nas);
        let mut lib = share.library(&dir.join("library.sqlite"));
        assert_eq!(lib.index_tree(&nas, &mut quiet()).unwrap().added, 3);
        share.unmount(None);
        assert!(
            lib.far_for(&nas.join("day0")).is_none(),
            "local to the table"
        );
        let mut refused = Vec::new();
        for folder in [nas.join("day0"), nas.join("day1"), nas.clone()] {
            let r = lib.index_folder_giving_up(&folder, &mut quiet(), &|| false, &[]);
            refused.push(is_nothing_mounted(r));
        }
        refused.push(is_nothing_mounted(lib.index_file(&frames[0])));
        assert_eq!(missing_among(&lib, &frames), Vec::<PathBuf>::new());
        assert_eq!(refused, [true; 4]);
        drop(lib);
        drop(share);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The root's own pass over a share's mount point left bare, with a
    /// frame copied into it while the share was away (so the folder is
    /// not empty, which alone shielded it): refused, nothing marked and
    /// nothing added. Mounted again, a pass finds every frame where it
    /// was and marks nothing, with no rescan of its own.
    #[test]
    fn a_root_pass_over_a_bare_mount_point_marks_nothing_and_a_remount_brings_it_back() {
        let dir = scratch("bare-mount-root");
        let nas = dir.join("nas");
        let frames = two_days(&nas);
        let share = Mount::new(&dir, &nas);
        let mut lib = share.library(&dir.join("library.sqlite"));
        assert_eq!(lib.index_tree(&nas, &mut quiet()).unwrap().added, 3);
        share.unmount(Some("stray.tif"));
        let walked = lib.index_tree(&nas, &mut quiet());
        assert_eq!(missing_among(&lib, &frames), Vec::<PathBuf>::new());
        assert!(lib.by_path(&nas.join("stray.tif")).unwrap().is_none());
        assert!(is_nothing_mounted(walked));
        share.remount();
        let r = lib.index_tree(&nas, &mut quiet()).unwrap();
        assert_eq!((r.missing, r.added, r.unchanged), (0, 0, 3), "{r:?}");
        let r = lib.index_folder(&nas.join("day0"), &mut quiet()).unwrap();
        assert_eq!((r.missing, r.unchanged), (0, 2), "{r:?}");
        assert_eq!(missing_among(&lib, &frames), Vec::<PathBuf>::new());
        drop(lib);
        drop(share);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A root inside a share, below its mount point: the share's mount
    /// point is recorded, not the root, so once unmounted the root, gone
    /// with its parent the bare mount point there, is told away by the
    /// mount point's device, and neither its folder pass nor its walk
    /// marks anything. While the share is mounted, a folder deleted on it
    /// is marked missing, by the editor's library and by one that is told
    /// nothing of shares (the command line's), since the mount point is on
    /// a device of its own.
    #[test]
    fn a_root_inside_a_share_is_told_by_the_shares_mount_point() {
        let dir = scratch("bare-mount-inside");
        let nas = dir.join("nas");
        let root = nas.join("photos");
        let mut frames = two_days(&root);
        let kept = root.join("day2").join("g.tif");
        std::fs::create_dir_all(kept.parent().unwrap()).unwrap();
        write_frame(&kept, &R6, 7);
        let deleted = root.join("day3").join("h.tif");
        std::fs::create_dir_all(deleted.parent().unwrap()).unwrap();
        write_frame(&deleted, &A7, 8);
        frames.push(kept);
        let share = Mount::new(&dir, &nas);
        let db = dir.join("library.sqlite");
        let mut lib = share.library(&db);
        assert_eq!(lib.index_tree(&root, &mut quiet()).unwrap().added, 5);
        let points: Vec<Vec<u8>> = lib
            .conn
            .prepare("SELECT point FROM mounts")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(points, [path_bytes(&nas)]);
        // An honest delete while the share is mounted.
        greycard_core::testing::remove_dir_retry(deleted.parent().unwrap());
        let mut told_nothing = Library::open(&db).unwrap();
        let r = told_nothing
            .index_folder(deleted.parent().unwrap(), &mut quiet())
            .unwrap();
        assert_eq!(r.missing, 1, "{r:?}");
        drop(told_nothing);
        share.unmount(None);
        let passed = lib.index_folder(&root, &mut quiet());
        let walked = lib.index_tree(&root, &mut quiet());
        assert_eq!(missing_among(&lib, &frames), Vec::<PathBuf>::new());
        assert!(is_nothing_mounted(passed));
        assert!(is_nothing_mounted(walked));
        drop(lib);
        drop(share);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A local root beside a share recorded and unmounted: the rule is
    /// the share's alone, and a folder deleted under the local root is
    /// marked missing by its folder pass and by its root's walk.
    #[test]
    fn a_local_root_beside_an_unmounted_share_marks_its_deletes_missing() {
        let dir = scratch("bare-mount-local");
        let nas = dir.join("nas");
        two_days(&nas);
        let local = dir.join("pictures");
        let frames = two_days(&local);
        // So the root is not left empty, which alone shields it.
        std::fs::create_dir_all(local.join("kept")).unwrap();
        write_frame(&local.join("kept").join("k.tif"), &R6, 9);
        let share = Mount::new(&dir, &nas);
        let mut lib = share.library(&dir.join("library.sqlite"));
        lib.index_tree(&nas, &mut quiet()).unwrap();
        assert_eq!(lib.index_tree(&local, &mut quiet()).unwrap().added, 4);
        share.unmount(None);
        greycard_core::testing::remove_dir_retry(&local.join("day0"));
        let r = lib.index_folder(&local.join("day0"), &mut quiet()).unwrap();
        assert_eq!(r.missing, 2, "{r:?}");
        greycard_core::testing::remove_dir_retry(&local.join("day1"));
        let r = lib.index_tree(&local, &mut quiet()).unwrap();
        assert_eq!(r.missing, 1, "{r:?}");
        assert_eq!(missing_among(&lib, &frames).len(), 3);
        drop(lib);
        drop(share);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A schema 19 library gains the mount points' table empty, its rows
    /// kept, and a pass over a share fills it.
    #[test]
    fn a_schema_19_library_gains_the_mount_points() {
        let dir = scratch("migrate-19");
        let db = dir.join("library.sqlite");
        let nas = dir.join("nas");
        two_days(&nas);
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_tree(&nas, &mut quiet()).unwrap();
            lib.conn
                .execute_batch("DROP TABLE mounts; PRAGMA user_version = 19;")
                .unwrap();
        }
        let share = Mount::new(&dir, &nas);
        let mut lib = share.library(&db);
        let version: i32 = lib
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, crate::SCHEMA_VERSION);
        let count = |lib: &Library| -> i64 {
            lib.conn
                .query_row("SELECT count(*) FROM mounts", [], |r| r.get(0))
                .unwrap()
        };
        assert_eq!(count(&lib), 0);
        let r = lib.index_tree(&nas, &mut quiet()).unwrap();
        assert_eq!((r.added, r.unchanged), (0, 3), "the rows kept");
        assert_eq!(count(&lib), 1);
        drop(lib);
        drop(share);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The mount points a library has recorded.
    fn recorded(lib: &Library) -> Vec<PathBuf> {
        lib.conn
            .prepare("SELECT point FROM mounts ORDER BY point")
            .unwrap()
            .query_map([], |r| r.get::<_, Vec<u8>>(0))
            .unwrap()
            .map(|p| path_from_bytes(&p.unwrap()))
            .collect()
    }

    /// Devices faked under `dir` by a function of the path and a state a
    /// test moves on.
    fn devices_by(
        dir: &Path,
        state: &Arc<std::sync::atomic::AtomicU8>,
        by: impl Fn(&Path, u8) -> u64 + Send + Sync + 'static,
    ) -> crate::fixture::FakedDevices {
        let state = state.clone();
        crate::fixture::fake_devices(
            dir,
            Arc::new(move |p: &Path| by(p, state.load(std::sync::atomic::Ordering::SeqCst))),
        )
    }

    /// A point recorded at a submount of a share (NFSv4 `crossmnt`), the
    /// share then mounted as one device, still mounted: the point is on
    /// its parent's device for good, but its frames are where they were,
    /// so the record is forgotten and a folder deleted there is marked
    /// missing. Before, every pass under it was refused for ever.
    #[test]
    fn a_submount_merged_into_its_share_is_forgotten_and_its_deletes_marked() {
        use std::sync::atomic::{AtomicU8, Ordering::SeqCst};
        let dir = scratch("stale-crossmnt");
        let nas = dir.join("nas");
        let sub = nas.join("sub");
        let frames = spread(&sub, 12);
        let state = Arc::new(AtomicU8::new(0));
        let (n, s) = (nas.clone(), sub.clone());
        let _devices = devices_by(&dir, &state, move |p, merged| {
            if p.starts_with(&s) && merged == 0 {
                3
            } else if p.starts_with(&n) {
                SHARE_DEVICE
            } else {
                LOCAL_DEVICE
            }
        });
        let mut lib = Library::open(&dir.join("library.sqlite")).unwrap();
        let on = nas.clone();
        lib.set_network(move |p| p.starts_with(&on), Default::default());
        assert_eq!(lib.index_tree(&sub, &mut quiet()).unwrap().added, 12);
        assert_eq!(recorded(&lib), std::slice::from_ref(&sub));
        state.store(1, SeqCst);
        greycard_core::testing::remove_dir_retry(frames[5].parent().unwrap());
        let r = lib
            .index_folder(frames[5].parent().unwrap(), &mut quiet())
            .unwrap();
        assert_eq!(r.missing, 1, "{r:?}");
        assert_eq!(missing_among(&lib, &frames), &frames[5..6]);
        assert!(!recorded(&lib).contains(&sub), "{:?}", recorded(&lib));
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A share retired and copied to a local folder at its mount point's
    /// path: the frames are at their paths at their sizes, so the record
    /// is forgotten, and passes there index as any local root's, a folder
    /// deleted marked missing.
    #[test]
    fn a_share_replaced_by_a_local_copy_is_indexed_as_one() {
        let dir = scratch("stale-copy");
        let nas = dir.join("nas");
        let frames = spread(&nas, 12);
        let share = Mount::new(&dir, &nas);
        let mut lib = share.library(&dir.join("library.sqlite"));
        lib.index_tree(&nas, &mut quiet()).unwrap();
        share.unmount(None);
        // The copy: the same files back at their paths, on the local disk.
        std::fs::remove_dir(&nas).unwrap();
        greycard_core::testing::rename_retry(&share.away, &nas);
        let r = lib.index_tree(&nas, &mut quiet()).unwrap();
        assert_eq!((r.unchanged, r.missing), (12, 0), "{r:?}");
        assert!(recorded(&lib).is_empty());
        greycard_core::testing::remove_dir_retry(frames[3].parent().unwrap());
        let r = lib
            .index_folder(frames[3].parent().unwrap(), &mut quiet())
            .unwrap();
        assert_eq!(r.missing, 1, "{r:?}");
        assert_eq!(missing_among(&lib, &frames), &frames[3..4]);
        assert!(recorded(&lib).is_empty());
        drop(lib);
        drop(share);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// `n` folders under `root`, a frame in each.
    fn spread(root: &Path, n: u16) -> Vec<PathBuf> {
        (0..n)
            .map(|i| {
                let f = root.join(format!("d{i:02}")).join("f.tif");
                std::fs::create_dir_all(f.parent().unwrap()).unwrap();
                write_frame(&f, &R5, i);
                f
            })
            .collect()
    }

    /// A share unmounted, a copy once left one of its frames at its path
    /// in the bare mount point: one row of many there is no share there,
    /// so the record is kept and a pass under it is refused, nothing
    /// marked. Before, the first rows were asked and one there forgot
    /// the record, and the next pass marked every other frame missing.
    #[test]
    fn a_frame_left_in_a_bare_mount_point_keeps_its_record() {
        let dir = scratch("stale-leftover");
        let nas = dir.join("nas");
        let frames = spread(&nas, 12);
        let share = Mount::new(&dir, &nas);
        let mut lib = share.library(&dir.join("library.sqlite"));
        lib.index_tree(&nas, &mut quiet()).unwrap();
        share.unmount(None);
        let left = &frames[0];
        std::fs::create_dir_all(left.parent().unwrap()).unwrap();
        greycard_core::testing::rename_retry(share.away.join("d00").join("f.tif"), left);
        for _ in 0..4 {
            let walked = lib.index_tree(&nas, &mut quiet());
            assert!(is_nothing_mounted(walked));
        }
        assert_eq!(missing_among(&lib, &frames), Vec::<PathBuf>::new());
        assert_eq!(recorded(&lib), std::slice::from_ref(&nas));
        drop(lib);
        drop(share);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A share copied to a local folder at its mount point's path, every
    /// file's time changed on the way by `retime`: its frames are told by
    /// their sizes, so the record is forgotten and a folder deleted is
    /// marked missing.
    fn copied_with_times(
        what: &str,
        retime: impl Fn(std::time::SystemTime) -> std::time::SystemTime,
    ) {
        let dir = scratch(what);
        let nas = dir.join("nas");
        let frames = spread(&nas, 12);
        let share = Mount::new(&dir, &nas);
        let mut lib = share.library(&dir.join("library.sqlite"));
        lib.index_tree(&nas, &mut quiet()).unwrap();
        share.unmount(None);
        std::fs::remove_dir(&nas).unwrap();
        greycard_core::testing::rename_retry(&share.away, &nas);
        for f in &frames {
            let file = std::fs::File::options().write(true).open(f).unwrap();
            let was = file.metadata().unwrap().modified().unwrap();
            file.set_modified(retime(was)).unwrap();
        }
        greycard_core::testing::remove_dir_retry(frames[4].parent().unwrap());
        let r = lib
            .index_folder(frames[4].parent().unwrap(), &mut quiet())
            .unwrap();
        assert_eq!(r.missing, 1, "{r:?}");
        assert!(recorded(&lib).is_empty());
        drop(lib);
        drop(share);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Times cut to whole seconds, as tar keeps them, and times another
    /// copy made anew: neither stops the copy being told.
    #[test]
    fn a_share_copied_with_other_times_is_told_by_its_sizes() {
        use std::time::{Duration, UNIX_EPOCH};
        copied_with_times("stale-seconds", |was| {
            let secs = was.duration_since(UNIX_EPOCH).unwrap().as_secs();
            UNIX_EPOCH + Duration::from_secs(secs)
        });
        copied_with_times("stale-new-times", |_| {
            UNIX_EPOCH + Duration::from_secs(1_000_000_000)
        });
    }

    /// A walk over a local root whose share below it is away, its mount
    /// point taken away with it: every folder of the share the sweep
    /// finds gone has its device looked at, but its frames are looked for
    /// once a walk, not once a folder.
    #[test]
    fn a_walk_over_a_share_away_looks_for_its_frames_once() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let dir = scratch("bare-look-once");
        let pictures = dir.join("pictures");
        let nas = pictures.join("nas");
        let frames = spread(&nas, 12);
        // So the root is not left empty, which alone shields it.
        write_frame(&pictures.join("local.tif"), &R6, 9);
        let share = Mount::new(&dir, &nas);
        let mut lib = share.library(&dir.join("library.sqlite"));
        lib.index_tree(&nas, &mut quiet()).unwrap();
        lib.index_tree(&pictures, &mut quiet()).unwrap();
        greycard_core::testing::rename_retry(&nas, &share.away);
        share.mounted.store(false, SeqCst);
        let looked = Arc::new(AtomicUsize::new(0));
        let (l, on) = (looked.clone(), nas.clone());
        let _counting = hold(
            &dir,
            Arc::new(move |p: &Path| {
                if p.starts_with(&on) && p.extension().is_some() {
                    l.fetch_add(1, SeqCst);
                }
            }),
        );
        lib.index_tree(&pictures, &mut quiet()).unwrap();
        assert_eq!(missing_among(&lib, &frames), Vec::<PathBuf>::new());
        let looked = looked.load(SeqCst);
        assert!(looked <= STILL_ASKED as usize, "{looked} frames looked for");
        drop(lib);
        drop(share);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A save's row read on a connection whose last pass knew no mount
    /// points, one recorded since on another: it is read afresh, and the
    /// frame under the share away is not marked missing.
    #[test]
    fn a_saves_row_sees_a_mount_point_recorded_elsewhere() {
        let dir = scratch("mount-index-file");
        let db = dir.join("library.sqlite");
        let local = dir.join("pictures");
        spread(&local, 1);
        let nas = dir.join("nas");
        let frames = spread(&nas, 4);
        let share = Mount::new(&dir, &nas);
        let mut told_nothing = Library::open(&db).unwrap();
        told_nothing.index_tree(&local, &mut quiet()).unwrap();
        let mut lib = share.library(&db);
        lib.index_tree(&nas, &mut quiet()).unwrap();
        drop(lib);
        share.unmount(None);
        let saved = told_nothing.index_file(&frames[0]);
        assert_eq!(missing_among(&told_nothing, &frames), Vec::<PathBuf>::new());
        assert!(is_nothing_mounted(saved));
        drop(told_nothing);
        drop(share);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A library with fewer than four frames under a point: all of them
    /// at their paths forgets its record; one left of three keeps it.
    #[test]
    fn a_small_share_needs_all_its_frames_to_forget_its_record() {
        let dir = scratch("stale-small");
        let nas = dir.join("nas");
        let frames = spread(&nas, 3);
        let share = Mount::new(&dir, &nas);
        let mut lib = share.library(&dir.join("library.sqlite"));
        lib.index_tree(&nas, &mut quiet()).unwrap();
        share.unmount(None);
        std::fs::create_dir_all(frames[0].parent().unwrap()).unwrap();
        greycard_core::testing::rename_retry(share.away.join("d00").join("f.tif"), &frames[0]);
        assert!(is_nothing_mounted(lib.index_tree(&nas, &mut quiet())));
        assert_eq!(recorded(&lib), std::slice::from_ref(&nas));
        for i in 1..3 {
            let name = format!("d{i:02}");
            greycard_core::testing::rename_retry(share.away.join(&name), nas.join(&name));
        }
        let r = lib.index_tree(&nas, &mut quiet()).unwrap();
        assert_eq!((r.unchanged, r.missing), (3, 0), "{r:?}");
        assert!(recorded(&lib).is_empty());
        assert_eq!(missing_among(&lib, &frames), Vec::<PathBuf>::new());
        drop(lib);
        drop(share);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A walk over many folders of a share mounted looks at its mount
    /// point once, not once a folder.
    #[test]
    fn a_walk_looks_at_its_mount_point_once() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let dir = scratch("mount-look-once");
        let nas = dir.join("nas");
        spread(&nas, 20);
        let looks = Arc::new(AtomicUsize::new(0));
        let (l, on) = (looks.clone(), nas.clone());
        let _devices = crate::fixture::fake_devices(
            &dir,
            Arc::new(move |p: &Path| {
                if p == on {
                    l.fetch_add(1, SeqCst);
                }
                if p.starts_with(&on) {
                    SHARE_DEVICE
                } else {
                    LOCAL_DEVICE
                }
            }),
        );
        let mut lib = Library::open(&dir.join("library.sqlite")).unwrap();
        let share = nas.clone();
        lib.set_network(move |p| p.starts_with(&share), Default::default());
        lib.index_tree(&nas, &mut quiet()).unwrap();
        looks.store(0, SeqCst);
        let r = lib.index_tree(&nas, &mut quiet()).unwrap();
        assert_eq!(r.unchanged, 20, "{r:?}");
        // The record's look (its point and that again made canonical) and
        // the point's own look, once.
        assert!(looks.load(SeqCst) <= 4, "{} looks", looks.load(SeqCst));
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A point with no live rows under it protects nothing: a local
    /// folder made where an empty share was mounted is indexed, and the
    /// point forgotten.
    #[test]
    fn a_mount_point_with_no_frames_under_it_is_forgotten() {
        let dir = scratch("stale-empty");
        let nas = dir.join("nas");
        std::fs::create_dir_all(&nas).unwrap();
        let share = Mount::new(&dir, &nas);
        let mut lib = share.library(&dir.join("library.sqlite"));
        lib.index_tree(&nas, &mut quiet()).unwrap();
        assert_eq!(recorded(&lib), std::slice::from_ref(&nas));
        share.unmount(Some("local.tif"));
        let r = lib.index_tree(&nas, &mut quiet()).unwrap();
        assert_eq!(r.added, 1, "{r:?}");
        assert!(recorded(&lib).is_empty());
        drop(lib);
        drop(share);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// An automount's key folder, browsed: on the automounter's device, as
    /// its parent is, until a listing of it mounts the share. Opened
    /// before it is called bare, it is found mounted, so a folder deleted
    /// under it is marked missing and its record is kept. Before, it was
    /// taken for bare and its record forgotten on its frames' look.
    #[test]
    fn an_automount_key_folder_is_mounted_by_a_listing_before_it_is_called_bare() {
        use std::sync::atomic::{AtomicU8, Ordering::SeqCst};
        let dir = scratch("automount-key");
        let auto = dir.join("auto");
        let key = auto.join("nas");
        let frames = two_days(&key);
        let state = Arc::new(AtomicU8::new(1));
        let (a, k) = (auto.clone(), key.clone());
        let _devices = devices_by(&dir, &state, move |p, mounted| {
            if p.starts_with(&k) && mounted == 1 {
                SHARE_DEVICE
            } else if p.starts_with(&a) {
                3
            } else {
                LOCAL_DEVICE
            }
        });
        let (st, at) = (state.clone(), key.clone());
        let _listing = hold(
            &dir,
            Arc::new(move |p: &Path| {
                if p == at {
                    st.store(1, SeqCst);
                }
            }),
        );
        let mut lib = Library::open(&dir.join("library.sqlite")).unwrap();
        let (m, on) = (state.clone(), key.clone());
        lib.set_network(
            move |p| m.load(SeqCst) == 1 && p.starts_with(&on),
            Default::default(),
        );
        lib.index_tree(&key, &mut quiet()).unwrap();
        assert_eq!(recorded(&lib), std::slice::from_ref(&key));
        // Expired: the key folder back on the automounter's device, to
        // the table an automount and no share.
        state.store(0, SeqCst);
        greycard_core::testing::remove_dir_retry(&key.join("day1"));
        let r = lib.index_folder(&key.join("day1"), &mut quiet()).unwrap();
        assert_eq!(r.missing, 1, "{r:?}");
        assert_eq!(missing_among(&lib, &frames), &frames[2..]);
        assert_eq!(recorded(&lib), std::slice::from_ref(&key), "kept");
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A share mounted inside another network mount, unmounted: its point
    /// is on the outer mount's device, which the table still calls a
    /// network mount, so the pass has its reads. The point is looked at
    /// all the same: with a file put in it, its own frames are not marked
    /// missing and the file is not indexed.
    #[test]
    fn a_bare_mount_point_inside_another_share_is_refused() {
        use std::sync::atomic::{AtomicU8, Ordering::SeqCst};
        let dir = scratch("bare-inside-share");
        let outer = dir.join("outer");
        let nas = outer.join("nas");
        let mut frames = two_days(&nas);
        let top = nas.join("top.tif");
        write_frame(&top, &R6, 5);
        frames.push(top);
        let state = Arc::new(AtomicU8::new(1));
        let (o, n) = (outer.clone(), nas.clone());
        let _devices = devices_by(&dir, &state, move |p, mounted| {
            if p.starts_with(&n) && mounted == 1 {
                SHARE_DEVICE
            } else if p.starts_with(&o) {
                3
            } else {
                LOCAL_DEVICE
            }
        });
        let mut lib = Library::open(&dir.join("library.sqlite")).unwrap();
        let on = outer.clone();
        lib.set_network(move |p| p.starts_with(&on), Default::default());
        assert_eq!(lib.index_tree(&nas, &mut quiet()).unwrap().added, 4);
        assert_eq!(recorded(&lib), std::slice::from_ref(&nas));
        greycard_core::testing::rename_retry(&nas, outer.join("away"));
        std::fs::create_dir_all(&nas).unwrap();
        write_frame(&nas.join("stray.tif"), &A7, 99);
        state.store(0, SeqCst);
        assert!(lib.far_for(&nas).is_some(), "a network mount to the table");
        let passed = lib.index_folder(&nas, &mut quiet());
        assert_eq!(missing_among(&lib, &frames), Vec::<PathBuf>::new());
        assert!(lib.by_path(&nas.join("stray.tif")).unwrap().is_none());
        assert!(is_nothing_mounted(passed));
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A walk begun while its share is mounted, the share unmounted as it
    /// reads the root's own files: the root's listing of its folders is the
    /// bare point's, empty, and the folders the index holds under it are
    /// left to the sweep, which finds them gone and the point bare, and
    /// marks nothing.
    #[test]
    fn a_walks_sweep_under_a_share_unmounted_mid_walk_marks_nothing() {
        let dir = scratch("bare-mount-sweep");
        let nas = dir.join("nas");
        let mut frames = two_days(&nas);
        let top = nas.join("top.tif");
        write_frame(&top, &R6, 5);
        frames.push(top.clone());
        let share = Mount::new(&dir, &nas);
        let mut lib = share.library(&dir.join("library.sqlite"));
        assert_eq!(lib.index_tree(&nas, &mut quiet()).unwrap().added, 4);
        write_frame(&top, &R6, 6);
        let mut gone = false;
        let r = lib.index_tree(&nas, &mut |_| {
            if !std::mem::replace(&mut gone, true) {
                share.unmount(None);
            }
        });
        assert!(gone);
        let day_frames = &frames[..3];
        assert_eq!(
            missing_among(&lib, day_frames),
            Vec::<PathBuf>::new(),
            "{r:?}"
        );
        drop(lib);
        drop(share);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A pass left behind while the sweep of folders gone asks the share
    /// about one ([`abandonable`]): the share's answer may come long after,
    /// and what the pass saw is stale, so it marks nothing missing; it ends
    /// with [`Error::Abandoned`].
    #[test]
    fn a_pass_left_behind_mid_sweep_marks_nothing_missing() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        let dir = scratch("left-mid-sweep");
        let nas = dir.join("nas");
        let frames = two_days(&nas);
        let share = Mount::new(&dir, &nas);
        let mut lib = share.library(&dir.join("library.sqlite"));
        assert_eq!(lib.index_tree(&nas, &mut quiet()).unwrap().added, 3);
        // day1 gone: the sweep asks the share about it.
        let day1 = nas.join("day1");
        greycard_core::testing::rename_retry(&day1, dir.join("day1"));
        let left = Arc::new(AtomicBool::new(false));
        let (l, gone) = (left.clone(), day1.clone());
        // Left behind as the sweep asks the share whether day1 is gone.
        let _held = hold(
            &nas,
            Arc::new(move |p: &Path| {
                if p == gone {
                    l.store(true, SeqCst);
                }
            }),
        );
        let l = left.clone();
        let r = crate::abandonable(Box::new(move || l.load(SeqCst)), || {
            lib.index_tree(&nas, &mut quiet())
        });
        assert!(left.load(SeqCst), "left behind in the sweep");
        assert!(matches!(r, Err(Error::Abandoned)), "{r:?}");
        assert_eq!(missing_among(&lib, &frames), Vec::<PathBuf>::new());
        drop(lib);
        drop(share);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A first walk of a share cut off by its unmount records nothing that
    /// makes a later walk skip what it never reached: no folder is marked
    /// walked, nothing missing, and once the share is back the next walk
    /// from the root indexes every frame.
    #[test]
    fn a_first_walk_cut_off_by_an_unmount_is_finished_by_the_next() {
        let dir = scratch("first-walk-cut-off");
        let nas = dir.join("nas");
        let frames = two_days(&nas);
        let share = Mount::new(&dir, &nas);
        let mut lib = share.library(&dir.join("library.sqlite"));
        let mut gone = false;
        let r = lib.index_tree(&nas, &mut |_| {
            if !std::mem::replace(&mut gone, true) {
                share.unmount(None);
            }
        });
        assert!(gone);
        let indexed = |lib: &Library| {
            frames
                .iter()
                .filter(|f| lib.by_path(f).unwrap().is_some_and(|r| !r.missing))
                .count()
        };
        assert!(indexed(&lib) < frames.len(), "{r:?}");
        assert_eq!(missing_among(&lib, &frames), Vec::<PathBuf>::new(), "{r:?}");
        share.remount();
        let r = lib.index_tree(&nas, &mut quiet()).unwrap();
        assert_eq!(indexed(&lib), frames.len(), "{r:?}");
        drop(lib);
        drop(share);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The caller's table says a folder is a share's, but by the time its
    /// mount point is looked for the share is gone, and the highest folder
    /// on its device is the local mount above: not recorded, since the
    /// table does not call that point a network mount.
    #[test]
    fn a_local_mount_found_for_a_share_just_gone_is_not_recorded() {
        let dir = scratch("mount-race");
        let nas = dir.join("nas");
        two_days(&nas);
        let _devices = crate::fixture::fake_devices(&dir, Arc::new(|_: &Path| LOCAL_DEVICE));
        let mut lib = Library::open(&dir.join("library.sqlite")).unwrap();
        let on = nas.clone();
        lib.set_network(move |p| p.starts_with(&on), Default::default());
        lib.index_tree(&nas, &mut quiet()).unwrap();
        assert_eq!(recorded(&lib), Vec::<PathBuf>::new());
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A root given through a link to a share: its share's own mount
    /// point is recorded, canonical, as the index keys the folders it then
    /// looks at, so a folder pass once the share is unmounted is refused.
    #[cfg(unix)]
    #[test]
    fn a_root_through_a_link_records_its_shares_own_mount_point() {
        let dir = scratch("mount-link");
        let nas = dir.join("nas");
        let frames = two_days(&nas);
        let link = dir.join("link");
        std::os::unix::fs::symlink(&nas, &link).unwrap();
        let share = Mount::new(&dir, &nas);
        let mut lib = share.library(&dir.join("library.sqlite"));
        let (m, on, by) = (share.mounted.clone(), nas.clone(), link.clone());
        lib.set_network(
            move |p| {
                m.load(std::sync::atomic::Ordering::SeqCst)
                    && (p.starts_with(&on) || p.starts_with(&by))
            },
            Default::default(),
        );
        lib.index_tree(&link, &mut quiet()).unwrap();
        assert_eq!(recorded(&lib), std::slice::from_ref(&nas));
        share.unmount(None);
        let passed = lib.index_folder(&nas.join("day0"), &mut quiet());
        assert_eq!(missing_among(&lib, &frames), Vec::<PathBuf>::new());
        assert!(is_nothing_mounted(passed));
        drop(lib);
        drop(share);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A point another connection forgot is recorded again by the next
    /// pass over the share on this one: no connection keeps its own
    /// account of what is recorded.
    #[test]
    fn a_point_forgotten_elsewhere_is_recorded_again() {
        let dir = scratch("mount-forgotten");
        let nas = dir.join("nas");
        two_days(&nas);
        let db = dir.join("library.sqlite");
        let share = Mount::new(&dir, &nas);
        let mut lib = share.library(&db);
        lib.index_tree(&nas, &mut quiet()).unwrap();
        let other = Library::open(&db).unwrap();
        other.conn.execute_batch("DELETE FROM mounts;").unwrap();
        drop(other);
        lib.index_tree(&nas, &mut quiet()).unwrap();
        assert_eq!(recorded(&lib), std::slice::from_ref(&nas));
        drop(lib);
        drop(share);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A pass the caller does not take for a share's looks at a recorded
    /// point under a limit of its own: a bare point whose listing never
    /// answers is a share away, said within the limit, not a pass held.
    #[test]
    fn a_bare_points_look_is_under_a_limit_where_the_pass_has_none() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        let dir = scratch("mount-look-limit");
        let nas = dir.join("nas");
        let frames = two_days(&nas);
        let share = Mount::new(&dir, &nas);
        let mut lib = Library::open(&dir.join("library.sqlite")).unwrap();
        let (m, on) = (share.mounted.clone(), nas.clone());
        lib.set_network(
            move |p| m.load(SeqCst) && p.starts_with(&on),
            crate::NetworkReads {
                limit: Duration::from_millis(300),
                at_once: 2,
            },
        );
        lib.index_tree(&nas, &mut quiet()).unwrap();
        share.unmount(None);
        let asleep = Arc::new(AtomicBool::new(true));
        let (a, at) = (asleep.clone(), nas.clone());
        let _holding = hold(
            &dir,
            Arc::new(move |p: &Path| {
                while a.load(SeqCst) && p == at {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }),
        );
        let woken = asleep.clone();
        let waker = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(10));
            woken.store(false, SeqCst);
        });
        let started = Instant::now();
        let passed = lib.index_folder(&nas.join("day0"), &mut quiet());
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{:?}",
            started.elapsed()
        );
        assert!(is_nothing_mounted(passed));
        assert_eq!(missing_among(&lib, &frames), Vec::<PathBuf>::new());
        asleep.store(false, SeqCst);
        waker.join().unwrap();
        settled(&nas);
        drop(lib);
        drop(share);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A walk begun unresolved, given its root by a path not yet
    /// canonical, leaves out what it is told once it has resolved it.
    #[test]
    fn a_walk_begun_unresolved_leaves_out_what_it_is_told() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        let dir = scratch("net-unresolved-left-out");
        let root = dir.join("nas");
        let mount = root.join("mnt");
        std::fs::create_dir_all(dir.join("x")).unwrap();
        std::fs::create_dir_all(root.join("day")).unwrap();
        std::fs::create_dir_all(mount.join("day")).unwrap();
        write_frame(&root.join("day").join("f.tif"), &R5, 1);
        write_frame(&mount.join("day").join("g.tif"), &R6, 2);
        let given = dir.join("x").join("..").join("nas");
        let mut lib = over_network(&dir, Duration::from_secs(2), 2);
        let asleep = Arc::new(AtomicBool::new(true));
        let (a, asleep_at) = (asleep.clone(), given.clone());
        let _holding = hold(
            &dir,
            Arc::new(move |p: &Path| {
                while a.load(SeqCst) && p == asleep_at {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }),
        );
        let mut walk = lib
            .tree_walk(&given)
            .unwrap()
            .leaving_out(std::slice::from_ref(&mount));
        asleep.store(false, SeqCst);
        settled(&dir);
        let done = lib.walk_until(&mut walk, &mut quiet(), &|| false).unwrap();
        assert_eq!(done.added, 1, "{done:?}");
        assert!(
            lib.by_path(&root.join("day").join("f.tif"))
                .unwrap()
                .is_some()
        );
        assert!(
            lib.by_path(&mount.join("day").join("g.tif"))
                .unwrap()
                .is_none()
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The gone sweep marks a folder's rows missing only for a folder
    /// that is not there (or a file in its place), never for a read that
    /// failed otherwise.
    #[test]
    fn a_folder_is_gone_only_when_it_is_not_there() {
        use std::io::{Error, ErrorKind};
        let dir = scratch("gone-of");
        assert!(!is_gone(&dir).unwrap());
        assert!(is_gone(&dir.join("not-here")).unwrap());
        write_frame(&dir.join("f.tif"), &R5, 1);
        assert!(is_gone(&dir.join("f.tif")).unwrap(), "a file in its place");
        for kind in [
            ErrorKind::PermissionDenied,
            ErrorKind::TimedOut,
            ErrorKind::Other,
        ] {
            assert!(gone_of(Err(Error::from(kind))).is_err(), "{kind:?}");
        }
        assert!(gone_of(Err(Error::from(ErrorKind::NotFound))).unwrap());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A first pass over files on a share, timed at several widths, for
    /// the choice of [`crate::READS_AT_ONCE`]. `GREYCARD_NETWORK_ROOT`
    /// names a folder of raws on one; each width takes its own slice of
    /// them (`GREYCARD_NETWORK_FILES` a width, 24 by default), so none
    /// is read from this machine's cache, and `GREYCARD_NETWORK_WIDTHS`
    /// the widths in the order run (0 is the local read, one file after
    /// another, with no limit). Bytes read are the process's `rchar`.
    #[test]
    #[ignore = "measures a share named by GREYCARD_NETWORK_ROOT"]
    fn network_reads_measured() {
        let Ok(root) = std::env::var("GREYCARD_NETWORK_ROOT") else {
            eprintln!("GREYCARD_NETWORK_ROOT is not set");
            return;
        };
        let per: usize = std::env::var("GREYCARD_NETWORK_FILES")
            .ok()
            .and_then(|n| n.parse().ok())
            .unwrap_or(24);
        let widths: Vec<usize> = std::env::var("GREYCARD_NETWORK_WIDTHS")
            .unwrap_or("0,1,2,4,8,16".into())
            .split(',')
            .map(|w| w.trim().parse().unwrap())
            .collect();
        let rchar = || {
            std::fs::read_to_string("/proc/self/io")
                .ok()
                .and_then(|io| {
                    io.lines()
                        .find_map(|l| l.strip_prefix("rchar: ").map(|n| n.parse::<u64>().ok()))
                        .flatten()
                })
                .unwrap_or(0)
        };
        let root = canonical(Path::new(&root)).unwrap();
        let files: Vec<PathBuf> = list_folder(&root)
            .unwrap()
            .into_iter()
            .filter(|p| greycard_core::decode::is_raw_path(p))
            .collect();
        assert!(files.len() >= per * widths.len(), "{} raws", files.len());
        for (i, &width) in widths.iter().enumerate() {
            let slice = &files[i * per..(i + 1) * per];
            let size: u64 = slice
                .iter()
                .map(|p| std::fs::metadata(p).unwrap().len())
                .sum();
            let mut lib = Library::open_in_memory().unwrap();
            let far = (width > 0).then(|| {
                Far::new(
                    crate::NetworkReads {
                        limit: crate::READ_LIMIT,
                        at_once: width,
                    },
                    &root,
                )
            });
            let (read_before, started) = (rchar(), Instant::now());
            let report = index_paths(
                lib.conn_mut(),
                &root,
                slice,
                Given::Named,
                HashMap::new(),
                &mut quiet(),
                &|| false,
                far.as_ref(),
                None,
                &[],
                &Default::default(),
                &mut HashSet::new(),
                None,
            )
            .unwrap();
            let took = started.elapsed();
            let read = rchar() - read_before;
            assert_eq!(report.added, per, "{report:?}");
            // Again, the rows current: a stat and a sidecar a file, the
            // timer's pass over an archive indexed already.
            let existing = rows_in_folder(lib.conn_mut(), &path_bytes(&root)).unwrap();
            // Past the attribute cache of an SMB mount (`actimeo=1`).
            std::thread::sleep(Duration::from_millis(1500));
            let again = Instant::now();
            let report = index_paths(
                lib.conn_mut(),
                &root,
                slice,
                Given::Named,
                existing,
                &mut quiet(),
                &|| false,
                far.as_ref(),
                None,
                &[],
                &Default::default(),
                &mut HashSet::new(),
                None,
            )
            .unwrap();
            let again = again.elapsed();
            assert_eq!(report.unchanged, per, "{report:?}");
            eprintln!(
                "width {width:2}: {per} files ({:.0} MB) in {:6.2} s, {:4.0} ms a file, \
                 {:.0} KB read a file; again {:4.0} ms a file",
                size as f64 / 1e6,
                took.as_secs_f64(),
                took.as_secs_f64() * 1000.0 / per as f64,
                read as f64 / 1024.0 / per as f64,
                again.as_secs_f64() * 1000.0 / per as f64,
            );
        }
    }

    /// A folder over a network mount is read a few files at a time,
    /// never more than asked.
    #[test]
    fn a_network_roots_reads_are_bounded() {
        let dir = scratch("net-bounded");
        for i in 0..12 {
            write_frame(&dir.join(format!("f{i:02}.tif")), &R5, i);
        }
        let out = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let most = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (o, m) = (out.clone(), most.clone());
        let _holding = hold(
            &dir,
            Arc::new(move |_: &Path| {
                use std::sync::atomic::Ordering::SeqCst;
                m.fetch_max(o.fetch_add(1, SeqCst) + 1, SeqCst);
                std::thread::sleep(Duration::from_millis(40));
                o.fetch_sub(1, SeqCst);
            }),
        );
        let mut lib = over_network(&dir, Duration::from_secs(20), 3);
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.added, 12, "{report:?}");
        assert_eq!(
            most.load(std::sync::atomic::Ordering::SeqCst),
            3,
            "three at once, no more"
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The lens database's name is one value for the whole process
    /// (`crate::set_lens_database`), and a develop key takes it in
    /// whenever the lens profile is on, which it is by default. A test
    /// that sets the name, and a test that compares a key the index
    /// made with one it makes itself, hold this for their whole run,
    /// or they race each other across threads: the index reads the
    /// name at one moment and the test at another.
    static LENS_NAME: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn lens_name_held() -> std::sync::MutexGuard<'static, ()> {
        LENS_NAME.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Names the lens database for the test, and names none again when
    /// the test ends, however it ends.
    struct LensNamed {
        _held: std::sync::MutexGuard<'static, ()>,
    }

    impl LensNamed {
        fn new(name: &str) -> Self {
            let held = lens_name_held();
            crate::set_lens_database(Some(name.into()));
            Self { _held: held }
        }
    }

    impl Drop for LensNamed {
        fn drop(&mut self) {
            crate::set_lens_database(None);
        }
    }

    #[test]
    fn a_pass_reports_a_carried_set_once_until_it_changes() {
        let dir = scratch("carried-sets");
        let (r5, _r6, _a7) = shoot(&dir);
        let mut c = crate::collections::Collection::new("Picks");
        c.add(&[(hash::hash_file(&r5).unwrap(), r5.clone(), None)]);
        c.stamp(1, "laptop");
        let item = crate::carry::Item::Collection(c.clone());
        crate::carry::put(&dir, &item).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        let first = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(first.sets.len(), 1, "{first:?}");
        assert_eq!(first.added, 3, "the sets' folder holds no frame");
        assert!(lib.index_tree(&dir, &mut quiet()).unwrap().sets.is_empty());
        c.name = "Renamed".into();
        c.stamp(2, "laptop");
        crate::carry::put(&dir, &crate::carry::Item::Collection(c)).unwrap();
        let again = lib.index_tree(&dir, &mut quiet()).unwrap();
        assert_eq!(again.sets.len(), 1);
        let Ok(crate::carry::Parsed::Item(crate::carry::Item::Collection(back))) =
            again.sets[0].parse()
        else {
            panic!("{:?}", again.sets);
        };
        assert_eq!(back.name, "Renamed");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A carried set's file past the size we read is passed over, its
    /// size asked first, and the others beside it still read.
    #[test]
    fn a_carried_set_too_large_is_passed_over() {
        let dir = scratch("carried-large");
        let (r5, _r6, _a7) = shoot(&dir);
        let mut c = crate::collections::Collection::new("Picks");
        c.add(&[(hash::hash_file(&r5).unwrap(), r5.clone(), None)]);
        c.stamp(1, "laptop");
        crate::carry::put(&dir, &crate::carry::Item::Collection(c.clone())).unwrap();
        let large = crate::carry::sets_dir(&dir).join("abcdef.json");
        let file = std::fs::File::create(&large).unwrap();
        file.set_len((64 << 20) + 1).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        let names = |sets: &[crate::carry::File]| -> Vec<String> {
            sets.iter().map(|f| f.name.clone()).collect()
        };
        let want = [format!("{}.json", c.id)];
        let first = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(names(&first.sets), want);
        assert_eq!(lib.sets_seen.len(), 2, "neither is opened again");
        assert_eq!(names(&crate::carry::read_folder(&dir)), want);
        // At the limit it is read, whatever it then says.
        file.set_len(64 << 20).unwrap();
        let again = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(names(&again.sets), ["abcdef.json"]);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A part file a write left a day ago is named by every pass, with
    /// the copy it was to replace read as before; a fresh one is not.
    #[test]
    fn a_pass_names_the_leftovers_in_a_sets_folder_every_time() {
        let dir = scratch("carried-leftovers");
        let (r5, _r6, _a7) = shoot(&dir);
        let mut c = crate::collections::Collection::new("Picks");
        c.add(&[(hash::hash_file(&r5).unwrap(), r5.clone(), None)]);
        c.stamp(1, "laptop");
        crate::carry::put(&dir, &crate::carry::Item::Collection(c.clone())).unwrap();
        let sets = crate::carry::sets_dir(&dir);
        let (old, fresh) = (
            sets.join(format!("{}.json.41-0.part", c.id)),
            sets.join(format!("{}.json.41-1.part", c.id)),
        );
        for p in [&old, &fresh] {
            std::fs::write(p, "{").unwrap();
        }
        let two_days = std::time::SystemTime::now() - Duration::from_secs(2 * 24 * 60 * 60);
        std::fs::File::options()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(two_days)
            .unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        let first = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(first.sets.len(), 1, "{first:?}");
        assert_eq!(first.sets_stale, std::slice::from_ref(&old));
        let again = lib.index_tree(&dir, &mut quiet()).unwrap();
        assert!(again.sets.is_empty());
        assert_eq!(again.sets_stale, [old]);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A file the decoder refuses was still reached on the disk: counted
    /// read, though it adds an error.
    #[test]
    fn a_file_the_decoder_refuses_is_counted_read() {
        let dir = scratch("read-refused");
        for name in ["a.tif", "b.tif", "c.tif"] {
            std::fs::write(dir.join(name), b"not a picture").unwrap();
        }
        let next = dir.join("next");
        std::fs::create_dir_all(&next).unwrap();
        std::fs::write(next.join("d.tif"), b"not a picture").unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        let mut read = Vec::new();
        lib.index_folder(&dir, &mut |p| read.push(p.read)).unwrap();
        assert_eq!(read, [0, 1, 2]);
        // Carried over: the last file of the folder before shows here.
        read.clear();
        lib.index_folder(&next, &mut |p| read.push(p.read)).unwrap();
        assert_eq!(read, [3]);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_folder_is_indexed_and_a_second_pass_reads_nothing() {
        let dir = scratch("index");
        let (r5, r6, _a7) = shoot(&dir);
        let mut lib = Library::open_in_memory().unwrap();
        let mut seen = Vec::new();
        let report = lib
            .index_folder(&dir, &mut |p| {
                seen.push((p.done, p.total, p.path.to_path_buf()))
            })
            .unwrap();
        assert_eq!(report.added, 3, "{report:?}");
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(seen.len(), 3);
        assert_eq!(seen[0].0, 0);
        assert_eq!(seen[2], (2, 3, canonical(&r6).unwrap()));
        assert_eq!(lib.len().unwrap(), 3);

        // The EXIF came through the probe.
        let e = lib.by_path(&r5).unwrap().expect("the R5's row");
        assert_eq!(e.exif.camera, "Canon EOS R5");
        assert_eq!(e.exif.lens.as_deref(), Some("RF35mm F1.4 L VCM"));
        assert_eq!(e.exif.iso, Some(100));
        assert_eq!(e.exif.focal, Some(35.0));
        assert_eq!(e.exif.aperture, Some(2.0));
        assert!((e.exif.shutter.unwrap() - 1.0 / 2500.0).abs() < 1e-9);
        assert_eq!(e.exif.taken.as_deref(), Some("2024-08-24 15:32:39"));
        assert_eq!(e.hash, hash::hash_file(&r5).unwrap());
        assert_eq!(e.size, std::fs::metadata(&r5).unwrap().len());
        // And the meta, from wherever the sidecar was.
        assert_eq!(e.meta.rating, 4);
        assert_eq!(e.meta.flag, Flag::Pick);
        assert_eq!(e.meta.keywords, ["Wedding", "Harbor"]);
        assert_eq!(
            e.sidecar,
            Some(canonical(&r5).unwrap().with_extension("tif.gcd"))
        );
        let e = lib.by_path(&r6).unwrap().unwrap();
        assert_eq!(e.meta.label, Label::Red);
        assert!(e.sidecar.unwrap().to_string_lossy().contains(".greycard"));

        // The filters, against the seeded rows.
        assert_eq!(names(&lib, ""), ["a7.tif", "r5.tif", "r6.tif"]);
        assert_eq!(names(&lib, "camera:R6"), ["r6.tif"]);
        assert_eq!(names(&lib, "make=canon"), ["r5.tif", "r6.tif"]);
        assert_eq!(names(&lib, "make!=canon"), ["a7.tif"]);
        assert_eq!(names(&lib, "lens:\"24-70\""), ["a7.tif"]);
        assert_eq!(names(&lib, "iso>=3200"), ["a7.tif", "r6.tif"]);
        assert_eq!(names(&lib, "iso>=3200 camera:sony"), ["a7.tif"]);
        assert_eq!(names(&lib, "focal:50mm"), ["r6.tif"]);
        assert_eq!(names(&lib, "focal<=35"), ["a7.tif", "r5.tif"]);
        assert_eq!(names(&lib, "focal>=24"), ["a7.tif", "r5.tif", "r6.tif"]);
        assert_eq!(names(&lib, "focal>24"), ["r5.tif", "r6.tif"]);
        assert_eq!(names(&lib, "aperture:f/1.8"), ["r6.tif"]);
        assert_eq!(names(&lib, "aperture<2.8"), ["r5.tif", "r6.tif"]);
        assert_eq!(names(&lib, "aperture<=2.8"), ["a7.tif", "r5.tif", "r6.tif"]);
        assert_eq!(names(&lib, "aperture>2"), ["a7.tif"]);
        assert_eq!(names(&lib, "aperture>=2"), ["a7.tif", "r5.tif"]);
        assert_eq!(names(&lib, "aperture:2.8"), ["a7.tif"]);
        assert_eq!(names(&lib, "aperture!=2.8"), ["r5.tif", "r6.tif"]);
        assert_eq!(names(&lib, "shutter:1/60"), ["r6.tif"]);
        assert_eq!(names(&lib, "shutter<1/1000"), ["r5.tif"]);
        assert_eq!(names(&lib, "date:2026-09"), ["a7.tif", "r6.tif"]);
        assert_eq!(names(&lib, "date:2026-09-21"), ["r6.tif"]);
        assert_eq!(names(&lib, "date<=2026-09-02"), ["a7.tif", "r5.tif"]);
        assert_eq!(names(&lib, "date>2024"), ["a7.tif", "r6.tif"]);
        assert_eq!(names(&lib, "date:2024"), ["r5.tif"]);
        assert_eq!(names(&lib, "rating>=3"), ["r5.tif"]);
        assert_eq!(names(&lib, "rating:0"), ["a7.tif"]);
        assert_eq!(names(&lib, "rating<=2 flag!=pick"), ["a7.tif", "r6.tif"]);
        assert_eq!(names(&lib, "flag:pick"), ["r5.tif"]);
        assert_eq!(names(&lib, "flag:none"), ["a7.tif", "r6.tif"]);
        assert_eq!(names(&lib, "label:red"), ["r6.tif"]);
        assert_eq!(names(&lib, "label!=none"), ["r6.tif"]);
        assert_eq!(names(&lib, "keyword:wedding"), ["r5.tif"]);
        assert_eq!(names(&lib, "keyword=harbor"), ["r5.tif"]);
        assert_eq!(names(&lib, "keyword=harb"), Vec::<String>::new());
        assert_eq!(names(&lib, "keyword!=wedding"), ["a7.tif", "r6.tif"]);
        assert_eq!(names(&lib, "harbor"), ["r5.tif"]);
        assert_eq!(names(&lib, "R6"), ["r6.tif"]);
        // Two words both have to land, in the name or a keyword.
        assert_eq!(names(&lib, "r 6"), ["r6.tif"]);
        assert_eq!(names(&lib, "r6 harbor"), Vec::<String>::new());
        assert_eq!(names(&lib, "r5 harbor"), ["r5.tif"]);
        assert_eq!(names(&lib, "name:.tif"), ["a7.tif", "r5.tif", "r6.tif"]);
        assert_eq!(
            names(
                &lib,
                &format!("folder=\"{}\"", canonical(&dir).unwrap().display())
            ),
            ["a7.tif", "r5.tif", "r6.tif"]
        );
        assert_eq!(lib.count(&Filter::parse("iso>=3200").unwrap()).unwrap(), 2);
        assert_eq!(lib.folders().unwrap(), vec![canonical(&dir).unwrap()]);

        // Again: nothing added, nothing read.
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(
            report,
            Report {
                unchanged: 3,
                ..Report::default()
            }
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The Keywords field's vocabulary: every spelling the library
    /// holds, each with how many files hold it, and a missing file's
    /// words gone with it. Spellings that differ in case are kept
    /// apart here; the window folds them.
    #[test]
    fn the_library_counts_its_keywords_for_the_keywords_field() {
        let dir = scratch("words");
        let (_r5, _r6, a7) = shoot(&dir);
        let mut s = Sidecar::default();
        s.meta
            .set_keywords(vec!["HARBOR".into(), "harvest".into(), "50%_off\\".into()]);
        s.save(&a7).unwrap();
        let gone = dir.join("gone.tif");
        write_frame(&gone, &R6, 9);
        let mut s = Sidecar::default();
        s.meta
            .set_keywords(vec!["Hartford".into(), "harvest".into()]);
        s.save(&gone).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let pairs = |want: &[(&str, usize)]| -> Vec<(String, usize)> {
            want.iter().map(|(w, n)| (w.to_string(), *n)).collect()
        };
        assert_eq!(
            lib.keyword_counts().unwrap(),
            pairs(&[
                ("50%_off\\", 1),
                ("HARBOR", 1),
                ("Harbor", 1),
                ("Hartford", 1),
                ("Wedding", 1),
                ("harvest", 2),
            ])
        );

        // The file gone from the disk: its words go with it.
        std::fs::remove_file(&gone).unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(
            lib.keyword_counts().unwrap(),
            pairs(&[
                ("50%_off\\", 1),
                ("HARBOR", 1),
                ("Harbor", 1),
                ("Wedding", 1),
                ("harvest", 1),
            ])
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A camera's JPEG and its raw name one body and one lens two ways
    /// (issue 225): each is one chip, a chip or a term in any spelling
    /// finds every frame of it, as a filter saved from an older index
    /// has it, and the rows keep what the files say.
    #[test]
    fn a_camera_or_a_lens_spelled_two_ways_is_one_chip() {
        use crate::filter::{Facet, Term};
        let dir = scratch("one-name");
        // As the EXIF has the names, and as the decoder does.
        let as_decoded =
            |of: &crate::fixture::Frame<'static>, make, model, lens| crate::fixture::Frame {
                make,
                model,
                lens,
                ..*of
            };
        write_frame(&dir.join("a.tif"), &A7, 1);
        let a7 = as_decoded(&A7, "Sony", "ILCE-7M4", "FE 24-70mm f/2.8 GM II");
        write_frame(&dir.join("b.tif"), &a7, 2);
        write_frame(&dir.join("c.tif"), &R6, 3);
        let r6 = as_decoded(&R6, "Canon", "EOS R6 Mark II", "RF 50mm F1.8 STM");
        write_frame(&dir.join("d.tif"), &r6, 4);
        // A lens the decoder's table lacks, twice one way and once
        // another.
        for (name, lens) in [
            ("e.tif", "Acme 35mm F2.0 X"),
            ("f.tif", "Acme 35mm F2.0 X"),
            ("g.tif", "ACME 35mm f/2 X"),
        ] {
            let r5 = as_decoded(&R5, "Canon", "Canon EOS R5", lens);
            write_frame(&dir.join(name), &r5, name.as_bytes()[0].into());
        }
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();

        let counts = |facet| -> Vec<(String, usize)> {
            lib.facet_counts(facet, None, &Filter::default())
                .unwrap()
                .into_iter()
                .map(|c| (c.label, c.count))
                .collect()
        };
        let pairs = |want: &[(&str, usize)]| -> Vec<(String, usize)> {
            want.iter().map(|(v, n)| (v.to_string(), *n)).collect()
        };
        assert_eq!(
            counts(Facet::Camera),
            pairs(&[
                ("Canon EOS R5", 3),
                ("Canon EOS R6 Mark II", 2),
                ("Sony ILCE-7M4", 2)
            ])
        );
        assert_eq!(
            counts(Facet::Lens),
            pairs(&[
                ("Acme 35mm F2.0 X", 3),
                ("FE 24-70mm F2.8 GM II", 2),
                ("RF 50mm F1.8 STM", 2)
            ])
        );
        for (facet, spelled, n) in [
            (Facet::Camera, "SONY ILCE-7M4", 2),
            (Facet::Camera, "Sony ILCE-7M4", 2),
            (Facet::Camera, "Canon EOS R6m2", 2),
            (Facet::Lens, "RF50mm F1.8 STM", 2),
            (Facet::Lens, "ACME 35mm f/2 X", 3),
        ] {
            let values = vec![spelled.to_string()];
            let on = Filter {
                terms: vec![Term::Facet {
                    facet,
                    values: values.clone(),
                }],
            };
            assert_eq!(lib.count(&on).unwrap(), n, "{spelled}");
            let out = Filter {
                terms: vec![Term::NotFacet { facet, values }],
            };
            assert_eq!(lib.count(&out).unwrap(), 7 - n, "not {spelled}");
        }
        for (typed, n) in [
            (r#"camera="SONY ILCE-7M4""#, 2),
            (r#"camera!="SONY ILCE-7M4""#, 5),
            (r#"camera="Canon EOS R6m2""#, 2),
            (r#"camera:"Mark II""#, 2),
            (r#"lens="RF50mm F1.8 STM""#, 2),
            (r#"lens:"RF 50mm""#, 2),
            // The file's own spelling is still found, where it has it.
            ("lens:RF50mm", 1),
            ("camera:R6m2", 1),
        ] {
            let filter = Filter::parse(typed).unwrap();
            assert_eq!(lib.count(&filter).unwrap(), n, "{typed}");
        }

        let kept = lib.by_path(&dir.join("a.tif")).unwrap().unwrap().exif;
        assert_eq!(
            (kept.make.as_str(), kept.camera.as_str()),
            ("SONY", "SONY ILCE-7M4")
        );
        let named = lib.named(Facet::Lens).unwrap();
        let rf = named.iter().find(|(n, _)| n == "RF 50mm F1.8 STM").unwrap();
        assert_eq!(rf.1, ["RF50mm F1.8 STM", "RF 50mm F1.8 STM"]);
    }

    /// The filter bar's chips: a facet's values counted with one
    /// `GROUP BY`, and a chip pressed matches exactly the files its
    /// count counted, whatever the facet.
    #[test]
    fn a_facet_counts_its_values_and_a_chip_matches_what_it_counted() {
        use crate::filter::{Facet, Term};
        let dir = scratch("facets");
        let (r5, r6, a7) = shoot(&dir);
        // A second R6 frame, its keyword in another case.
        let r6b = dir.join("r6b.tif");
        write_frame(&r6b, &R6, 40);
        let mut s = Sidecar::default();
        s.meta.set_keywords(vec!["HARBOR".into()]);
        s.save(&r6b).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let counts = |facet, within: Option<&[i64]>, filter: &Filter| -> Vec<(String, usize)> {
            lib.facet_counts(facet, within, filter)
                .unwrap()
                .into_iter()
                .map(|c| (c.value, c.count))
                .collect()
        };
        let pairs = |want: &[(&str, usize)]| -> Vec<(String, usize)> {
            want.iter().map(|(v, n)| (v.to_string(), *n)).collect()
        };
        let all = Filter::default();
        assert_eq!(
            counts(Facet::Camera, None, &all),
            pairs(&[
                ("Canon EOS R6 Mark II", 2),
                ("Canon EOS R5", 1),
                ("Sony ILCE-7M4", 1)
            ])
        );
        assert_eq!(
            counts(Facet::Lens, None, &all),
            pairs(&[
                ("RF 50mm F1.8 STM", 2),
                ("FE 24-70mm F2.8 GM II", 1),
                ("RF 35mm F1.4L VCM", 1)
            ])
        );
        // Numbers in their own order, not the text's: 100 before 3200.
        assert_eq!(
            counts(Facet::Iso, None, &all),
            pairs(&[("100", 1), ("3200", 1), ("6400", 2)])
        );
        assert_eq!(
            counts(Facet::Focal, None, &all),
            pairs(&[("24", 1), ("35", 1), ("50", 2)])
        );
        assert_eq!(
            counts(Facet::Date, None, &all),
            pairs(&[("2024-08-24", 1), ("2026-09-02", 1), ("2026-09-21", 2)])
        );
        // A keyword in two cases is one chip, counted once a file.
        assert_eq!(
            counts(Facet::Keyword, None, &all),
            pairs(&[("harbor", 2), ("wedding", 1)])
        );
        let words = lib.facet_counts(Facet::Keyword, None, &all).unwrap();
        assert_eq!(words[1].label, "Wedding", "the case it was written in");

        // Every chip of every facet, pressed alone, lists what it
        // counted: the match is the grouping's own expression.
        for facet in Facet::ALL {
            for chip in lib.facet_counts(facet, None, &all).unwrap() {
                let pressed = Filter {
                    terms: vec![Term::Facet {
                        facet,
                        values: vec![chip.value.clone()],
                    }],
                };
                assert_eq!(
                    lib.count(&pressed).unwrap(),
                    chip.count,
                    "{facet:?} {}",
                    chip.value
                );
            }
        }
        // Two chips of one facet are either, and none is everything.
        let either = Filter {
            terms: vec![Term::Facet {
                facet: Facet::Iso,
                values: vec!["100".into(), "3200".into()],
            }],
        };
        assert_eq!(lib.count(&either).unwrap(), 2);
        let none = Filter {
            terms: vec![Term::Facet {
                facet: Facet::Iso,
                values: Vec::new(),
            }],
        };
        assert_eq!(lib.count(&none).unwrap(), 4);
        // A chip held out lists every file it did not count, a file
        // with no value for the facet among them.
        for facet in Facet::ALL {
            for chip in lib.facet_counts(facet, None, &all).unwrap() {
                let held_out = Filter {
                    terms: vec![Term::NotFacet {
                        facet,
                        values: vec![chip.value.clone()],
                    }],
                };
                assert_eq!(
                    lib.count(&held_out).unwrap(),
                    4 - chip.count,
                    "{facet:?} {}",
                    chip.value
                );
            }
        }

        // The other tests narrow the count; `within` narrows the rows.
        assert_eq!(
            counts(Facet::Iso, None, &Filter::parse("camera:R6").unwrap()),
            pairs(&[("6400", 2)])
        );
        let ids = lib
            .ids_of(&[r5.clone(), r6.clone(), dir.join("not-there.tif")])
            .unwrap();
        assert!(ids[0].is_some() && ids[1].is_some());
        assert_eq!(ids[2], None, "no row, no id");
        let two: Vec<i64> = ids.iter().flatten().copied().collect();
        assert_eq!(
            counts(Facet::Camera, Some(&two), &all),
            pairs(&[("Canon EOS R5", 1), ("Canon EOS R6 Mark II", 1)])
        );
        assert_eq!(counts(Facet::Camera, Some(&[]), &all), pairs(&[]));
        let every: Vec<i64> = lib
            .ids_of(&[r5, r6, a7, r6b])
            .unwrap()
            .into_iter()
            .flatten()
            .collect();
        assert_eq!(every.len(), 4);
        let passing = lib
            .ids_passing(&every, &Filter::parse("camera:R6").unwrap())
            .unwrap();
        assert_eq!(passing.len(), 2);
        assert!(passing.contains(&every[1]) && passing.contains(&every[3]));
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The terms a sidecar and a path can answer are answered by
    /// them as the index answers them from the row, so the editor can
    /// ask its sidecars — fresher than a row still being written —
    /// and get the index's answer.
    #[test]
    fn a_meta_term_answers_from_the_sidecar_as_the_index_does() {
        let dir = scratch("onmeta");
        shoot(&dir);
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let entries = lib.query(&Filter::default()).unwrap();
        let folder = format!("folder:\"{}\"", canonical(&dir).unwrap().display());
        for text in [
            "rating>=3",
            "rating:0",
            "rating!=2",
            "rating<4",
            "rating>2",
            "rating<=2",
            "rating:0,3",
            "rating!=0,3",
            "flag:pick",
            "flag!=pick",
            "flag:none",
            "label:red",
            "label!=none",
            "keyword:wed",
            "keyword=harbor",
            "keyword=HARBOR",
            "keyword!=wedding",
            "harbor",
            "r6",
            "TIF",
            "name:r5",
            "name=a7.tif",
            "name!=a7.tif",
            "missing:no",
            "missing:yes",
        ] {
            let filter = Filter::parse(text).unwrap();
            let term = &filter.terms[0];
            assert!(term.is_meta(), "{text}");
            let got: Vec<String> = entries
                .iter()
                .filter(|e| term.on_meta(&e.path, &e.meta).unwrap())
                .map(Entry::name)
                .collect();
            assert_eq!(got, names(&lib, text), "{text}");
        }
        for text in [
            "camera:R6",
            "make=canon",
            "iso>=100",
            "lens:RF",
            "date:2026",
            "focal:50",
            "aperture:2",
            "shutter<1",
            // The folder as the index keys it, canonical: `/var` on
            // macOS is `/private/var` there, which a path in hand
            // need not say.
            &folder,
        ] {
            let filter = Filter::parse(text).unwrap();
            assert!(!filter.terms[0].is_meta(), "{text} is the index's");
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A keyword path's parent finds the frames under it, in the index
    /// and in a sidecar alike; a slash within a word is no parent, and
    /// the word as its chip shows it finds it.
    #[test]
    fn a_keywords_parent_finds_the_frames_under_it() {
        use crate::filter::{Facet, Term};
        let dir = scratch("keyword-parents");
        let (_, _, a7) = shoot(&dir);
        let mut s = Sidecar::default();
        s.meta.add_keyword("Places/Scotland/Skye");
        s.meta.add_keyword(r"AC\/DC");
        s.save(&a7).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let entries = lib.query(&Filter::default()).unwrap();
        let facet = |value: &str| Filter {
            terms: vec![Term::Facet {
                facet: Facet::Keyword,
                values: vec![value.into()],
            }],
        };
        for (text, want) in [
            ("keyword=places", &["a7.tif"][..]),
            ("keyword=PLACES/scotland", &["a7.tif"]),
            ("keyword=places/scotland/skye", &["a7.tif"]),
            ("keyword=scotland", &[]),
            ("keyword=plac", &[]),
            ("keyword=ac", &[]),
            // What the chip shows finds the word, and a path typed with
            // spaces finds the path.
            ("keyword=ac/dc", &["a7.tif"]),
            (r#"keyword="places / scotland""#, &["a7.tif"]),
            ("keyword!=places", &["r5.tif", "r6.tif"]),
        ] {
            let filter = Filter::parse(text).unwrap();
            assert_eq!(names(&lib, text), want, "{text}");
            let term = &filter.terms[0];
            let got: Vec<String> = entries
                .iter()
                .filter(|e| term.on_meta(&e.path, &e.meta).unwrap())
                .map(Entry::name)
                .collect();
            assert_eq!(got, want, "{text} on the sidecar");
        }
        for (value, want) in [
            ("Places", &["a7.tif"][..]),
            ("AC", &[]),
            ("Wedding", &["r5.tif"]),
        ] {
            let filter = facet(value);
            let got: Vec<String> = lib
                .query(&filter)
                .unwrap()
                .iter()
                .map(Entry::name)
                .collect();
            assert_eq!(got, want, "{value}");
            let term = &filter.terms[0];
            let on: Vec<String> = entries
                .iter()
                .filter(|e| term.on_meta(&e.path, &e.meta).unwrap())
                .map(Entry::name)
                .collect();
            assert_eq!(on, want, "{value} on the sidecar");
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Several values of a number field find the frames at any of
    /// them, and `!=` the frames at none.
    #[test]
    fn a_number_list_finds_the_frames_with_any_of_its_values() {
        let dir = scratch("number-lists");
        shoot(&dir);
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        for (text, want) in [
            ("focal:35,50", &["r5.tif", "r6.tif"][..]),
            ("focal!=35,50", &["a7.tif"]),
            ("iso:100,3200", &["a7.tif", "r5.tif"]),
            ("iso!=100,3200", &["r6.tif"]),
        ] {
            let mut got = names(&lib, text);
            got.sort();
            assert_eq!(got, want, "{text}");
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A file's kind is a facet and a term, both read from its name
    /// through the one function: the chips count raws and pictures
    /// by format, a chip lists what it counted, and `kind:` answered
    /// from a path in hand is the index's answer from the row.
    #[test]
    fn a_files_kind_is_counted_and_matched_by_one_reading_of_its_name() {
        use crate::filter::{Facet, Term};
        use crate::fixture::write_mosaic_dng;
        let dir = scratch("kinds");
        shoot(&dir);
        write_mosaic_dng(&dir.join("d1.dng"), "RGGB");
        write_mosaic_dng(&dir.join("d2.DNG"), "RGGB");
        for name in ["SHOT.JPG", "shot.jpeg", "flat.png"] {
            image::RgbImage::from_pixel(4, 3, image::Rgb([90, 120, 150]))
                .save(dir.join(name))
                .unwrap();
        }
        let mut lib = Library::open_in_memory().unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.added, 8, "{report:?}");
        let all = Filter::default();
        let counts = |filter: &Filter| -> Vec<(String, usize)> {
            lib.facet_counts(Facet::Kind, None, filter)
                .unwrap()
                .into_iter()
                .map(|c| (c.value, c.count))
                .collect()
        };
        let pairs = |want: &[(&str, usize)]| -> Vec<(String, usize)> {
            want.iter().map(|(v, n)| (v.to_string(), *n)).collect()
        };
        // Most held first, as the cameras are; two spellings of JPEG
        // and two cases of DNG are one chip each.
        assert_eq!(
            counts(&all),
            pairs(&[("tiff", 3), ("jpeg", 2), ("raw", 2), ("png", 1)])
        );
        // The other tests narrow it: only the R5 is rated.
        assert_eq!(
            counts(&Filter::parse("rating>=3").unwrap()),
            pairs(&[("tiff", 1)])
        );
        // A chip pressed lists what it counted, on the rows and on
        // the paths in hand, and so does the term typed for it.
        let entries = lib.query(&all).unwrap();
        for chip in lib.facet_counts(Facet::Kind, None, &all).unwrap() {
            let pressed = Filter {
                terms: vec![Term::Facet {
                    facet: Facet::Kind,
                    values: vec![chip.value.clone()],
                }],
            };
            assert_eq!(lib.count(&pressed).unwrap(), chip.count, "{}", chip.value);
            let term = &pressed.terms[0];
            assert!(term.is_meta());
            let in_hand = entries
                .iter()
                .filter(|e| term.on_meta(&e.path, &e.meta).unwrap())
                .count();
            assert_eq!(in_hand, chip.count, "{}", chip.value);
            let typed = Filter::parse(&format!("kind={}", chip.value)).unwrap();
            assert_eq!(lib.count(&typed).unwrap(), chip.count, "{}", chip.value);
        }
        let mut raws = names(&lib, "kind:raw");
        raws.sort();
        assert_eq!(raws, ["d1.dng", "d2.DNG"]);

        // The term on a path in hand agrees with the index's row.
        for text in [
            "kind:raw",
            "kind!=raw",
            "kind=jpeg",
            "kind:jpg",
            "kind!=tif",
            "kind:pngs",
            "kind:TIFF",
        ] {
            let filter = Filter::parse(text).unwrap();
            let term = &filter.terms[0];
            assert!(term.is_meta(), "{text}");
            let got: Vec<String> = entries
                .iter()
                .filter(|e| term.on_meta(&e.path, &e.meta).unwrap())
                .map(Entry::name)
                .collect();
            assert!(!got.is_empty(), "{text}");
            assert_eq!(got, names(&lib, text), "{text}");
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A camera's JPEG beside its raw is the raw's companion: both keep
    /// rows, and every listing and count leaves the JPEG out unless the
    /// JPEGs are listed apart, by the same rule the folder's paths are
    /// paired by in hand. A raw gone from the disk frees its JPEG.
    #[test]
    fn a_jpeg_beside_its_raw_is_left_out_of_listings_unless_apart() {
        use crate::filter::Facet;
        use crate::fixture::write_mosaic_dng;
        let dir = scratch("pairs");
        write_mosaic_dng(&dir.join("IMG_1.dng"), "RGGB");
        write_mosaic_dng(&dir.join("IMG_3.DNG"), "RGGB");
        // Not a raw the decoder reads, and a row all the same.
        std::fs::write(dir.join("IMG_3.CR3"), b"not a raw").unwrap();
        for name in ["IMG_1.JPG", "IMG_1.png", "IMG_2.JPG", "img_3.jpeg"] {
            image::RgbImage::from_pixel(4, 3, image::Rgb([90, 120, 150]))
                .save(dir.join(name))
                .unwrap();
        }
        let mut lib = Library::open_in_memory().unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.seen(), 7, "{report:?}");
        let kinds = |lib: &Library| -> Vec<(String, usize)> {
            lib.facet_counts(Facet::Kind, None, &Filter::default())
                .unwrap()
                .into_iter()
                .map(|c| (c.value, c.count))
                .collect()
        };
        let listed = |lib: &Library| -> Vec<String> {
            let mut got: Vec<String> = lib
                .paths_under(std::slice::from_ref(&dir.to_path_buf()))
                .unwrap()
                .iter()
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                .collect();
            got.sort();
            got
        };
        let frames = [
            "IMG_1.dng",
            "IMG_1.png",
            "IMG_2.JPG",
            "IMG_3.CR3",
            "IMG_3.DNG",
        ];
        assert_eq!(listed(&lib), frames);
        // The rule in SQL is the rule in hand.
        let mut on_disk: Vec<PathBuf> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        on_disk.sort();
        let mut by_hand: Vec<PathBuf> = crate::pairs::pair(on_disk, false).frames;
        by_hand.sort();
        let mut by_index: Vec<PathBuf> = lib
            .query(&Filter::default())
            .unwrap()
            .into_iter()
            .map(|e| e.path)
            .collect();
        by_index.sort();
        assert_eq!(by_index, by_hand);
        assert_eq!(lib.count(&Filter::default()).unwrap(), 5);
        assert_eq!(names(&lib, "kind:jpeg"), ["IMG_2.JPG"]);
        let one = |v: &str, n: usize| (v.to_string(), n);
        assert_eq!(kinds(&lib), [one("raw", 3), one("jpeg", 1), one("png", 1)]);
        assert_eq!(lib.count_under(&dir).unwrap(), 5);
        assert_eq!(lib.count_in_canonical(&dir).unwrap(), 5);
        assert_eq!(
            lib.rows_in_canonical(&dir, crate::Order::NAME)
                .unwrap()
                .len(),
            5
        );
        assert_eq!(
            lib.rows_under_canonical(std::slice::from_ref(&dir.to_path_buf()), crate::Order::NAME)
                .unwrap()
                .len(),
            5
        );
        assert_eq!(
            lib.folder_counts_under_canonical(&dir).unwrap(),
            [(dir.to_path_buf(), 5)]
        );
        // Each raw's companions, the camera's raw taking its JPEG over
        // the DNG of its name.
        assert_eq!(
            lib.companions_in(std::slice::from_ref(&dir.to_path_buf()))
                .unwrap(),
            [
                (dir.join("IMG_1.dng"), vec![dir.join("IMG_1.JPG")]),
                (dir.join("IMG_3.CR3"), vec![dir.join("img_3.jpeg")]),
            ]
        );
        // Rows asked about by id answer for themselves, companion or not.
        let ids: Vec<i64> = lib
            .ids_of(&[dir.join("IMG_1.JPG")])
            .unwrap()
            .into_iter()
            .flatten()
            .collect();
        assert_eq!(ids.len(), 1);
        assert_eq!(lib.ids_passing(&ids, &Filter::default()).unwrap().len(), 1);

        // Apart, every file is a frame.
        lib.set_jpegs_apart(true);
        assert_eq!(listed(&lib).len(), 7);
        assert_eq!(lib.count(&Filter::default()).unwrap(), 7);
        let mut jpegs = names(&lib, "kind:jpeg");
        jpegs.sort();
        assert_eq!(jpegs, ["IMG_1.JPG", "IMG_2.JPG", "img_3.jpeg"]);
        assert_eq!(kinds(&lib), [one("jpeg", 3), one("raw", 3), one("png", 1)]);
        assert_eq!(lib.count_in_canonical(&dir).unwrap(), 7);
        assert!(
            lib.companions_in(std::slice::from_ref(&dir.to_path_buf()))
                .unwrap()
                .is_empty()
        );

        // A raw gone from the disk leaves its JPEG a frame of its own.
        lib.set_jpegs_apart(false);
        std::fs::remove_file(dir.join("IMG_1.dng")).unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let mut jpegs = names(&lib, "kind:jpeg");
        jpegs.sort();
        assert_eq!(jpegs, ["IMG_1.JPG", "IMG_2.JPG"]);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// What the index keeps of each file: the frame its packet says it
    /// is an export of ours from, NULL for any other.
    fn made_from_of(lib: &Library) -> Vec<(String, Option<String>)> {
        lib.conn
            .prepare("SELECT name, nullif(made_from, '') FROM files ORDER BY name")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    /// Issue 469: exports of ours named as the camera's JPEG beside their
    /// raw (a JPEG, a TIFF, and a PNG, each marked by its packet) are
    /// frames of their own. The index keeps what each was made from, every
    /// listing and count shows it, no raw takes it, and the rule in hand
    /// says the same; the camera's JPEG beside the other raw still pairs.
    #[test]
    fn an_export_of_ours_beside_its_raw_is_a_frame_of_its_own() {
        use crate::fixture::write_mosaic_dng;
        use greycard_core::testing::exports;
        let dir = scratch("pairs-exports");
        write_mosaic_dng(&dir.join("IMG_1.dng"), "RGGB");
        write_mosaic_dng(&dir.join("IMG_2.dng"), "RGGB");
        exports::write_later(&dir.join("IMG_1.jpg"), &exports::marked_jpeg("IMG_1.dng"));
        exports::write_later(&dir.join("IMG_1.tif"), &exports::marked_tiff("IMG_1.dng"));
        exports::write_later(&dir.join("IMG_1.png"), &exports::marked_png("IMG_1.dng"));
        std::fs::write(dir.join("IMG_2.JPG"), exports::plain_jpeg()).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let ours = Some("IMG_1.dng".to_string());
        let row = |name: &str, made: &Option<String>| (name.to_string(), made.clone());
        assert_eq!(
            made_from_of(&lib),
            [
                row("IMG_1.dng", &None),
                row("IMG_1.jpg", &ours),
                row("IMG_1.png", &ours),
                row("IMG_1.tif", &ours),
                row("IMG_2.JPG", &None),
                row("IMG_2.dng", &None),
            ]
        );
        let frames = [
            "IMG_1.dng",
            "IMG_1.jpg",
            "IMG_1.png",
            "IMG_1.tif",
            "IMG_2.dng",
        ];
        let listed: Vec<String> = lib
            .rows_in_canonical(&dir, crate::Order::NAME)
            .unwrap()
            .iter()
            .map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(listed, frames);
        assert_eq!(lib.count_in_canonical(&dir).unwrap(), 5);
        assert_eq!(lib.count(&Filter::default()).unwrap(), 5);
        assert_eq!(
            lib.companions_in(std::slice::from_ref(&dir.to_path_buf()))
                .unwrap(),
            [(dir.join("IMG_2.dng"), vec![dir.join("IMG_2.JPG")])]
        );
        // The rule in SQL is the rule in hand.
        let mut on_disk: Vec<PathBuf> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        on_disk.sort();
        let by_hand: Vec<String> = crate::pairs::pair(on_disk, false)
            .frames
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(by_hand, frames);
        // Passed again, read for nothing, and kept.
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(made_from_of(&lib)[1], row("IMG_1.jpg", &ours));
        // Rated here, so with a `.gcd` of its own, then written over with
        // the camera's JPEG: no longer ours, and paired, whatever the
        // `.gcd` says.
        let mut rated = Sidecar::default();
        rated.meta.set_rating(3);
        rated.save(&dir.join("IMG_1.jpg")).unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(made_from_of(&lib)[1], row("IMG_1.jpg", &ours));
        std::fs::write(dir.join("IMG_1.jpg"), exports::plain_jpeg()).unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(made_from_of(&lib)[1], row("IMG_1.jpg", &None));
        assert_eq!(lib.count_in_canonical(&dir).unwrap(), 4);
    }

    /// A raw whose packet carries the mark (a DNG we wrote) is a raw:
    /// the index keeps no `made_from` for it, so nothing that keeps an
    /// export of ours from a pair or a burst takes it for one.
    #[test]
    fn a_raw_that_carries_our_mark_keeps_none() {
        use greycard_core::testing::exports;
        let dir = scratch("made-from-raw");
        exports::write_later(&dir.join("IMG_3.dng"), &exports::marked_tiff("IMG_3.CR3"));
        exports::write_later(&dir.join("IMG_3.tif"), &exports::marked_tiff("IMG_3.CR3"));
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(
            made_from_of(&lib),
            [
                ("IMG_3.dng".to_string(), None),
                ("IMG_3.tif".to_string(), Some("IMG_3.CR3".to_string())),
            ]
        );
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A library from before the mark (schema 36) comes up in place: the
    /// column added, and its pictures' words marked unread, so the next
    /// pass over the folder reads each picture's packet once, and the
    /// export beside its raw is a frame of its own from then on. Until
    /// that pass it is paired as it was.
    #[test]
    fn a_schema_36_library_reads_its_pictures_for_the_mark_once() {
        use crate::fixture::write_mosaic_dng;
        use greycard_core::kept::{reads_of, unwatch_reads_under, watch_reads_under};
        use greycard_core::testing::exports;
        let dir = scratch("made-from-step");
        let db = dir.join("library.sqlite");
        let shoot = dir.join("shoot");
        std::fs::create_dir_all(&shoot).unwrap();
        let (raw, export, tiff, camera) = (
            shoot.join("IMG_1.dng"),
            shoot.join("IMG_1.jpg"),
            shoot.join("IMG_1.tif"),
            shoot.join("IMG_2.jpg"),
        );
        write_mosaic_dng(&raw, "RGGB");
        Sidecar::default().save(&raw).unwrap();
        exports::write_later(&export, &exports::marked_jpeg("IMG_1.dng"));
        exports::write_later(&tiff, &exports::marked_tiff("IMG_1.dng"));
        std::fs::write(&camera, exports::plain_jpeg()).unwrap();
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot, &mut quiet()).unwrap();
            lib.conn
                .execute_batch(
                    "ALTER TABLE files DROP COLUMN made_from; \
                     ALTER TABLE files DROP COLUMN sidecar_size; ALTER TABLE files DROP COLUMN sidecar_unsure; PRAGMA user_version = 36;",
                )
                .unwrap();
        }
        let mut lib = Library::open(&db).unwrap();
        let version: i32 = lib
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, crate::SCHEMA_VERSION);
        assert!(made_from_of(&lib).iter().all(|(_, m)| m.is_none()));
        let unread: Vec<String> = lib
            .conn
            .prepare("SELECT name FROM files WHERE camera_words IS NULL ORDER BY name")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            unread,
            ["IMG_1.jpg", "IMG_1.tif"],
            "the pictures of a raw's stem; the raw's, and a picture with no raw beside it, left as they were"
        );
        assert_eq!(
            lib.count_in_canonical(&shoot).unwrap(),
            3,
            "paired as before"
        );
        watch_reads_under(&shoot, Duration::ZERO);
        lib.index_folder(&shoot, &mut quiet()).unwrap();
        let reads = || {
            [&export, &tiff, &camera, &raw]
                .into_iter()
                .map(|p| reads_of(p))
                .collect::<Vec<_>>()
        };
        let first = reads();
        lib.index_folder(&shoot, &mut quiet()).unwrap();
        let again = reads();
        unwatch_reads_under(&shoot);
        assert_eq!(
            first,
            [1, 1, 0, 0],
            "one head read a picture of the raw's stem, none of the rest"
        );
        assert_eq!(again, first, "read once");
        // The raw's `.gcd`, read by every pass to hash it, has its length
        // kept by the first pass after the step.
        let gcd = [Placement::Beside, Placement::Folder]
            .into_iter()
            .map(|p| Sidecar::path_in(&raw, p))
            .find(|p| p.exists())
            .unwrap();
        let kept: Option<i64> = lib
            .conn
            .query_row(
                "SELECT sidecar_size FROM files WHERE name = 'IMG_1.dng'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(kept, Some(std::fs::metadata(&gcd).unwrap().len() as i64));
        let ours = Some("IMG_1.dng".to_string());
        assert_eq!(
            made_from_of(&lib),
            [
                ("IMG_1.dng".to_string(), None),
                ("IMG_1.jpg".to_string(), ours.clone()),
                ("IMG_1.tif".to_string(), ours),
                ("IMG_2.jpg".to_string(), None),
            ]
        );
        assert_eq!(lib.count_in_canonical(&shoot).unwrap(), 4);
    }

    /// A library from before the GPS (schema 35) walks both steps in
    /// one open: the GPS columns and the mark's added, every row's EXIF
    /// marked unread, and the pictures of a raw's stem marked for their
    /// packet, so one pass learns the mark.
    #[test]
    fn a_schema_35_library_walks_both_steps_to_the_mark() {
        use crate::fixture::write_mosaic_dng;
        use greycard_core::testing::exports;
        let dir = scratch("made-from-two-steps");
        let db = dir.join("library.sqlite");
        let shoot = dir.join("shoot");
        std::fs::create_dir_all(&shoot).unwrap();
        let raw = shoot.join("IMG_1.dng");
        write_mosaic_dng(&raw, "RGGB");
        exports::write_later(&shoot.join("IMG_1.jpg"), &exports::marked_jpeg("IMG_1.dng"));
        std::fs::write(shoot.join("IMG_2.jpg"), exports::plain_jpeg()).unwrap();
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot, &mut quiet()).unwrap();
            lib.conn
                .execute_batch(&format!(
                    "{DROP_POSITION} ALTER TABLE files DROP COLUMN made_from; \
                     ALTER TABLE files DROP COLUMN sidecar_size; \
                     ALTER TABLE files DROP COLUMN sidecar_unsure; \
                     ALTER TABLE files DROP COLUMN gps_lat; ALTER TABLE files DROP COLUMN gps_lon; \
                     ALTER TABLE files DROP COLUMN gps_alt; PRAGMA user_version = 35;"
                ))
                .unwrap();
        }
        let mut lib = Library::open(&db).unwrap();
        let version: i32 = lib
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, crate::SCHEMA_VERSION);
        let column = |name: &str| -> bool {
            lib.conn
                .query_row(
                    "SELECT EXISTS (SELECT 1 FROM pragma_table_info('files') WHERE name = ?)",
                    [name],
                    |r| r.get(0),
                )
                .unwrap()
        };
        for name in [
            "gps_lat",
            "gps_lon",
            "gps_alt",
            "made_from",
            "sidecar_size",
            "sidecar_unsure",
        ] {
            assert!(column(name), "{name} added");
        }
        let exif_unread: i64 = lib
            .conn
            .query_row(
                "SELECT COUNT(*) FROM files WHERE exif_unread = 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(exif_unread, 3, "the GPS step marks every row's EXIF");
        let unread: Vec<String> = lib
            .conn
            .prepare("SELECT name FROM files WHERE camera_words IS NULL ORDER BY name")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(unread, ["IMG_1.jpg"], "the mark's step, after the GPS's");
        lib.index_folder(&shoot, &mut quiet()).unwrap();
        assert_eq!(
            made_from_of(&lib),
            [
                ("IMG_1.dng".to_string(), None),
                ("IMG_1.jpg".to_string(), Some("IMG_1.dng".to_string())),
                ("IMG_2.jpg".to_string(), None),
            ]
        );
        assert_eq!(lib.count_in_canonical(&shoot).unwrap(), 3);
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Issue 469: an export of ours alone in its folder under schema 36
    /// keeps its words read through the step, its mark never looked for
    /// (NULL): the index vouches for nothing of it ([`crate::Mark`]).
    /// A raw of its stem come beside it later has the first pass that
    /// finds the raw read the export's head once, so the listing keeps
    /// it a frame of its own and no companion; the camera's JPEG beside
    /// another raw come with it is read the same once, and folded.
    #[test]
    fn a_raw_come_beside_an_export_from_before_the_step_leaves_it_a_frame() {
        use crate::fixture::write_mosaic_dng;
        use greycard_core::kept::{reads_of, unwatch_reads_under, watch_reads_under};
        use greycard_core::testing::exports;
        let dir = scratch("made-from-later");
        let db = dir.join("library.sqlite");
        let shoot = dir.join("shoot");
        std::fs::create_dir_all(&shoot).unwrap();
        let (export, camera, raw, other) = (
            shoot.join("IMG_1.jpg"),
            shoot.join("IMG_2.jpg"),
            shoot.join("IMG_1.dng"),
            shoot.join("IMG_2.dng"),
        );
        exports::write_later(&export, &exports::marked_jpeg("IMG_1.dng"));
        exports::write_later(&camera, &exports::plain_jpeg());
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot, &mut quiet()).unwrap();
            lib.conn
                .execute_batch(
                    "ALTER TABLE files DROP COLUMN made_from; \
                     ALTER TABLE files DROP COLUMN sidecar_size; ALTER TABLE files DROP COLUMN sidecar_unsure; PRAGMA user_version = 36;",
                )
                .unwrap();
        }
        let mut lib = Library::open(&db).unwrap();
        let folder = crate::key_folder(&shoot);
        let marks = lib.marks_in(std::slice::from_ref(&folder)).unwrap();
        let mark = &marks[&folder.join("IMG_1.jpg")];
        assert!(!mark.read, "a mark never looked for vouches for nothing");
        let words: Option<String> = lib
            .conn
            .query_row(
                "SELECT camera_words FROM files WHERE name = 'IMG_1.jpg'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(words.is_some(), "the step left its words read");
        write_mosaic_dng(&raw, "RGGB");
        write_mosaic_dng(&other, "RGGB");
        watch_reads_under(&shoot, Duration::ZERO);
        lib.index_folder(&shoot, &mut quiet()).unwrap();
        let first = (reads_of(&export), reads_of(&camera));
        lib.index_folder(&shoot, &mut quiet()).unwrap();
        let again = (reads_of(&export), reads_of(&camera));
        unwatch_reads_under(&shoot);
        assert_eq!(first, (1, 1), "each picture a raw came beside, once");
        assert_eq!(again, first);
        let marks = lib.marks_in(std::slice::from_ref(&folder)).unwrap();
        let mark = &marks[&folder.join("IMG_1.jpg")];
        assert!(mark.read);
        assert_eq!(mark.made_from.as_deref(), Some("IMG_1.dng"));
        assert_eq!(
            lib.count_in_canonical(&shoot).unwrap(),
            3,
            "two raws and the export; the camera's JPEG folded"
        );
        let companions = lib.companions_in(std::slice::from_ref(&folder)).unwrap();
        assert!(
            companions
                .iter()
                .flat_map(|(_, c)| c)
                .all(|c| c.file_name().unwrap() != "IMG_1.jpg"),
            "{companions:?}"
        );
    }

    /// An Olympus or OM System High Res Shot: the merge as `.ORF`, one
    /// of its frames as `.ORI`. Two raw rows, each with its own hash
    /// and sidecar; the camera's JPEG is the ORF's; and the one gone
    /// is forgotten alone.
    #[test]
    fn a_high_res_shot_and_its_single_frame_are_two_frames() {
        let dir = scratch("ori");
        let (orf, ori, jpg) = (dir.join("P1.ORF"), dir.join("P1.ORI"), dir.join("P1.JPG"));
        // Not raws the decoder reads, and rows all the same.
        std::fs::write(&orf, b"the merge").unwrap();
        std::fs::write(&ori, b"one frame").unwrap();
        image::RgbImage::from_pixel(4, 3, image::Rgb([90, 120, 150]))
            .save(&jpg)
            .unwrap();
        for (raw, rating) in [(&orf, 5), (&ori, 2)] {
            let mut s = Sidecar::default();
            s.meta.rating = rating;
            s.save(raw).unwrap();
        }
        assert_ne!(Sidecar::path_for(&orf), Sidecar::path_for(&ori));
        let mut lib = Library::open_in_memory().unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.seen(), 3, "{report:?}");
        let sorted = |mut v: Vec<String>| {
            v.sort();
            v
        };
        assert_eq!(sorted(names(&lib, "kind:raw")), ["P1.ORF", "P1.ORI"]);
        assert_eq!(sorted(names(&lib, "")), ["P1.ORF", "P1.ORI"]);
        assert_eq!(
            lib.companions_in(std::slice::from_ref(&dir.to_path_buf()))
                .unwrap(),
            [(orf.clone(), vec![jpg.clone()])]
        );
        let (a, b) = (
            lib.by_path(&orf).unwrap().unwrap(),
            lib.by_path(&ori).unwrap().unwrap(),
        );
        assert_ne!(a.hash, b.hash);
        assert_eq!((a.meta.rating, b.meta.rating), (5, 2));

        std::fs::remove_file(&ori).unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.missing, 1, "{report:?}");
        assert_eq!(lib.prune_missing().unwrap(), 1);
        assert_eq!(names(&lib, "kind:raw"), ["P1.ORF"]);
        assert_eq!(lib.by_path(&orf).unwrap().unwrap().meta.rating, 5);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A Pentax `.PEF` is indexed as a raw, with its camera's JPEG
    /// beside it as its companion and not a row of its own.
    #[test]
    fn a_pef_is_indexed_as_a_raw_with_its_jpeg() {
        let dir = scratch("pef");
        let (pef, jpg) = (dir.join("IMGP0001.PEF"), dir.join("IMGP0001.JPG"));
        // Not a raw the decoder reads, and a row all the same.
        std::fs::write(&pef, b"a pentax raw").unwrap();
        image::RgbImage::from_pixel(4, 3, image::Rgb([90, 120, 150]))
            .save(&jpg)
            .unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.seen(), 2, "{report:?}");
        assert_eq!(names(&lib, "kind:raw"), ["IMGP0001.PEF"]);
        assert_eq!(names(&lib, ""), ["IMGP0001.PEF"]);
        assert_eq!(
            lib.companions_in(std::slice::from_ref(&dir.to_path_buf()))
                .unwrap(),
            [(pef.clone(), vec![jpg.clone()])]
        );
        assert!(lib.by_path(&pef).unwrap().is_some());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A Hasselblad `.3FR` is indexed as a raw, with its camera's JPEG
    /// beside it as its companion and not a row of its own.
    #[test]
    fn a_3fr_is_indexed_as_a_raw_with_its_jpeg() {
        let dir = scratch("3fr");
        let (raw, jpg) = (dir.join("B0001234.3FR"), dir.join("B0001234.JPG"));
        // Not a raw the decoder reads, and a row all the same.
        std::fs::write(&raw, b"a hasselblad raw").unwrap();
        image::RgbImage::from_pixel(4, 3, image::Rgb([90, 120, 150]))
            .save(&jpg)
            .unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.seen(), 2, "{report:?}");
        assert_eq!(names(&lib, "kind:raw"), ["B0001234.3FR"]);
        assert_eq!(names(&lib, ""), ["B0001234.3FR"]);
        assert_eq!(
            lib.companions_in(std::slice::from_ref(&dir.to_path_buf()))
                .unwrap(),
            [(raw.clone(), vec![jpg.clone()])]
        );
        assert!(lib.by_path(&raw).unwrap().is_some());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A Canon `.CRW` is indexed as a raw, with a JPEG of its stem as
    /// its companion; the camera's `.THM` beside it is no row at all.
    #[test]
    fn a_crw_is_indexed_as_a_raw_with_its_jpeg() {
        let dir = scratch("crw");
        let (raw, jpg) = (dir.join("CRW_0099.CRW"), dir.join("CRW_0099.JPG"));
        // Not a raw the decoder reads, and a row all the same.
        std::fs::write(&raw, b"a canon raw").unwrap();
        std::fs::write(dir.join("CRW_0099.THM"), b"a camera thumbnail").unwrap();
        image::RgbImage::from_pixel(4, 3, image::Rgb([90, 120, 150]))
            .save(&jpg)
            .unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.seen(), 2, "{report:?}");
        assert_eq!(names(&lib, "kind:raw"), ["CRW_0099.CRW"]);
        assert_eq!(names(&lib, ""), ["CRW_0099.CRW"]);
        assert_eq!(
            lib.companions_in(std::slice::from_ref(&dir.to_path_buf()))
                .unwrap(),
            [(raw.clone(), vec![jpg.clone()])]
        );
        assert!(lib.by_path(&raw).unwrap().is_some());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The index keeps each file's kind of mosaic, read on the same
    /// decoder as its EXIF: a Bayer DNG, an X-Trans DNG, a picture;
    /// and a row from before the column (schema 10) gets it on the next
    /// pass without its file being read again for anything else.
    #[test]
    fn the_index_keeps_each_files_mosaic() {
        use crate::fixture::write_mosaic_dng;
        use greycard_core::raw::Mosaic;
        let dir = scratch("mosaic");
        let (bayer, xtrans, picture) = (
            dir.join("bayer.dng"),
            dir.join("xtrans.dng"),
            dir.join("r5.tif"),
        );
        write_mosaic_dng(&bayer, "RGGB");
        write_mosaic_dng(&xtrans, "GGRGGBGGBGGRBRGRBGGGBGGRGGRGGBRBGBRG");
        write_frame(&picture, &R5, 1);
        let mut lib = Library::open_in_memory().unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.added, 3, "{report:?}");
        let mosaic = |lib: &Library, p: &Path| lib.mosaic(p).unwrap();
        assert_eq!(
            mosaic(&lib, &bayer),
            Some(FileMosaic::Mosaic(Mosaic::Bayer))
        );
        assert_eq!(
            mosaic(&lib, &xtrans),
            Some(FileMosaic::Mosaic(Mosaic::XTrans))
        );
        assert_eq!(mosaic(&lib, &picture), Some(FileMosaic::NotMosaic));
        assert_eq!(mosaic(&lib, &dir.join("absent.RAF")), None);
        // A row from before the column: unread, and filled by the next
        // pass, which otherwise finds nothing changed.
        lib.conn
            .execute("UPDATE files SET mosaic = NULL", [])
            .unwrap();
        assert_eq!(mosaic(&lib, &xtrans), None);
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!((report.added, report.changed), (0, 0), "{report:?}");
        assert_eq!(
            mosaic(&lib, &xtrans),
            Some(FileMosaic::Mosaic(Mosaic::XTrans))
        );
        assert_eq!(
            mosaic(&lib, &bayer),
            Some(FileMosaic::Mosaic(Mosaic::Bayer))
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The pass reads each raw in its turn: its EXIF and mosaic, the
    /// mosaic a row from before the column is owed, and the camera's
    /// orientation an XMP's turn is measured from.
    #[test]
    fn a_pass_reads_each_raw_in_its_turn() {
        use crate::fixture::write_mosaic_dng;
        use greycard_core::raw::Mosaic;
        let dir = scratch("unmapped");
        let (turned, plain) = (dir.join("turned.dng"), dir.join("plain.DNG"));
        write_mosaic_dng(&turned, "RGGB");
        write_mosaic_dng(&plain, "GGRGGBGGBGGRBRGRBGGGBGGRGGRGGBRBGBRG");
        let xmp = greycard_edit_io::xmp::fresh(&Meta::default(), None).replace(
            "<rdf:Description rdf:about=\"\"",
            "<rdf:Description rdf:about=\"\" \
             xmlns:tiff=\"http://ns.adobe.com/tiff/1.0/\" tiff:Orientation=\"6\"",
        );
        std::fs::write(greycard_edit_io::xmp::short_path(&turned), xmp).unwrap();
        // A sidecar whose mask waits on the frame's shape (§724): the
        // summary asks the frame's header for it, unmapped too.
        let mut waiting = Sidecar::default();
        let mut placed = greycard_edit::Edit::default();
        placed
            .retouch
            .patches
            .push(greycard_edit::retouch::Patch::default());
        waiting.record(placed);
        assert!(waiting.turn_by(1, Some(1.5)).is_some());
        let mut file: serde_json::Value = serde_json::from_str(&waiting.to_json()).unwrap();
        file.as_object_mut().unwrap().remove("shape");
        std::fs::write(Sidecar::path_for(&plain), file.to_string()).unwrap();
        greycard_core::decode::watch_direct_reads_under(&dir);
        let mut lib = Library::open_in_memory().unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.added, 2, "{report:?}");
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        let row = |p: &Path| lib.by_path(p).unwrap().unwrap();
        assert_eq!(row(&plain).exif.make, "Synthetic");
        assert_ne!(row(&turned).turns, 0, "the XMP's turn, on the camera's tag");
        assert_eq!(
            lib.mosaic(&plain).unwrap(),
            Some(FileMosaic::Mosaic(Mosaic::XTrans))
        );
        // A row from before the column: its mosaic read alone.
        lib.conn
            .execute("UPDATE files SET mosaic = NULL", [])
            .unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(
            lib.mosaic(&turned).unwrap(),
            Some(FileMosaic::Mosaic(Mosaic::Bayer))
        );
        assert_eq!(
            greycard_core::decode::direct_reads_under(&dir),
            0,
            "raws read out of turn"
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Two bodies at one event, the second's clock five minutes slow,
    /// one of its frames shot just after midnight by the first's clock.
    /// Returned with the four frames: the first body's two, the second
    /// body's two.
    fn two_bodies(dir: &Path) -> [PathBuf; 4] {
        use crate::fixture::Frame;
        let at = |frame: &Frame<'static>, taken: &'static str| Frame { taken, ..*frame };
        let frames = [
            (dir.join("a1.tif"), at(&R5, "2026:09:19 23:57:00")),
            (dir.join("a2.tif"), at(&R5, "2026:09:20 00:04:00")),
            (dir.join("b1.tif"), at(&R6, "2026:09:19 23:56:00")),
            (dir.join("b2.tif"), at(&R6, "2026:09:20 00:00:00")),
        ];
        for (i, (path, frame)) in frames.iter().enumerate() {
            write_frame(path, frame, i as u16 + 1);
        }
        frames.map(|(path, _)| path)
    }

    /// The second body's frames given a shift in their sidecars' meta.
    fn shift_by(paths: &[PathBuf], seconds: i64) {
        for path in paths {
            let mut s = Sidecar::default();
            s.meta.set_time_shift(seconds);
            s.save(path).unwrap();
        }
    }

    /// A shift kept in a sidecar's meta is the frame's time for the
    /// index: a list by capture time interleaves the two bodies, the
    /// date filter and the Day chips go by it, and the EXIF's own
    /// time is kept beside it. Taken off, the frames go back.
    #[test]
    fn a_shift_in_the_sidecar_moves_the_frame_for_the_sort_and_the_days() {
        let dir = scratch("shift");
        let [a1, _, b1, b2] = two_bodies(&dir);
        let mut lib = Library::open_in_memory().unwrap();
        let order = |lib: &Library| -> Vec<String> {
            lib.rows_under_canonical(
                std::slice::from_ref(&dir.to_path_buf()),
                crate::Order::TAKEN,
            )
            .unwrap()
            .iter()
            .map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
        };
        let days = |lib: &Library| -> Vec<(String, usize)> {
            lib.facet_counts(crate::Facet::Date, None, &Filter::parse("").unwrap())
                .unwrap()
                .into_iter()
                .map(|c| (c.value, c.count))
                .collect()
        };
        let day = |d: &str| d.to_string();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        // By the clocks as they were set: the slow body's frames early.
        assert_eq!(order(&lib), ["b1.tif", "a1.tif", "b2.tif", "a2.tif"]);
        assert_eq!(days(&lib), [(day("2026-09-19"), 2), (day("2026-09-20"), 2)]);

        shift_by(&[b1.clone(), b2.clone()], 300);
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.meta_refreshed, 2, "{report:?}");
        assert_eq!(order(&lib), ["a1.tif", "b1.tif", "a2.tif", "b2.tif"]);
        // b1 crossed midnight: the 20th has three frames now.
        assert_eq!(days(&lib), [(day("2026-09-19"), 1), (day("2026-09-20"), 3)]);
        let mut on_20th = names(&lib, "date:2026-09-20");
        on_20th.sort();
        assert_eq!(on_20th, ["a2.tif", "b1.tif", "b2.tif"]);
        // The row's time is the shifted one; the EXIF's is kept.
        let e = lib.by_path(&b1).unwrap().unwrap();
        assert_eq!(e.exif.taken.as_deref(), Some("2026-09-19 23:56:00"));
        assert_eq!(e.taken_at.as_deref(), Some("2026-09-20 00:01:00"));
        assert_eq!(e.meta.time_shift, 300);
        // A collection's reference, shown from its hash, sorts by the
        // same time.
        let by_hash = lib.rows_by_hash(&e.hash).unwrap();
        assert_eq!(by_hash[0].taken.as_deref(), Some("2026-09-20 00:01:00"));
        let rows = lib
            .rows_under_canonical(
                std::slice::from_ref(&dir.to_path_buf()),
                crate::Order::TAKEN,
            )
            .unwrap();
        let (_, row) = rows.iter().find(|(p, _)| p.ends_with("b1.tif")).unwrap();
        assert_eq!(row.taken.as_deref(), Some("2026-09-20 00:01:00"));
        assert_eq!(row.meta.time_shift, 300);
        // A frame with no shift reads its EXIF's time as it is.
        let e = lib.by_path(&a1).unwrap().unwrap();
        assert_eq!(e.taken_at, e.exif.taken);
        // The Rust order over the rows agrees with the SQL's.
        let mut keys: Vec<_> = rows.iter().map(|(p, r)| r.sort_key(p)).collect();
        keys.reverse();
        keys.sort_by(|a, b| crate::Order::TAKEN.compare(a, b));
        let by_rust: Vec<&Path> = keys.iter().map(|k| k.path).collect();
        let by_sql: Vec<&Path> = rows.iter().map(|(p, _)| p.as_path()).collect();
        assert_eq!(by_rust, by_sql);

        // Taken off: back to the clocks as they were set.
        shift_by(&[b1, b2], 0);
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(order(&lib), ["b1.tif", "a1.tif", "b2.tif", "a2.tif"]);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A checker of `contrast` either side of mid grey, `w` by `h`.
    fn checker(path: &Path, contrast: u16) {
        let (w, h) = (64u32, 48u32);
        let data: Vec<u16> = (0..w * h * 3)
            .map(|k| {
                let (x, y) = ((k / 3) % w, (k / 3) / w);
                if (x + y) % 2 == 0 {
                    30000 + contrast
                } else {
                    30000 - contrast
                }
            })
            .collect();
        crate::fixture::write_frame_of(path, &crate::fixture::R5, w, h, &data);
    }

    /// Score what the passes left NULL, every frame at once.
    fn score_all(lib: &mut Library) -> Report {
        crate::score::score(lib, 2, &|| false, &mut |_| {}).unwrap()
    }

    /// The `focus` column itself, NULL included.
    fn focus_column(lib: &Library, p: &Path) -> Option<f64> {
        lib.conn
            .query_row(
                "SELECT focus FROM files WHERE path = ?",
                params![path_bytes(p)],
                |r| r.get(0),
            )
            .unwrap()
    }

    /// A pass writes its rows unscored and reads no preview; the scorer
    /// after it scores each from its preview, and a raw with none is
    /// read once and left unscored. A schema 13 library comes up with
    /// the column NULL, the next pass reads nothing for it, and the
    /// scorer scores those rows.
    #[test]
    fn each_frame_is_scored_after_its_pass_and_a_schema_13_library_too() {
        let dir = scratch("focus");
        let db = dir.join("library.sqlite");
        let shoot = dir.join("shoot");
        std::fs::create_dir_all(&shoot).unwrap();
        let (hard, soft) = (shoot.join("hard.tif"), shoot.join("soft.tif"));
        checker(&hard, 24000);
        checker(&soft, 3000);
        let bare = shoot.join("bare.dng");
        crate::fixture::write_mosaic_dng(&bare, "RGGB");
        let focus = |lib: &Library, p: &Path| lib.by_path(p).unwrap().unwrap().exif.focus;
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot, &mut quiet()).unwrap();
            assert_eq!(focus_column(&lib, &hard), None, "the pass scores nothing");
            assert_eq!(score_all(&mut lib).scored, 3);
            let (a, b) = (focus(&lib, &hard).unwrap(), focus(&lib, &soft).unwrap());
            assert!(a > b && (0.0..=1.0).contains(&a), "{a} against {b}");
            assert_eq!(focus(&lib, &bare), None, "no preview");
            assert!(focus_column(&lib, &bare).is_some_and(|v| v < 0.0));
            lib.index_folder(&shoot, &mut quiet()).unwrap();
            assert_eq!(
                score_all(&mut lib).scored,
                0,
                "the bare raw is not read again"
            );
            // A file changed is scored again.
            checker(&soft, 2000);
            let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
            std::fs::File::options()
                .write(true)
                .open(&soft)
                .unwrap()
                .set_modified(later)
                .unwrap();
            lib.index_folder(&shoot, &mut quiet()).unwrap();
            assert_eq!(focus(&lib, &soft), None);
            assert_eq!(score_all(&mut lib).scored, 1);
            lib.conn
                .execute_batch("ALTER TABLE files DROP COLUMN focus; PRAGMA user_version = 13;")
                .unwrap();
        }
        let mut lib = Library::open(&db).unwrap();
        let version: i32 = lib
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, crate::SCHEMA_VERSION);
        assert_eq!(focus(&lib, &hard), None, "not scored yet");
        let report = lib.index_folder(&shoot, &mut quiet()).unwrap();
        assert_eq!(report.unchanged, 3, "nothing read");
        assert_eq!(score_all(&mut lib).scored, 3);
        assert!(focus(&lib, &hard).unwrap() > focus(&lib, &soft).unwrap());
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// An ORF indexed before the style reader read Olympus's maker note
    /// has its tags read and no maker; a schema 14 library marks it
    /// unread, so the next pass over its folder reads its tags, and
    /// leaves every other row alone.
    #[test]
    fn a_schema_14_library_marks_its_orfs_unread() {
        let dir = scratch("migrate-14");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let (r5, r6, a7) = shoot(&shoot_dir);
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
            // As a schema 14 build left them, named as raws: an ORF of
            // each Make with no maker, and a Canon raw.
            for (path, name, make) in [
                (&r5, "a.ORF", "OM Digital Solutions"),
                (&r6, "b.ORF", "OLYMPUS IMAGING CORP."),
                (&a7, "c.CR3", "Canon"),
            ] {
                lib.conn
                    .execute(
                        "UPDATE files SET name = ?, make = ?, maker = NULL, style_read = 1 \
                         WHERE path = ?",
                        params![name, make, path_bytes(path)],
                    )
                    .unwrap();
            }
            lib.conn.execute_batch("PRAGMA user_version = 14;").unwrap();
        }
        let lib = Library::open(&db).unwrap();
        let version: i32 = lib
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, crate::SCHEMA_VERSION);
        assert_eq!(lib.styles_unread(None).unwrap(), 2);
        let unread: Vec<String> = lib
            .conn
            .prepare("SELECT name FROM files WHERE style_read = 0 ORDER BY name")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(unread, ["a.ORF", "b.ORF"]);
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A 3FR indexed before the style reader read Hasselblad's has its
    /// tags read and no maker; a schema 18 library marks it unread, so
    /// the next pass over its folder reads its tags, and leaves every
    /// other row alone.
    #[test]
    fn a_schema_18_library_marks_its_hasselblad_rows_unread() {
        let dir = scratch("migrate-18");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let (r5, r6, a7) = shoot(&shoot_dir);
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
            // As a schema 18 build left them: a 3FR with no maker, one
            // with a maker (read since), and a Sony-made Hasselblad ARW.
            for (path, name, make, maker) in [
                (&r5, "a.3FR", "Hasselblad", None),
                (&r6, "b.3FR", "Hasselblad", Some("Hasselblad")),
                (&a7, "c.ARW", "Hasselblad", None),
            ] {
                lib.conn
                    .execute(
                        "UPDATE files SET name = ?, make = ?, maker = ?, style_read = 1 \
                         WHERE path = ?",
                        params![name, make, maker, path_bytes(path)],
                    )
                    .unwrap();
            }
            lib.conn.execute_batch("PRAGMA user_version = 18;").unwrap();
        }
        let lib = Library::open(&db).unwrap();
        let version: i32 = lib
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, crate::SCHEMA_VERSION);
        let unread: Vec<String> = lib
            .conn
            .prepare("SELECT name FROM files WHERE style_read = 0 ORDER BY name")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(unread, ["a.3FR"]);
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A schema 21 library's RAF rows gain the lift their capture gives
    /// a new edit on the next pass, from the file's head, one read
    /// each and never again; its other rows are marked read by the step
    /// and not opened for it. A listing of the folder from the index
    /// then gives each frame's start its row's lift and opens no raw.
    #[test]
    fn a_schema_21_librarys_raf_rows_gain_their_lift_once_and_a_listing_reads_none() {
        use greycard_core::testing::raf::raf_head;
        let dir = scratch("migrate-21");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let dr400 = shoot_dir.join("DSCF0400.RAF");
        std::fs::write(&dr400, raf_head(Some(1), Some(400), None)).unwrap();
        let dr100 = shoot_dir.join("DSCF0100.raf");
        std::fs::write(&dr100, raf_head(Some(1), Some(100), None)).unwrap();
        let tif = shoot_dir.join("other.tif");
        image::RgbImage::new(2, 2).save(&tif).unwrap();
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
            // As a schema 21 build left them: neither column.
            lib.conn
                .execute_batch(&format!(
                    "{DROP_POSITION} ALTER TABLE files DROP COLUMN exif_unread; \
                     ALTER TABLE files DROP COLUMN style_failed; \
                     ALTER TABLE files DROP COLUMN camera_stars; ALTER TABLE files DROP COLUMN lift; \
                     ALTER TABLE files DROP COLUMN own_render; \
                     ALTER TABLE files DROP COLUMN camera_words; \
                     ALTER TABLE files DROP COLUMN style_recipe; \
                     ALTER TABLE files DROP COLUMN bracket; ALTER TABLE files DROP COLUMN shot; \
                     ALTER TABLE files DROP COLUMN gps_lat; ALTER TABLE files DROP COLUMN gps_lon; \
                     ALTER TABLE files DROP COLUMN gps_alt; \
                     ALTER TABLE files DROP COLUMN made_from; \
                     ALTER TABLE files DROP COLUMN sidecar_size; ALTER TABLE files DROP COLUMN sidecar_unsure; \
                     ALTER TABLE files DROP COLUMN edit_marks; \
                     ALTER TABLE versions DROP COLUMN edit_marks; \
                     ALTER TABLE files DROP COLUMN style_settings; \
                     ALTER TABLE files DROP COLUMN exposure_bias; \
                     ALTER TABLE files DROP COLUMN program; \
                     ALTER TABLE files DROP COLUMN metering; \
                     ALTER TABLE files DROP COLUMN flash; \
                     ALTER TABLE files DROP COLUMN white_balance; \
                     ALTER TABLE files DROP COLUMN light_source; \
                     ALTER TABLE files DROP COLUMN artist; ALTER TABLE files DROP COLUMN copyright; \
                     PRAGMA user_version = 21;"
                ))
                .unwrap();
        }
        let mut lib = Library::open(&db).unwrap();
        let version: i32 = lib
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, crate::SCHEMA_VERSION);
        // The step leaves `files` as a fresh library makes it.
        let columns = |conn: &rusqlite::Connection| -> Vec<(String, String)> {
            conn.prepare("SELECT name, type FROM pragma_table_xinfo('files') ORDER BY cid")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        };
        let fresh = Library::open(&dir.join("fresh.sqlite")).unwrap();
        assert_eq!(columns(&lib.conn), columns(&fresh.conn));
        drop(fresh);
        let lifts = |lib: &Library| -> Vec<(String, Option<f64>)> {
            lib.conn
                .prepare("SELECT name, lift FROM files ORDER BY name")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        };
        assert_eq!(
            lifts(&lib),
            [
                ("DSCF0100.raf".to_string(), None),
                ("DSCF0400.RAF".to_string(), None),
                ("other.tif".to_string(), Some(0.0)),
            ]
        );
        let reads = || lift_reads(&[&dr400, &dr100, &tif]);
        let before = reads();
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        assert_eq!(reads() - before, 2, "one read a RAF");
        assert_eq!(
            lifts(&lib),
            [
                ("DSCF0100.raf".to_string(), Some(0.0)),
                ("DSCF0400.RAF".to_string(), Some(2.0)),
                ("other.tif".to_string(), Some(0.0)),
            ]
        );
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        assert_eq!(reads() - before, 2, "and never again");

        // The listing: rows, and each frame's start from its row.
        let heads = || greycard_core::decode::lift_heads_read_under(&shoot_dir);
        let heads_before = heads();
        let paths = [dr400.clone(), dr100.clone(), tif.clone()];
        let rows = lib.rows_of_with(&paths, &mut |p| p.to_path_buf()).unwrap();
        let held: Vec<_> = paths
            .iter()
            .zip(&rows)
            .map(|(p, r)| crate::held::from_row(p, r.as_ref().unwrap(), true, &Default::default()))
            .collect();
        assert_eq!(held[0].sidecar.line.current().lift, Some(2.0));
        assert_eq!(held[1].sidecar.line.current().lift, None);
        assert_eq!(held[2].sidecar.line.current().lift, None);
        assert_eq!(heads(), heads_before, "no raw opened");
        assert!(
            !crate::held::DISK_READS
                .lock()
                .unwrap()
                .iter()
                .any(|p| p.starts_with(&shoot_dir)),
            "no sidecar read"
        );
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A schema 24 library's DNG rows have their start read again on the
    /// next pass, from the file's IFDs, one read each and never again,
    /// and a phone's DNG's row says it carries its own render; its other
    /// rows are left read. A listing then starts the phone's frame with
    /// its own render on, from the row, opening no raw.
    #[test]
    fn a_schema_24_librarys_dng_rows_learn_their_own_render_once() {
        use greycard_core::testing::own_render::{MapAt, own_render_dng};
        let dir = scratch("migrate-24");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let phone = shoot_dir.join("IMG_0001.DNG");
        std::fs::write(&phone, own_render_dng(MapAt::RawImage)).unwrap();
        let tif = shoot_dir.join("other.tif");
        image::RgbImage::new(2, 2).save(&tif).unwrap();
        let starts = |lib: &Library| -> Vec<(String, Option<f64>, i64)> {
            lib.conn
                .prepare("SELECT name, lift, own_render FROM files ORDER BY name")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        };
        let read = [
            ("IMG_0001.DNG".to_string(), Some(0.0), 1),
            ("other.tif".to_string(), Some(0.0), 0),
        ];
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
            assert_eq!(starts(&lib), read, "a new row reads it with the EXIF");
            lib.conn
                .execute_batch(&format!(
                    "{DROP_POSITION} ALTER TABLE files DROP COLUMN own_render; \
                     ALTER TABLE files DROP COLUMN gps_lat; ALTER TABLE files DROP COLUMN gps_lon; \
                     ALTER TABLE files DROP COLUMN gps_alt; PRAGMA user_version = 24;"
                ))
                .unwrap();
        }
        let mut lib = Library::open(&db).unwrap();
        assert_eq!(
            starts(&lib),
            [
                ("IMG_0001.DNG".to_string(), None, 0),
                ("other.tif".to_string(), Some(0.0), 0),
            ]
        );
        let reads = || lift_reads(&[&phone, &tif]);
        let before = reads();
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        assert_eq!(reads() - before, 1, "once");
        assert_eq!(starts(&lib), read);
        let paths = [phone.clone(), tif.clone()];
        let rows = lib.rows_of_with(&paths, &mut |p| p.to_path_buf()).unwrap();
        let held: Vec<_> = paths
            .iter()
            .zip(&rows)
            .map(|(p, r)| crate::held::from_row(p, r.as_ref().unwrap(), true, &Default::default()))
            .collect();
        assert!(held[0].sidecar.line.current().wants_own_render());
        assert_eq!(held[1].sidecar.line.current().own_render, None);
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A schema 25 library's RAF rows have their lift and style read
    /// again on the next pass, for the Fujifilm D-Range Priority the
    /// reader learned since, and every other row is left read.
    #[test]
    fn a_schema_25_librarys_raf_rows_are_read_again() {
        let dir = scratch("migrate-25");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let (r5, r6, a7) = shoot(&shoot_dir);
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
            for (path, name) in [(&r5, "a.RAF"), (&r6, "b.raf"), (&a7, "c.DNG")] {
                lib.conn
                    .execute(
                        // An own render on the DNG's row, so the step
                        // from 27 leaves it read too.
                        "UPDATE files SET name = ?, lift = 2.0, style_read = 1, own_render = 1 \
                         WHERE path = ?",
                        params![name, path_bytes(path)],
                    )
                    .unwrap();
            }
            lib.conn.execute_batch("PRAGMA user_version = 25;").unwrap();
        }
        let lib = Library::open(&db).unwrap();
        let version: i32 = lib
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, crate::SCHEMA_VERSION);
        let rows: Vec<(String, Option<f64>, i64)> = lib
            .conn
            .prepare("SELECT name, lift, style_read FROM files ORDER BY name")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            rows,
            [
                ("a.RAF".to_string(), None, 0),
                ("b.raf".to_string(), None, 0),
                // The step from 31 reads every DNG row again, and the
                // step from 34 its start.
                ("c.DNG".to_string(), None, 0),
            ]
        );
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A library from before the keyword paths has its keyworded rows,
    /// and its rows with only an XMP beside them, read again once: a
    /// Lightroom path the build before took as its leaf comes in whole,
    /// and a row with neither is not read.
    #[test]
    fn a_library_from_before_the_paths_reads_its_keywords_again() {
        let dir = scratch("migrate-paths");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let (r5, r6, a7) = shoot(&shoot_dir);
        let packet = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/"
    xmlns:lr="http://ns.adobe.com/lightroom/1.0/">
   <dc:subject><rdf:Bag><rdf:li>Places</rdf:li><rdf:li>Skye</rdf:li></rdf:Bag></dc:subject>
   <lr:hierarchicalSubject><rdf:Bag><rdf:li>Places|Skye</rdf:li></rdf:Bag></lr:hierarchicalSubject>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>"#;
        std::fs::write(greycard_edit_io::xmp::short_path(&a7), packet).unwrap();
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
            // The row as the build before left it: the leaves.
            let id: i64 = lib
                .conn
                .query_row(
                    "SELECT id FROM files WHERE path = ?",
                    params![path_bytes(&a7)],
                    |r| r.get(0),
                )
                .unwrap();
            lib.conn
                .execute_batch(&format!(
                    "UPDATE files SET keywords = '[\"Places\",\"Skye\"]' WHERE id = {id};
                     DELETE FROM keywords WHERE file = {id};
                     INSERT INTO keywords (file, word) VALUES ({id}, 'Places'), ({id}, 'Skye');"
                ))
                .unwrap();
            assert!(
                names(&lib, "keyword=places/skye").is_empty(),
                "the leaves alone"
            );
            // Embedded words as a read keeps them: one naming keywords,
            // one with none, whose `"keywords"` is there all the same.
            for (path, words) in [
                (&r5, r#"{"keywords":["Skye"]}"#),
                (&r6, r#"{"keywords":[]}"#),
            ] {
                lib.conn
                    .execute(
                        "UPDATE files SET camera_words = ? WHERE path = ?",
                        params![words, path_bytes(path)],
                    )
                    .unwrap();
            }
            lib.conn
                .execute_batch(&format!(
                    "PRAGMA user_version = {};",
                    crate::KEYWORD_PATHS_FROM
                ))
                .unwrap();
        }
        let mut lib = Library::open(&db).unwrap();
        let words_unread = |path: &Path| -> bool {
            lib.conn
                .query_row(
                    "SELECT camera_words IS NULL FROM files WHERE path = ?",
                    params![path_bytes(path)],
                    |r| r.get(0),
                )
                .unwrap()
        };
        assert!(words_unread(&r5), "embedded words that name keywords");
        assert!(!words_unread(&r6), "embedded words that name none");
        let unread = |lib: &Library, path: &Path| -> bool {
            lib.conn
                .query_row(
                    "SELECT sidecar_hash IS NULL FROM files WHERE path = ?",
                    params![path_bytes(path)],
                    |r| r.get(0),
                )
                .unwrap()
        };
        assert!(unread(&lib, &r5), "keywords");
        assert!(unread(&lib, &a7), "an XMP alone");
        assert!(!unread(&lib, &r6), "neither");
        let report = lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        assert_eq!(report.meta_refreshed, 2, "{report:?}");
        let a = lib.by_path(&a7).unwrap().unwrap();
        assert_eq!(a.meta.keywords, ["Places/Skye"]);
        assert_eq!(names(&lib, "keyword=places/skye"), ["a7.tif"]);
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A schema 26 library's unfixed RAF rows have their style read
    /// again on the next pass, for the Fujifilm DR Auto at 100% the
    /// reader learned is fixed; a fixed RAF row and an unfixed row of
    /// another raw stay read, and no row's lift is touched.
    #[test]
    fn a_schema_26_librarys_unfixed_raf_rows_are_read_again() {
        let dir = scratch("migrate-26");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let (r5, r6, a7) = shoot(&shoot_dir);
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
            for (path, name, fixed) in [(&r5, "a.RAF", 1), (&r6, "b.raf", 0), (&a7, "c.DNG", 0)] {
                lib.conn
                    .execute(
                        // An own render on the DNG's row, so the step
                        // from 27 leaves it read too.
                        "UPDATE files SET name = ?, lift = 2.0, style_fixed = ?, style_read = 1, \
                         own_render = 1 WHERE path = ?",
                        params![name, fixed, path_bytes(path)],
                    )
                    .unwrap();
            }
            lib.conn.execute_batch("PRAGMA user_version = 26;").unwrap();
        }
        let lib = Library::open(&db).unwrap();
        let version: i32 = lib
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, crate::SCHEMA_VERSION);
        let rows: Vec<(String, Option<f64>, i64)> = lib
            .conn
            .prepare("SELECT name, lift, style_read FROM files ORDER BY name")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            rows,
            [
                // Step 26 leaves `a.RAF` read (fixed), and step 29 then
                // marks fixed RAFs unread for Color / Color Chrome.
                ("a.RAF".to_string(), Some(2.0), 0),
                ("b.raf".to_string(), Some(2.0), 0),
                // The step from 31 reads every DNG row again, and the
                // step from 34 its start.
                ("c.DNG".to_string(), None, 0),
            ]
        );
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A schema 29 library's fixed RAF rows have their maker note read
    /// again on the next pass, once, for nonzero Color (on color
    /// simulations), Color Chrome Effect, and Color Chrome FX Blue;
    /// unfixed RAFs, non-RAFs, and lift stay untouched.
    #[test]
    fn a_schema_29_librarys_fixed_raf_rows_are_read_again() {
        let dir = scratch("migrate-29");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let (r5, r6, a7) = shoot(&shoot_dir);
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
            for (path, name, fixed) in [(&r5, "a.RAF", 1), (&r6, "b.raf", 0), (&a7, "c.DNG", 1)] {
                lib.conn
                    .execute(
                        "UPDATE files SET name = ?, lift = 2.0, style_fixed = ?, style_read = 1 \
                         WHERE path = ?",
                        params![name, fixed, path_bytes(path)],
                    )
                    .unwrap();
            }
            lib.conn.execute_batch("PRAGMA user_version = 29;").unwrap();
        }
        let lib = Library::open(&db).unwrap();
        let version: i32 = lib
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, crate::SCHEMA_VERSION);
        let rows: Vec<(String, Option<f64>, i64)> = lib
            .conn
            .prepare("SELECT name, lift, style_read FROM files ORDER BY name")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            rows,
            [
                ("a.RAF".to_string(), Some(2.0), 0),
                // Step 29 leaves `b.raf` read (unfixed), and step 32 then
                // marks unfixed RAFs unread for `style_recipe`.
                ("b.raf".to_string(), Some(2.0), 0),
                // The step from 31 reads every DNG row again, and the
                // step from 34 its start.
                ("c.DNG".to_string(), None, 0),
            ]
        );
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A schema 32 library gains `style_recipe` and marks unfixed RAF rows
    /// unread so the next pass reads their recipe; non-RAFs and lift
    /// stay untouched.
    #[test]
    fn a_schema_32_librarys_unfixed_raf_rows_learn_their_recipe() {
        let dir = scratch("migrate-32");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let (r5, r6, a7) = shoot(&shoot_dir);
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
            for (path, name, fixed) in [(&r5, "a.RAF", 1), (&r6, "b.raf", 0), (&a7, "c.DNG", 0)] {
                lib.conn
                    .execute(
                        "UPDATE files SET name = ?, lift = 2.0, style_fixed = ?, style_read = 1 \
                         WHERE path = ?",
                        params![name, fixed, path_bytes(path)],
                    )
                    .unwrap();
            }
            lib.conn
                .execute_batch(
                    "ALTER TABLE files DROP COLUMN style_recipe; \
                     PRAGMA user_version = 32;",
                )
                .unwrap();
        }
        let lib = Library::open(&db).unwrap();
        let version: i32 = lib
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, crate::SCHEMA_VERSION);
        let rows: Vec<(String, Option<f64>, i64, Option<String>)> = lib
            .conn
            .prepare("SELECT name, lift, style_read, style_recipe FROM files ORDER BY name")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            rows,
            [
                // The step from 42 reads every RAF's maker note again,
                // the fixed ones too, for a white balance shift.
                ("a.RAF".to_string(), Some(2.0), 0, None),
                ("b.raf".to_string(), Some(2.0), 0, None),
                // The step from 34 reads every DNG row's start again.
                ("c.DNG".to_string(), None, 1, None),
            ]
        );
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A schema 40 library's rows have their EXIF read again, once, for
    /// how the camera was set, and a RAF's maker note with it for what was
    /// set on top of its simulation.
    #[test]
    fn a_schema_40_library_learns_how_the_camera_was_set() {
        use greycard_core::raw::Taking;
        use greycard_core::testing::raf::raf_head;
        let dir = scratch("migrate-40-taking");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        crate::fixture::write_frame(&shoot_dir.join("plain.tif"), &crate::fixture::R5, 1);
        crate::fixture::write_frame_set(&shoot_dir.join("set.tif"), &crate::fixture::R6, 2);
        std::fs::write(
            shoot_dir.join("dr400.RAF"),
            raf_head(Some(1), Some(400), None),
        )
        .unwrap();
        let settings = |lib: &Library| {
            let raf = lib.by_path(&shoot_dir.join("dr400.RAF")).unwrap().unwrap();
            raf.exif.style.settings
        };
        let said = |lib: &Library, name: &str| {
            let exif = lib.by_path(&shoot_dir.join(name)).unwrap().unwrap().exif;
            exif.taking
        };
        let set = Taking {
            bias: Some(-0.67),
            program: Some(3),
            metering: Some(5),
            flash: Some(16),
            white_balance: Some(1),
            light_source: Some(1),
        };
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
            assert_eq!(said(&lib, "set.tif"), set, "a new row");
            lib.conn
                .execute_batch(&format!(
                    "ALTER TABLE files DROP COLUMN style_settings; \
                     ALTER TABLE files DROP COLUMN exposure_bias; \
                     ALTER TABLE files DROP COLUMN program; \
                     ALTER TABLE files DROP COLUMN metering; \
                     ALTER TABLE files DROP COLUMN flash; \
                     ALTER TABLE files DROP COLUMN white_balance; \
                     ALTER TABLE files DROP COLUMN light_source; \
                     PRAGMA user_version = {};",
                    crate::TAKING_FROM
                ))
                .unwrap();
        }
        let mut lib = Library::open(&db).unwrap();
        assert_eq!(said(&lib, "set.tif"), Taking::default());
        assert_eq!(settings(&lib), None);
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        assert_eq!(said(&lib, "set.tif"), set, "read again");
        assert_eq!(settings(&lib).as_deref(), Some("DR400"));
        assert_eq!(said(&lib, "plain.tif"), Taking::default());
        let unread: i64 = lib
            .conn
            .query_row(
                "SELECT count(*) FROM files WHERE exif_unread IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(unread, 0, "once");
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A schema 27 library's DNG rows with no own render have their
    /// start read again on the next pass, once, for the gain table map
    /// with no tone curve the reader now offers as one: a Galaxy's
    /// linear DNG then starts with its own render, from the row. A row
    /// marked with one already (a phone's with a curve) and a picture's
    /// stay read.
    #[test]
    fn a_schema_27_librarys_dng_rows_learn_a_map_without_a_curve() {
        use greycard_core::testing::own_render::{Linear, MapAt, linear_dng, own_render_dng};
        let dir = scratch("migrate-27");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let galaxy = shoot_dir.join("a.dng");
        std::fs::write(
            &galaxy,
            linear_dng(Linear {
                level: 900,
                gain: Some(1.0),
                curve: false,
                baseline: Some(3.75),
            }),
        )
        .unwrap();
        let phone = shoot_dir.join("b.DNG");
        std::fs::write(&phone, own_render_dng(MapAt::RawImage)).unwrap();
        let tif = shoot_dir.join("c.tif");
        image::RgbImage::new(2, 2).save(&tif).unwrap();
        let starts = |lib: &Library| -> Vec<(String, Option<f64>, i64)> {
            lib.conn
                .prepare("SELECT name, lift, own_render FROM files ORDER BY name")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        };
        // The Galaxy's `BaselineExposure` lifts its start too.
        let lift = greycard_edit_io::on_disk::frame_start(&galaxy)
            .lift
            .map(f64::from);
        assert!(lift.is_some_and(|l| l > 3.0), "{lift:?}");
        let read = [
            ("a.dng".to_string(), lift, 1),
            ("b.DNG".to_string(), Some(0.0), 1),
            ("c.tif".to_string(), Some(0.0), 0),
        ];
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
            assert_eq!(starts(&lib), read, "a new row reads it with the EXIF");
            // As the reader before wrote the Galaxy's row.
            lib.conn
                .execute(
                    "UPDATE files SET own_render = 0 WHERE path = ?",
                    params![path_bytes(&galaxy)],
                )
                .unwrap();
            lib.conn.execute_batch("PRAGMA user_version = 27;").unwrap();
        }
        let mut lib = Library::open(&db).unwrap();
        // The step from 34 reads the phone's start again too.
        assert_eq!(
            starts(&lib),
            [
                ("a.dng".to_string(), None, 0),
                ("b.DNG".to_string(), None, 1),
                ("c.tif".to_string(), Some(0.0), 0),
            ]
        );
        let reads = || lift_reads(&[&galaxy, &phone, &tif]);
        let before = reads();
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        assert_eq!(reads() - before, 2, "once each DNG");
        assert_eq!(starts(&lib), read);
        let rows = lib
            .rows_of_with(std::slice::from_ref(&galaxy), &mut |p| p.to_path_buf())
            .unwrap();
        let held = crate::held::from_row(
            &galaxy,
            rows[0].as_ref().unwrap(),
            true,
            &Default::default(),
        );
        assert!(held.sidecar.line.current().wants_own_render());
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A schema 34 library's DNG rows have their start read again on
    /// the next pass, once, for the lift a DNG's own `BaselineExposure`
    /// now gives a new edit of it; a picture's row stays read, and a
    /// DNG with no tag reads back to none.
    #[test]
    fn a_schema_34_librarys_dng_rows_learn_their_own_baseline() {
        use greycard_core::testing::own_render::{Linear, linear_dng};
        let dir = scratch("migrate-34");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let dng = |name: &str, baseline| {
            let path = shoot_dir.join(name);
            let bytes = linear_dng(Linear {
                level: 1500,
                gain: None,
                curve: false,
                baseline,
            });
            std::fs::write(&path, bytes).unwrap();
            path
        };
        let tagged = dng("a.dng", Some(1.0));
        let plain = dng("b.DNG", None);
        let tif = shoot_dir.join("c.tif");
        image::RgbImage::new(2, 2).save(&tif).unwrap();
        let lifts = |lib: &Library| -> Vec<(String, Option<f64>)> {
            lib.conn
                .prepare("SELECT name, lift FROM files ORDER BY name")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        };
        let lift = greycard_edit_io::on_disk::frame_start(&tagged)
            .lift
            .map(f64::from);
        assert!(lift.is_some_and(|l| l > 0.0), "{lift:?}");
        let read = [
            ("a.dng".to_string(), lift),
            ("b.DNG".to_string(), Some(0.0)),
            ("c.tif".to_string(), Some(0.0)),
        ];
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
            assert_eq!(lifts(&lib), read, "a new row reads it with the EXIF");
            // As the reader before wrote every row: no lift for a DNG.
            lib.conn
                .execute_batch("UPDATE files SET lift = 0; PRAGMA user_version = 34;")
                .unwrap();
        }
        let mut lib = Library::open(&db).unwrap();
        assert_eq!(
            lifts(&lib),
            [
                ("a.dng".to_string(), None),
                ("b.DNG".to_string(), None),
                ("c.tif".to_string(), Some(0.0)),
            ]
        );
        let reads = || lift_reads(&[&tagged, &plain, &tif]);
        let before = reads();
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        assert_eq!(reads() - before, 2, "once each DNG");
        assert_eq!(lifts(&lib), read);
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A schema 39 library's Panasonic RW2 row with no position has its
    /// EXIF marked to read again; one with a position, another make's
    /// RW2, and a Panasonic file of another format stay read.
    #[test]
    fn a_schema_39_library_reads_its_panasonic_rw2_rows_without_gps_again() {
        let dir = scratch("migrate-39-rw2-gps");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        for n in ["a.tif", "b.tif", "c.tif", "d.tif"] {
            image::RgbImage::new(2, 2).save(shoot_dir.join(n)).unwrap();
        }
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
            lib.conn
                .execute_batch(&format!(
                    "UPDATE files SET make = 'Panasonic', name = 'a.RW2', gps_lat = NULL
                         WHERE name = 'a.tif';
                     UPDATE files SET make = 'Panasonic', name = 'b.rw2', gps_lat = 1.5,
                         gps_lon = 2.5 WHERE name = 'b.tif';
                     UPDATE files SET make = 'Sony', name = 'c.rw2', gps_lat = NULL
                         WHERE name = 'c.tif';
                     UPDATE files SET make = 'Panasonic', gps_lat = NULL WHERE name = 'd.tif';
                     UPDATE files SET exif_unread = NULL;
                     PRAGMA user_version = {};",
                    crate::RW2_GPS_FROM
                ))
                .unwrap();
        }
        let lib = Library::open(&db).unwrap();
        let version: i32 = lib
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, crate::SCHEMA_VERSION);
        let unread: Vec<(String, Option<i64>)> = lib
            .conn
            .prepare("SELECT name, exif_unread FROM files ORDER BY name")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            unread,
            [
                ("a.RW2".to_string(), Some(1)),
                ("b.rw2".to_string(), None),
                ("c.rw2".to_string(), None),
                ("d.tif".to_string(), None),
            ]
        );
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The artist and the copyright a file's EXIF holds are in its row
    /// and its entry, a blank one none. A schema 41 library, from before
    /// the columns, reads every row's head again on the next pass, once,
    /// and learns them.
    #[test]
    fn the_files_rights_are_kept_in_the_row_and_learned_by_a_schema_41_library() {
        use crate::fixture::write_frame_by;
        let dir = scratch("migrate-41-rights");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let by = |name: &str, artist: &str, copyright: &str| {
            let path = shoot_dir.join(name);
            write_frame_by(&path, &R5, 1, artist, copyright);
            path
        };
        let named = by("a.tif", "Zoë Ångström", "© 2026 Zoë");
        by("b.tif", "   ", "Jo Doe");
        let long = "x".repeat(crate::RIGHTS_MAX + 9);
        by("c.tif", "", &long);
        // A row's name, artist, and copyright.
        type Rights = (String, Option<String>, Option<String>);
        let rights = |lib: &Library| -> Vec<Rights> {
            lib.conn
                .prepare("SELECT name, artist, copyright FROM files ORDER BY name")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        };
        let some = |s: &str| Some(s.to_string());
        let read = [
            ("a.tif".into(), some("Zoë Ångström"), some("© 2026 Zoë")),
            ("b.tif".into(), None, some("Jo Doe")),
            ("c.tif".into(), None, some(&long[..crate::RIGHTS_MAX])),
        ];
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
            assert_eq!(rights(&lib), read, "a new row reads them with the EXIF");
            let exif = lib.by_path(&named).unwrap().unwrap().exif;
            assert_eq!(exif.artist, some("Zoë Ångström"));
            assert_eq!(exif.copyright, some("© 2026 Zoë"));
            lib.conn
                .execute_batch(&format!(
                    "ALTER TABLE files DROP COLUMN artist; \
                     ALTER TABLE files DROP COLUMN copyright; PRAGMA user_version = {};",
                    crate::RIGHTS_FROM
                ))
                .unwrap();
        }
        let mut lib = Library::open(&db).unwrap();
        assert!(
            rights(&lib)
                .iter()
                .all(|(_, a, c)| a.is_none() && c.is_none())
        );
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        assert_eq!(rights(&lib), read, "read again");
        let unread: i64 = lib
            .conn
            .query_row(
                "SELECT count(*) FROM files WHERE exif_unread IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(unread, 0, "and once");
        // A file written over with none loses them.
        write_frame(&named, &A7, 2);
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        assert_eq!(rights(&lib)[0], ("a.tif".into(), None, None));
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A schema 40 library steps through 41 and 42 in one open. Each step
    /// adds its columns and marks every row's EXIF unread, and one pass
    /// fills in both: how the camera was set, and the artist and the
    /// copyright.
    #[test]
    fn a_schema_40_library_learns_the_settings_and_the_rights_in_one_pass() {
        use crate::fixture::{write_frame_by, write_frame_set};
        use greycard_core::raw::Taking;
        let dir = scratch("migrate-40-taking-and-rights");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let set = shoot_dir.join("set.tif");
        write_frame_set(&set, &R6, 1);
        let by = shoot_dir.join("by.tif");
        write_frame_by(&by, &R5, 2, "Zoë Ångström", "© 2026 Zoë");
        let exif = |lib: &Library, path: &Path| lib.by_path(path).unwrap().unwrap().exif;
        let unread = |lib: &Library| -> i64 {
            lib.conn
                .query_row(
                    "SELECT count(*) FROM files WHERE exif_unread IS NOT NULL",
                    [],
                    |r| r.get(0),
                )
                .unwrap()
        };
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
            for (_, table, name, _) in crate::COLUMNS_ADDED
                .iter()
                .filter(|(from, ..)| [crate::TAKING_FROM, crate::RIGHTS_FROM].contains(from))
            {
                lib.conn
                    .execute_batch(&format!("ALTER TABLE {table} DROP COLUMN {name};"))
                    .unwrap();
            }
            lib.conn
                .execute_batch(&format!("PRAGMA user_version = {};", crate::TAKING_FROM))
                .unwrap();
        }
        let mut lib = Library::open(&db).unwrap();
        let version: i32 = lib
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, crate::SCHEMA_VERSION);
        assert_eq!(exif(&lib, &set).taking, Taking::default());
        assert_eq!(exif(&lib, &by).artist, None);
        assert_eq!(exif(&lib, &by).copyright, None);
        assert_eq!(unread(&lib), 2, "both rows are to be read again");
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        assert_eq!(
            exif(&lib, &set).taking,
            Taking {
                bias: Some(-0.67),
                program: Some(3),
                metering: Some(5),
                flash: Some(16),
                white_balance: Some(1),
                light_source: Some(1),
            }
        );
        let rights = exif(&lib, &by);
        assert_eq!(rights.artist.as_deref(), Some("Zoë Ångström"));
        assert_eq!(rights.copyright.as_deref(), Some("© 2026 Zoë"));
        assert_eq!(unread(&lib), 0, "once");
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A schema 42 library's RAF rows have their maker note marked to
    /// read again, for a white balance shift that is of the look now:
    /// fixed or not, since a shifted frame was read as fixed and a
    /// recipe is named with its shift. Another format's row stays read.
    #[test]
    fn a_schema_42_librarys_raf_rows_read_their_white_balance_shift() {
        let dir = scratch("migrate-42-fuji-wb-shift");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        for n in ["a.tif", "b.tif", "c.tif"] {
            image::RgbImage::new(2, 2).save(shoot_dir.join(n)).unwrap();
        }
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
            lib.conn
                .execute_batch(&format!(
                    "UPDATE files SET style_read = 1, style_fixed = 0;
                     UPDATE files SET name = 'a.RAF' WHERE name = 'a.tif';
                     UPDATE files SET name = 'b.raf', style_fixed = 1 WHERE name = 'b.tif';
                     PRAGMA user_version = {};",
                    crate::FUJI_WB_SHIFT_FROM
                ))
                .unwrap();
        }
        let lib = Library::open(&db).unwrap();
        let version: i32 = lib
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, crate::SCHEMA_VERSION);
        let read: Vec<(String, i64)> = lib
            .conn
            .prepare("SELECT name, style_read FROM files ORDER BY name")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            read,
            [
                ("a.RAF".to_string(), 0),
                ("b.raf".to_string(), 0),
                ("c.tif".to_string(), 1),
            ]
        );
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A schema 43 library's unfixed RAF rows have their maker note
    /// marked to read again so lifted DR200/DR400 frames learn their
    /// `style_recipe`; fixed RAFs, non-RAFs, and `lift` stay untouched.
    #[test]
    fn a_schema_43_librarys_unfixed_raf_rows_learn_their_lifted_recipe() {
        let dir = scratch("migrate-43-fuji-dr-recipes");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        for n in ["a.tif", "b.tif", "c.tif"] {
            image::RgbImage::new(2, 2).save(shoot_dir.join(n)).unwrap();
        }
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
            lib.conn
                .execute_batch(&format!(
                    "UPDATE files SET style_read = 1, style_fixed = 0;
                     UPDATE files SET name = 'a.RAF', lift = 2.0 WHERE name = 'a.tif';
                     UPDATE files SET name = 'b.raf', style_fixed = 1, lift = 0.0 WHERE name = 'b.tif';
                     PRAGMA user_version = {};",
                    crate::FUJI_DR_RECIPES_FROM
                ))
                .unwrap();
        }
        let lib = Library::open(&db).unwrap();
        let version: i32 = lib
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, crate::SCHEMA_VERSION);
        let rows: Vec<(String, i64, Option<f64>)> = lib
            .conn
            .prepare("SELECT name, style_read, lift FROM files ORDER BY name")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            rows,
            [
                ("a.RAF".to_string(), 0, Some(2.0)),
                ("b.raf".to_string(), 1, Some(0.0)),
                ("c.tif".to_string(), 1, Some(0.0)),
            ]
        );
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A schema 27 library's Sony A7 V and a7R VI rows, whose lens the
    /// reader before named a Sigma 24-70mm, have their EXIF read again
    /// on the next pass, the wrong name replaced; another Sony body's
    /// row and another make's stay read.
    #[test]
    fn a_schema_27_library_reads_the_lens_of_its_sony_a7_v_rows_again() {
        let dir = scratch("migrate-27-sony");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        for n in ["a.tif", "b.tif", "c.tif", "d.tif"] {
            image::RgbImage::new(2, 2).save(shoot_dir.join(n)).unwrap();
        }
        let sigma = "Sigma 24-70mm F2.8 DG DN | A";
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
            lib.conn
                .execute_batch(&format!(
                    "UPDATE files SET make = 'Sony', model = 'ILCE-7M5', lens = '{sigma}'
                         WHERE name = 'a.tif';
                     UPDATE files SET make = 'Sony', model = 'ILCE-7RM6', lens = '{sigma}'
                         WHERE name = 'b.tif';
                     UPDATE files SET make = 'Sony', model = 'ILCE-7M4', lens = '{sigma}'
                         WHERE name = 'c.tif';
                     UPDATE files SET make = 'Canon', model = 'ILCE-7M5', lens = '{sigma}'
                         WHERE name = 'd.tif';
                     PRAGMA user_version = 27;"
                ))
                .unwrap();
        }
        let mut lib = Library::open(&db).unwrap();
        let rows = |lib: &Library| -> Vec<(String, Option<i64>, Option<String>)> {
            lib.conn
                .prepare("SELECT name, exif_unread, lens FROM files ORDER BY name")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        };
        let unread: Vec<_> = rows(&lib).into_iter().map(|(n, u, _)| (n, u)).collect();
        assert_eq!(
            unread,
            [
                ("a.tif".to_string(), Some(1)),
                ("b.tif".to_string(), Some(1)),
                ("c.tif".to_string(), None),
                ("d.tif".to_string(), None),
            ]
        );
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        // Read again: the picture's own lens (none) over the Sigma, the
        // mark gone; the others as they were.
        assert_eq!(
            rows(&lib),
            [
                ("a.tif".to_string(), None, None),
                ("b.tif".to_string(), None, None),
                ("c.tif".to_string(), None, Some(sigma.to_string())),
                ("d.tif".to_string(), None, Some(sigma.to_string())),
            ]
        );
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A frame's position is the place its sidecar sets, else another
    /// tool's in the XMP beside it, else its camera's, and none where
    /// the sidecar withholds it. The GPS data chips and `has:gps` count
    /// by it.
    #[test]
    fn a_frames_position_is_the_sidecars_over_the_xmps_over_the_cameras() {
        use crate::filter::{Facet, Term};
        use crate::fixture::write_frame_at;
        let dir = scratch("position");
        let (shot, bare) = (dir.join("shot.tif"), dir.join("bare.tif"));
        let camera = greycard_core::exif::Position::new(47.6553, -122.3035, Some(56.0)).unwrap();
        write_frame_at(&shot, &R5, 1, camera);
        write_frame(&bare, &A7, 2);
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let (a, b) = (
            lib.by_path(&shot).unwrap().unwrap().id,
            lib.by_path(&bare).unwrap().unwrap().id,
        );
        type At = Option<(f64, f64, Option<f64>)>;
        let at = |lib: &Library, id: i64| -> At {
            lib.conn
                .query_row(
                    "SELECT pos_lat, pos_lon, pos_alt FROM files WHERE id = ?",
                    params![id],
                    |r| {
                        let (lat, lon): (Option<f64>, Option<f64>) = (r.get(0)?, r.get(1)?);
                        Ok(lat.zip(lon).map(|(lat, lon)| (lat, lon, r.get(2).unwrap())))
                    },
                )
                .unwrap()
        };
        let chips = |lib: &Library| -> Vec<(String, usize)> {
            lib.facet_counts(Facet::Gps, None, &Filter::default())
                .unwrap()
                .into_iter()
                .map(|c| (c.value, c.count))
                .collect()
        };
        let with = |lib: &Library, text: &str| {
            lib.ids_passing(&[a, b], &Filter::parse(text).unwrap())
                .unwrap()
        };
        let chip = |lib: &Library, value: &str| {
            let filter = Filter {
                terms: vec![Term::Facet {
                    facet: Facet::Gps,
                    values: vec![value.to_string()],
                }],
            };
            lib.ids_passing(&[a, b], &filter).unwrap()
        };
        let (yes, no) = (|n| ("yes".to_string(), n), |n| ("no".to_string(), n));

        // The camera's, where nothing else is said.
        assert_eq!(at(&lib, a), Some((47.6553, -122.3035, Some(56.0))));
        assert_eq!(at(&lib, b), None);
        assert_eq!(chips(&lib), [yes(1), no(1)]);
        assert_eq!(with(&lib, "has:gps"), HashSet::from([a]));
        assert_eq!(with(&lib, "has!=gps"), HashSet::from([b]));
        assert_eq!(chip(&lib, "yes"), HashSet::from([a]));
        assert_eq!(chip(&lib, "no"), HashSet::from([b]));

        // A place set on the frame with none, and the camera's withheld
        // on the other. The camera's columns keep what the file says.
        let mut placed = Sidecar::default();
        placed.meta.position = Some(MetaPlace::At(Position::new(-33.85, 151.2, None).unwrap()));
        placed.save(&bare).unwrap();
        let mut withheld = Sidecar::default();
        withheld.meta.position = Some(MetaPlace::Withheld);
        withheld.save(&shot).unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(at(&lib, a), None);
        assert_eq!(at(&lib, b), Some((-33.85, 151.2, None)));
        assert_eq!(
            lib.by_path(&shot).unwrap().unwrap().exif.gps,
            Position::new(47.6553, -122.3035, Some(56.0))
        );
        assert_eq!(with(&lib, "has:gps"), HashSet::from([b]));
        assert_eq!(chip(&lib, "no"), HashSet::from([a]));
        let not_yes = Filter {
            terms: vec![Term::NotFacet {
                facet: Facet::Gps,
                values: vec!["yes".to_string()],
            }],
        };
        assert_eq!(
            lib.ids_passing(&[a, b], &not_yes).unwrap(),
            HashSet::from([a])
        );

        // Another tool's XMP overrides the camera's GPS while the
        // sidecar says nothing, and a sidecar place overrides both.
        let shot_xmp = greycard_edit_io::xmp::long_path(&shot);
        std::fs::write(
            &shot_xmp,
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:exif="http://ns.adobe.com/exif/1.0/" exif:GPSLatitude="12,30.0N" exif:GPSLongitude="45,15.0E"/></rdf:RDF></x:xmpmeta>"#,
        )
        .unwrap();
        Sidecar::default().save(&shot).unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(at(&lib, a), Some((12.5, 45.25, None)));

        // A place with no altitude over the XMP and camera's GPS leaves
        // the camera's altitude out too.
        placed.save(&shot).unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(at(&lib, a), Some((-33.85, 151.2, None)));

        // With the XMP gone and nothing said in the sidecar, the
        // camera's GPS shows again.
        std::fs::remove_file(&shot_xmp).unwrap();
        Sidecar::default().save(&shot).unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(at(&lib, a), Some((47.6553, -122.3035, Some(56.0))));
        assert_eq!(chips(&lib), [yes(2)]);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Another tool's position, in the XMP beside a frame whose camera
    /// wrote none, is the frame's: taken up when the XMP arrives,
    /// followed when the tool moves it, gone with the file, and never
    /// written into our sidecar.
    #[test]
    fn another_tools_position_in_the_xmp_is_the_frames_while_none_is_set_here() {
        let dir = scratch("position-xmp");
        let frame = dir.join("frame.tif");
        write_frame(&frame, &A7, 1);
        let xmp = greycard_edit_io::xmp::long_path(&frame);
        let packet = |lat: &str| {
            format!(
                r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:exif="http://ns.adobe.com/exif/1.0/" exif:GPSLatitude="{lat}" exif:GPSLongitude="45,15.0E"/></rdf:RDF></x:xmpmeta>"#
            )
        };
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let at = |lib: &Library| -> Option<(f64, f64)> {
            lib.conn
                .query_row("SELECT pos_lat, pos_lon FROM files", [], |r| {
                    Ok(r.get::<_, Option<f64>>(0)?.zip(r.get(1)?))
                })
                .unwrap()
        };
        let has = |lib: &Library| -> usize {
            let id = lib.by_path(&frame).unwrap().unwrap().id;
            lib.ids_passing(&[id], &Filter::parse("has:gps").unwrap())
                .unwrap()
                .len()
        };
        assert_eq!((at(&lib), has(&lib)), (None, 0));

        std::fs::write(&xmp, packet("12,30.0N")).unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!((at(&lib), has(&lib)), (Some((12.5, 45.25)), 1));
        let ours = Sidecar::load_as_file(&frame).unwrap();
        assert!(ours.is_none_or(|s| s.meta.position.is_none()));

        // A longer packet, so the file's size tells the pass it changed.
        std::fs::write(&xmp, packet("13,30.00N")).unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(at(&lib), Some((13.5, 45.25)));

        // Withholding here hides another tool's XMP position without
        // removing it from the XMP.
        let mut withheld = Sidecar::default();
        withheld.meta.position = Some(MetaPlace::Withheld);
        withheld.save(&frame).unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!((at(&lib), has(&lib)), (None, 0));

        // Removing the sidecar lets the XMP's position stand again, and
        // removing the XMP drops it.
        std::fs::remove_file(Sidecar::find(&frame).unwrap()).unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!((at(&lib), has(&lib)), (Some((13.5, 45.25)), 1));

        std::fs::remove_file(&xmp).unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!((at(&lib), has(&lib)), (None, 0));
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Upgrading a schema 45 library adds the position columns and clears
    /// `sidecar_hash` so the next pass reads every sidecar and XMP once
    /// without opening any frame file. Camera-only rows resolve their
    /// position immediately through the generated columns.
    #[test]
    fn a_schema_45_library_learns_the_position_its_sidecars_set() {
        use crate::fixture::write_frame_at;
        use greycard_core::kept::{reads_of, unwatch_reads_under, watch_reads_under};
        let dir = scratch("migrate-45-position");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let frame = shoot_dir.join("frame.tif");
        let xmp_only = shoot_dir.join("xmp.tif");
        let bare = shoot_dir.join("bare.tif");
        let camera = greycard_core::exif::Position::new(47.6553, -122.3035, None).unwrap();
        write_frame(&frame, &R5, 1);
        write_frame(&xmp_only, &A7, 2);
        write_frame_at(&bare, &R5, 3, camera);
        let mut placed = Sidecar::default();
        placed.meta.position = Some(MetaPlace::At(Position::new(60.3913, 5.3221, None).unwrap()));
        placed.save(&frame).unwrap();
        std::fs::write(
            greycard_edit_io::xmp::long_path(&xmp_only),
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:exif="http://ns.adobe.com/exif/1.0/" exif:GPSLatitude="12,30.0N" exif:GPSLongitude="45,15.0E"/></rdf:RDF></x:xmpmeta>"#,
        )
        .unwrap();
        let at = |lib: &Library, path: &Path| -> Option<(f64, f64)> {
            let id = lib.by_path(path).unwrap().unwrap().id;
            lib.conn
                .query_row(
                    "SELECT pos_lat, pos_lon FROM files WHERE id = ?",
                    params![id],
                    |r| Ok(r.get::<_, Option<f64>>(0)?.zip(r.get(1)?)),
                )
                .unwrap()
        };
        let hash_null = |lib: &Library, path: &Path| -> bool {
            let id = lib.by_path(path).unwrap().unwrap().id;
            lib.conn
                .query_row(
                    "SELECT sidecar_hash IS NULL FROM files WHERE id = ?",
                    params![id],
                    |r| r.get(0),
                )
                .unwrap()
        };
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
            assert_eq!(at(&lib, &frame), Some((60.3913, 5.3221)));
            assert_eq!(at(&lib, &xmp_only), Some((12.5, 45.25)));
            assert_eq!(at(&lib, &bare), Some((47.6553, -122.3035)));
            lib.conn
                .execute_batch(&format!(
                    "{DROP_POSITION} PRAGMA user_version = {};",
                    crate::POSITION_FROM
                ))
                .unwrap();
        }
        let mut lib = Library::open(&db).unwrap();
        let version: i32 = lib
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, crate::SCHEMA_VERSION);
        assert_eq!((at(&lib, &frame), hash_null(&lib, &frame)), (None, true));
        assert_eq!(
            (at(&lib, &xmp_only), hash_null(&lib, &xmp_only)),
            (None, true)
        );
        assert_eq!(
            (at(&lib, &bare), hash_null(&lib, &bare)),
            (Some((47.6553, -122.3035)), true),
            "camera GPS works immediately through the generated columns"
        );
        watch_reads_under(&shoot_dir, Duration::ZERO);
        let report = lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        let opened = reads_of(&frame) + reads_of(&xmp_only) + reads_of(&bare);
        unwatch_reads_under(&shoot_dir);
        assert_eq!(opened, 0, "no frame file opened for the sidecar re-read");
        assert_eq!(report.added + report.changed, 0, "{report:?}");
        assert_eq!(
            (at(&lib, &frame), hash_null(&lib, &frame)),
            (Some((60.3913, 5.3221)), false)
        );
        assert_eq!(
            (at(&lib, &xmp_only), hash_null(&lib, &xmp_only)),
            (Some((12.5, 45.25)), false)
        );
        // Opened again, the step does not run again.
        drop(lib);
        let lib = Library::open(&db).unwrap();
        assert!(!hash_null(&lib, &frame));
        assert!(!hash_null(&lib, &xmp_only));
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A frame whose camera's GPS put it somewhere has that place in its
    /// row, its entry and its listing; one without has none. A schema 35
    /// library, from before the columns, reads every row's head again
    /// on the next pass, once, and learns the place.
    #[test]
    fn the_cameras_gps_is_kept_in_the_row_and_learned_by_a_schema_35_library() {
        use crate::fixture::write_frame_at;
        use greycard_edit::meta::Position;
        let dir = scratch("migrate-35-gps");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let placed = shoot_dir.join("placed.tif");
        let gps = greycard_core::exif::Position::new(50.829612, -0.857104, Some(-3.2)).unwrap();
        write_frame_at(&placed, &R5, 1, gps);
        let plain = shoot_dir.join("plain.tif");
        write_frame(&plain, &A7, 2);
        let want = Position::new(50.829612, -0.857104, Some(-3.2));
        // A row's name and its three GPS columns.
        type Place = (String, Option<f64>, Option<f64>, Option<f64>);
        let places = |lib: &Library| -> Vec<Place> {
            lib.conn
                .prepare("SELECT name, gps_lat, gps_lon, gps_alt FROM files ORDER BY name")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        };
        let read = [
            (
                "placed.tif".to_string(),
                Some(50.829612),
                Some(-0.857104),
                Some(-3.2),
            ),
            ("plain.tif".to_string(), None, None, None),
        ];
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
            assert_eq!(places(&lib), read, "a new row reads it with the EXIF");
            let entry = lib.by_path(&placed).unwrap().unwrap();
            assert_eq!(entry.exif.gps, want);
            let rows = lib
                .rows_of_with(&[placed.clone(), plain.clone()], &mut |p| p.to_path_buf())
                .unwrap();
            assert_eq!(rows[0].as_ref().unwrap().gps, want);
            assert_eq!(rows[1].as_ref().unwrap().gps, None);
            lib.conn
                .execute_batch(&format!(
                    "{DROP_POSITION} ALTER TABLE files DROP COLUMN gps_lat; ALTER TABLE files DROP COLUMN gps_lon; \
                     ALTER TABLE files DROP COLUMN gps_alt; PRAGMA user_version = 35;"
                ))
                .unwrap();
        }
        let mut lib = Library::open(&db).unwrap();
        assert!(places(&lib).iter().all(|(_, lat, ..)| lat.is_none()));
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        assert_eq!(places(&lib), read, "read again");
        let unread: i64 = lib
            .conn
            .query_row(
                "SELECT count(*) FROM files WHERE exif_unread IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(unread, 0, "and once");
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A Leica DNG indexed before the style reader read an M11's film
    /// style has its tags read and no maker; a schema 20 library marks
    /// it unread, so the next pass over its folder reads its tags, and
    /// leaves every other row alone: one with a maker (read since) and
    /// a Leica raw that is not a DNG.
    #[test]
    fn a_schema_20_library_marks_its_leica_dng_rows_unread() {
        let dir = scratch("migrate-20");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let (r5, r6, a7) = shoot(&shoot_dir);
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
            for (path, name, make, maker) in [
                (&r5, "a.DNG", "Leica Camera AG", None),
                (&r6, "b.DNG", "Leica Camera AG", Some("Leica")),
                (&a7, "c.RWL", "LEICA", None),
            ] {
                lib.conn
                    .execute(
                        "UPDATE files SET name = ?, make = ?, maker = ?, style_read = 1 \
                         WHERE path = ?",
                        params![name, make, maker, path_bytes(path)],
                    )
                    .unwrap();
            }
            lib.conn.execute_batch("PRAGMA user_version = 20;").unwrap();
        }
        let lib = Library::open(&db).unwrap();
        let version: i32 = lib
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, crate::SCHEMA_VERSION);
        let unread: Vec<String> = lib
            .conn
            .prepare("SELECT name FROM files WHERE style_read = 0 ORDER BY name")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        // The step from 31 reads every DNG row again, the one
        // with a maker too.
        assert_eq!(unread, ["a.DNG", "b.DNG"]);
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A Ricoh GR DNG indexed before the style reader read its Image
    /// Control has its tags read and no maker; a schema 30 library marks
    /// it unread, so the next pass over its folder reads its tags, and
    /// leaves every other row alone: one with a maker (read since) and
    /// a Ricoh raw that is not a DNG.
    #[test]
    fn a_schema_30_library_marks_its_ricoh_dng_rows_unread() {
        let dir = scratch("migrate-30");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let (r5, r6, a7) = shoot(&shoot_dir);
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
            for (path, name, make, maker) in [
                (&r5, "a.DNG", "RICOH IMAGING COMPANY, LTD.", None),
                (&r6, "b.DNG", "Ricoh", Some("Ricoh")),
                (&a7, "c.PEF", "Ricoh", None),
            ] {
                lib.conn
                    .execute(
                        "UPDATE files SET name = ?, make = ?, maker = ?, style_read = 1 \
                         WHERE path = ?",
                        params![name, make, maker, path_bytes(path)],
                    )
                    .unwrap();
            }
            lib.conn.execute_batch("PRAGMA user_version = 30;").unwrap();
        }
        let lib = Library::open(&db).unwrap();
        let version: i32 = lib
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, crate::SCHEMA_VERSION);
        let unread: Vec<String> = lib
            .conn
            .prepare("SELECT name FROM files WHERE style_read = 0 ORDER BY name")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        // The step from 31 reads every DNG row again, the one
        // with a maker too.
        assert_eq!(unread, ["a.DNG", "b.DNG"]);
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A DNG may now have a camera frame (a merged panorama's mask): a
    /// schema 31 library marks every DNG row's tags unread, a failed
    /// read's mark cleared too, so the next pass reads its head once;
    /// any other raw's row is left as it was.
    #[test]
    fn a_schema_31_library_marks_its_dng_rows_unread() {
        let dir = scratch("migrate-31");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let (r5, r6, a7) = shoot(&shoot_dir);
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
            for (path, name, failed) in [
                (&r5, "a.DNG", None),
                (&r6, "b.dng", Some("0.14.1")),
                (&a7, "c.PEF", Some("0.14.1")),
            ] {
                lib.conn
                    .execute(
                        "UPDATE files SET name = ?, style_read = 1, style_failed = ? WHERE path = ?",
                        params![name, failed, path_bytes(path)],
                    )
                    .unwrap();
            }
            lib.conn.execute_batch("PRAGMA user_version = 31;").unwrap();
        }
        let lib = Library::open(&db).unwrap();
        let rows: Vec<(String, i64, Option<String>)> = lib
            .conn
            .prepare("SELECT name, style_read, style_failed FROM files ORDER BY name")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            rows,
            [
                ("a.DNG".to_string(), 0, None),
                ("b.dng".to_string(), 0, None),
                ("c.PEF".to_string(), 1, Some("0.14.1".to_string())),
            ]
        );
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// An ORF a schema 15 build read before it knew Gradation Auto is
    /// held as no style; a schema 15 library marks every Olympus and
    /// OM System row with no style unread, so the next pass reads its
    /// tags again, and leaves every other maker's row alone. The step
    /// from 16 after it marks the one with a style too, for its camera
    /// frame.
    #[test]
    fn a_schema_15_library_marks_its_olympus_rows_unread() {
        let dir = scratch("migrate-15");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let (r5, r6, a7) = shoot(&shoot_dir);
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
            // As a schema 15 build left them: an Auto frame with its
            // maker and no style, an ORF of the older Make with a style,
            // a Canon raw with none, every one read.
            for (path, name, make, maker, style) in [
                (
                    &r5,
                    "a.ORF",
                    "OM Digital Solutions",
                    "OM Digital Solutions",
                    None,
                ),
                (
                    &r6,
                    "b.ORF",
                    "OLYMPUS IMAGING CORP.",
                    "Olympus",
                    Some("Olympus Vivid"),
                ),
                (&a7, "c.CR3", "Canon", "Canon", None),
            ] {
                lib.conn
                    .execute(
                        "UPDATE files SET name = ?, make = ?, maker = ?, style = ?, \
                         style_read = 1 WHERE path = ?",
                        params![name, make, maker, style, path_bytes(path)],
                    )
                    .unwrap();
            }
            lib.conn.execute_batch("PRAGMA user_version = 15;").unwrap();
        }
        let lib = Library::open(&db).unwrap();
        let version: i32 = lib
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, crate::SCHEMA_VERSION);
        assert_eq!(lib.styles_unread(None).unwrap(), 2);
        let unread: Vec<String> = lib
            .conn
            .prepare("SELECT name FROM files WHERE style_read = 0 ORDER BY name")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(unread, ["a.ORF", "b.ORF"]);
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A row marked unread whose maker's tags will not read now keeps
    /// what it held: its style, its frame, and the mark, to be read at
    /// a later pass. Nothing it held is written over with nothing.
    #[test]
    fn a_row_whose_tags_will_not_read_again_keeps_its_style() {
        let dir = scratch("style-kept");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        // A TIFF header whose first directory is past the end: the tags
        // will not read.
        let broken = shoot_dir.join("P.ORF");
        let mut bytes = b"II*\0\x00\x00\x00\x7f".to_vec();
        bytes.resize(4096, 0);
        std::fs::write(&broken, &bytes).unwrap();
        assert_eq!(read_style(&broken), Read::Nothing, "the read fails");
        // Read ahead (a share's pass), the failure is carried as a read
        // made, so the pass does not read the share a second time.
        let m = std::fs::metadata(&broken).unwrap();
        let hint = Row {
            id: 1,
            size: m.len(),
            mtime: mtime_of(&m),
            sidecar: None,
            sidecar_hash: None,
            sidecar_size: None,
            missing: false,
            style_read: false,
            style_failed: false,
            exif_unread: false,
            mosaic_read: true,
            lift_read: true,
            camera_stars: Some(0),
            camera_words: Some(Meta::default()),
            made_from: None,
            edited: false,
            develop_key: None,
            hash: String::new(),
        };
        assert!(matches!(
            read_ahead(&broken, Some(hint), false).style,
            Some(Read::Nothing)
        ));
        let held = "8 8 5184 3888 8 224 5184 3456 1";
        let mut lib = Library::open(&db).unwrap();
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        lib.conn
            .execute(
                "UPDATE files SET maker = 'Olympus', style = 'Olympus Vivid', style_read = 0, \
                 camera_frame = ? WHERE path = ?",
                params![held, path_bytes(&broken)],
            )
            .unwrap();
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        let row: (Option<String>, Option<String>, Option<String>, i64) = lib
            .conn
            .query_row(
                "SELECT maker, style, camera_frame, style_read FROM files WHERE path = ?",
                params![path_bytes(&broken)],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(
            row,
            (
                Some("Olympus".into()),
                Some("Olympus Vivid".into()),
                Some(held.into()),
                0
            )
        );
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A row whose maker's tags were read and found wanting is not read
    /// again at the next pass while the file and the readers are as they
    /// were; a change of the file's mtime, or a build of another version,
    /// reads it again.
    #[test]
    fn a_failed_read_of_an_unchanged_file_is_not_made_again() {
        let dir = scratch("style-failed");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let broken = shoot_dir.join("P.ORF");
        let mut bytes = b"II*\0\x00\x00\x00\x7f".to_vec();
        bytes.resize(4096, 0);
        std::fs::write(&broken, &bytes).unwrap();
        let reads = || {
            STYLE_READS
                .lock()
                .unwrap()
                .get(&broken)
                .copied()
                .unwrap_or(0)
        };
        let failed = |lib: &Library| -> Option<String> {
            lib.conn
                .query_row(
                    "SELECT style_failed FROM files WHERE path = ?",
                    params![path_bytes(&broken)],
                    |r| r.get(0),
                )
                .unwrap()
        };
        let mut lib = Library::open(&dir.join("library.sqlite")).unwrap();
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        let unread = |lib: &Library| {
            lib.conn
                .execute(
                    "UPDATE files SET style_read = 0 WHERE path = ?",
                    params![path_bytes(&broken)],
                )
                .unwrap();
        };
        unread(&lib);
        assert_eq!(lib.styles_unread(None).unwrap(), 1);
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        assert_eq!(reads(), 1);
        assert_eq!(failed(&lib).as_deref(), Some(READERS));
        assert_eq!(lib.styles_unread(None).unwrap(), 0);
        // The same file, the same build: not read.
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        assert_eq!(reads(), 1);
        // Another build's failure: read again, once.
        lib.conn
            .execute(
                "UPDATE files SET style_failed = '0.0.0' WHERE path = ?",
                params![path_bytes(&broken)],
            )
            .unwrap();
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        assert_eq!(reads(), 2);
        // The file changed: probed again, the failure gone, and read
        // again when its tags are next wanted.
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(&broken)
            .unwrap()
            .set_modified(later)
            .unwrap();
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        assert_eq!(failed(&lib), None);
        unread(&lib);
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        assert_eq!(reads(), 3);
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A read an I/O error cut short is the disk's, not the file's: an
    /// I/O error, and asked again only after a wait; one that completed
    /// and found nothing is the file's.
    #[test]
    fn an_io_error_is_not_taken_for_a_file_that_says_nothing() {
        let dir = scratch("io-read");
        let gone = dir.join("gone.ORF");
        assert_eq!(read_mosaic(&gone), Read::Io);
        assert_eq!(read_style(&gone), Read::Io);
        assert!(!io_wanted(&gone), "waits before it is asked again");
        let broken = dir.join("P.ORF");
        let mut bytes = b"II*\0\x00\x00\x00\x7f".to_vec();
        bytes.resize(4096, 0);
        std::fs::write(&broken, &bytes).unwrap();
        assert_eq!(read_mosaic(&broken), Read::Nothing);
        assert!(io_wanted(&broken));
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A row whose mosaic a read cut short by an I/O error left unread
    /// is not written `unknown`: it stays unread for a later pass, which
    /// reads it once the file reads; one that completed with nothing is
    /// `unknown` and not read again.
    #[cfg(unix)]
    #[test]
    fn a_mosaic_an_io_error_cut_short_stays_unread() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("io-mosaic");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let broken = shoot_dir.join("P.ORF");
        let mut bytes = b"II*\0\x00\x00\x00\x7f".to_vec();
        bytes.resize(4096, 0);
        std::fs::write(&broken, &bytes).unwrap();
        let mut lib = Library::open(&dir.join("library.sqlite")).unwrap();
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        let mosaic = |lib: &Library| -> Option<String> {
            lib.conn
                .query_row(
                    "SELECT mosaic FROM files WHERE path = ?",
                    params![path_bytes(&broken)],
                    |r| r.get(0),
                )
                .unwrap()
        };
        let set = |mode| {
            std::fs::set_permissions(&broken, std::fs::Permissions::from_mode(mode)).unwrap()
        };
        lib.conn
            .execute(
                "UPDATE files SET mosaic = NULL WHERE path = ?",
                params![path_bytes(&broken)],
            )
            .unwrap();
        set(0o000);
        if std::fs::read(&broken).is_ok() {
            // Run with the power to read anything: nothing to test.
            set(0o644);
            drop(lib);
            greycard_core::testing::remove_dir_retry(&dir);
            return;
        }
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        assert_eq!(mosaic(&lib), None, "left unread");
        assert!(!io_wanted(&broken));
        set(0o644);
        // The wait over, the file reads: completed, and said nothing.
        IO_FAILED.lock().unwrap().remove(&broken);
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        assert_eq!(mosaic(&lib).as_deref(), Some("unknown"));
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A new file whose probe an I/O error cuts short is listed all the
    /// same, marked for its EXIF to be read again; the pass after the
    /// wait reads it and clears the mark, and none before it does.
    #[test]
    fn a_new_file_whose_probe_is_cut_short_is_listed_and_read_again() {
        let dir = scratch("io-probe");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let tif = shoot_dir.join("a.tif");
        image::RgbImage::new(2, 2).save(&tif).unwrap();
        let mut lib = Library::open(&dir.join("library.sqlite")).unwrap();
        let row = |lib: &Library| -> Option<(Option<i64>, Option<String>)> {
            use rusqlite::OptionalExtension;
            lib.conn
                .query_row(
                    "SELECT exif_unread, mosaic FROM files WHERE path = ?",
                    params![path_bytes(&tif)],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .unwrap()
        };
        PROBE_CUT.lock().unwrap().insert(tif.clone(), true);
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        PROBE_CUT.lock().unwrap().remove(&tif);
        let (unread, cut_mosaic) = row(&lib).expect("listed");
        assert_eq!(unread, Some(1));
        assert!(!io_wanted(&tif));
        // Inside the wait: not read again.
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        assert_eq!(row(&lib).unwrap(), (Some(1), cut_mosaic.clone()));
        // The wait over: read, and the mark gone.
        IO_FAILED.lock().unwrap().remove(&tif);
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        let (unread, mosaic) = row(&lib).unwrap();
        assert_eq!(unread, None);
        assert_eq!(
            mosaic.as_deref(),
            Some(FileMosaic::text(Some(FileMosaic::NotMosaic)))
        );
        assert_ne!(mosaic, cut_mosaic);
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A row marked unread whose probe the file refuses keeps the EXIF
    /// it has, its make, model, and date, and loses the mark, so it is
    /// not probed again.
    #[test]
    fn a_marked_row_the_file_will_not_probe_keeps_its_exif() {
        let dir = scratch("refused-probe");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let tif = shoot_dir.join("a.tif");
        image::RgbImage::new(2, 2).save(&tif).unwrap();
        let mut lib = Library::open(&dir.join("library.sqlite")).unwrap();
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        lib.conn
            .execute(
                "UPDATE files SET make = 'Panasonic', model = 'DC-G9', \
                 taken = '2024-05-01T10:00:00', exif_unread = 1 WHERE path = ?",
                params![path_bytes(&tif)],
            )
            .unwrap();
        PROBE_CUT.lock().unwrap().insert(tif.clone(), false);
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        PROBE_CUT.lock().unwrap().remove(&tif);
        let got: (Option<String>, Option<String>, Option<String>, Option<i64>) = lib
            .conn
            .query_row(
                "SELECT make, model, taken, exif_unread FROM files WHERE path = ?",
                params![path_bytes(&tif)],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(
            got,
            (
                Some("Panasonic".into()),
                Some("DC-G9".into()),
                Some("2024-05-01T10:00:00".into()),
                None
            )
        );
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A schema 23 library's Panasonic and Olympus or OM rows with no
    /// lens are marked for their EXIF to be read again, the others not;
    /// the next pass reads each once, keeping its hash and focus, and
    /// the one after reads none.
    #[test]
    fn a_schema_23_library_reads_the_lens_of_its_panasonic_and_om_rows_again() {
        let dir = scratch("migrate-23");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let names = ["a.tif", "b.tif", "c.tif", "d.tif", "e.tif"];
        for n in names {
            image::RgbImage::new(2, 2).save(shoot_dir.join(n)).unwrap();
        }
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
            lib.conn
                .execute_batch(
                    "UPDATE files SET make = 'Panasonic', lens = NULL WHERE name = 'a.tif';
                     UPDATE files SET make = 'OLYMPUS IMAGING CORP.', lens = '' WHERE name = 'b.tif';
                     UPDATE files SET make = 'OM Digital Solutions', lens = NULL WHERE name = 'c.tif';
                     UPDATE files SET make = 'Panasonic', lens = 'LUMIX G 20/F1.7' WHERE name = 'd.tif';
                     UPDATE files SET make = 'Canon', lens = NULL WHERE name = 'e.tif';
                     ALTER TABLE files DROP COLUMN exif_unread;
                     PRAGMA user_version = 23;",
                )
                .unwrap();
        }
        let mut lib = Library::open(&db).unwrap();
        let marked = |lib: &Library| -> Vec<(String, Option<i64>, Option<String>)> {
            lib.conn
                .prepare("SELECT name, exif_unread, make FROM files ORDER BY name")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        };
        let got = marked(&lib);
        let unread: Vec<_> = got.iter().map(|(n, u, _)| (n.as_str(), *u)).collect();
        assert_eq!(
            unread,
            [
                ("a.tif", Some(1)),
                ("b.tif", Some(1)),
                ("c.tif", Some(1)),
                ("d.tif", None),
                ("e.tif", None)
            ]
        );
        // Set here: a later step clears a TIFF's score.
        lib.conn
            .execute("UPDATE files SET focus = 0.5 WHERE name = 'a.tif'", [])
            .unwrap();
        let hash_a: String = lib
            .conn
            .query_row("SELECT hash FROM files WHERE name = 'a.tif'", [], |r| {
                r.get(0)
            })
            .unwrap();
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        let got = marked(&lib);
        // Read again: the picture's own (no make), the mark gone; the
        // others as they were.
        assert!(got.iter().all(|(_, u, _)| u.is_none()), "{got:?}");
        assert_eq!(got[0].2.as_deref().unwrap_or_default(), "");
        assert_eq!(got[3].2.as_deref(), Some("Panasonic"));
        assert_eq!(got[4].2.as_deref(), Some("Canon"));
        let (hash, focus): (String, Option<f64>) = lib
            .conn
            .query_row(
                "SELECT hash, focus FROM files WHERE name = 'a.tif'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((hash, focus), (hash_a, Some(0.5)));
        // Once: a second pass reads none, the make set back staying.
        lib.conn
            .execute(
                "UPDATE files SET make = 'Panasonic' WHERE name = 'a.tif'",
                [],
            )
            .unwrap();
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        assert_eq!(marked(&lib)[0].2.as_deref(), Some("Panasonic"));
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A schema 16 library gains the camera's frame: every Olympus and
    /// OM System row is marked unread, and the next pass reads its tags
    /// (the maker note, from the file's head) and fills the column, a
    /// frame shot at 3:2 with its frame and one at 4:3 with none. An
    /// edit with no crop on the 3:2 frame has its key taken anew with
    /// the frame in it. The step met again on a library that has the
    /// column adds nothing twice.
    #[test]
    fn a_schema_16_library_reads_the_cameras_frame_of_its_olympus_rows() {
        use greycard_core::raw::CameraFrame;
        use greycard_edit::Edit;
        let held = lens_name_held();
        let dir = scratch("migrate-16");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let area = [8, 8, 5184, 3888];
        let (framed, whole) = (shoot_dir.join("P1.ORF"), shoot_dir.join("P2.ORF"));
        let head = greycard_core::testing::olympus_head;
        std::fs::write(&framed, head(1, area, [0, 216, 5183, 3671])).unwrap();
        std::fs::write(&whole, head(1, area, [0, 0, 5183, 3887])).unwrap();
        let mut brightened = Edit::default();
        brightened.light.exposure = 0.7;
        Sidecar {
            line: greycard_edit::Line::of(brightened.clone(), 0).unwrap(),
            ..Sidecar::default()
        }
        .save(&framed)
        .unwrap();
        let unframed = greycard_edit_io::key::develop_key(&brightened, None);
        let row = |lib: &Library, p: &Path| -> (Option<String>, Option<i64>) {
            lib.conn
                .query_row(
                    "SELECT camera_frame, develop_key FROM files WHERE path = ?",
                    params![path_bytes(p)],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap()
        };
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
            // As a schema 16 build left them: read, a maker of theirs
            // (the head is no raw the decoder opens, so the make is set
            // here), no column, and the edit's key without the frame.
            lib.conn
                .execute(
                    "UPDATE files SET make = 'OM Digital Solutions', style_read = 1, \
                     develop_key = CASE WHEN develop_key IS NULL THEN NULL ELSE ? END",
                    params![unframed as i64],
                )
                .unwrap();
            lib.conn
                .execute_batch(
                    "ALTER TABLE files DROP COLUMN camera_frame; PRAGMA user_version = 16;",
                )
                .unwrap();
        }
        let mut lib = Library::open(&db).unwrap();
        let version: i32 = lib
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, crate::SCHEMA_VERSION);
        let unread: Vec<String> = lib
            .conn
            .prepare("SELECT name FROM files WHERE style_read = 0 ORDER BY name")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(unread, ["P1.ORF", "P2.ORF"]);
        assert_eq!(row(&lib, &framed), (None, Some(unframed as i64)));
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        let frame = greycard_core::decode::camera_frame_path(&framed)
            .unwrap()
            .expect("a 3:2 frame");
        let (text, key) = row(&lib, &framed);
        assert_eq!(
            text.as_deref().and_then(CameraFrame::from_text),
            Some(frame)
        );
        assert_eq!(
            key,
            Some(greycard_edit::key::framed_key(unframed, true, false, Some(&frame)) as i64),
            "the key taken anew with the frame"
        );
        assert_ne!(key, Some(unframed as i64));
        assert_eq!(row(&lib, &whole), (None, None), "4:3: no frame, no edit");
        // A library of this schema marked back to 16 comes up again,
        // the column kept.
        lib.conn.execute_batch("PRAGMA user_version = 16;").unwrap();
        drop(lib);
        let lib = Library::open(&db).unwrap();
        assert_eq!(row(&lib, &framed).0, text);
        drop(lib);
        drop(held);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A schema 33 library gains `bracket` and `shot`: every Olympus
    /// and OM System row is marked unread, and the next pass reads its
    /// maker note once and fills them for a focus bracket's shots and
    /// for nothing else. The step met again on a library that has the
    /// columns adds nothing twice.
    #[test]
    fn a_schema_33_library_reads_the_sequence_of_its_olympus_rows() {
        use crate::fixture::{R5, write_frame};
        use greycard_core::testing::olympus_head_with;
        let held = lens_name_held();
        let dir = scratch("migrate-33");
        let db = dir.join("library.sqlite");
        let shoot = dir.join("shoot");
        std::fs::create_dir_all(&shoot).unwrap();
        let (area, whole) = ([8, 8, 5184, 3888], [0, 0, 5183, 3887]);
        let bracket = |shot: u16| olympus_head_with(1, area, whole, Some(&[5, shot, 64, 0, 4, 39]));
        let (p1, p2, single, tif) = (
            shoot.join("P1.ORF"),
            shoot.join("P2.ORF"),
            shoot.join("P3.ORF"),
            shoot.join("a.tif"),
        );
        std::fs::write(&p1, bracket(1)).unwrap();
        std::fs::write(&p2, bracket(2)).unwrap();
        std::fs::write(&single, olympus_head_with(1, area, whole, Some(&[]))).unwrap();
        write_frame(&tif, &R5, 1);
        type Columns = (String, Option<String>, Option<i64>, i64);
        let rows = |lib: &Library| -> Vec<Columns> {
            lib.conn
                .prepare("SELECT name, bracket, shot, style_read FROM files ORDER BY name")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        };
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot, &mut quiet()).unwrap();
            // As a schema 33 build left them: read, a maker of theirs
            // (the heads are no raws the decoder opens, so the make is
            // set here), and no columns.
            lib.conn
                .execute_batch(
                    "UPDATE files SET style_read = 1;
                     UPDATE files SET make = 'OM Digital Solutions' WHERE name LIKE '%.ORF';
                     ALTER TABLE files DROP COLUMN bracket;
                     ALTER TABLE files DROP COLUMN shot;
                     PRAGMA user_version = 33;",
                )
                .unwrap();
        }
        let mut lib = Library::open(&db).unwrap();
        let version: i32 = lib
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, crate::SCHEMA_VERSION);
        let none = |name: &str, read| (name.to_string(), None, None, read);
        assert_eq!(
            rows(&lib),
            [
                none("P1.ORF", 0),
                none("P2.ORF", 0),
                none("P3.ORF", 0),
                none("a.tif", 1)
            ],
            "the rows kept, the Olympus ones alone unread"
        );
        lib.index_folder(&shoot, &mut quiet()).unwrap();
        let focus = |name: &str, shot| (name.to_string(), Some("focus".to_string()), Some(shot), 1);
        let read = [
            focus("P1.ORF", 1),
            focus("P2.ORF", 2),
            none("P3.ORF", 1),
            none("a.tif", 1),
        ];
        assert_eq!(rows(&lib), read);
        // Once: a second pass reads none.
        let reads = || {
            let reads = STYLE_READS.lock().unwrap();
            [&p1, &p2, &single, &tif].map(|p| reads.get(p).copied().unwrap_or(0))
        };
        let before = reads();
        assert_eq!(before[..3], [1, 1, 1]);
        lib.index_folder(&shoot, &mut quiet()).unwrap();
        assert_eq!(reads(), before);
        // A library of this schema marked back to 33 comes up again,
        // the columns kept, and its Olympus rows read once more.
        lib.conn.execute_batch("PRAGMA user_version = 33;").unwrap();
        drop(lib);
        let mut lib = Library::open(&db).unwrap();
        assert_eq!(
            rows(&lib)[0],
            (read[0].0.clone(), read[0].1.clone(), read[0].2, 0)
        );
        lib.index_folder(&shoot, &mut quiet()).unwrap();
        assert_eq!(rows(&lib), read);
        drop(lib);
        drop(held);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A schema 17 library forgets its DNGs' focus scores and looks,
    /// made from the first preview listed, and keeps every other file's.
    #[test]
    fn a_schema_17_library_scores_its_dngs_again() {
        let dir = scratch("migrate-17");
        let db = dir.join("library.sqlite");
        let shoot = dir.join("shoot");
        std::fs::create_dir_all(&shoot).unwrap();
        for name in ["a.DNG", "b.dng", "c.CR3"] {
            std::fs::write(shoot.join(name), b"not a raw").unwrap();
        }
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot, &mut quiet()).unwrap();
            lib.conn
                .execute_batch(
                    "UPDATE files SET focus = 0.5;
                     INSERT INTO looks (file, mtime, signature, focus)
                         SELECT id, mtime, x'00', 0.5 FROM files;
                     PRAGMA user_version = 17;",
                )
                .unwrap();
        }
        let lib = Library::open(&db).unwrap();
        let rows: Vec<(String, Option<f64>, bool)> = lib
            .conn
            .prepare(
                "SELECT name, focus, EXISTS (SELECT 1 FROM looks WHERE looks.file = files.id)
                 FROM files ORDER BY name",
            )
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            rows,
            [
                ("a.DNG".to_string(), None, false),
                ("b.dng".to_string(), None, false),
                ("c.CR3".to_string(), Some(0.5), true),
            ]
        );
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A schema 44 library forgets the focus scores and looks of the
    /// pictures that may decode to linear floats, which were taken for
    /// sRGB's values, and keeps every other file's.
    #[test]
    fn a_schema_44_library_scores_its_float_pictures_again() {
        let dir = scratch("migrate-44-picture-color");
        let db = dir.join("library.sqlite");
        let shoot = dir.join("shoot");
        std::fs::create_dir_all(&shoot).unwrap();
        let again = ["a.TIF", "b.tiff", "c.jxl", "d.HEIC", "e.heif", "f.hif"];
        let kept = ["g.jpg", "h.JPEG", "i.png", "j.dng", "k.CR3"];
        {
            let mut lib = Library::open(&db).unwrap();
            for name in again.iter().chain(&kept) {
                // Rows alone: a HEIF is listed only where one is read.
                lib.conn
                    .execute(
                        "INSERT INTO files (path, folder, folder_text, name, size, mtime, hash) \
                         VALUES (?1, x'2f', '/', ?1, 1, 1, ?1)",
                        [name],
                    )
                    .unwrap();
            }
            lib.conn_mut()
                .execute_batch(&format!(
                    "UPDATE files SET focus = 0.5;
                     INSERT INTO looks (file, mtime, signature, focus)
                         SELECT id, mtime, x'00', 0.5 FROM files;
                     PRAGMA user_version = {};",
                    crate::PICTURE_COLOR_FROM
                ))
                .unwrap();
        }
        let lib = Library::open(&db).unwrap();
        let rows: Vec<(String, Option<f64>, bool)> = lib
            .conn
            .prepare(
                "SELECT name, focus, EXISTS (SELECT 1 FROM looks WHERE looks.file = files.id)
                 FROM files ORDER BY id",
            )
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let want: Vec<(String, Option<f64>, bool)> = again
            .iter()
            .map(|n| (n.to_string(), None, false))
            .chain(kept.iter().map(|n| (n.to_string(), Some(0.5), true)))
            .collect();
        assert_eq!(rows, want);
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// On a network mount only a CR3's or a RAF's preview is read, from
    /// the file's ends: a NEF stays unscored after the pass and the
    /// scorer, and a CR3 is read (this one, a picture under a raw's
    /// name, has no preview to find, and is stored so).
    #[test]
    fn on_a_network_mount_only_a_preview_from_the_ends_is_scored() {
        let dir = scratch("focus-far");
        let shoot = dir.join("share");
        std::fs::create_dir_all(&shoot).unwrap();
        let (nef, cr3, tif) = (
            shoot.join("a.NEF"),
            shoot.join("b.CR3"),
            shoot.join("c.tif"),
        );
        for p in [&nef, &cr3, &tif] {
            checker(p, 20000);
        }
        let mut lib = Library::open(&dir.join("library.sqlite")).unwrap();
        let on = shoot.clone();
        lib.set_network(move |p| p.starts_with(&on), Default::default());
        lib.index_folder(&shoot, &mut quiet()).unwrap();
        let report = score_all(&mut lib);
        assert_eq!(report.scored, 1, "{report:?}");
        assert_eq!(focus_column(&lib, &nef), None, "left for good");
        assert_eq!(focus_column(&lib, &tif), None, "a picture is read whole");
        assert!(focus_column(&lib, &cr3).is_some(), "read from its ends");
        // Asked again, nothing more.
        assert_eq!(score_all(&mut lib).scored, 0);
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A network read that does not answer holds its share: the next
    /// sweep asks it nothing, the reader not called again, and once the
    /// read comes back the sweep after scores the file.
    #[test]
    fn a_share_whose_score_read_hangs_is_asked_nothing_until_it_answers() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        let dir = scratch("focus-hung");
        let shoot = dir.join("share").join("shoot");
        std::fs::create_dir_all(&shoot).unwrap();
        let cr3 = shoot.join("a.CR3");
        checker(&cr3, 20000);
        let mut lib = Library::open(&dir.join("library.sqlite")).unwrap();
        let on = dir.join("share");
        lib.set_network(move |p| p.starts_with(&on), Default::default());
        lib.index_folder(&shoot, &mut quiet()).unwrap();
        let (held, calls) = (
            Arc::new(AtomicBool::new(true)),
            Arc::new(AtomicUsize::new(0)),
        );
        let reader: crate::score::Reader = {
            let (held, calls) = (held.clone(), calls.clone());
            Arc::new(move |_: &Path| {
                calls.fetch_add(1, Ordering::SeqCst);
                while held.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Some(0.5)
            })
        };
        let sweep = |lib: &mut Library| {
            crate::score::score_with(
                lib,
                2,
                &|| false,
                &mut |_| {},
                &reader,
                Duration::from_millis(100),
            )
            .unwrap()
            .scored
        };
        assert_eq!(sweep(&mut lib), 0, "given up on");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(sweep(&mut lib), 0, "held");
        assert_eq!(calls.load(Ordering::SeqCst), 1, "the share asked nothing");
        // Back: the next sweep asks it again and scores the file.
        held.store(false, Ordering::SeqCst);
        let mut scored = 0;
        for _ in 0..200 {
            scored = sweep(&mut lib);
            if scored > 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(scored, 1);
        assert_eq!(focus_column(&lib, &cr3), Some(0.5));
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A schema 11 library comes up with the shift's columns and its
    /// rows kept, and the next pass reads a shift a sidecar already
    /// carried.
    #[test]
    fn a_schema_11_library_is_brought_up_and_reads_the_shifts_already_there() {
        let dir = scratch("migrate-11");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let [_, _, b1, _] = two_bodies(&shoot_dir);
        shift_by(std::slice::from_ref(&b1), 300);
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
            // Back to schema 11, as an older build left it: the shift
            // never read.
            lib.conn_mut()
                .execute_batch(
                    "DROP INDEX files_taken_at;
                     ALTER TABLE files DROP COLUMN taken_at;
                     ALTER TABLE files DROP COLUMN shift; ALTER TABLE files DROP COLUMN focus;
                     PRAGMA user_version = 11;",
                )
                .unwrap();
        }
        let mut lib = Library::open(&db).unwrap();
        let version: i32 = lib
            .conn_mut()
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, crate::SCHEMA_VERSION);
        assert_eq!(lib.len().unwrap(), 4);
        let e = lib.by_path(&b1).unwrap().unwrap();
        assert_eq!((e.meta.time_shift, e.taken_at.clone()), (0, e.exif.taken));
        let report = lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        assert_eq!(report.added + report.changed, 0, "{report:?}");
        let e = lib.by_path(&b1).unwrap().unwrap();
        assert_eq!(e.meta.time_shift, 300);
        assert_eq!(e.taken_at.as_deref(), Some("2026-09-20 00:01:00"));
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The upgrade's pass over rows from before the column reads each
    /// file's description once, and stops between batches like the rest
    /// of a pass: rows past the stop stay unread, and the next pass
    /// takes them up.
    #[test]
    fn the_upgrades_mosaic_reads_stop_with_the_pass() {
        use crate::fixture::write_mosaic_dng;
        let dir = scratch("mosaic-upgrade");
        for i in 0..(BATCH + 10) {
            write_mosaic_dng(&dir.join(format!("f{i:03}.dng")), "RGGB");
        }
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        lib.conn
            .execute("UPDATE files SET mosaic = NULL", [])
            .unwrap();
        let unread = |lib: &Library| -> i64 {
            lib.conn
                .query_row("SELECT count(*) FROM files WHERE mosaic IS NULL", [], |r| {
                    r.get(0)
                })
                .unwrap()
        };
        let first = lib
            .index_folder_until(&dir, &mut quiet(), &|| true)
            .unwrap();
        assert!(first.stopped, "{first:?}");
        assert_eq!(unread(&lib), 10, "a batch read, the rest left for later");
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(unread(&lib), 0);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A DNG whose CFA repeat is out of shape (65535 a side, or none)
    /// is refused by rawler's DNG decoder before the repeat is
    /// allocated, its metadata with it: one file's error each, beside
    /// the folder indexed. (A raw whose metadata reads and whose image
    /// description does not keeps its EXIF: `decode::MosaicRead::Unknown`,
    /// tested in the engine.)
    #[test]
    fn a_dng_with_a_cfa_out_of_shape_is_one_files_error() {
        use crate::fixture::{patch_short_tag, write_mosaic_dng};
        let dir = scratch("mosaic-damaged");
        let (huge, zero) = (dir.join("huge.dng"), dir.join("zero.dng"));
        for p in [&huge, &zero] {
            write_mosaic_dng(p, "RGGB");
        }
        assert!(patch_short_tag(&huge, 33421, &[65535, 65535]) >= 1);
        assert!(patch_short_tag(&zero, 33421, &[0, 0]) >= 1);
        let mut lib = Library::open_in_memory().unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.added, 2, "{report:?}");
        assert_eq!(report.errors.len(), 2, "{:?}", report.errors);
        for (path, why) in &report.errors {
            assert!(
                why.contains("CFARepeatPatternDim"),
                "{}: {why}",
                path.display()
            );
        }
        for p in [&huge, &zero] {
            assert_eq!(lib.by_path(p).unwrap().unwrap().exif, Exif::default());
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// `!=` leaves a file that does not say out, on every kind of
    /// field: a JPEG with no EXIF is not "not ISO 100", it is
    /// unknown, and a listing of "everything but ISO 100" that
    /// carried it would surprise.
    #[test]
    fn not_equals_leaves_the_unknown_out_on_every_field() {
        let dir = scratch("unknown");
        shoot(&dir);
        // A picture with no EXIF at all.
        let bare = dir.join("bare.png");
        image::RgbImage::new(2, 2).save(&bare).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.added, 4, "{report:?}");
        // Nothing of the EXIF; a picture is no mosaic.
        assert_eq!(
            lib.by_path(&bare).unwrap().unwrap().exif,
            Exif {
                mosaic: Some(FileMosaic::NotMosaic),
                ..Exif::default()
            }
        );
        assert_eq!(names(&lib, "iso!=100"), ["a7.tif", "r6.tif"]);
        assert_eq!(names(&lib, "aperture!=2.8"), ["r5.tif", "r6.tif"]);
        assert_eq!(names(&lib, "focal!=50"), ["a7.tif", "r5.tif"]);
        assert_eq!(names(&lib, "date!=2024"), ["a7.tif", "r6.tif"]);
        assert_eq!(
            names(&lib, "lens!=\"RF50mm F1.8 STM\""),
            ["a7.tif", "r5.tif"]
        );
        // An empty camera is an empty string, which `make!=canon`
        // could see as "not Canon"; it is unknown and stays out.
        assert_eq!(names(&lib, "make!=canon"), ["a7.tif"]);
        assert_eq!(
            names(&lib, "camera!=\"Canon EOS R5\""),
            ["a7.tif", "r6.tif"]
        );
        // No keywords is known, and `keyword!=` keeps such a file.
        assert_eq!(
            names(&lib, "keyword!=wedding"),
            ["a7.tif", "bare.png", "r6.tif"]
        );
        // A chip held out is the other way: "everything but the R5"
        // keeps what has no camera, or no ISO, to say.
        let held_out = |facet, value: &str| -> Vec<String> {
            let filter = Filter {
                terms: vec![crate::filter::Term::NotFacet {
                    facet,
                    values: vec![value.to_string()],
                }],
            };
            lib.query(&filter)
                .unwrap()
                .iter()
                .map(Entry::name)
                .collect()
        };
        use crate::filter::Facet;
        assert_eq!(
            held_out(Facet::Camera, "Canon EOS R5"),
            ["a7.tif", "bare.png", "r6.tif"]
        );
        assert_eq!(
            held_out(Facet::Iso, "100"),
            ["a7.tif", "bare.png", "r6.tif"]
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The browser's box lowercases both sides with Unicode rules;
    /// SQLite's LIKE folds ASCII only. The index folds the same way
    /// the browser does.
    #[test]
    fn a_name_is_found_whatever_its_case_in_any_script() {
        let dir = scratch("unicode");
        let odd = dir.join("Ärger_50%.tif");
        write_frame(&odd, &R5, 4);
        let plain = dir.join("plain.tif");
        write_frame(&plain, &R6, 5);
        let mut s = Sidecar::default();
        s.meta.set_keywords(vec!["Straße".into(), "ÉTÉ".into()]);
        s.save(&plain).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        for word in ["Ärger", "ärger", "ÄRGER", "rger_50%", "Ärger_50%.tif"] {
            assert_eq!(names(&lib, word), ["Ärger_50%.tif"], "{word}");
            assert_eq!(
                names(&lib, &format!("name:{word}")),
                ["Ärger_50%.tif"],
                "name:{word}"
            );
        }
        assert_eq!(names(&lib, "name=\"ärger_50%.TIF\""), ["Ärger_50%.tif"]);
        assert_eq!(names(&lib, "name!=\"ärger_50%.TIF\""), ["plain.tif"]);
        for word in ["straße", "STRASSE", "été", "Été"] {
            let want: Vec<&str> = if word == "STRASSE" {
                // ß has no single-character upper case; a search
                // for the two-letter spelling does not find it, as
                // the browser's box does not either.
                vec![]
            } else {
                vec!["plain.tif"]
            };
            assert_eq!(names(&lib, word), want, "{word}");
            assert_eq!(
                names(&lib, &format!("keyword:{word}")),
                want,
                "keyword:{word}"
            );
        }
        assert_eq!(names(&lib, "keyword=été"), ["plain.tif"]);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_changed_sidecar_refreshes_the_meta_and_nothing_else() {
        let dir = scratch("meta");
        let (r5, _r6, a7) = shoot(&dir);
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let before = lib.by_path(&r5).unwrap().unwrap();

        // The R5 loses a star; the A7 gains a sidecar.
        let mut s = Sidecar::load_as_file(&r5).unwrap().unwrap();
        s.meta.rating = 3;
        s.save(&r5).unwrap();
        let mut s = Sidecar::default();
        s.meta.set_keywords(vec!["sea".into()]);
        s.save(&a7).unwrap();

        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(
            report,
            Report {
                meta_refreshed: 2,
                unchanged: 1,
                ..Report::default()
            }
        );
        let after = lib.by_path(&r5).unwrap().unwrap();
        assert_eq!(after.meta.rating, 3);
        assert_eq!(after.meta.flag, Flag::Pick);
        assert_eq!(after.id, before.id);
        assert_eq!(after.hash, before.hash);
        assert_eq!(after.exif, before.exif);
        assert_eq!(names(&lib, "keyword:sea"), ["a7.tif"]);

        // The sidecar taken away: the meta goes with it.
        std::fs::remove_file(Sidecar::find(&a7).unwrap()).unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.meta_refreshed, 1, "{report:?}");
        assert!(names(&lib, "keyword:sea").is_empty());
        assert_eq!(lib.by_path(&a7).unwrap().unwrap().sidecar, None);

        // One file on its own, after a save: the same rules.
        let mut s = Sidecar::load_as_file(&r5).unwrap().unwrap();
        s.meta.rating = 5;
        s.save(&r5).unwrap();
        let report = lib.index_file(&r5).unwrap();
        assert_eq!(report.meta_refreshed, 1, "{report:?}");
        assert_eq!(lib.by_path(&r5).unwrap().unwrap().meta.rating, 5);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A write that changes one digit changes neither the sidecar's
    /// length nor, within one filesystem tick, its mtime. The hash
    /// of its bytes still sees it. The digit is changed in place: a
    /// save by this build adds a revision line (§233) and so grows
    /// the file, but a build from before, or a hand, does not.
    #[test]
    fn a_same_size_save_in_the_same_tick_is_still_seen() {
        let dir = scratch("tick");
        let (r5, _, _) = shoot(&dir);
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let gcd = Sidecar::find(&r5).unwrap();
        let before = std::fs::metadata(&gcd).unwrap();
        let text = std::fs::read_to_string(&gcd).unwrap();
        assert!(text.contains("\"rating\": 4"), "{text}");
        std::fs::write(&gcd, text.replacen("\"rating\": 4", "\"rating\": 3", 1)).unwrap();
        // The same mtime as before, to the nanosecond, and the same
        // length.
        std::fs::File::options()
            .write(true)
            .open(&gcd)
            .unwrap()
            .set_modified(before.modified().unwrap())
            .unwrap();
        let after = std::fs::metadata(&gcd).unwrap();
        assert_eq!(after.len(), before.len());
        assert_eq!(after.modified().unwrap(), before.modified().unwrap());
        let report = lib.index_file(&r5).unwrap();
        assert_eq!(report.meta_refreshed, 1, "{report:?}");
        assert_eq!(lib.by_path(&r5).unwrap().unwrap().meta.rating, 3);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_file_changed_on_disk_is_read_again() {
        let dir = scratch("changed");
        let (r5, _, _) = shoot(&dir);
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let before = lib.by_path(&r5).unwrap().unwrap();
        // Overwritten by another frame, a second later.
        write_frame(&r5, &A7, 9);
        std::fs::File::options()
            .write(true)
            .open(&r5)
            .unwrap()
            .set_modified(SystemTime::now() + Duration::from_secs(5))
            .unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.changed, 1, "{report:?}");
        let after = lib.by_path(&r5).unwrap().unwrap();
        assert_eq!(after.id, before.id);
        assert_ne!(after.hash, before.hash);
        assert_eq!(after.exif.camera, "SONY ILCE-7M4");
        // The sidecar beside it still counts.
        assert_eq!(after.meta.rating, 4);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_renamed_file_is_a_move_and_keeps_its_row() {
        let dir = scratch("move");
        let (r5, _r6, a7) = shoot(&dir);
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let before = lib.by_path(&r5).unwrap().unwrap();

        // Renamed within the folder, the sidecar with it.
        let renamed = dir.join("z_renamed.tif");
        let was = canonical(&r5).unwrap();
        std::fs::rename(&r5, &renamed).unwrap();
        std::fs::rename(Sidecar::path_for(&r5), Sidecar::path_for(&renamed)).unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(
            report,
            Report {
                moved: 1,
                moved_files: vec![(was, canonical(&renamed).unwrap())],
                unchanged: 2,
                ..Report::default()
            }
        );
        assert_eq!(lib.len().unwrap(), 3);
        let after = lib
            .by_path(&renamed)
            .unwrap()
            .expect("the row at the new path");
        assert_eq!(after.id, before.id);
        assert_eq!(after.hash, before.hash);
        assert_eq!(after.exif, before.exif);
        assert_eq!(after.meta.rating, 4);
        assert!(lib.by_path(&r5).unwrap().is_none());
        let found = lib.by_hash(&before.hash).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, canonical(&renamed).unwrap());
        assert!(!found[0].missing);

        // Moved to a folder indexed later: the old folder marks it
        // missing, the new one claims it.
        let sub = dir.join("picks");
        std::fs::create_dir(&sub).unwrap();
        let moved = sub.join("a7.tif");
        let was = canonical(&a7).unwrap();
        std::fs::rename(&a7, &moved).unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.missing, 1, "{report:?}");
        assert!(lib.by_path(&moved).unwrap().is_none());
        assert!(names(&lib, "").iter().all(|n| n != "a7.tif"));
        assert_eq!(names(&lib, "missing:yes"), ["a7.tif"]);
        let report = lib.index_folder(&sub, &mut quiet()).unwrap();
        assert_eq!(report.moved, 1, "{report:?}");
        assert_eq!(
            report.moved_files,
            [(was, canonical(&moved).unwrap())],
            "both paths as the index keys them"
        );
        assert_eq!(report.added, 0);
        assert_eq!(lib.len().unwrap(), 3);
        let e = lib.by_path(&moved).unwrap().unwrap();
        assert_eq!(e.exif.camera, "SONY ILCE-7M4");
        assert!(!e.missing);
        assert!(names(&lib, "missing:yes").is_empty());
        // And the old folder, indexed again, has nothing to say.
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.missing, 0, "{report:?}");
        assert_eq!(report.unchanged, 2);

        // Moved the other way round: the new folder indexed first
        // finds the old path gone and claims the row before the old
        // folder ever notices. The old folder keeps another file, so
        // that it is a folder in use and not an empty mount point.
        write_frame(&sub.join("keep.tif"), &R6, 21);
        assert_eq!(lib.index_folder(&sub, &mut quiet()).unwrap().added, 1);
        let back = dir.join("a7.tif");
        std::fs::rename(&moved, &back).unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.moved, 1, "{report:?}");
        let report = lib.index_folder(&sub, &mut quiet()).unwrap();
        assert_eq!(report.unchanged, 1, "{report:?}");
        assert_eq!(report.missing, 0);
        assert_eq!(lib.len().unwrap(), 4);

        // A copy is not a move: both files are there, so both rows.
        let copy = dir.join("copy.tif");
        std::fs::copy(&back, &copy).unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.added, 1, "{report:?}");
        assert_eq!(lib.by_hash(&e.hash).unwrap().len(), 2);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A raw dragged by hand to another folder, or renamed, leaves its
    /// sidecar behind: the pass that sees the move carries the sidecar
    /// to the new place in the placement it had, and the row keeps the
    /// edits and the flag.
    #[test]
    fn a_hand_moved_raw_has_its_sidecar_carried_along() {
        let dir = scratch("carry");
        let (r5, r6, a7) = shoot(&dir);
        let picks = dir.join("picks");
        std::fs::create_dir(&picks).unwrap();
        // A frame in each folder, so neither is ever empty.
        write_frame(&picks.join("keep.tif"), &A7, 21);
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_tree(&dir, &mut quiet()).unwrap();

        // The raws alone, one with a sidecar beside it and one with
        // its sidecar under the hidden folder.
        let (r5_to, r6_to) = (picks.join("r5.tif"), picks.join("r6.tif"));
        std::fs::rename(&r5, &r5_to).unwrap();
        std::fs::rename(&r6, &r6_to).unwrap();
        let report = lib.index_tree(&dir, &mut quiet()).unwrap();
        assert_eq!(
            (report.moved, report.carried, report.added),
            (2, 2, 0),
            "{report:?}"
        );
        assert_eq!(Sidecar::find(&r5_to), Some(Sidecar::path_for(&r5_to)));
        assert_eq!(
            Sidecar::find(&r6_to),
            Some(Sidecar::path_in(&r6_to, Placement::Folder))
        );
        assert!(Sidecar::find(&r5).is_none(), "nothing left behind");
        assert!(Sidecar::find(&r6).is_none(), "nothing left behind");
        let row = lib.by_path(&r5_to).unwrap().unwrap();
        assert_eq!((row.meta.rating, row.meta.flag), (4, Flag::Pick));
        let row = lib.by_path(&r6_to).unwrap().unwrap();
        assert_eq!((row.meta.rating, row.meta.label), (2, Label::Red));

        // Renamed within the folder, the raw alone: the same, and what
        // saves put aside beside the sidecar goes along under the new
        // name, none left for a later frame of the old one.
        for aside in ["r5.tif.gcd.other", "r5.tif.gcd.3.other", "r5.tif.gcd.bad"] {
            std::fs::write(picks.join(aside), aside).unwrap();
        }
        let renamed = picks.join("z.tif");
        std::fs::rename(&r5_to, &renamed).unwrap();
        let report = lib.index_folder(&picks, &mut quiet()).unwrap();
        assert_eq!((report.moved, report.carried), (1, 1), "{report:?}");
        assert_eq!(Sidecar::find(&renamed), Some(Sidecar::path_for(&renamed)));
        assert!(Sidecar::find(&r5_to).is_none());
        for (from, to) in [
            ("r5.tif.gcd.other", "z.tif.gcd.other"),
            ("r5.tif.gcd.3.other", "z.tif.gcd.3.other"),
            ("r5.tif.gcd.bad", "z.tif.gcd.bad"),
        ] {
            assert_eq!(std::fs::read_to_string(picks.join(to)).unwrap(), from);
            assert!(!picks.join(from).exists(), "{from} left behind");
        }
        assert_eq!(lib.by_path(&renamed).unwrap().unwrap().meta.rating, 4);

        // A frame with no sidecar moves as before.
        let a7_to = picks.join("a7.tif");
        std::fs::rename(&a7, &a7_to).unwrap();
        let report = lib.index_tree(&dir, &mut quiet()).unwrap();
        assert_eq!((report.moved, report.carried), (1, 0), "{report:?}");
        assert!(Sidecar::find(&a7_to).is_none());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A sidecar at the new place already is the frame's now: the one
    /// left behind stays where it is, and the row reads the new one.
    #[test]
    fn a_sidecar_at_the_new_place_is_not_written_over() {
        let dir = scratch("carry-taken");
        let (r5, _r6, _a7) = shoot(&dir);
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let renamed = dir.join("z.tif");
        std::fs::rename(&r5, &renamed).unwrap();
        let mut s = Sidecar::default();
        s.meta.rating = 1;
        s.save(&renamed).unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!((report.moved, report.carried), (1, 0), "{report:?}");
        assert!(Sidecar::path_for(&r5).is_file(), "left where it was");
        assert_eq!(lib.by_path(&renamed).unwrap().unwrap().meta.rating, 1);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A copy cut short leaves nothing at the new place and the
    /// original whole, so a later try goes through; a file already
    /// there is never written to or taken away.
    #[test]
    fn a_copy_cut_short_leaves_the_new_place_free() {
        let dir = scratch("carry-cut-short");
        let (from, to) = (dir.join("a.gcd"), dir.join("b.gcd"));
        std::fs::write(&from, "the whole edit").unwrap();
        let cut = copy_new(&from, &to, |file, bytes| {
            std::io::Write::write_all(file, &bytes[..5])?;
            Err(std::io::ErrorKind::StorageFull.into())
        });
        assert_eq!(cut.unwrap_err().kind(), std::io::ErrorKind::StorageFull);
        assert!(!to.exists(), "a cut-off copy left behind");
        assert_eq!(std::fs::read_to_string(&from).unwrap(), "the whole edit");

        move_noreplace(&from, &to).unwrap();
        assert!(!from.exists());
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "the whole edit");

        std::fs::write(&from, "another").unwrap();
        let taken = copy_new(&from, &to, |_, _| panic!("written over a file there"));
        assert_eq!(taken.unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "the whole edit");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A folder of raws moved by hand, each with its sidecar and what
    /// saves put aside beside it: the old folder is listed once a
    /// batch for the asides, not once a frame, and each frame's go
    /// with it under its new name.
    #[test]
    fn a_moved_folder_is_listed_once_for_its_asides() {
        let dir = scratch("carry-listed");
        let (from, to) = (dir.join("from"), dir.join("to"));
        std::fs::create_dir(&from).unwrap();
        std::fs::create_dir(&to).unwrap();
        // A frame in each folder, so neither is ever empty.
        write_frame(&from.join("keep.tif"), &A7, 900);
        write_frame(&to.join("keep.tif"), &A7, 901);
        let frames = 8;
        let name = |i: usize| format!("f{i}.tif");
        for i in 0..frames {
            let raw = from.join(name(i));
            write_frame(&raw, &R5, 100 + i as u16);
            let mut s = Sidecar::default();
            s.meta.rating = 3;
            s.save(&raw).unwrap();
            std::fs::write(from.join(format!("{}.gcd.other", name(i))), name(i)).unwrap();
        }
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&from, &mut quiet()).unwrap();
        lib.index_folder(&to, &mut quiet()).unwrap();
        for i in 0..frames {
            std::fs::rename(from.join(name(i)), to.join(name(i))).unwrap();
        }
        LISTED.with(|l| l.set(0));
        let report = lib.index_folder(&to, &mut quiet()).unwrap();
        assert_eq!(
            (report.moved, report.carried),
            (frames, frames),
            "{report:?}"
        );
        let listed = LISTED.with(|l| l.get());
        // One a batch: a slow machine may cut the pass by time.
        assert!(listed < frames, "the old folder listed {listed} times");
        for i in 0..frames {
            let other = format!("{}.gcd.other", name(i));
            assert_eq!(std::fs::read_to_string(to.join(&other)).unwrap(), name(i));
            assert!(!from.join(&other).exists(), "{other} left behind");
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The batch's listing follows its own moves: a sidecar carried
    /// into a folder already listed, then on out of it, takes its
    /// asides along, and each listing held reads as a fresh one.
    #[test]
    fn a_batch_listing_follows_its_own_moves() {
        let dir = scratch("carry-listing");
        let (a, b, c) = (dir.join("a"), dir.join("b"), dir.join("c"));
        for d in [&a, &b, &c] {
            std::fs::create_dir(d).unwrap();
        }
        for (folder, sidecar) in [(&a, "x.tif.gcd"), (&b, "w.tif.gcd")] {
            std::fs::write(folder.join(sidecar), sidecar).unwrap();
            let other = format!("{sidecar}.other");
            std::fs::write(folder.join(&other), &other).unwrap();
        }
        let mut listings = Listings::default();
        // `b` listed, then `x` carried into it, then on to `c`.
        assert!(carry_sidecar(&b.join("w.tif"), &c.join("w.tif"), &mut listings).carried);
        assert!(carry_sidecar(&a.join("x.tif"), &b.join("y.tif"), &mut listings).carried);
        assert!(carry_sidecar(&b.join("y.tif"), &c.join("z.tif"), &mut listings).carried);
        assert_eq!(
            std::fs::read_to_string(c.join("z.tif.gcd.other")).unwrap(),
            "x.tif.gcd.other"
        );
        assert!(!b.join("y.tif.gcd.other").exists(), "left behind");
        let fresh = |folder: &Path| {
            let mut names: Vec<OsString> = std::fs::read_dir(folder)
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            names.sort();
            names
        };
        for (folder, names) in &listings.0 {
            let mut held = names.clone();
            held.sort();
            assert_eq!(held, fresh(folder), "{}", folder.display());
        }
        assert_eq!(listings.0.len(), 2, "a and b listed, once each");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A row whose whole folder is gone is not a move's other end:
    /// the folder is a drive not mounted, as likely as not, and a
    /// copy of its file on the laptop must not take its row. When
    /// the drive is back its files are still where the index says.
    #[test]
    fn a_copy_from_an_unmounted_drive_is_not_a_move() {
        let dir = scratch("drive");
        let drive = dir.join("drive");
        let day = drive.join("day1");
        std::fs::create_dir_all(&day).unwrap();
        let (r5, _, _) = shoot(&day);
        let laptop = dir.join("laptop");
        std::fs::create_dir(&laptop).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_tree(&drive, &mut quiet()).unwrap();
        let on_drive = lib.by_path(&r5).unwrap().unwrap();
        // The copy made, then the drive unmounted.
        std::fs::copy(&r5, laptop.join("r5.tif")).unwrap();
        let off = dir.join("drive.off");
        std::fs::rename(&drive, &off).unwrap();
        let report = lib.index_folder(&laptop, &mut quiet()).unwrap();
        assert_eq!(report.added, 1, "{report:?}");
        assert_eq!(report.moved, 0);
        let same = lib.by_hash(&on_drive.hash).unwrap();
        assert_eq!(same.len(), 2);
        assert!(same.iter().any(|e| e.path == on_drive.path && !e.missing));
        // The drive back: its file is unchanged, not new.
        std::fs::rename(&off, &drive).unwrap();
        let report = lib.index_tree(&drive, &mut quiet()).unwrap();
        assert_eq!(report.added, 0, "{report:?}");
        assert_eq!(report.unchanged, 3);
        assert_eq!(lib.len().unwrap(), 4);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_file_gone_is_missing_until_pruned_or_back() {
        let dir = scratch("missing");
        let (r5, _, _) = shoot(&dir);
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let bytes = std::fs::read(&r5).unwrap();
        std::fs::remove_file(&r5).unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.missing, 1, "{report:?}");
        assert_eq!(names(&lib, ""), ["a7.tif", "r6.tif"]);
        assert_eq!(names(&lib, "missing:yes"), ["r5.tif"]);
        assert_eq!(names(&lib, "missing:no"), ["a7.tif", "r6.tif"]);
        assert!(lib.by_path(&r5).unwrap().unwrap().missing);
        // Still missing next time, and not counted twice.
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.missing, 0, "{report:?}");
        // Back where it was: found, and its row is the same row.
        let id = lib.by_path(&r5).unwrap().unwrap().id;
        std::fs::write(&r5, &bytes).unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert!(report.returned == 1 || report.changed == 1, "{report:?}");
        assert_eq!(report.added, 0);
        let e = lib.by_path(&r5).unwrap().unwrap();
        assert_eq!(e.id, id);
        assert!(!e.missing);
        // Gone for good, and pruned.
        std::fs::remove_file(&r5).unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(lib.prune_missing().unwrap(), 1);
        assert_eq!(lib.len().unwrap(), 2);
        assert!(lib.by_path(&r5).unwrap().is_none());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A delete the editor made: the rows go at once, keywords and
    /// all, by the path as it was handed over, and the neighbors stay.
    #[test]
    fn a_deleted_file_is_forgotten_at_once() {
        let dir = scratch("forget");
        let (r5, r6, a7) = shoot(&dir);
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(lib.len().unwrap(), 3);
        assert_eq!(names(&lib, "keyword:Harbor"), ["r5.tif"]);
        std::fs::remove_file(&r5).unwrap();
        // Gone from disk already, and a path never indexed: one row.
        assert_eq!(lib.forget(&[r5.clone(), dir.join("never.tif")]).unwrap(), 1);
        assert!(lib.by_path(&r5).unwrap().is_none());
        assert!(lib.by_path(&r6).unwrap().is_some());
        assert!(lib.by_path(&a7).unwrap().is_some());
        assert!(names(&lib, "missing:yes").is_empty());
        assert!(names(&lib, "keyword:Harbor").is_empty());
        // A second forget finds nothing, and a pass over the folder
        // marks nothing missing.
        assert_eq!(lib.forget(std::slice::from_ref(&r5)).unwrap(), 0);
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.missing, 0, "{report:?}");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A move the editor made, told to the index: the row goes to the
    /// new path with its id, its hash and its keywords, found again if
    /// it was missing, even out of a folder the move emptied, which a
    /// pass takes for a drive that is away. A stale row at the new path
    /// goes; a path with no row moves nothing.
    #[test]
    fn a_move_the_editor_made_takes_the_row_along() {
        let dir = scratch("told-move");
        let rejects = dir.join("rejects");
        std::fs::create_dir_all(&rejects).unwrap();
        let (r5, r6, _a7) = shoot(&dir);
        let from = rejects.join("r5.tif");
        std::fs::rename(&r5, &from).unwrap();
        std::fs::rename(Sidecar::path_for(&r5), Sidecar::path_for(&from)).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        lib.index_folder(&rejects, &mut quiet()).unwrap();
        let before = lib.by_path(&from).unwrap().unwrap();
        // A row at the new path from a file once there, gone since:
        // r6 renamed away and its row marked missing.
        let stale = dir.join("r6-gone.tif");
        std::fs::rename(&r6, &stale).unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        std::fs::remove_file(&stale).unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert!(lib.by_path(&stale).unwrap().unwrap().missing);
        let to = stale;
        std::fs::rename(&from, &to).unwrap();

        assert!(lib.file_moved(&from, &to).unwrap());
        let after = lib.by_path(&to).unwrap().unwrap();
        assert_eq!(after.id, before.id);
        assert_eq!(after.hash, before.hash);
        assert!(!after.missing);
        assert_eq!(after.name(), "r6-gone.tif");
        assert!(lib.by_path(&from).unwrap().is_none());
        assert_eq!(names(&lib, "keyword:Harbor"), ["r6-gone.tif"]);
        // The emptied folder's pass and the new one's agree: nothing
        // added, nothing missing.
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!((report.added, report.missing), (0, 0), "{report:?}");
        lib.index_folder(&rejects, &mut quiet()).unwrap();
        assert!(names(&lib, "missing:yes").is_empty());
        assert!(!lib.file_moved(&from, &to).unwrap(), "nothing left at from");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// What the editor writes after a read of its own waits for another
    /// connection's write (the focus scorer's) rather than failing. A
    /// move begun as a read failed at once, its row left at the old path
    /// and the window never told of it.
    #[test]
    fn the_editors_own_writes_wait_for_another_connections() {
        let dir = scratch("writes-wait");
        let shots = dir.join("shots");
        std::fs::create_dir_all(&shots).unwrap();
        let (from, ..) = shoot(&shots);
        let path = dir.join("library.sqlite");
        let mut lib = Library::open(&path).unwrap();
        lib.index_folder(&shots, &mut quiet()).unwrap();
        let to = shots.join("moved.tif");
        std::fs::rename(&from, &to).unwrap();
        let mut other = Library::open(&path).unwrap();
        type Write<'a> = (&'a str, &'a dyn Fn(&mut Library) -> bool);
        let writes: [Write; 3] = [
            ("move", &|l| l.file_moved(&from, &to).unwrap()),
            ("keys", &|l| {
                l.settle_develop_keys_under("a test's").unwrap().is_some()
            }),
            ("walked", &|l| {
                l.seed_walked_whole(std::slice::from_ref(&shots)).unwrap() == Some(1)
            }),
        ];
        for (what, write) in writes {
            let (held, is_held) = std::sync::mpsc::channel();
            std::thread::scope(|s| {
                let other = &mut other;
                s.spawn(move || {
                    let tx = begin(other.conn_mut()).unwrap();
                    tx.execute("UPDATE files SET focus = 0.5", []).unwrap();
                    held.send(()).unwrap();
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    tx.commit().unwrap();
                });
                is_held.recv().unwrap();
                assert!(write(&mut lib), "{what}");
            });
        }
        assert!(lib.by_path(&to).unwrap().is_some());
        // Both of a launch's done before: neither asks for the lock.
        let tx = begin(other.conn_mut()).unwrap();
        lib.set_busy_timeout(std::time::Duration::ZERO).unwrap();
        assert_eq!(lib.settle_develop_keys_under("a test's").unwrap(), None);
        assert_eq!(lib.seed_walked_whole(&[shots]).unwrap(), None);
        drop(tx);
        drop((lib, other));
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A folder deleted with its files: a pass over the tree above
    /// it marks them missing, and so does a pass over the folder
    /// itself, which is not an error while its parent is there.
    #[test]
    fn a_deleted_folder_marks_its_files_missing() {
        let dir = scratch("gone");
        let day1 = dir.join("day1");
        let day2 = dir.join("day2");
        std::fs::create_dir_all(&day1).unwrap();
        std::fs::create_dir_all(&day2).unwrap();
        shoot(&day1);
        write_frame(&day2.join("x.tif"), &A7, 7);
        let mut lib = Library::open_in_memory().unwrap();
        let report = lib.index_tree(&dir, &mut quiet()).unwrap();
        assert_eq!(report.added, 4, "{report:?}");

        greycard_core::testing::remove_dir_retry(&day1);
        let report = lib.index_tree(&dir, &mut quiet()).unwrap();
        assert_eq!(report.missing, 3, "{report:?}");
        assert_eq!(names(&lib, ""), ["x.tif"]);
        assert_eq!(names(&lib, "missing:yes").len(), 3);
        // Not marked twice.
        let report = lib.index_tree(&dir, &mut quiet()).unwrap();
        assert_eq!(report.missing, 0, "{report:?}");
        assert_eq!(lib.prune_missing().unwrap(), 3);
        assert_eq!(lib.len().unwrap(), 1);

        // The folder on its own.
        greycard_core::testing::remove_dir_retry(&day2);
        let report = lib.index_folder(&day2, &mut quiet()).unwrap();
        assert_eq!(report.missing, 1, "{report:?}");
        assert!(lib.by_path(&day2.join("x.tif")).unwrap().unwrap().missing);
        // A folder whose parent is gone too is a drive gone, and
        // an error rather than a marking.
        assert!(
            lib.index_folder(&dir.join("nowhere").join("deep"), &mut quiet())
                .is_err()
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// macOS's `._` resource forks and `.DS_Store` beside a raw on a
    /// share, and the temporaries of a staged write of its sidecar or
    /// XMP (this build's `.~` and the one before's), are no rows, and
    /// give the raw no companion.
    #[test]
    fn hidden_files_beside_a_raw_are_not_rows_or_companions() {
        let dir = scratch("hidden");
        let raw = dir.join("IMG.CR3");
        std::fs::write(&raw, b"not a raw").unwrap();
        for name in [
            "._IMG.CR3",
            "._IMG.xmp",
            "._IMG.JPG",
            ".DS_Store",
            ".~IMG.CR3.gcd.4242-0.tmp",
            ".~IMG.xmp.4242-1.tmp",
            ".IMG.CR3.gcd.4242-2.tmp",
        ] {
            std::fs::write(dir.join(name), b"mac").unwrap();
        }
        let mut lib = Library::open_in_memory().unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!((report.seen(), report.added), (1, 1), "{report:?}");
        let rows: Vec<String> = lib
            .query(&Filter::default())
            .unwrap()
            .iter()
            .map(Entry::name)
            .collect();
        assert_eq!(rows, ["IMG.CR3"]);
        let paired = crate::pairs::pair(list_folder(&dir).unwrap(), false);
        assert_eq!(paired.frames, std::slice::from_ref(&raw));
        assert!(paired.companions.is_empty());
        assert!(crate::pairs::companions_of(&[raw]).is_empty());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Rows an index made of hidden files before the listing passed
    /// over them go on the next pass, there or not, missing or not,
    /// rather than wait under missing for Forget missing.
    #[test]
    fn old_rows_of_hidden_files_go_on_the_next_pass() {
        let dir = scratch("hidden-rows");
        for name in ["IMG.CR3", "A.CR3", "B.CR3"] {
            std::fs::write(dir.join(name), b"not a raw").unwrap();
        }
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        // As an older build left them: `._A.CR3` there, `._B.CR3` gone
        // and already marked missing.
        let folder = canonical(&dir).unwrap();
        for (from, to, missing) in [("A.CR3", "._A.CR3", None), ("B.CR3", "._B.CR3", Some(1))] {
            std::fs::rename(dir.join(from), dir.join(to)).unwrap();
            lib.conn_mut()
                .execute(
                    "UPDATE files SET path = ?, name = ?, missing_since = ? WHERE path = ?",
                    params![
                        path_bytes(&folder.join(to)),
                        to,
                        missing,
                        path_bytes(&folder.join(from))
                    ],
                )
                .unwrap();
        }
        std::fs::remove_file(dir.join("._B.CR3")).unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.missing, 0, "{report:?}");
        let names: Vec<String> = lib
            .conn_mut()
            .prepare("SELECT name FROM files ORDER BY name")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(names, ["IMG.CR3"]);
        // Nor does one named on its own come back.
        lib.index_file(&dir.join("._A.CR3")).unwrap();
        assert_eq!(lib.len().unwrap(), 1);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_file_that_will_not_probe_is_still_a_row() {
        let dir = scratch("bad");
        let bad = dir.join("IMG_0001.CR3");
        std::fs::write(&bad, b"not a raw at all").unwrap();
        let mut s = Sidecar::default();
        s.meta.rating = 1;
        s.save(&bad).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.added, 1);
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        assert_eq!(report.errors[0].0, canonical(&bad).unwrap());
        let e = lib.by_path(&bad).unwrap().unwrap();
        assert_eq!(e.exif, Exif::default());
        assert_eq!(e.meta.rating, 1);
        assert_eq!(names(&lib, "rating:1"), ["IMG_0001.CR3"]);
        // Not retried while the file stands.
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert!(report.errors.is_empty());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A file rawler once panicked on is indexed with the rest of its
    /// folder and its EXIF. The panic's own path (one file's error, the
    /// folder indexed) has no file left to take it: rawler since dnglab
    /// d31f883f9 checks the image size this fixture lied about.
    #[test]
    fn a_file_rawler_once_panicked_on_is_indexed() {
        let dir = scratch("panic");
        let (_r5, _, _) = shoot(&dir);
        // The first 8,192 bytes of the sample P1000247.RW2 with
        // fifteen bytes changed by a fuzz pass (offsets 15, 42, 54,
        // 59, 102, 114, 122, 123, 167, 185, 190, 201, 206, 222, 245),
        // the body's and the lens's serial numbers zeroed and every
        // byte past 6,150 zeroed (the embedded preview starts at
        // 6,144, and this repo holds nobody's picture), on which
        // rawler 0.8's RW2 decoder divided by zero in `rw2.rs:76`.
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/rawler-rw2-divide-by-zero.RW2");
        let bad = dir.join("P1000247.RW2");
        std::fs::copy(&fixture, &bad).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.added, 4, "{report:?}");
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(names(&lib, "camera:canon").len(), 2);
        assert_eq!(names(&lib, "camera:panasonic"), ["P1000247.RW2"]);
        let e = lib.by_path(&bad).unwrap().unwrap();
        assert_eq!(e.hash, hash::hash_file(&bad).unwrap());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// How far each file's word says the walk of `root` has got, the walk
    /// stopped and taken up at every chance.
    fn of_root(
        lib: &mut Library,
        root: &Path,
        left_out: &[PathBuf],
    ) -> Vec<Option<(usize, usize)>> {
        let mut said = Vec::new();
        let mut walk = lib.tree_walk(root).unwrap().leaving_out(left_out);
        while lib
            .walk_until(&mut walk, &mut |p| said.push(p.of_root()), &|| true)
            .unwrap()
            .stopped
        {}
        said
    }

    /// A walk over a root walked whole before says how far it has got, of
    /// the files the index held: a first walk does not, a root that grew
    /// stops at the whole, one that shrank ends short, and a folder left
    /// out is not counted.
    #[test]
    fn a_walk_again_says_how_far_of_the_files_the_index_holds() {
        let dir = scratch("of-root");
        let (a, b) = (dir.join("a"), dir.join("b"));
        for d in [&a, &b] {
            std::fs::create_dir_all(d).unwrap();
        }
        for (i, f) in [
            a.join("1.tif"),
            a.join("2.tif"),
            b.join("3.tif"),
            b.join("4.tif"),
        ]
        .iter()
        .enumerate()
        {
            write_frame(f, &R5, i as u16);
        }
        let root = canonical(&dir).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        assert_eq!(of_root(&mut lib, &root, &[]), [None; 4], "a first walk");
        // Rows alone do not say it was walked to its end.
        assert_eq!(of_root(&mut lib, &root, &[]), [None; 4]);
        lib.mark_walked_whole(&root).unwrap();
        let of =
            |said: &[usize], held| -> Vec<_> { said.iter().map(|d| Some((*d, held))).collect() };
        assert_eq!(of_root(&mut lib, &root, &[]), of(&[0, 1, 2, 3], 4));
        // `b` a share of its own.
        assert_eq!(of_root(&mut lib, &root, &[root.join("b")]), of(&[0, 1], 2));
        for i in 5..8 {
            write_frame(&a.join(format!("{i}.tif")), &R5, i);
        }
        assert_eq!(
            of_root(&mut lib, &root, &[]),
            of(&[0, 1, 2, 3, 4, 4, 4], 4),
            "grown"
        );
        for i in 5..8 {
            std::fs::remove_file(a.join(format!("{i}.tif"))).unwrap();
        }
        assert_eq!(
            of_root(&mut lib, &root, &[]),
            of(&[0, 1, 2, 3], 7),
            "shrunk"
        );
        // The missing are not held.
        assert_eq!(of_root(&mut lib, &root, &[]), of(&[0, 1, 2, 3], 4));
        // Nor does a folder's own pass say it.
        lib.index_folder(&a, &mut |p| assert_eq!(p.of_root(), None))
            .unwrap();
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The rows by path, hash, and whether missing.
    fn all_rows(lib: &Library) -> Vec<(PathBuf, String, bool)> {
        let mut rows: Vec<_> = lib
            .query(&Filter::parse("").unwrap())
            .unwrap()
            .into_iter()
            .map(|e| (e.path, e.hash, e.missing))
            .collect();
        rows.sort();
        rows
    }

    /// A walk cut short by a quit goes on from its folder at the next
    /// launch and comes round to every folder before it: whatever changed
    /// while nothing ran (a file added, removed, or changed, a folder new,
    /// renamed, or deleted, the one it had reached among them) is found as
    /// a walk from the root finds it, wherever the last one stopped.
    #[test]
    fn a_walk_cut_short_by_a_quit_goes_on_from_its_folder_and_misses_nothing() {
        let folders = ["a", "b", "b/1", "b/2", "b/2/x", "b/3", "c", "d", "e"];
        // The folders the walk looks at after the changes, in order.
        let after = ["a", "aa", "b", "b/1", "b/2", "b/2/x", "b/4", "c", "e"];
        for at in 0..folders.len() {
            let dir = scratch(&format!("cut-short-{at}"));
            let shots = dir.join("shots");
            for (i, f) in folders.iter().enumerate() {
                std::fs::create_dir_all(shots.join(f)).unwrap();
                for n in 0..2 {
                    write_frame(
                        &shots.join(f).join(format!("{n}.tif")),
                        &R5,
                        (i * 10 + n) as u16,
                    );
                }
            }
            let root = canonical(&shots).unwrap();
            let db = dir.join("library.sqlite");
            {
                let mut lib = Library::open(&db).unwrap();
                lib.index_tree(&root, &mut quiet()).unwrap();
                let walk = lib.tree_walk(&root).unwrap();
                let mut walk = lib.keeping_place(walk).unwrap();
                walk.place.as_mut().unwrap().every = Duration::ZERO;
                let reached = root.join(folders[at]);
                let now = std::cell::Cell::new(false);
                let r = lib
                    .walk_until(
                        &mut walk,
                        &mut |p| now.set(p.path.starts_with(&reached)),
                        &|| now.get(),
                    )
                    .unwrap();
                assert!(r.stopped || at == folders.len() - 1, "{r:?}");
                // The last folder's stop comes after its last file: put
                // back as a kill in the middle of it would leave it.
                if !r.stopped {
                    lib.write_place(&root, &reached);
                }
            }
            // While nothing runs.
            let f = |p: &str| shots.join(p);
            std::fs::remove_file(f("a/0.tif")).unwrap();
            write_frame(&f("a/1.tif"), &A7, 900);
            write_frame(&f("b/2/new.tif"), &R6, 901);
            write_frame(&f("e/new.tif"), &R6, 902);
            std::fs::rename(f("b/3"), f("b/4")).unwrap();
            std::fs::create_dir_all(f("aa")).unwrap();
            write_frame(&f("aa/0.tif"), &R6, 903);
            greycard_core::testing::remove_dir_retry(&f("d"));
            let plain = dir.join("plain.sqlite");
            std::fs::copy(&db, &plain).unwrap();

            let mut lib = Library::open(&db).unwrap();
            let walk = lib.tree_walk(&root).unwrap();
            let mut walk = lib.keeping_place(walk).unwrap();
            let mut order: Vec<PathBuf> = Vec::new();
            lib.walk_until(
                &mut walk,
                &mut |p| {
                    let folder = p.path.parent().unwrap().to_path_buf();
                    if order.last() != Some(&folder) {
                        order.push(folder);
                    }
                },
                &|| false,
            )
            .unwrap();
            let mut want: Vec<PathBuf> = after.iter().map(|f| root.join(f)).collect();
            let from = want.partition_point(|d| *d < root.join(folders[at]));
            // A folder over the one reached is read before it can be, and
            // so ahead of its turn.
            let above: Vec<PathBuf> = want[..from]
                .iter()
                .filter(|d| root.join(folders[at]).starts_with(d))
                .cloned()
                .collect();
            want.rotate_left(from);
            want.retain(|d| !above.contains(d));
            want.splice(0..0, above);
            assert_eq!(order, want, "cut short at {}", folders[at]);

            let mut whole = Library::open(&plain).unwrap();
            whole.index_tree(&root, &mut quiet()).unwrap();
            assert_eq!(all_rows(&lib), all_rows(&whole), "at {}", folders[at]);
            // Round to its end, the next begins at the root.
            let walk = lib.tree_walk(&root).unwrap();
            let walk = lib.keeping_place(walk).unwrap();
            assert_eq!(walk.place.unwrap().from, None);
            drop((lib, whole));
            greycard_core::testing::remove_dir_retry(&dir);
        }
    }

    /// The place the next walk of `root` begins at.
    fn next_place(lib: &mut Library, root: &Path) -> Option<PathBuf> {
        let walk = lib.tree_walk(root).unwrap();
        lib.keeping_place(walk).unwrap().place.unwrap().from
    }

    /// A walk whose disk drops under it runs out over folders it cannot
    /// read; the root is walked again, from the place it had.
    #[test]
    fn a_walk_whose_disk_drops_keeps_its_place() {
        let dir = scratch("place-dropped");
        let shots = dir.join("shots");
        for d in ["a", "b"] {
            std::fs::create_dir_all(shots.join(d)).unwrap();
            write_frame(&shots.join(d).join("0.tif"), &R5, 1);
        }
        let root = canonical(&shots).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_tree(&root, &mut quiet()).unwrap();
        lib.write_place(&root, &root.join("b"));
        let walk = lib.tree_walk(&root).unwrap();
        let mut walk = lib.keeping_place(walk).unwrap();
        // At the first file, its mount point left bare.
        let away = dir.join("away");
        let mut dropped = false;
        let report = lib
            .walk_until(
                &mut walk,
                &mut |_| {
                    if !std::mem::replace(&mut dropped, true) {
                        greycard_core::testing::rename_retry(&root, &away);
                        std::fs::create_dir(&root).unwrap();
                    }
                },
                &|| false,
            )
            .unwrap();
        assert!(report.disk_dropped, "{report:?}");
        std::fs::remove_dir(&root).unwrap();
        greycard_core::testing::rename_retry(&away, &root);
        assert_eq!(next_place(&mut lib, &root), Some(root.join("b")));
        // Back, and walked to its end: done with.
        let walk = lib.tree_walk(&root).unwrap();
        let mut walk = lib.keeping_place(walk).unwrap();
        lib.walk_until(&mut walk, &mut quiet(), &|| false).unwrap();
        assert_eq!(next_place(&mut lib, &root), None);
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A place the library will not let go of does not fail the walk that
    /// is done with it.
    #[test]
    fn a_place_that_cannot_be_forgotten_does_not_fail_its_walk() {
        let dir = scratch("place-kept");
        std::fs::create_dir_all(dir.join("a")).unwrap();
        write_frame(&dir.join("a").join("0.tif"), &R5, 1);
        let root = canonical(&dir).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        lib.write_place(&root, &root.join("a"));
        lib.conn_mut()
            .execute_batch(
                "CREATE TEMP TRIGGER held BEFORE DELETE ON meta \
                 WHEN old.name LIKE 'walk_place %' \
                 BEGIN SELECT RAISE(FAIL, 'held'); END;",
            )
            .unwrap();
        let walk = lib.tree_walk(&root).unwrap();
        let mut walk = lib.keeping_place(walk).unwrap();
        let report = lib.walk_until(&mut walk, &mut quiet(), &|| false).unwrap();
        assert_eq!((report.added, report.stopped), (1, false));
        assert_eq!(next_place(&mut lib, &root), Some(root.join("a")));
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A small xorshift, for trees that are the same every run.
    struct Dice(u64);

    impl Dice {
        fn roll(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as usize % n
        }

        fn pick<'a>(&mut self, among: &'a [PathBuf]) -> &'a Path {
            &among[self.roll(among.len())]
        }
    }

    /// The folders under `root`, and the files in it and them.
    fn on_disk(root: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let (mut folders, mut files) = (Vec::new(), Vec::new());
        let mut todo = vec![root.to_path_buf()];
        while let Some(dir) = todo.pop() {
            for e in std::fs::read_dir(&dir).unwrap() {
                let e = e.unwrap();
                if e.file_type().unwrap().is_dir() {
                    todo.push(e.path());
                    folders.push(e.path());
                } else {
                    files.push(e.path());
                }
            }
        }
        folders.sort();
        files.sort();
        (folders, files)
    }

    /// Folder names that sort awkwardly beside each other.
    const AWKWARD: [&str; 9] = ["a", "a b", "a-b", "A", "ab", "a.b", "z", "\u{e9}", "0"];

    /// A frame no other is a copy of, but for one now and then in a tree
    /// with `copies`.
    fn add_frame(dice: &mut Dice, dir: &Path, made: &mut u16, copies: bool) {
        *made += 1;
        let seed = if copies && dice.roll(3) == 0 {
            1 + dice.roll(3) as u16
        } else {
            *made + 10
        };
        write_frame(&dir.join(format!("{made}.tif")), &R5, seed);
    }

    /// One change made under `root` while nothing runs.
    fn change_one(dice: &mut Dice, root: &Path, made: &mut u16, copies: bool) {
        let (folders, files) = on_disk(root);
        match dice.roll(8) {
            0 if !folders.is_empty() => {
                let dir = dice.pick(&folders);
                add_frame(dice, dir, made, copies);
            }
            1 if !files.is_empty() => std::fs::remove_file(dice.pick(&files)).unwrap(),
            2 if !files.is_empty() => {
                *made += 1;
                write_frame(dice.pick(&files), &A7, 5000 + *made);
            }
            3 if !files.is_empty() && !folders.is_empty() => {
                let from = dice.pick(&files);
                let to = dice.pick(&folders).join(from.file_name().unwrap());
                if !to.exists() {
                    greycard_core::testing::rename_retry(from, &to);
                }
            }
            4 | 5 if !folders.is_empty() => {
                let from = dice.pick(&folders);
                let to = from.with_file_name(AWKWARD[dice.roll(AWKWARD.len())]);
                if !to.exists() {
                    greycard_core::testing::rename_retry(from, &to);
                }
            }
            6 if !folders.is_empty() => {
                greycard_core::testing::remove_dir_retry(dice.pick(&folders));
            }
            _ => {
                let dir = root.join(AWKWARD[dice.roll(AWKWARD.len())]).join("n");
                std::fs::create_dir_all(&dir).unwrap();
                add_frame(dice, &dir, made, copies);
            }
        }
    }

    /// One random tree, walked over one to three sessions cut short at
    /// random with changes between, then to its end: every file is looked
    /// at, and the rows are a walk from the root's. Whether that last walk
    /// began at a place.
    fn a_random_tree_walked_over_sessions(seed: u64) -> bool {
        let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        for _ in 0..5 {
            dice.roll(2);
        }
        let dir = scratch(&format!("sessions-{seed}"));
        std::fs::create_dir_all(dir.join("shots")).unwrap();
        let root = canonical(&dir.join("shots")).unwrap();
        // Which of several copies takes a moved file's row is the walk's
        // order, so only the rows are compared for a tree with copies.
        let copies = seed.is_multiple_of(4);
        let mut made = 0;
        for _ in 0..3 + dice.roll(12) {
            let mut folders = on_disk(&root).0;
            folders.push(root.clone());
            let at = dice.pick(&folders).join(AWKWARD[dice.roll(AWKWARD.len())]);
            if at.strip_prefix(&root).unwrap().components().count() < 5 {
                std::fs::create_dir_all(&at).unwrap();
                for _ in 0..dice.roll(4) {
                    add_frame(&mut dice, &at, &mut made, copies);
                }
            }
        }
        let db = dir.join("library.sqlite");
        // One in four was never walked whole.
        if dice.roll(4) != 0 {
            let mut lib = Library::open(&db).unwrap();
            lib.index_tree(&root, &mut quiet()).unwrap();
        }
        for _ in 0..1 + dice.roll(3) {
            let mut lib = Library::open(&db).unwrap();
            let walk = lib.tree_walk(&root).unwrap();
            let mut walk = lib.keeping_place(walk).unwrap();
            walk.place.as_mut().unwrap().every = Duration::ZERO;
            let quit_at = dice.roll(on_disk(&root).1.len() + 1);
            let looked = std::cell::Cell::new(0);
            lib.walk_until(&mut walk, &mut |_| looked.set(looked.get() + 1), &|| {
                looked.get() >= quit_at
            })
            .unwrap();
            drop(lib);
            for _ in 0..dice.roll(7) {
                change_one(&mut dice, &root, &mut made, copies);
            }
        }
        let plain = dir.join("plain.sqlite");
        std::fs::copy(&db, &plain).unwrap();
        let folders = on_disk(&root).0;
        let left_out: Vec<PathBuf> = if !folders.is_empty() && dice.roll(5) == 0 {
            vec![dice.pick(&folders).to_path_buf()]
        } else {
            Vec::new()
        };

        let mut lib = Library::open(&db).unwrap();
        let walk = lib.tree_walk(&root).unwrap();
        let mut walk = lib.keeping_place(walk).unwrap().leaving_out(&left_out);
        let resumed = walk.place.as_ref().unwrap().from.is_some();
        let mut looked: Vec<PathBuf> = Vec::new();
        // Stopped and taken up within the session, too.
        let mut found = loop {
            let count = std::cell::Cell::new(looked.len());
            let stop_at = looked.len() + 1 + dice.roll(9);
            let report = lib
                .walk_until(
                    &mut walk,
                    &mut |p| {
                        looked.push(p.path.to_path_buf());
                        count.set(count.get() + 1);
                    },
                    &|| count.get() >= stop_at,
                )
                .unwrap();
            if !report.stopped {
                break report;
            }
        };
        let mut whole = Library::open(&plain).unwrap();
        let mut from_root = whole.tree_walk(&root).unwrap().leaving_out(&left_out);
        let mut want = whole
            .walk_until(&mut from_root, &mut quiet(), &|| false)
            .unwrap();
        looked.sort();
        looked.dedup();
        let mut files = on_disk(&root).1;
        files.retain(|f| !left_out.iter().any(|l| f.starts_with(l)));
        assert_eq!(looked, files, "seed {seed}");
        assert_eq!(walk.visited, from_root.visited, "seed {seed}");
        assert_eq!(all_rows(&lib), all_rows(&whole), "seed {seed}");
        if !copies {
            for r in [&mut found, &mut want] {
                r.moved_files.sort();
                r.moved_folders.sort();
            }
            assert_eq!(found.moved_files, want.moved_files, "seed {seed}");
            assert_eq!(found.moved_folders, want.moved_folders, "seed {seed}");
        }
        drop((lib, whole));
        greycard_core::testing::remove_dir_retry(&dir);
        resumed
    }

    /// Random trees walked over several sessions miss nothing a walk from
    /// the root finds.
    #[test]
    fn random_trees_walked_over_sessions_miss_nothing() {
        let resumed = (1..=24)
            .filter(|s| a_random_tree_walked_over_sessions(*s))
            .count();
        assert!(resumed > 8, "{resumed} begun at a place");
    }

    /// The same over many more trees.
    #[test]
    #[ignore = "slow: 3,000 trees"]
    fn many_random_trees_walked_over_sessions_miss_nothing() {
        for seed in 1..=3000 {
            a_random_tree_walked_over_sessions(seed);
        }
    }

    /// A walk's place goes with a root taken out of the library, and is
    /// not written before its time.
    #[test]
    fn a_walks_place_is_forgotten_with_its_root() {
        let dir = scratch("place-forgotten");
        for d in ["a", "b"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
            write_frame(&dir.join(d).join("0.tif"), &R5, 1);
        }
        let root = canonical(&dir).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        let from = |lib: &mut Library, every| {
            let walk = lib.tree_walk(&root).unwrap();
            let mut walk = lib.keeping_place(walk).unwrap();
            let from = walk.place.as_ref().unwrap().from.clone();
            walk.place.as_mut().unwrap().every = every;
            while !walk.visited.contains(&path_bytes(&root.join("a"))) {
                assert!(
                    lib.walk_until(&mut walk, &mut quiet(), &|| true)
                        .unwrap()
                        .stopped
                );
            }
            from
        };
        assert_eq!(from(&mut lib, PLACE_EVERY), None);
        assert_eq!(from(&mut lib, Duration::ZERO), None, "a walk of seconds");
        assert_eq!(from(&mut lib, PLACE_EVERY), Some(root.join("a")));
        lib.forget_walked_whole(&root).unwrap();
        assert_eq!(from(&mut lib, PLACE_EVERY), None);
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A walk leaving out a folder below its root (a share mounted there,
    /// passed over as its own) neither goes into it nor marks its rows,
    /// and walks the rest.
    #[test]
    fn a_walk_leaves_out_the_folders_it_is_told() {
        let dir = scratch("left-out");
        let (day, nas) = (dir.join("day"), dir.join("nas"));
        std::fs::create_dir_all(nas.join("2026")).unwrap();
        std::fs::create_dir_all(&day).unwrap();
        write_frame(&day.join("a.tif"), &R5, 1);
        write_frame(&nas.join("b.tif"), &R6, 2);
        write_frame(&nas.join("2026").join("c.tif"), &A7, 3);
        let mut lib = Library::open_in_memory().unwrap();
        // Indexed whole once, as before the share was found below it.
        lib.index_tree(&dir, &mut quiet()).unwrap();
        assert_eq!(lib.len().unwrap(), 3);
        // Then the share's folders are not there to be read (the share
        // gone): a walk told to leave them out marks nothing, and finds
        // a new file outside them.
        // Out of the root altogether, so no walk finds it elsewhere.
        let gone = dir.with_extension("gone-nas");
        std::fs::rename(&nas, &gone).unwrap();
        std::fs::create_dir_all(&nas).unwrap();
        write_frame(&day.join("d.tif"), &R5, 4);
        let mut walk = lib
            .tree_walk(&dir)
            .unwrap()
            .leaving_out(std::slice::from_ref(&nas));
        let report = lib.walk_until(&mut walk, &mut quiet(), &|| false).unwrap();
        assert_eq!(report.added, 1, "{report:?}");
        assert_eq!(
            report.missing, 0,
            "the share's rows left as they were: {report:?}"
        );
        let rows = lib.query(&Filter::parse("").unwrap()).unwrap();
        assert_eq!(rows.iter().filter(|e| !e.missing).count(), 4);
        // Without it, and the mount point gone too, the same walk marks
        // the share's two missing.
        std::fs::remove_dir(&nas).unwrap();
        let mut walk = lib.tree_walk(&dir).unwrap();
        let report = lib.walk_until(&mut walk, &mut quiet(), &|| false).unwrap();
        assert_eq!(report.missing, 2, "{report:?}");
        greycard_core::testing::remove_dir_retry(&dir);
        greycard_core::testing::remove_dir_retry(&gone);
    }

    /// A walk stopped partway and taken up again with a folder now left
    /// out (a share found below the root meanwhile) does not go into it.
    #[test]
    fn a_walk_taken_up_again_leaves_out_what_is_left_out_now() {
        let dir = scratch("left-out-resumed");
        let (day, nas) = (dir.join("a-day"), dir.join("z-nas"));
        std::fs::create_dir_all(&day).unwrap();
        std::fs::create_dir_all(&nas).unwrap();
        write_frame(&day.join("a.tif"), &R5, 1);
        write_frame(&nas.join("b.tif"), &R6, 2);
        let mut lib = Library::open_in_memory().unwrap();
        let mut walk = lib.tree_walk(&dir).unwrap();
        // Stopped at the first chance, after the root's own folder.
        let report = lib.walk_until(&mut walk, &mut quiet(), &|| true).unwrap();
        assert!(report.stopped);
        let mut walk = walk.leaving_out(std::slice::from_ref(&nas));
        let report = lib.walk_until(&mut walk, &mut quiet(), &|| false).unwrap();
        assert!(!report.stopped);
        assert_eq!(report.added, 1, "{report:?}");
        assert!(lib.by_path(&nas.join("b.tif")).unwrap().is_none());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A pass asks the disk everything in its first phase and nothing
    /// under the write lock: over files whose rows are current (the
    /// common case, a re-poll of an indexed archive), with a sidecar
    /// changed, an XMP appearing, a file new and a file renamed. So a
    /// share that stops answering mid-pass stops it holding no lock.
    #[test]
    fn a_batch_asks_the_disk_nothing_under_the_lock() {
        use greycard_edit_io::xmp;
        let dir = scratch("under-lock");
        let (r5, r6, a7) = shoot(&dir);
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        // All as indexed: every row current.
        DISK_CALLS.with(|c| c.set((0, 0)));
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.unchanged, 3, "{report:?}");
        let (all, locked) = DISK_CALLS.with(|c| c.get());
        assert!(
            all >= 6,
            "the stats and the sidecars, in the first phase: {all}"
        );
        assert_eq!(locked, 0, "nothing asked of the disk under the lock");
        // A sidecar changed, an XMP beside another, a file new and a
        // file renamed.
        let mut s = Sidecar::load_as_file(&r5).unwrap().unwrap();
        s.meta.rating = 1;
        s.save(&r5).unwrap();
        let three = Meta {
            rating: 3,
            ..Meta::default()
        };
        std::fs::write(xmp::short_path(&a7), xmp::fresh(&three, None)).unwrap();
        write_frame(&dir.join("new.tif"), &R5, 77);
        std::fs::rename(&r6, dir.join("renamed.tif")).unwrap();
        DISK_CALLS.with(|c| c.set((0, 0)));
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.meta_refreshed, 2, "{report:?}");
        assert_eq!(report.added, 1, "{report:?}");
        assert_eq!(report.moved, 1, "{report:?}");
        assert_eq!(DISK_CALLS.with(|c| c.get()).1, 0);
        assert_eq!(lib.by_path(&r5).unwrap().unwrap().meta.rating, 1);
        assert_eq!(lib.by_path(&a7).unwrap().unwrap().meta.rating, 3);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The editor saves a rating and calls `index_file` while a pass
    /// over the folder is between its phases: the pass read the old
    /// sidecar before the lock, and must not write it back over the
    /// newer meta.
    #[test]
    fn a_meta_saved_between_the_phases_is_not_overwritten() {
        let dir = scratch("stale");
        let (r5, _, a7) = shoot(&dir);
        let db = dir.join("lib").join("library.sidecar.sqlite");
        let mut lib = Library::open(&db).unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(lib.by_path(&r5).unwrap().unwrap().meta.rating, 4);
        let mut other = Library::open(&db).unwrap();
        // The progress call for the last file comes after the first
        // files' phase one and before the batch is written.
        let last = canonical(&dir).unwrap().join("r6.tif");
        let mut saved = false;
        let report = lib
            .index_folder(&dir, &mut |p| {
                if p.path == last {
                    let mut s = Sidecar::load_as_file(&r5).unwrap().unwrap();
                    s.meta.rating = 5;
                    s.save(&r5).unwrap();
                    let r = other.index_file(&r5).unwrap();
                    assert_eq!(r.meta_refreshed, 1, "{r:?}");
                    saved = true;
                }
            })
            .unwrap();
        assert!(saved);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        // The five stands, in the index and on disk.
        assert_eq!(lib.by_path(&r5).unwrap().unwrap().meta.rating, 5);
        assert_eq!(Sidecar::load_as_file(&r5).unwrap().unwrap().meta.rating, 5);
        assert_eq!(lib.by_path(&a7).unwrap().unwrap().meta.rating, 0);
        // The same with the file itself changed on disk between the
        // passes' snapshots, which takes the other write path.
        write_frame(&r5, &A7, 31);
        std::fs::File::options()
            .write(true)
            .open(&r5)
            .unwrap()
            .set_modified(SystemTime::now() + Duration::from_secs(5))
            .unwrap();
        let report = lib
            .index_folder(&dir, &mut |p| {
                if p.path == last {
                    let mut s = Sidecar::load_as_file(&r5).unwrap().unwrap();
                    s.meta.rating = 1;
                    s.save(&r5).unwrap();
                    other.index_file(&r5).unwrap();
                }
            })
            .unwrap();
        assert_eq!(report.changed, 1, "{report:?}");
        let e = lib.by_path(&r5).unwrap().unwrap();
        assert_eq!(e.meta.rating, 1);
        assert_eq!(e.exif.camera, "SONY ILCE-7M4");
        // Changed on disk before the pass, then set back to what the
        // index holds in the seam: the row's sidecar hash is the
        // snapshot's again, and the pass must still not write the
        // change it would have read before the lock. The index says
        // what the disk says.
        let mut s = Sidecar::load_as_file(&r5).unwrap().unwrap();
        s.meta.rating = 2;
        s.save(&r5).unwrap();
        let report = lib
            .index_folder(&dir, &mut |p| {
                if p.path == last {
                    let mut s = Sidecar::load_as_file(&r5).unwrap().unwrap();
                    s.meta.rating = 1;
                    s.save(&r5).unwrap();
                    other.index_file(&r5).unwrap();
                }
            })
            .unwrap();
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(lib.by_path(&r5).unwrap().unwrap().meta.rating, 1);
        assert_eq!(Sidecar::load_as_file(&r5).unwrap().unwrap().meta.rating, 1);
        drop(other);
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// `index_file` on a copy in the same folder must not take the
    /// original's row: a pass over one file knows nothing of the
    /// folder's listing, and the original is on disk.
    #[test]
    fn an_index_file_on_a_copy_leaves_the_original_its_row() {
        let dir = scratch("copyfile");
        let (r5, _, a7) = shoot(&dir);
        let mut lib = Library::open_in_memory().unwrap();
        assert_eq!(lib.index_folder(&dir, &mut quiet()).unwrap().added, 3);
        let original = lib.by_path(&r5).unwrap().unwrap();
        let other = lib.by_path(&a7).unwrap().unwrap();
        let copy = dir.join("r5_copy.tif");
        std::fs::copy(&r5, &copy).unwrap();
        let report = lib.index_file(&copy).unwrap();
        assert_eq!((report.added, report.moved), (1, 0), "{report:?}");
        assert_eq!(lib.len().unwrap(), 4);
        assert_eq!(lib.by_path(&r5).unwrap().unwrap().id, original.id);
        assert_eq!(lib.by_path(&a7).unwrap().unwrap().id, other.id);
        let added = lib.by_path(&copy).unwrap().expect("the copy's own row");
        assert_ne!(added.id, original.id);
        assert_eq!(added.hash, original.hash);
        // And the folder pass agrees: nothing to do.
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.unchanged, 4, "{report:?}");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Two passes on two folders at once, on a library that is not
    /// there yet: both make rows, neither fails. This is the CLI's
    /// `index a & index b` on a fresh database.
    #[test]
    fn two_passes_on_two_folders_at_once_both_finish() {
        let dir = scratch("twopass");
        let (a, b) = (dir.join("a"), dir.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let n = BATCH * 3;
        for i in 0..n {
            write_frame(&a.join(format!("a{i:03}.tif")), &R5, i as u16);
            write_frame(&b.join(format!("b{i:03}.tif")), &R6, (i + 500) as u16);
        }
        for round in 0..3 {
            let db = dir.join(format!("lib{round}")).join("library.sqlite");
            let passes: Vec<_> = [a.clone(), b.clone()]
                .into_iter()
                .map(|folder| {
                    let db = db.clone();
                    std::thread::spawn(move || {
                        let mut lib = Library::open(&db).map_err(|e| format!("open: {e:?}"))?;
                        lib.index_folder(&folder, &mut |_| {})
                            .map_err(|e| format!("pass over {}: {e:?}", folder.display()))
                    })
                })
                .collect();
            for pass in passes {
                let report = pass
                    .join()
                    .unwrap()
                    .unwrap_or_else(|e| panic!("round {round}: {e}"));
                assert_eq!(report.added, n, "round {round}: {report:?}");
                assert!(report.errors.is_empty(), "{:?}", report.errors);
            }
            let lib = Library::open_read_only(&db).unwrap();
            assert_eq!(lib.len().unwrap(), 2 * n);
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Two writers take turns rather than colliding: a folder pass
    /// with the editor's `index_file` on the folder's last file
    /// running beside it, from another connection on another thread,
    /// finishes with every row and no error on either side.
    #[test]
    fn a_pass_and_a_concurrent_index_file_both_finish() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        let dir = scratch("concurrent");
        let n = BATCH * 4;
        for i in 0..n {
            write_frame(&dir.join(format!("f{i:03}.tif")), &R5, i as u16);
        }
        let last = dir.join(format!("f{:03}.tif", n - 1));
        let db = dir.join("lib").join("library.sqlite");
        let mut lib = Library::open(&db).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let writer = std::thread::spawn({
            let (db, last, stop) = (db.clone(), last.clone(), stop.clone());
            move || {
                let mut other = Library::open(&db).unwrap();
                let (mut calls, mut errors) = (0usize, Vec::new());
                while !stop.load(Ordering::Relaxed) {
                    match other.index_file(&last) {
                        Ok(_) => calls += 1,
                        Err(e) => errors.push(e.to_string()),
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                (calls, errors)
            }
        });
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        stop.store(true, Ordering::Relaxed);
        let (calls, errors) = writer.join().unwrap();
        assert!(errors.is_empty(), "{errors:?}");
        assert!(calls > 0);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        // The last file was added by whichever got there first and
        // found unchanged by the other; every file has one row.
        assert_eq!(report.seen(), n, "{report:?}");
        assert_eq!(lib.len().unwrap(), n);
        assert!(lib.by_path(&last).unwrap().is_some());
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// An unmounted drive leaves its mount point behind, an empty
    /// folder: nothing under it is marked missing or claimed as a
    /// move, and a prune forgets nothing of it.
    #[test]
    fn an_empty_mount_point_is_unavailable_not_deleted() {
        let dir = scratch("mount");
        let mnt = dir.join("mnt");
        let drive = mnt.join("drive");
        let day1 = drive.join("day1");
        std::fs::create_dir_all(&day1).unwrap();
        let (r5, _, _) = shoot(&day1);
        let mut lib = Library::open_in_memory().unwrap();
        assert_eq!(lib.index_tree(&drive, &mut quiet()).unwrap().added, 3);
        // Unmounted: the folder stays, empty.
        let off = dir.join("drive.off");
        std::fs::rename(&drive, &off).unwrap();
        std::fs::create_dir(&drive).unwrap();
        let laptop = dir.join("laptop");
        std::fs::create_dir(&laptop).unwrap();
        std::fs::copy(off.join("day1").join("r5.tif"), laptop.join("r5.tif")).unwrap();
        let report = lib.index_folder(&laptop, &mut quiet()).unwrap();
        assert_eq!((report.added, report.moved), (1, 0), "{report:?}");
        let report = lib.index_tree(&drive, &mut quiet()).unwrap();
        assert_eq!(
            report,
            Report {
                unavailable: vec![canonical(&drive).unwrap()],
                ..Report::default()
            }
        );
        let report = lib.index_folder(&drive, &mut quiet()).unwrap();
        assert_eq!(report.unavailable.len(), 1, "{report:?}");
        assert_eq!(lib.prune_missing().unwrap(), 0);
        assert_eq!(names(&lib, "missing:yes"), Vec::<String>::new());
        assert!(!lib.by_path(&r5).unwrap().unwrap().missing);
        // A mount point inside a tree shields what is under it too.
        let report = lib.index_tree(&mnt, &mut quiet()).unwrap();
        assert_eq!(
            (report.missing, report.unavailable.len()),
            (0, 1),
            "{report:?}"
        );
        // Mounted again: everything is where it was.
        std::fs::remove_dir(&drive).unwrap();
        std::fs::rename(&off, &drive).unwrap();
        let report = lib.index_tree(&drive, &mut quiet()).unwrap();
        assert_eq!((report.unchanged, report.added), (3, 0), "{report:?}");
        // An empty folder the index knows nothing of is just empty.
        let fresh = dir.join("fresh");
        std::fs::create_dir(&fresh).unwrap();
        assert_eq!(
            lib.index_folder(&fresh, &mut quiet()).unwrap(),
            Report::default()
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A folder that is not there and that the index knows nothing
    /// of is a name mistyped, and an error; one with rows is the
    /// deleted-folder case.
    #[test]
    fn a_mistyped_folder_is_an_error() {
        let dir = scratch("typo");
        shoot(&dir);
        let mut lib = Library::open_in_memory().unwrap();
        let typo = dir.join("tpyo");
        let said = lib
            .index_folder(&typo, &mut quiet())
            .unwrap_err()
            .to_string();
        assert!(said.contains("tpyo"), "{said}");
        assert!(lib.index_tree(&typo, &mut quiet()).is_err());
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let sub = dir.join("sub");
        std::fs::create_dir(&sub).unwrap();
        write_frame(&sub.join("x.tif"), &A7, 1);
        lib.index_folder(&sub, &mut quiet()).unwrap();
        greycard_core::testing::remove_dir_retry(&sub);
        assert_eq!(lib.index_folder(&sub, &mut quiet()).unwrap().missing, 1);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A link to a file is one entry of its folder, under its own
    /// name, and a save through the link or a lookup by it finds that
    /// row and not a second one for the target.
    #[cfg(unix)]
    #[test]
    fn a_linked_file_has_one_row() {
        let dir = scratch("link");
        let (r5, _, _) = shoot(&dir);
        let link = dir.join("link.tif");
        std::os::unix::fs::symlink(&r5, &link).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        assert_eq!(lib.index_folder(&dir, &mut quiet()).unwrap().added, 4);
        let e = lib.by_path(&link).unwrap().expect("the link's own row");
        assert_eq!(e.name(), "link.tif");
        let report = lib.index_file(&link).unwrap();
        assert_eq!((report.added, report.unchanged), (0, 1), "{report:?}");
        assert_eq!(lib.len().unwrap(), 4);
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.unchanged, 4, "{report:?}");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Two names that a lossy conversion spells the same are two
    /// files, and a copy of a file with such a name is a copy.
    #[cfg(unix)]
    #[test]
    fn a_name_that_is_not_utf8_is_stored_as_its_bytes() {
        use std::os::unix::ffi::OsStrExt;
        let dir = scratch("bytes");
        let a = dir.join(std::ffi::OsStr::from_bytes(b"caf\xe9.tif"));
        let b = dir.join(std::ffi::OsStr::from_bytes(b"caf\xff.tif"));
        // APFS refuses a name that is not UTF-8 ("Illegal byte
        // sequence"), so on a Mac there is nothing to test.
        if let Err(e) = std::fs::write(&b, b"") {
            eprintln!("skipped a_name_that_is_not_utf8_is_stored_as_its_bytes: {e}");
            return;
        }
        write_frame(&a, &R5, 11);
        write_frame(&b, &R6, 12);
        assert_eq!(a.to_string_lossy(), b.to_string_lossy());
        let mut lib = Library::open_in_memory().unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.added, 2, "{report:?}");
        assert!(report.errors.is_empty());
        assert_eq!(lib.len().unwrap(), 2);
        assert_eq!(
            lib.by_path(&a).unwrap().unwrap().exif.camera,
            "Canon EOS R5"
        );
        assert_eq!(
            lib.by_path(&b).unwrap().unwrap().exif.camera,
            "Canon EOS R6m2"
        );
        assert_eq!(
            lib.by_path(&a).unwrap().unwrap().path,
            canonical(&a).unwrap()
        );
        // A second pass and a copy: no flip-flop between moved and
        // added, since the stored path is one that exists.
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.unchanged, 2, "{report:?}");
        std::fs::copy(&a, dir.join("copy.tif")).unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.added, 1, "{report:?}");
        assert_eq!(report.moved, 0);
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.unchanged, 3, "{report:?}");
        assert_eq!(report.moved, 0);
        assert_eq!(lib.len().unwrap(), 3);
        // The folder listing shows the name as best it can.
        assert_eq!(names(&lib, "caf").len(), 2);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_tree_is_indexed_folder_by_folder_and_hidden_folders_are_not() {
        let dir = scratch("tree");
        shoot(&dir);
        let sub = dir.join("day2");
        std::fs::create_dir(&sub).unwrap();
        write_frame(&sub.join("x.tif"), &A7, 7);
        // The hidden sidecar folder holds a .gcd, and a hidden
        // folder with a picture in it is somebody else's business.
        let hidden = dir.join(".cache");
        std::fs::create_dir(&hidden).unwrap();
        write_frame(&hidden.join("thumb.tif"), &A7, 8);
        let mut lib = Library::open_in_memory().unwrap();
        let report = lib.index_tree(&dir, &mut quiet()).unwrap();
        assert_eq!(report.added, 4, "{report:?}");
        assert!(report.skipped.is_empty());
        assert_eq!(lib.folders().unwrap().len(), 2);
        assert_eq!(names(&lib, "camera:sony"), ["a7.tif", "x.tif"]);
        // A symbolic link to a folder is not followed, and is named.
        #[cfg(unix)]
        {
            let link = dir.join("link");
            std::os::unix::fs::symlink(&sub, &link).unwrap();
            let report = lib.index_tree(&dir, &mut quiet()).unwrap();
            assert_eq!(report.skipped, vec![link]);
            assert_eq!(report.added, 0);
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Another program's package below a root (Apple Photos' library,
    /// Lightroom's previews), in any case, is not gone into: none of its
    /// files is a row and it is no folder of the library.
    #[test]
    fn a_package_below_a_root_is_not_walked() {
        let dir = scratch("package-below");
        let day = dir.join("day");
        std::fs::create_dir(&day).unwrap();
        write_frame(&day.join("x.tif"), &A7, 7);
        let photos = dir
            .join("Photos Library.photoslibrary")
            .join("resources")
            .join("derivatives");
        std::fs::create_dir_all(&photos).unwrap();
        write_frame(&photos.join("d.tif"), &A7, 8);
        let previews = day.join("Catalog Smart Previews.LRDATA").join("0");
        std::fs::create_dir_all(&previews).unwrap();
        write_frame(&previews.join("p.tif"), &A7, 9);
        let mut lib = Library::open_in_memory().unwrap();
        let report = lib.index_tree(&dir, &mut quiet()).unwrap();
        assert_eq!(report.added, 1, "{report:?}");
        assert_eq!(names(&lib, "camera:sony"), ["x.tif"]);
        assert_eq!(lib.folders().unwrap(), [canonical(&day).unwrap()]);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A root that is itself a package, named on purpose, is walked; a
    /// package below it is not.
    #[test]
    fn a_root_that_is_a_package_is_walked() {
        let dir = scratch("package-root");
        let root = dir.join("Photos Library.photoslibrary");
        let originals = root.join("originals").join("0");
        std::fs::create_dir_all(&originals).unwrap();
        write_frame(&originals.join("o.tif"), &A7, 7);
        let inner = root.join("Previews.lrdata");
        std::fs::create_dir_all(&inner).unwrap();
        write_frame(&inner.join("p.tif"), &A7, 8);
        let mut lib = Library::open_in_memory().unwrap();
        let report = lib.index_tree(&root, &mut quiet()).unwrap();
        assert_eq!(report.added, 1, "{report:?}");
        assert_eq!(names(&lib, "camera:sony"), ["o.tif"]);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Rows an index made under a package before the walks passed over
    /// packages go on the next pass over the root, missing or not; the
    /// files and the sidecars beside them stay on the disk.
    #[test]
    fn old_rows_under_a_package_go_on_the_next_pass() {
        let dir = scratch("package-rows");
        write_frame(&dir.join("x.tif"), &A7, 7);
        let inside = dir.join("Old.aplibrary").join("Masters");
        std::fs::create_dir_all(&inside).unwrap();
        write_frame(&inside.join("m.tif"), &A7, 8);
        write_frame(&inside.join("n.tif"), &A7, 9);
        let sidecars = inside.join(greycard_edit::SIDECAR_FOLDER);
        std::fs::create_dir_all(&sidecars).unwrap();
        let sidecar = sidecars.join("m.tif.gcd");
        std::fs::write(&sidecar, b"{}").unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        // As an older build left them: the package's folder indexed.
        lib.index_folder(&dir, &mut quiet()).unwrap();
        lib.index_folder(&inside, &mut quiet()).unwrap();
        assert_eq!(lib.len().unwrap(), 3);
        // One of them already marked missing, and the other with an
        // archive write owed.
        lib.conn_mut()
            .execute(
                "UPDATE files SET missing_since = 1 WHERE name = 'n.tif'",
                [],
            )
            .unwrap();
        let owed = path_bytes(&canonical(&inside).unwrap().join("m.tif"));
        lib.conn_mut()
            .execute(
                "INSERT INTO pending (hash, archive, copy, frame, since, reason) \
                 VALUES ('h', x'00', x'00', ?, 1, 'r')",
                params![owed],
            )
            .unwrap();
        let report = lib.index_tree(&dir, &mut quiet()).unwrap();
        assert_eq!(report.forgotten, 2, "{report:?}");
        assert_eq!(report.missing, 0, "{report:?}");
        assert_eq!(lib.len().unwrap(), 1);
        assert_eq!(lib.folders().unwrap(), [canonical(&dir).unwrap()]);
        assert!(inside.join("m.tif").is_file());
        assert!(sidecar.is_file());
        let pending: i64 = lib
            .conn_mut()
            .query_row("SELECT count(*) FROM pending", [], |r| r.get(0))
            .unwrap();
        assert_eq!(pending, 1, "the archive write owed is kept");
        // A second pass finds nothing more to forget.
        let again = lib.index_tree(&dir, &mut quiet()).unwrap();
        assert_eq!(again.forgotten, 0, "{again:?}");
        // Once a root: a frame opened there by hand since keeps its row
        // through the walks after.
        lib.index_folder(&inside, &mut quiet()).unwrap();
        assert_eq!(lib.len().unwrap(), 3);
        let after = lib.index_tree(&dir, &mut quiet()).unwrap();
        assert_eq!((after.forgotten, after.missing), (0, 0), "{after:?}");
        assert_eq!(lib.len().unwrap(), 3);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A folder past the batch size commits as it goes, so a reader
    /// on another connection sees the first batch before the folder
    /// is done, and a read-only open never waits.
    #[test]
    fn a_pass_commits_in_batches_and_a_reader_gets_in() {
        let dir = scratch("batch");
        for i in 0..(BATCH + 5) {
            write_frame(&dir.join(format!("f{i:03}.tif")), &R5, i as u16);
        }
        let db = dir.join("lib").join("library.sqlite");
        let mut lib = Library::open(&db).unwrap();
        let reader = Library::open_read_only(&db).unwrap();
        assert!(reader.is_read_only());
        let mut seen_mid_pass = None;
        let report = lib
            .index_folder(&dir, &mut |p| {
                if p.done == BATCH + 2 {
                    seen_mid_pass = Some(reader.len().unwrap());
                }
            })
            .unwrap();
        assert_eq!(report.added, BATCH + 5);
        // The first batch was committed before the pass ended.
        assert_eq!(seen_mid_pass, Some(BATCH));
        assert_eq!(reader.len().unwrap(), BATCH + 5);
        drop(reader);
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A pass asked to stop ends after the batch it is on, keeps what
    /// it wrote, marks nothing missing, and the next pass takes up
    /// where it left off.
    #[test]
    fn a_pass_stops_between_batches_and_the_next_takes_up_from_there() {
        let dir = scratch("stop");
        for i in 0..(BATCH + 5) {
            write_frame(&dir.join(format!("f{i:03}.tif")), &R5, i as u16);
        }
        let mut lib = Library::open_in_memory().unwrap();
        let report = lib
            .index_folder_until(&dir, &mut quiet(), &|| true)
            .unwrap();
        assert!(report.stopped);
        assert_eq!(report.added, BATCH);
        assert_eq!(lib.len().unwrap(), BATCH);
        // A file gone before a stopped pass is not marked: the pass
        // did not look for it.
        std::fs::remove_file(dir.join("f000.tif")).unwrap();
        let report = lib
            .index_folder_until(&dir, &mut quiet(), &|| true)
            .unwrap();
        assert!(report.stopped);
        assert_eq!(report.missing, 0);
        // Its batch was f001 to f050, the last of them new.
        assert_eq!((report.unchanged, report.added), (BATCH - 1, 1));
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert!(!report.stopped);
        assert_eq!(report.added, 4);
        assert_eq!(report.missing, 1);
        assert_eq!(report.unchanged, BATCH);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_library_on_disk_keeps_what_it_indexed() {
        let dir = scratch("disk");
        shoot(&dir);
        let db = dir.join("lib").join("library.sqlite");
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&dir, &mut quiet()).unwrap();
            lib.checkpoint().unwrap();
            assert!(lib.size_on_disk().unwrap() > 0);
        }
        let lib = Library::open_read_only(&db).unwrap();
        assert_eq!(lib.len().unwrap(), 3);
        assert_eq!(names(&lib, "flag:pick"), ["r5.tif"]);
        assert_eq!(lib.path(), db);
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The sample raws, when they are to hand: `GREYCARD_SAMPLES`
    /// or the workspace's `target/work/samples`. Real cameras' EXIF
    /// through the raw probe. Skipped, and says so, when neither is
    /// there.
    #[test]
    fn the_sample_raws_index_with_their_exif() {
        let samples = std::env::var_os("GREYCARD_SAMPLES")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/work/samples")
            });
        let Ok(files) = list_folder(&samples) else {
            eprintln!(
                "no sample raws at {}; set GREYCARD_SAMPLES to a folder of them",
                samples.display()
            );
            return;
        };
        let raws: Vec<&PathBuf> = files
            .iter()
            .filter(|p| greycard_core::decode::is_raw_path(p))
            .collect();
        if raws.is_empty() {
            eprintln!("no raws under {}", samples.display());
            return;
        }
        let mut lib = Library::open_in_memory().unwrap();
        let report = lib.index_folder(&samples, &mut quiet()).unwrap();
        assert_eq!(report.added, files.len(), "{report:?}");
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        // A Canon CRW says its camera and nothing more: rawler's CRW
        // decoder reads none of the CIFF's EXIF (a gap upstream).
        let crw = |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("crw"));
        let raws: Vec<&PathBuf> = raws.into_iter().filter(|p| !crw(p)).collect();
        for raw in files.iter().filter(|p| crw(p)) {
            let e = lib.by_path(raw).unwrap().unwrap();
            assert!(!e.exif.camera.is_empty(), "{}: no camera", raw.display());
        }
        for raw in &raws {
            let e = lib.by_path(raw).unwrap().unwrap();
            assert!(!e.exif.camera.is_empty(), "{}: no camera", raw.display());
            assert!(e.exif.iso.is_some(), "{}: no ISO", raw.display());
            assert!(e.exif.shutter.is_some(), "{}: no shutter", raw.display());
            assert!(e.exif.aperture.is_some(), "{}: no aperture", raw.display());
            assert!(e.exif.focal.is_some(), "{}: no focal length", raw.display());
            let taken = e
                .exif
                .taken
                .as_deref()
                .unwrap_or_else(|| panic!("{}: no date", raw.display()));
            assert!(
                taken.len() >= 10 && &taken[4..5] == "-",
                "{}: {taken}",
                raw.display()
            );
        }
        // A lens is not every body's to say (a Panasonic RW2 in the
        // samples names none), but most do.
        let with_lens = lib
            .query(&Filter::default())
            .unwrap()
            .iter()
            .filter(|e| e.exif.lens.is_some())
            .count();
        assert!(
            raws.is_empty() || with_lens * 2 > raws.len(),
            "{with_lens} of {} lenses",
            raws.len()
        );
        // Every raw answers some camera filter, and the filters
        // partition the folder.
        let all = lib.count(&Filter::default()).unwrap();
        let canon = lib.count(&Filter::parse("make:canon").unwrap()).unwrap();
        let not_canon = lib.count(&Filter::parse("make!=canon").unwrap()).unwrap();
        let no_make = lib
            .query(&Filter::default())
            .unwrap()
            .iter()
            .filter(|e| e.exif.make.is_empty())
            .count();
        assert_eq!(canon + not_canon + no_make, all);
        // A picture without EXIF has no ISO and answers neither side.
        let low = lib.count(&Filter::parse("iso<800").unwrap()).unwrap();
        let high = lib.count(&Filter::parse("iso>=800").unwrap()).unwrap();
        let with_iso = lib.count(&Filter::parse("iso>=0").unwrap()).unwrap();
        assert_eq!(low + high, with_iso);
        assert!(with_iso >= raws.len());
        let report = lib.index_folder(&samples, &mut quiet()).unwrap();
        assert_eq!(report.unchanged, files.len(), "{report:?}");
        // The maker's tags beside the EXIF: every Canon and Fujifilm
        // raw names its maker, and a frame called fixed has a style.
        for raw in &raws {
            let e = lib.by_path(raw).unwrap().unwrap();
            let make = e.exif.make.to_ascii_lowercase();
            if make.starts_with("canon") || make.starts_with("fujifilm") {
                assert!(e.exif.style.maker.is_some(), "{}: no maker", raw.display());
            }
            if e.exif.style.fixed {
                assert!(e.exif.style.style.is_some(), "{}", raw.display());
            }
        }
    }

    /// The numbers for the notes: a thousand frames, half with a
    /// sidecar, into a library on disk. Prints the database's size
    /// and the times; ignored, since it is a measurement and not a
    /// check. `cargo test -p greycard-library -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement, run by hand"]
    fn a_thousand_frames_for_the_numbers() {
        let dir = scratch("thousand");
        let frames = [R5, R6, A7];
        for i in 0..1000u32 {
            let path = dir.join(format!("IMG_{i:04}.tif"));
            write_frame(&path, &frames[(i % 3) as usize], i as u16);
            if i % 2 == 0 {
                let mut s = Sidecar::default();
                s.meta.rating = (i % 6) as u8;
                s.meta.flag = if i % 5 == 0 { Flag::Pick } else { Flag::None };
                s.meta
                    .set_keywords(vec![format!("shoot{}", i / 100), "Skye".into()]);
                s.save(&path).unwrap();
            }
        }
        let db = dir.join("lib").join("library.sqlite");
        let mut lib = Library::open(&db).unwrap();
        let start = std::time::Instant::now();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        let first = start.elapsed();
        assert_eq!(report.added, 1000, "{report:?}");
        let start = std::time::Instant::now();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        let second = start.elapsed();
        assert_eq!(report.unchanged, 1000, "{report:?}");
        lib.checkpoint().unwrap();
        let size = lib.size_on_disk().unwrap();
        let start = std::time::Instant::now();
        let picks = lib
            .query(&Filter::parse("flag:pick rating>=3 keyword:shoot4 camera:R6").unwrap())
            .unwrap();
        let listed = start.elapsed();
        let start = std::time::Instant::now();
        let n = lib
            .count(&Filter::parse("iso>=3200 date:2026-09").unwrap())
            .unwrap();
        let counted = start.elapsed();
        eprintln!(
            "1000 frames under {}: first pass {:.3} s, second {:.3} s; {size} bytes on disk, {} a row; \
             a four-term query {:.1} ms for {} rows, a count {:.1} ms for {n}",
            dir.display(),
            first.as_secs_f64(),
            second.as_secs_f64(),
            size / 1000,
            listed.as_secs_f64() * 1000.0,
            picks.len(),
            counted.as_secs_f64() * 1000.0,
        );
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The roots' questions: every file under them by folder then
    /// name, a root's count, the missing left out, and a folder
    /// beside a root whose name starts like it not under it.
    #[test]
    fn the_files_under_the_roots_are_listed_by_folder_then_name() {
        let dir = scratch("under");
        let (a, a2, b, ab) = (
            dir.join("a"),
            dir.join("a2"),
            dir.join("b"),
            dir.join("a").join("day"),
        );
        for d in [&a, &a2, &b, &ab] {
            std::fs::create_dir_all(d).unwrap();
        }
        write_frame(&a.join("z.tif"), &R5, 1);
        write_frame(&ab.join("c.tif"), &R6, 2);
        write_frame(&ab.join("b.tif"), &A7, 3);
        write_frame(&a2.join("n.tif"), &R5, 4);
        write_frame(&b.join("m.tif"), &R6, 5);
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_tree(&dir, &mut quiet()).unwrap();
        let under =
            |lib: &Library, roots: &[PathBuf]| -> Vec<PathBuf> { lib.paths_under(roots).unwrap() };
        assert_eq!(
            under(&lib, std::slice::from_ref(&a)),
            [a.join("z.tif"), ab.join("b.tif"), ab.join("c.tif")]
        );
        assert_eq!(
            under(&lib, &[b.clone(), a.clone()]),
            [
                a.join("z.tif"),
                ab.join("b.tif"),
                ab.join("c.tif"),
                b.join("m.tif")
            ]
        );
        assert_eq!(lib.count_under(&a).unwrap(), 3);
        assert_eq!(lib.count_under(&a2).unwrap(), 1);
        assert!(under(&lib, &[]).is_empty());
        // The whole disk as a root (`/`, or a drive's own `D:\` on
        // Windows): nothing is left out for want of a separator
        // doubled.
        let disk = dir.ancestors().last().unwrap().to_path_buf();
        assert_eq!(under(&lib, &[disk]).len(), 5);
        std::fs::remove_file(ab.join("b.tif")).unwrap();
        lib.index_folder(&ab, &mut quiet()).unwrap();
        assert_eq!(
            under(&lib, std::slice::from_ref(&a)),
            [a.join("z.tif"), ab.join("c.tif")]
        );
        assert_eq!(lib.count_under(&a).unwrap(), 2);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The walked marks: set and read by the root's exact path, forgotten
    /// with the root and the folders under it and not a root beside it
    /// whose name starts like it, and seeded once a library from the rows.
    #[test]
    fn a_roots_walked_mark_is_kept_forgotten_and_seeded_once() {
        let dir = scratch("walked-marks");
        let (a, a2, ab, b) = (
            dir.join("a"),
            dir.join("a2"),
            dir.join("a").join("day"),
            dir.join("b"),
        );
        for d in [&a2, &ab, &b] {
            std::fs::create_dir_all(d).unwrap();
        }
        write_frame(&ab.join("x.tif"), &R5, 1);
        let mut lib = Library::open_in_memory().unwrap();
        assert!(!lib.walked_whole(&a).unwrap());
        for r in [&a, &a2, &ab] {
            lib.mark_walked_whole(r).unwrap();
        }
        assert!(lib.walked_whole(&a).unwrap());
        assert!(!lib.walked_whole(&b).unwrap());
        assert_eq!(lib.forget_walked_whole(&a).unwrap(), 2, "a and a/day");
        assert!(!lib.walked_whole(&a).unwrap());
        assert!(!lib.walked_whole(&ab).unwrap());
        assert!(lib.walked_whole(&a2).unwrap(), "beside a, not under it");
        // Seeded from the rows: a, with rows, marked; b, with none, not.
        let canonical = crate::nearest_canonical(&dir);
        let (ca, cb) = (canonical.join("a"), canonical.join("b"));
        lib.index_folder(&ab, &mut quiet()).unwrap();
        assert_eq!(
            lib.seed_walked_whole(&[ca.clone(), cb.clone()]).unwrap(),
            Some(1)
        );
        assert!(lib.walked_whole(&ca).unwrap());
        assert!(!lib.walked_whole(&cb).unwrap());
        // Once a library: a root forgotten since is not marked again.
        lib.forget_walked_whole(&ca).unwrap();
        assert_eq!(
            lib.seed_walked_whole(std::slice::from_ref(&ca)).unwrap(),
            None
        );
        assert!(!lib.walked_whole(&ca).unwrap());
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A root's folders as a tree is built from them: each folder with
    /// files directly in it and how many, the root's own among them, a
    /// folder beside the root whose name starts like it left out, and
    /// a folder's own rows without those of the folders under it.
    #[test]
    fn a_roots_folders_are_counted_and_a_folders_own_rows_listed() {
        let dir = scratch("folder-counts");
        let (a, a2, ab, abc) = (
            dir.join("a"),
            dir.join("a2"),
            dir.join("a").join("day"),
            dir.join("a").join("day").join("more"),
        );
        for d in [&a, &a2, &ab, &abc] {
            std::fs::create_dir_all(d).unwrap();
        }
        write_frame(&a.join("z.tif"), &R5, 1);
        write_frame(&ab.join("c.tif"), &R6, 2);
        write_frame(&ab.join("b.tif"), &A7, 3);
        write_frame(&abc.join("d.tif"), &A7, 4);
        write_frame(&a2.join("n.tif"), &R5, 5);
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_tree(&dir, &mut quiet()).unwrap();
        assert_eq!(
            lib.folder_counts_under_canonical(&a).unwrap(),
            [(a.clone(), 1), (ab.clone(), 2), (abc.clone(), 1)]
        );
        // The parent of them all has no file of its own and is not
        // listed.
        assert_eq!(lib.folder_counts_under_canonical(&dir).unwrap().len(), 4);
        let own: Vec<PathBuf> = lib
            .rows_in_canonical(&ab, crate::Order::NAME)
            .unwrap()
            .into_iter()
            .map(|(p, _)| p)
            .collect();
        assert_eq!(own, [ab.join("b.tif"), ab.join("c.tif")]);
        assert_eq!(lib.count_in_canonical(&ab).unwrap(), 2);
        assert_eq!(lib.count_in_canonical(&dir).unwrap(), 0);
        assert!(
            lib.rows_in_canonical(&dir, crate::Order::NAME)
                .unwrap()
                .is_empty()
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A file moved from one folder under a root to another, either
    /// way round the walk's order, keeps its row and is not missing
    /// at the end of the tree pass; and the window can ask where the
    /// row it knew is now.
    #[test]
    fn a_file_moved_across_folders_is_found_by_a_tree_pass() {
        let dir = scratch("tree-move");
        let (early, late) = (dir.join("a-early"), dir.join("z-late"));
        std::fs::create_dir_all(&early).unwrap();
        std::fs::create_dir_all(&late).unwrap();
        // A frame left in each folder, so neither is ever empty (an
        // emptied folder is an unmounted drive's mount point to the
        // index, §160).
        write_frame(&early.join("stay.tif"), &A7, 1);
        write_frame(&late.join("stay2.tif"), &A7, 2);
        write_frame(&early.join("x.tif"), &R5, 3);
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_tree(&dir, &mut quiet()).unwrap();
        let id = lib.by_path(&early.join("x.tif")).unwrap().unwrap().id;

        // Walked first, then its new folder: missing, then claimed.
        std::fs::rename(early.join("x.tif"), late.join("x.tif")).unwrap();
        let report = lib.index_tree(&dir, &mut quiet()).unwrap();
        assert_eq!(report.moved, 1, "{report:?}");
        assert_eq!(report.added, 0, "{report:?}");
        let row = lib.by_path(&late.join("x.tif")).unwrap().unwrap();
        assert_eq!((row.id, row.missing), (id, false));
        assert_eq!(lib.found_at(&[id]).unwrap()[&id], late.join("x.tif"));

        // And back, the new folder walked first: claimed at once.
        std::fs::rename(late.join("x.tif"), early.join("x.tif")).unwrap();
        let report = lib.index_tree(&dir, &mut quiet()).unwrap();
        assert_eq!((report.moved, report.missing, report.added), (1, 0, 0));
        let row = lib.by_path(&early.join("x.tif")).unwrap().unwrap();
        assert_eq!((row.id, row.missing), (id, false));
        assert_eq!(lib.len().unwrap(), 3);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A folder renamed is not a move to the index — the old folder
    /// is gone, which is what an unmounted drive looks like — so its
    /// files are new rows. The window still finds its frame, by the
    /// hash of the row it knew.
    #[test]
    fn a_frame_in_a_renamed_folder_is_found_by_its_hash() {
        let dir = scratch("found-at");
        let (old, new) = (dir.join("old"), dir.join("new"));
        std::fs::create_dir_all(&old).unwrap();
        write_frame(&old.join("x.tif"), &R5, 1);
        write_frame(&old.join("y.tif"), &R6, 2);
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_tree(&dir, &mut quiet()).unwrap();
        let id = lib.by_path(&old.join("x.tif")).unwrap().unwrap().id;
        std::fs::rename(&old, &new).unwrap();
        lib.index_tree(&dir, &mut quiet()).unwrap();
        let old_row = lib.by_hash(&hash::hash_file(&new.join("x.tif")).unwrap());
        assert_eq!(
            old_row.unwrap().len(),
            2,
            "the old row, missing, and a new one"
        );
        assert_eq!(lib.found_at(&[id]).unwrap()[&id], new.join("x.tif"));
        // Gone for good: no answer.
        std::fs::remove_file(new.join("x.tif")).unwrap();
        lib.index_folder(&new, &mut quiet()).unwrap();
        assert!(lib.found_at(&[id]).unwrap().is_empty());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A file away when its folder was renamed waits for it in the new
    /// folder: moved back there under another name, it is a move, its
    /// row and its sidecar kept. A row whose name the new folder has
    /// stays in the old one.
    #[test]
    fn a_file_away_while_its_folder_is_renamed_is_a_move_when_it_comes_back() {
        let dir = scratch("away-renamed");
        let root = dir.join("root");
        let [a, b] = ["a", "b"].map(|n| root.join(n));
        std::fs::create_dir_all(&a).unwrap();
        write_frame(&a.join("x.tif"), &R5, 1);
        write_frame(&a.join("y.tif"), &R6, 2);
        write_frame(&a.join("z.tif"), &A7, 3);
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_tree(&root, &mut quiet()).unwrap();
        let before = lib.by_path(&a.join("z.tif")).unwrap().unwrap();
        let mut edit = Sidecar::default();
        edit.meta.rating = 5;
        edit.save(&a.join("z.tif")).unwrap();
        lib.index_tree(&root, &mut quiet()).unwrap();
        // z out of the root, then the folder renamed.
        let outside = dir.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::rename(a.join("z.tif"), outside.join("z.tif")).unwrap();
        lib.index_tree(&root, &mut quiet()).unwrap();
        std::fs::rename(&a, &b).unwrap();
        let report = lib.index_tree(&root, &mut quiet()).unwrap();
        assert_eq!(report.moved_folders.len(), 1, "{report:?}");
        // Back into the new folder, renamed.
        std::fs::rename(outside.join("z.tif"), b.join("z2.tif")).unwrap();
        let report = lib.index_tree(&root, &mut quiet()).unwrap();
        let cb = canonical(&b).unwrap();
        assert_eq!(
            report.moved_files,
            [(cb.join("z.tif"), cb.join("z2.tif"))],
            "{report:?}"
        );
        assert_eq!(report.added, 0, "{report:?}");
        let after = lib.by_path(&b.join("z2.tif")).unwrap().unwrap();
        assert_eq!(after.id, before.id);
        assert_eq!(after.meta.rating, 5);
        // x and y, live in the new folder, left their old rows behind.
        assert!(lib.by_path(&a.join("x.tif")).unwrap().unwrap().missing);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A folder renamed is said by its old path and its new: found in
    /// one tree pass (the editor closed), or in two passes on the same
    /// connection, one over each folder, in either order (the watcher's,
    /// the editor open), and renamed back to a name whose rows are
    /// missing. Copied twice and the original deleted is a tie, and no
    /// rename; deleted with one of three files carried out first, none.
    #[test]
    fn a_renamed_folder_is_said_by_both_paths() {
        let dir = scratch("folder-renamed");
        let [a, b, c] = ["a", "b", "c"].map(|n| dir.join(n));
        std::fs::create_dir_all(&a).unwrap();
        write_frame(&a.join("x.tif"), &R5, 1);
        write_frame(&a.join("y.tif"), &R6, 2);
        write_frame(&a.join("z.tif"), &A7, 3);
        let canon = |p: &Path| canonical(p).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_tree(&dir, &mut quiet()).unwrap();
        let ca = canon(&a);

        // One pass over the root.
        std::fs::rename(&a, &b).unwrap();
        let report = lib.index_tree(&dir, &mut quiet()).unwrap();
        assert_eq!(
            report.moved_folders,
            [(ca.clone(), canon(&b))],
            "{report:?}"
        );
        assert_eq!((report.added, report.missing), (3, 3), "{report:?}");
        let report = lib.index_tree(&dir, &mut quiet()).unwrap();
        assert!(report.moved_folders.is_empty(), "nothing new: {report:?}");

        // Two passes, the new folder's first.
        std::fs::rename(&b, &c).unwrap();
        let cb = ca.with_file_name("b");
        let report = lib.index_tree(&c, &mut quiet()).unwrap();
        assert!(report.moved_folders.is_empty(), "{report:?}");
        let report = lib.index_tree(&b, &mut quiet()).unwrap();
        assert_eq!(
            report.moved_folders,
            [(cb.clone(), canon(&c))],
            "{report:?}"
        );

        // Back to a, whose rows come back from missing: the old
        // folder's pass first.
        let cc = canon(&c);
        std::fs::rename(&c, &a).unwrap();
        let report = lib.index_tree(&c, &mut quiet()).unwrap();
        assert!(report.moved_folders.is_empty(), "{report:?}");
        let report = lib.index_tree(&a, &mut quiet()).unwrap();
        assert_eq!(report.moved_folders, [(cc, ca.clone())], "{report:?}");
        assert_eq!(report.returned, 3, "{report:?}");

        // Copied twice, the original deleted: a tie.
        for to in [&b, &c] {
            std::fs::create_dir_all(to).unwrap();
            for name in ["x.tif", "y.tif", "z.tif"] {
                std::fs::copy(a.join(name), to.join(name)).unwrap();
            }
        }
        lib.index_tree(&dir, &mut quiet()).unwrap();
        greycard_core::testing::remove_dir_retry(&a);
        let report = lib.index_tree(&dir, &mut quiet()).unwrap();
        assert!(report.moved_folders.is_empty(), "{report:?}");
        assert_eq!(report.missing, 3, "{report:?}");

        // One file of three carried out, and the folder deleted.
        greycard_core::testing::remove_dir_retry(&c);
        let picks = dir.join("picks");
        std::fs::create_dir_all(&picks).unwrap();
        std::fs::rename(b.join("x.tif"), picks.join("x.tif")).unwrap();
        greycard_core::testing::remove_dir_retry(&b);
        let report = lib.index_tree(&dir, &mut quiet()).unwrap();
        assert!(report.moved_folders.is_empty(), "{report:?}");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The halves of a rename wait a while and no longer; a new folder
    /// is claimed once; more than half of each side's files is needed;
    /// a tie drops the halves it weighed; and folders gone in one pass
    /// are none of them another's new name, in either order.
    #[test]
    fn a_half_of_a_rename_waits_and_is_matched_once() {
        let files = |names: &[&str]| -> Files {
            names
                .iter()
                .map(|n| (OsString::from(n), format!("h-{n}")))
                .collect()
        };
        let at = |n: &str| Path::new(&std::path::MAIN_SEPARATOR_STR).join("s").join(n);
        let gone =
            |r: &mut Renames, n: &str, f: &[&str], t: Instant| r.gone(vec![(at(n), files(f))], t);
        let t = Instant::now();
        let mut r = Renames::default();
        assert!(gone(&mut r, "a", &["x", "y"], t).is_empty());
        let late = t + RENAME_WAIT + Duration::from_secs(1);
        assert!(
            r.live(at("b"), files(&["x", "y"]), late).is_none(),
            "too late"
        );
        // The live half waits now; a gone folder takes it, and a second
        // gone folder of the same files finds nothing left.
        assert_eq!(gone(&mut r, "c", &["x", "y"], late), [(at("c"), at("b"))]);
        assert!(gone(&mut r, "d", &["x", "y"], late).is_empty());
        // Half of the files is not more than half, on either side.
        let mut r = Renames::default();
        gone(&mut r, "a", &["x", "y"], t);
        assert!(r.live(at("b"), files(&["x"]), t).is_none());
        let mut r = Renames::default();
        gone(&mut r, "a", &["x", "y"], t);
        assert!(r.live(at("b"), files(&["x", "y", "p", "q"]), t).is_none());
        // A tie: two copies weighed against one gone folder are dropped,
        // and are no later folder's new name.
        let mut r = Renames::default();
        r.live(at("b"), files(&["x", "y", "z"]), t);
        r.live(at("c"), files(&["x", "y", "z"]), t);
        assert!(gone(&mut r, "a", &["x", "y", "z"], t).is_empty());
        assert!(r.live.is_empty());
        // Gone in one pass, in either order: neither is the other's.
        for order in [["b", "c"], ["c", "b"]] {
            let mut r = Renames::default();
            r.live(at("c"), files(&["x", "y", "z"]), t);
            let went = order.map(|n| (at(n), files(&["x", "y", "z"]))).to_vec();
            assert!(r.gone(went, t).is_empty(), "{order:?}");
        }
        // Kept to a bound.
        let mut r = Renames::default();
        for i in 0..RENAME_MOST + 5 {
            gone(&mut r, &i.to_string(), &["x"], t);
        }
        assert_eq!(r.gone.len(), RENAME_MOST);
    }

    /// A folder under the root that cannot be read is an error in the
    /// report, its rows left as they were, and the rest of the tree
    /// is indexed.
    #[cfg(unix)]
    #[test]
    fn a_locked_folder_under_a_root_is_said_and_walked_around() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("locked");
        let (locked, open) = (dir.join("a-locked"), dir.join("b-open"));
        std::fs::create_dir_all(&locked).unwrap();
        std::fs::create_dir_all(&open).unwrap();
        write_frame(&locked.join("x.tif"), &R5, 1);
        write_frame(&open.join("y.tif"), &R6, 2);
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_tree(&dir, &mut quiet()).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        write_frame(&open.join("z.tif"), &A7, 3);
        let passed = lib.index_tree(&dir, &mut quiet());
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        if std::fs::read_dir(&locked).is_ok() && passed.as_ref().is_ok_and(|r| r.errors.is_empty())
        {
            // Run as root, which reads the folder anyway.
            greycard_core::testing::remove_dir_retry(&dir);
            return;
        }
        let report = passed.unwrap();
        assert_eq!(report.added, 1, "{report:?}");
        assert_eq!(report.missing, 0, "the locked folder's row stands");
        assert_eq!(report.errors.len(), 1, "{report:?}");
        assert_eq!(report.errors[0].0, locked);
        assert_eq!(
            report.unreadable,
            std::slice::from_ref(&locked),
            "said as a folder"
        );
        assert!(report.may_pass.is_empty(), "a lock does not pass");
        assert_eq!(lib.len().unwrap(), 3);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A folder that goes between the walk's listing and its read is a
    /// delete when the root still reads, not empty, at the walk's end, and
    /// the index had nothing under it: unreadable, and nothing to try
    /// again. When the root has gone too, or reads empty (a mount point
    /// left by an unmount), it may pass, for the editor to walk the root
    /// again. When the whole disk drops and is back before the walk ends,
    /// the folders it had indexed say the disk dropped, though none may
    /// pass now.
    #[test]
    fn a_folder_gone_mid_walk_may_pass_only_with_its_root() {
        #[derive(Debug, Clone, Copy, PartialEq)]
        enum Case {
            Deleted,
            DeletedHadRows,
            RootGone,
            RootEmptied,
            BackBeforeTheEnd,
        }
        for case in [
            Case::Deleted,
            Case::DeletedHadRows,
            Case::RootGone,
            Case::RootEmptied,
            Case::BackBeforeTheEnd,
        ] {
            let dir = scratch(&format!("gone-mid-walk-{case:?}"));
            let disk = dir.join("disk");
            let (a, b, c) = (disk.join("a"), disk.join("b"), disk.join("c"));
            for (d, seed) in [(&a, 1), (&b, 2), (&c, 3)] {
                std::fs::create_dir_all(d).unwrap();
                write_frame(&d.join("x.tif"), &R5, seed);
            }
            let away = dir.join("away");
            let deleted = matches!(case, Case::Deleted | Case::DeletedHadRows);
            let (from, to) = if deleted {
                (b.clone(), away.clone())
            } else {
                (disk.clone(), away.clone())
            };
            let in_a = canonical(&a).unwrap();
            // A folder with rows deleted: in it, so its listing fails.
            let at = if case == Case::DeletedHadRows {
                canonical(&b).unwrap()
            } else {
                in_a.clone()
            };
            let (a, b, c) = (in_a.clone(), canonical(&b).unwrap(), canonical(&c).unwrap());
            let mut lib = Library::open_in_memory().unwrap();
            if matches!(case, Case::BackBeforeTheEnd | Case::DeletedHadRows) {
                lib.index_tree(&disk, &mut quiet()).unwrap();
            }
            let mut walk = lib.tree_walk(&disk).unwrap();
            let mut moved = None;
            let gone = std::cell::Cell::new(false);
            // Asked before b and before c once the disk is gone: back
            // before c, after b failed.
            let stops = std::cell::Cell::new(0);
            let report = lib.walk_until(
                &mut walk,
                &mut |p: Progress<'_>| {
                    if moved.is_none() && p.path.starts_with(&at) {
                        moved = Some(std::fs::rename(&from, &to));
                        gone.set(true);
                        if case == Case::RootEmptied {
                            std::fs::create_dir(&from).unwrap();
                        }
                    }
                },
                &|| {
                    if gone.get() {
                        stops.set(stops.get() + 1);
                    }
                    if case == Case::BackBeforeTheEnd && stops.get() == 2 {
                        std::fs::rename(&to, &from).unwrap();
                    }
                    false
                },
            );
            assert!(matches!(moved, Some(Ok(()))), "{case:?}: {moved:?}");
            let report = report.unwrap();
            let (may_pass, dropped) = match case {
                Case::Deleted | Case::DeletedHadRows => (Vec::new(), false),
                // `a`'s own listing of its subfolders fails after its files.
                Case::RootGone | Case::RootEmptied => (vec![a.clone(), b.clone(), c.clone()], true),
                Case::BackBeforeTheEnd => (Vec::new(), true),
            };
            assert_eq!(report.may_pass, may_pass, "{case:?}: {report:?}");
            assert_eq!(report.disk_dropped, dropped, "{case:?}: {report:?}");
            assert!(report.unreadable.contains(&b), "{case:?}: {report:?}");
            greycard_core::testing::remove_dir_retry(&dir);
        }
        assert!(may_pass(&std::io::Error::from_raw_os_error(5)) == cfg!(unix));
        assert!(!may_pass(&std::io::Error::from(
            std::io::ErrorKind::PermissionDenied
        )));
    }

    /// A tree pass asked to stop ends between folders, marks nothing
    /// missing, and the next one finishes the walk.
    #[test]
    fn a_tree_pass_stops_between_folders_and_takes_up_again() {
        let dir = scratch("tree-stop");
        for d in ["a", "b", "c"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
            write_frame(&dir.join(d).join("f.tif"), &R5, d.len() as u16);
        }
        std::fs::create_dir_all(dir.join("gone")).unwrap();
        write_frame(&dir.join("gone").join("g.tif"), &R6, 9);
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_tree(&dir, &mut quiet()).unwrap();
        greycard_core::testing::remove_dir_retry(&dir.join("gone"));
        for d in ["a", "b", "c"] {
            write_frame(&dir.join(d).join("new.tif"), &A7, 7);
        }
        let folders = std::cell::Cell::new(0);
        let report = lib
            .index_tree_until(
                &dir,
                &mut |p| {
                    if p.done == 0 {
                        folders.set(folders.get() + 1);
                    }
                },
                &|| folders.get() >= 2,
            )
            .unwrap();
        assert!(report.stopped, "{report:?}");
        assert_eq!(report.missing, 0, "the gone folder was not looked for");
        assert!(report.added < 3, "{report:?}");
        let report = lib.index_tree(&dir, &mut quiet()).unwrap();
        assert!(!report.stopped);
        assert_eq!(report.missing, 1);
        assert_eq!(
            lib.paths_under(std::slice::from_ref(&dir.to_path_buf()))
                .unwrap()
                .len(),
            6
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The review's repro for a frame "followed" to its backup: the
    /// frame copied to `backup/` and the original deleted. The copy is
    /// not where the frame went, and `found_at` has no answer for it,
    /// since the frame's own folder is still there.
    #[test]
    fn a_deleted_frame_is_not_found_at_its_copy() {
        let dir = scratch("found-copy");
        let (shoot, backup) = (dir.join("shoot"), dir.join("backup"));
        std::fs::create_dir_all(&shoot).unwrap();
        std::fs::create_dir_all(&backup).unwrap();
        write_frame(&shoot.join("x.tif"), &R5, 1);
        write_frame(&shoot.join("y.tif"), &R6, 2);
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_tree(&dir, &mut quiet()).unwrap();
        let id = lib.by_path(&shoot.join("x.tif")).unwrap().unwrap().id;
        std::fs::copy(shoot.join("x.tif"), backup.join("x.tif")).unwrap();
        lib.index_tree(&dir, &mut quiet()).unwrap();
        std::fs::remove_file(shoot.join("x.tif")).unwrap();
        lib.index_tree(&dir, &mut quiet()).unwrap();
        assert!(lib.by_path(&shoot.join("x.tif")).unwrap().unwrap().missing);
        assert!(
            lib.found_at(&[id]).unwrap().is_empty(),
            "a copy is not a move"
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A tree pass stopped over and over, as the launch pass is while
    /// someone culls, takes up where it stopped: every file is looked
    /// at once, not once a stop.
    #[test]
    fn a_tree_walk_stopped_again_and_again_still_gets_there() {
        let dir = scratch("tree-walk");
        for d in ["a", "b", "c", "d"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
            for n in 0..3 {
                write_frame(&dir.join(d).join(format!("f{n}.tif")), &R5, n);
            }
        }
        let mut lib = Library::open_in_memory().unwrap();
        let mut walk = lib.tree_walk(&dir).unwrap();
        let mut looked = 0;
        let mut calls = 0;
        loop {
            calls += 1;
            // A stop asked for before every folder, as a save waiting
            // does.
            let report = lib
                .walk_until(&mut walk, &mut |_| looked += 1, &|| true)
                .unwrap();
            if !report.stopped {
                assert_eq!(report.added, 12, "{report:?}");
                break;
            }
            assert!(calls < 20, "no headway");
        }
        assert_eq!(looked, 12, "each file looked at once");
        assert_eq!(lib.len().unwrap(), 12);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A walk stopped in the middle of a folder counts that folder's
    /// files once when it is done, as the first look found them, not
    /// again as unchanged to the second.
    #[test]
    fn a_walk_stopped_inside_a_folder_counts_its_files_once() {
        let dir = scratch("tree-walk-once");
        for i in 0..(BATCH + 10) {
            write_frame(&dir.join(format!("f{i:03}.tif")), &R5, i as u16);
        }
        let mut lib = Library::open_in_memory().unwrap();
        let mut walk = lib.tree_walk(&dir).unwrap();
        let first = lib.walk_until(&mut walk, &mut |_| {}, &|| true).unwrap();
        assert!(first.stopped, "stopped after the first batch");
        let done = lib.walk_until(&mut walk, &mut |_| {}, &|| false).unwrap();
        assert!(!done.stopped);
        assert_eq!((done.added, done.unchanged), (BATCH + 10, 0), "{done:?}");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A walk stopped inside a large folder at every batch goes on from
    /// the file it reached: each file is looked at once, on a local disk
    /// and over a share. While it is stopped, a file added before that
    /// place is found by the leg after, one removed there is marked
    /// missing when the folder is done, one whose row is gone is looked at
    /// again, and one changed there is the next pass's to find.
    #[test]
    fn a_walk_stopped_inside_a_folder_goes_on_from_the_file_it_reached() {
        for far in [false, true] {
            let dir = scratch("tree-walk-inside");
            let n = 3 * BATCH + 10;
            let name = |i: usize| dir.join(format!("f{i:03}.tif"));
            for i in 0..n {
                write_frame(&name(i), &R5, i as u16);
            }
            let mut lib = if far {
                over_network(&dir, Duration::from_secs(20), 2)
            } else {
                Library::open_in_memory().unwrap()
            };
            let mut walk = lib.tree_walk(&dir).unwrap();
            let mut looked: HashMap<PathBuf, usize> = HashMap::new();
            let mut legs = 0;
            let report = loop {
                legs += 1;
                let mut progress =
                    |p: Progress<'_>| *looked.entry(p.path.to_path_buf()).or_default() += 1;
                let report = lib.walk_until(&mut walk, &mut progress, &|| true).unwrap();
                if !report.stopped {
                    break report;
                }
                assert!(legs < 20, "no headway");
                if legs == 1 {
                    assert!(looked.len() < n, "stopped inside the folder");
                    write_frame(&dir.join("a.tif"), &R6, 900);
                    std::fs::remove_file(name(1)).unwrap();
                    write_frame(&name(2), &A7, 901);
                    lib.conn
                        .execute(
                            "DELETE FROM files WHERE path = ?",
                            params![path_bytes(&name(3))],
                        )
                        .unwrap();
                }
            };
            assert!(legs > 2, "{legs}");
            for i in 0..n {
                let times = if i == 3 { 2 } else { 1 };
                assert_eq!(looked[&name(i)], times, "far {far}: f{i:03}");
            }
            assert_eq!(looked[&dir.join("a.tif")], 1);
            assert_eq!((report.missing, report.changed), (1, 0), "{report:?}");
            let missing = |lib: &Library, p: &Path| lib.by_path(p).unwrap().unwrap().missing;
            assert!(missing(&lib, &name(1)));
            assert!(!missing(&lib, &name(3)) && !missing(&lib, &dir.join("a.tif")));
            let again = lib.index_tree(&dir, &mut quiet()).unwrap();
            assert_eq!(again.changed_files, [name(2)], "{again:?}");
            assert_eq!((again.unchanged, again.missing), (n - 1, 0), "{again:?}");
            greycard_core::testing::remove_dir_retry(&dir);
        }
    }

    /// A pass names the files it found changed, so a window makes
    /// their pictures again and no others.
    #[test]
    fn a_pass_names_the_files_it_found_changed() {
        let dir = scratch("changed-files");
        write_frame(&dir.join("a.tif"), &R5, 1);
        write_frame(&dir.join("b.tif"), &R6, 2);
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        // A copy that finished: another length, another mtime.
        std::thread::sleep(std::time::Duration::from_millis(20));
        write_frame(&dir.join("b.tif"), &A7, 3);
        let report = lib.index_tree(&dir, &mut quiet()).unwrap();
        assert_eq!(report.changed, 1, "{report:?}");
        assert_eq!(report.changed_files, [dir.join("b.tif")]);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A file rewritten in place under its own name is said with the
    /// hash its row had and the one it has now; a save of its sidecar
    /// alone, or a pass that finds it as it was, says none.
    #[test]
    fn a_file_rewritten_in_place_is_said_with_both_hashes() {
        let dir = scratch("rehashed");
        let a = dir.join("a.tif");
        write_frame(&a, &R5, 1);
        write_frame(&dir.join("b.tif"), &R6, 2);
        let mut lib = Library::open_in_memory().unwrap();
        let first = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert!(first.rehashed.is_empty());
        let old = lib.by_path(&a).unwrap().unwrap().hash;
        std::thread::sleep(std::time::Duration::from_millis(20));
        write_frame(&a, &A7, 3);
        let new = crate::hash_file(&a).unwrap();
        assert_ne!(old, new);
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(
            report.rehashed,
            [Rehash {
                path: a.clone(),
                old: old.clone(),
                new: new.clone()
            }]
        );
        // The rows of the new hash, and none of the old.
        let rows = lib.rows_by_hash(&new).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].path, a);
        assert!(lib.rows_by_hash(&old).unwrap().is_empty());
        let ids = lib.ids_by_hashes([new.as_str(), old.as_str()]).unwrap();
        assert_eq!(ids.len(), 1);
        // Again, nothing changed: nothing said.
        let again = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert!(again.rehashed.is_empty());
        // The editor's own row for the file says it too.
        std::thread::sleep(std::time::Duration::from_millis(20));
        write_frame(&a, &R6, 4);
        let one = lib.index_file(&a).unwrap();
        assert_eq!(one.rehashed.len(), 1);
        assert_eq!(one.rehashed[0].old, new);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Sets a row's maker tags by hand, as the reader would have for
    /// a raw: the test frames are TIFFs, which carry none.
    fn tag(lib: &mut Library, path: &Path, style: &str, fixed: bool) {
        lib.conn_mut()
            .execute(
                "UPDATE files SET maker = 'Canon', style = ?, style_fixed = ? WHERE path = ?",
                params![style, fixed, path_bytes(path)],
            )
            .unwrap();
    }

    /// Frames of two bodies in two folders, some in each style, with
    /// their dates a day apart in the order they are written.
    fn styled_library(dir: &Path) -> (Library, Vec<PathBuf>) {
        let mut lib = Library::open_in_memory().unwrap();
        let mut paths = Vec::new();
        for (sub, n) in [("a", 5usize), ("b", 3)] {
            let folder = dir.join(sub);
            std::fs::create_dir_all(&folder).unwrap();
            for i in 0..n {
                let taken = format!("2026:0{}:1{i} 10:00:00", if sub == "a" { 3 } else { 4 });
                let frame = crate::fixture::Frame {
                    taken: &taken,
                    ..if i % 2 == 0 { R6 } else { R5 }
                };
                let path = folder.join(format!("{sub}{i}.tif"));
                write_frame(&path, &frame, i as u16);
                paths.push(path);
            }
            lib.index_folder(&folder, &mut quiet()).unwrap();
        }
        (lib, paths)
    }

    /// Sony's JPEG says `SONY` where its raw says `Sony` (issue 225):
    /// one body, one group, and every frame of it listed.
    #[test]
    fn a_body_cased_two_ways_is_one_group() {
        let dir = scratch("style-groups-case");
        std::fs::create_dir_all(&dir).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        let mut paths = Vec::new();
        for (i, make) in ["SONY", "Sony", "SONY"].into_iter().enumerate() {
            let frame = crate::fixture::Frame {
                make,
                taken: &format!("2026:03:1{i} 10:00:00"),
                ..A7
            };
            let path = dir.join(format!("s{i}.tif"));
            write_frame(&path, &frame, i as u16);
            paths.push(path);
        }
        lib.index_folder(&dir, &mut quiet()).unwrap();
        for p in &paths {
            tag(&mut lib, p, "Sony Standard", true);
        }
        let groups = lib.style_groups(None).unwrap();
        assert_eq!(groups.len(), 1, "{groups:?}");
        assert_eq!((groups[0].fixed, groups[0].unfixed), (3, 0));
        // The spelling shown is the one that sorts last, whatever the
        // order the frames were indexed in.
        assert_eq!(groups[0].make, "Sony");
        let frames = lib.style_frames(&groups[0], None).unwrap();
        assert_eq!(frames.len(), 3);
    }

    #[test]
    fn the_groups_are_body_and_style_with_their_fixed_counts() {
        let dir = scratch("style-groups");
        let (mut lib, paths) = styled_library(&dir);
        // R6 frames are a0, a2, a4, b0, b2; R5 frames a1, a3, b1.
        for (i, p) in paths.iter().enumerate() {
            let style = if i == 3 {
                "Canon Standard"
            } else {
                "Canon Faithful"
            };
            // a2 has the optimizer on; everything else is fixed.
            tag(&mut lib, p, style, i != 2);
        }
        let groups = lib.style_groups(None).unwrap();
        let seen: Vec<(&str, &str, usize, usize)> = groups
            .iter()
            .map(|g| (g.camera.as_str(), g.style.as_str(), g.fixed, g.unfixed))
            .collect();
        assert_eq!(
            seen,
            [
                ("Canon EOS R5", "Canon Faithful", 2, 0),
                ("Canon EOS R5", "Canon Standard", 1, 0),
                ("Canon EOS R6m2", "Canon Faithful", 4, 1),
            ]
        );
        assert_eq!(groups[2].maker, "Canon");
        // Under one folder, only its frames count.
        let under = lib.style_groups(Some(&[dir.join("b")])).unwrap();
        let seen: Vec<(&str, usize)> = under
            .iter()
            .map(|g| (g.camera.as_str(), g.fixed + g.unfixed))
            .collect();
        assert_eq!(seen, [("Canon EOS R5", 1), ("Canon EOS R6m2", 2)]);
        // The frames of one group, by date, with whether each is fixed.
        let frames = lib.style_frames(&groups[2], None).unwrap();
        let names: Vec<(String, bool)> = frames
            .iter()
            .map(|f| {
                (
                    f.path.file_name().unwrap().to_string_lossy().into_owned(),
                    f.fixed,
                )
            })
            .collect();
        assert_eq!(
            names,
            [
                ("a0.tif".to_string(), true),
                ("a2.tif".to_string(), false),
                ("a4.tif".to_string(), true),
                ("b0.tif".to_string(), true),
                ("b2.tif".to_string(), true),
            ]
        );
        assert_eq!(frames[0].taken.as_deref(), Some("2026-03-10 10:00:00"));
        assert_eq!(frames[0].lens.as_deref(), Some(R6.lens));
        let frames = lib
            .style_frames(&groups[2], Some(&[dir.join("a")]))
            .unwrap();
        assert_eq!(frames.len(), 3);
        // The style is a facet too, and a chip lists what it counted.
        let chips = lib
            .facet_counts(crate::Facet::Style, None, &Filter::default())
            .unwrap();
        let seen: Vec<(&str, usize)> = chips.iter().map(|c| (c.value.as_str(), c.count)).collect();
        assert_eq!(seen, [("Canon Faithful", 7), ("Canon Standard", 1)]);
        let faithful = Filter {
            terms: vec![crate::filter::Term::Facet {
                facet: crate::Facet::Style,
                values: vec!["Canon Faithful".into()],
            }],
        };
        assert_eq!(lib.count(&faithful).unwrap(), 7);
        // A frame gone from its folder is in no group.
        std::fs::remove_file(&paths[0]).unwrap();
        lib.index_folder(&dir.join("a"), &mut quiet()).unwrap();
        let groups = lib.style_groups(None).unwrap();
        assert_eq!((groups[2].fixed, groups[2].unfixed), (3, 1));
        // Only raws count as unread or as having no style: a row named
        // like a raw with its tags not read, and one read with none.
        assert_eq!(lib.styles_unread(None).unwrap(), 0);
        assert_eq!(lib.styles_missing(None).unwrap(), 0);
        lib.conn_mut()
            .execute(
                "UPDATE files SET name = 'x.CR3', style_read = 0 WHERE path = ?",
                params![path_bytes(&paths[6])],
            )
            .unwrap();
        lib.conn_mut()
            .execute(
                "UPDATE files SET name = 'y.raf', style = NULL, style_read = 1 WHERE path = ?",
                params![path_bytes(&paths[7])],
            )
            .unwrap();
        assert_eq!(lib.styles_unread(None).unwrap(), 1);
        assert_eq!(lib.styles_missing(None).unwrap(), 1);
        assert_eq!(lib.styles_missing(Some(&[dir.join("a")])).unwrap(), 0);
        // The tags come back on the row's entry too.
        assert_eq!(
            lib.by_path(&paths[1])
                .unwrap()
                .unwrap()
                .exif
                .style
                .maker
                .as_deref(),
            Some("Canon")
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A library from before the maker's tags keeps its rows and gets
    /// the new columns, every row marked unread; the next pass reads
    /// the tags of each and nothing else.
    #[test]
    fn a_schema_2_library_is_brought_up_and_its_rows_refilled() {
        let dir = scratch("migrate-2");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let (r5, _, _) = shoot(&shoot_dir);
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
            // Back to schema 2 as it was: the columns and the index
            // this schema added gone, the version at 2.
            lib.conn_mut()
                .execute_batch(
                    "DROP INDEX files_style;
                     ALTER TABLE files DROP COLUMN maker;
                     ALTER TABLE files DROP COLUMN style;
                     ALTER TABLE files DROP COLUMN style_fixed;
                     ALTER TABLE files DROP COLUMN peripheral;
                     ALTER TABLE files DROP COLUMN style_read;
                     ALTER TABLE files DROP COLUMN edited;
                     ALTER TABLE files DROP COLUMN turns;
                     ALTER TABLE files DROP COLUMN whole_hash;
                     ALTER TABLE files DROP COLUMN exported; ALTER TABLE files DROP COLUMN develop_key;
                     ALTER TABLE files DROP COLUMN mosaic; DROP INDEX files_taken_at;
                     ALTER TABLE files DROP COLUMN taken_at; ALTER TABLE files DROP COLUMN shift; ALTER TABLE files DROP COLUMN focus;
                     PRAGMA user_version = 2;",
                )
                .unwrap();
        }
        // A reader cannot bring it up, and says so.
        assert!(matches!(
            Library::open_read_only(&db),
            Err(Error::NeedsRebuild(_))
        ));
        let mut lib = Library::open(&db).unwrap();
        let version: i32 = lib
            .conn_mut()
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, crate::SCHEMA_VERSION);
        // The rows are the same rows, meta and all.
        assert_eq!(lib.len().unwrap(), 3);
        let e = lib.by_path(&r5).unwrap().unwrap();
        assert_eq!(e.meta.rating, 4);
        assert_eq!(e.exif.style, StyleTags::default());
        // Every row is marked unread, but the test frames are TIFFs,
        // and only raws are counted as waiting for their tags.
        let unread: i64 = lib
            .conn_mut()
            .query_row("SELECT count(*) FROM files WHERE style_read = 0", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(unread, 3);
        assert_eq!(lib.styles_unread(None).unwrap(), 0);
        // The next pass reads the tags, and the two sidecars again for
        // schema 4's columns, and nothing else.
        let report = lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        assert_eq!(
            (report.styled, report.unchanged, report.meta_refreshed),
            (3, 1, 2),
            "{report:?}"
        );
        assert_eq!(report.added + report.changed, 0);
        assert_eq!(lib.styles_unread(None).unwrap(), 0);
        let report = lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        assert_eq!(report.styled, 0, "{report:?}");
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A row sums up a turned frame's edit as the editor reads it (§724):
    /// a state placed under the turn before is shown under the file's, by
    /// the shape the file writes, so the develop key is the one the
    /// editor's read makes and not that of the state as placed.
    #[test]
    fn a_row_sums_up_a_turned_frame_as_the_editor_reads_it() {
        use greycard_edit::Edit;
        let _held = lens_name_held();
        let mut s = Sidecar::default();
        let mut e = Edit::default();
        e.geometry.crop = Some(greycard_edit::geometry::Crop::of([0.1, 0.2, 0.3, 0.4]));
        s.record(e);
        assert!(s.turn_by(1, Some(1.5)).is_some());
        let json = s.to_json();
        let raw = Path::new("frame.cr3");
        let summary = summary_from_json(json.as_bytes(), Path::new("frame.cr3.gcd"), Some(raw));
        let key = |e: &Edit| {
            greycard_edit::key::decode_key(
                greycard_edit_io::key::develop_key(e, crate::lens_database().as_deref()),
                raw,
            )
        };
        let editor = Sidecar::from_json(&json, &greycard_edit::Edit::default()).unwrap();
        assert_eq!(summary.develop_key, Some(key(editor.current())));
        let mut placed = editor.current_written().into_owned();
        placed.placed_under = 0;
        assert_ne!(summary.develop_key, Some(key(&placed)));
    }

    /// A row says whether its sidecar holds a develop, and which way
    /// up the picture is shown, beside the meta: what a browser needs
    /// to list a frame, badge it and turn its thumbnail without
    /// reading the sidecar. A frame only rated has no develop; a
    /// picture's default is a picture's, not a raw's.
    #[test]
    fn a_row_mirrors_the_develop_and_the_turns_beside_the_meta() {
        use greycard_edit::Edit;
        let dir = scratch("edited");
        let rated = dir.join("rated.tif");
        let developed = dir.join("developed.tif");
        let turned = dir.join("turned.tif");
        let bare = dir.join("bare.tif");
        for (i, p) in [&rated, &developed, &turned, &bare].iter().enumerate() {
            write_frame(p, &R5, i as u16 + 1);
        }
        let fresh = || Sidecar {
            line: greycard_edit::Line::of(Edit::for_picture(), 0).unwrap(),
            ..Sidecar::default()
        };
        // Rated only: the picture's own default edit, three stars.
        let mut s = fresh();
        s.meta.rating = 3;
        s.save(&rated).unwrap();
        // Developed: one step in the history.
        let mut s = fresh();
        let mut e = Edit::for_picture();
        e.light.exposure = 0.7;
        s.record(e);
        s.save(&developed).unwrap();
        // Turned: the edit's quarter turn and mirror, and the frame's
        // own turn on top.
        let mut s = fresh();
        let mut e = Edit::for_picture();
        e.geometry.turns = 1;
        e.geometry.flip = true;
        let shown = e.geometry.shown_turns(1);
        s.turn = 1;
        s.record(e);
        s.save(&turned).unwrap();

        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let rows = lib
            .rows_under_canonical(std::slice::from_ref(&dir.to_path_buf()), crate::Order::NAME)
            .unwrap();
        let by_name: HashMap<String, &crate::RowMeta> = rows
            .iter()
            .map(|(p, r)| (p.file_name().unwrap().to_string_lossy().into_owned(), r))
            .collect();
        assert_eq!(by_name.len(), 4);
        let r = by_name["rated.tif"];
        assert_eq!(
            (r.meta.rating, r.edited, r.shown_turns()),
            (3, false, (0, false))
        );
        let d = by_name["developed.tif"];
        assert_eq!((d.meta.rating, d.edited), (0, true));
        let t = by_name["turned.tif"];
        assert!(t.edited);
        assert_eq!(t.shown_turns(), shown);
        assert_eq!(shown, (2, true), "the turn and the mirror both count");
        let b = by_name["bare.tif"];
        assert_eq!((b.edited, b.shown_turns()), (false, (0, false)));
        assert_eq!(b.hash, crate::hash_file(&bare).unwrap());
        // By path, a file the index has not seen among them.
        let asked = lib
            .rows_of_with(
                &[rated.clone(), dir.join("none.tif"), turned.clone()],
                &mut |d| d.to_path_buf(),
            )
            .unwrap();
        assert_eq!(asked[0].as_ref().map(|r| r.meta.rating), Some(3));
        assert!(asked[1].is_none());
        assert_eq!(
            asked[2].as_ref().map(|r| r.turns),
            Some(crate::pack_turns(shown))
        );
        let e = lib.by_path(&turned).unwrap().unwrap();
        assert_eq!((e.edited, crate::unpack_turns(e.turns)), (true, shown));

        // The rated frame gets a develop: the next pass reads its
        // sidecar again and the row says so.
        let mut s = Sidecar::load_as_file(&rated).unwrap().unwrap();
        let mut e = s.current().clone();
        e.light.exposure = -0.3;
        s.record(e);
        s.save(&rated).unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(
            (report.meta_refreshed, report.unchanged),
            (1, 3),
            "{report:?}"
        );
        let e = lib.by_path(&rated).unwrap().unwrap();
        assert_eq!((e.meta.rating, e.edited), (3, true));
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A picture's sidecar an older build wrote when it was only rated
    /// holds the picture default of then, its lens corrections on: not
    /// edited, in the row as in memory. One with a real edit over that
    /// old default is.
    #[test]
    fn a_picture_rated_before_its_lens_started_off_is_not_edited() {
        use greycard_edit::Edit;
        let dir = scratch("picture-lens-on");
        let rated = dir.join("rated.tif");
        let edited = dir.join("edited.tif");
        for (i, p) in [&rated, &edited].iter().enumerate() {
            write_frame(p, &R5, i as u16 + 1);
        }
        let old = Edit::picture_defaults()[1].clone();
        assert!(old.lens.distortion && old.lens.vignetting && old.lens.chromatic_aberration);
        let mut s = Sidecar {
            line: greycard_edit::Line::of(old.clone(), 0).unwrap(),
            ..Sidecar::default()
        };
        s.meta.rating = 2;
        s.save(&rated).unwrap();
        let mut moved = old.clone();
        moved.light.exposure = 0.4;
        let mut s = Sidecar {
            line: greycard_edit::Line::of(moved, 0).unwrap(),
            ..Sidecar::default()
        };
        s.save(&edited).unwrap();

        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let r = lib.by_path(&rated).unwrap().unwrap();
        assert_eq!((r.meta.rating, r.edited), (2, false));
        assert!(lib.by_path(&edited).unwrap().unwrap().edited);
        // The rule in memory, which the strip's mark follows.
        let back = Sidecar::load_as_file(&rated).unwrap().unwrap();
        assert_eq!(crate::develop_marks(&back, &rated, None), (false, false));
        let back = Sidecar::load_as_file(&edited).unwrap().unwrap();
        assert_eq!(crate::develop_marks(&back, &edited, None), (true, false));
        // A raw holding a picture's old default is edited: the rule is
        // a picture's.
        assert!(!crate::is_untouched(&old, None, &dir.join("IMG.CR3"), None));
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A reset leaves its history behind and is no develop; the blend
    /// the ISO seeds is none either, one set on purpose is. An export
    /// is a fact about the frame: it stays through an undo past the
    /// exported state and past the history's cap, and a sidecar from
    /// before the fact is read from its history.
    #[test]
    fn a_row_mirrors_an_export_and_a_reset_is_not_a_develop() {
        use greycard_edit::{Edit, Exported};
        let _held = lens_name_held();
        let dir = scratch("exported");
        let names = [
            "plain", "reset", "now", "behind", "undone", "capped", "seeded", "blended", "legacy",
        ];
        let path = |n: &str| dir.join(format!("{n}.tif"));
        for (i, n) in names.iter().enumerate() {
            write_frame(&path(n), &R5, i as u16 + 1);
        }
        let fresh = || Sidecar {
            line: greycard_edit::Line::of(Edit::for_picture(), 0).unwrap(),
            ..Sidecar::default()
        };
        let moved = |x: f32| {
            let mut e = Edit::for_picture();
            e.light.exposure = x;
            e
        };
        let sent = || Exported {
            file: "out.jpg".into(),
            at: 5,
            ..Exported::default()
        };
        let mut s = fresh();
        s.record(moved(0.5));
        s.record(Edit::for_picture());
        s.save(&path("reset")).unwrap();
        let mut s = fresh();
        s.record(moved(0.5));
        assert!(s.record_export(&moved(0.5), sent()));
        s.save(&path("now")).unwrap();
        let mut s = fresh();
        s.record(moved(0.5));
        assert!(s.record_export(&moved(0.5), sent()));
        s.record(moved(0.9));
        s.save(&path("behind")).unwrap();
        // Exported, then undone past the exported state: its record
        // goes with the redo stack, which is not written.
        let mut s = fresh();
        s.record(moved(0.5));
        s.record(moved(0.9));
        assert!(s.record_export(&moved(0.9), sent()));
        assert!(s.undo());
        s.save(&path("undone")).unwrap();
        // Exported, then more steps than the history keeps.
        let mut s = fresh();
        s.record(moved(0.5));
        assert!(s.record_export(&moved(0.5), sent()));
        for k in 0..51 {
            s.record(moved(1.0 + k as f32 / 100.0));
        }
        assert!(
            s.history.iter().all(|h| h.exports.is_empty()),
            "the record fell off the history"
        );
        s.save(&path("capped")).unwrap();
        fresh().save(&path("plain")).unwrap();
        // The blend the ISO seeds, as an open or an export leaves it,
        // and the same frame with the blend moved.
        let mut s = fresh();
        {
            let mut e = s.current().clone();
            {
                e.noise.learned_strength = greycard_edit::Noise::blend_for_iso(Some(R5.iso.into()))
            }
            s.record(e);
        }
        s.save(&path("seeded")).unwrap();
        let mut s = fresh();
        {
            let mut e = s.current().clone();
            e.noise.learned_strength = 0.8;
            s.record(e);
        }
        s.save(&path("blended")).unwrap();
        // A sidecar from before `last_export`: its history says.
        let mut s = fresh();
        s.record(moved(0.5));
        assert!(s.record_export(&moved(0.5), sent()));
        s.record(moved(0.9));
        s.save(&path("legacy")).unwrap();
        let gcd = dir.join("legacy.tif.gcd");
        let mut json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&gcd).unwrap()).unwrap();
        assert!(
            json.as_object_mut()
                .unwrap()
                .remove("last_export")
                .is_some()
        );
        std::fs::write(&gcd, serde_json::to_vec(&json).unwrap()).unwrap();

        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let said = |n: &str| {
            let e = lib.by_path(&path(n)).unwrap().unwrap();
            (e.edited, e.exported)
        };
        assert_eq!(said("plain"), (false, false));
        assert_eq!(said("reset"), (false, false));
        assert_eq!(said("seeded"), (false, false), "the seed is no edit");
        assert_eq!(said("blended"), (true, false), "a blend set is");
        assert_eq!(said("now"), (true, true));
        assert_eq!(said("behind"), (true, true));
        assert_eq!(said("undone"), (true, true), "an undo does not unexport");
        assert_eq!(said("capped"), (true, true), "nor does the cap");
        assert_eq!(said("legacy"), (true, true));
        // The same rule on the sidecar in memory.
        let iso = Some(Some(u32::from(R5.iso)));
        for n in names {
            let s = Sidecar::load_as_file(&path(n)).unwrap().unwrap();
            assert_eq!(crate::develop_marks(&s, &path(n), iso), said(n), "{n}");
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A schema 8 library gains the develop key column empty; the next
    /// pass over a folder reads the sidecar of each edited row without
    /// a key and fills it, and nothing else of the folder is read. The
    /// key is the edit's own with how a picture file is read, as the
    /// editor makes it.
    #[test]
    fn a_schema_8_library_fills_its_develop_keys_on_the_next_pass() {
        use greycard_edit::Edit;
        let held = lens_name_held();
        let dir = scratch("schema8");
        // The frames are pictures: the first is edited; the second's
        // sidecar holds a rating and no state (§724), so it is no more
        // edited than the third, with no sidecar.
        let (edited, _rated, plain) = shoot(&dir);
        let mut brightened = Edit::for_picture();
        brightened.light.exposure = 0.7;
        let mut s = Sidecar {
            line: greycard_edit::Line::of(brightened.clone(), 0).unwrap(),
            ..Sidecar::default()
        };
        s.save(&edited).unwrap();
        let key_under = |lenses: Option<&str>| {
            let own = greycard_edit_io::key::develop_key(&brightened, lenses);
            greycard_edit::key::decode_key(own, &edited) as i64
        };
        let key = key_under(None);
        let db = dir.join("library.sqlite");
        let key_of = |lib: &mut Library, p: &Path| -> Option<i64> {
            lib.conn_mut()
                .query_row(
                    "SELECT develop_key FROM files WHERE path = ?",
                    params![path_bytes(p)],
                    |r| r.get(0),
                )
                .unwrap()
        };
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&dir, &mut quiet()).unwrap();
            assert_eq!(
                key_of(&mut lib, &edited),
                Some(key),
                "the key is written with the row"
            );
            assert_eq!(key_of(&mut lib, &plain), None, "no sidecar, no key");
            lib.conn_mut()
                .execute_batch(
                    "ALTER TABLE files DROP COLUMN develop_key; ALTER TABLE files DROP COLUMN mosaic; DROP INDEX files_taken_at; ALTER TABLE files DROP COLUMN taken_at; ALTER TABLE files DROP COLUMN shift; ALTER TABLE files DROP COLUMN focus; PRAGMA user_version = 8;",
                )
                .unwrap();
        }
        let mut lib = Library::open(&db).unwrap();
        assert_eq!(
            key_of(&mut lib, &edited),
            None,
            "the column comes back empty"
        );
        // Both sidecars are read again with the schema's step; the
        // edited row alone gets a key.
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.meta_refreshed, 2, "{report:?}");
        assert_eq!(key_of(&mut lib, &edited), Some(key));
        // Filled, the next pass reads nothing again.
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.meta_refreshed, 0, "{report:?}");
        // The lens database changing clears the keys, and the pass
        // after fills them under its name.
        drop(held);
        let named = LensNamed::new("elsewhere 2026");
        assert_eq!(lib.clear_develop_keys().unwrap(), 1);
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.meta_refreshed, 1, "{report:?}");
        assert_eq!(
            key_of(&mut lib, &edited),
            Some(key_under(Some("elsewhere 2026")))
        );
        drop(named);
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The rows of the `versions` table the file's row lists, by id,
    /// name and place.
    fn version_rows(lib: &Library, dir: &Path, file: &Path) -> Vec<crate::VersionRow> {
        lib.rows_in_canonical(dir, crate::Order::NAME)
            .unwrap()
            .into_iter()
            .find(|(p, _)| p == file)
            .map(|(_, row)| row.versions)
            .unwrap_or_default()
    }

    fn versions_in_table(lib: &mut Library) -> i64 {
        lib.conn_mut()
            .query_row("SELECT count(*) FROM versions", [], |r| r.get(0))
            .unwrap()
    }

    /// A frame's sidecar with two versions beside its own: one a copy
    /// of its brightened edit, renamed, and one from the defaults.
    fn with_versions(path: &Path) -> (Sidecar, String, String, greycard_edit::Edit) {
        let mut brightened = greycard_edit::Edit::for_picture();
        brightened.light.exposure = 0.7;
        let mut s = Sidecar {
            line: greycard_edit::Line::of(brightened.clone(), 0).unwrap(),
            ..Sidecar::default()
        };
        s.meta.rating = 3;
        let warm = s.new_version(None, Some("Warm")).unwrap();
        let fresh = s
            .new_version_from_original(greycard_edit::Edit::for_picture(), None)
            .unwrap();
        s.save(path).unwrap();
        (s, warm, fresh, brightened)
    }

    /// A sidecar with two versions makes two rows of the `versions`
    /// table, in the sidecar's order, each with its own name, marks and
    /// key; the file's row keeps version 0's, and `has:versions` finds
    /// the file.
    #[test]
    fn a_sidecar_with_two_versions_gives_two_version_rows() {
        let _held = lens_name_held();
        let dir = scratch("versions");
        let (r5, _r6, _a7) = shoot(&dir);
        let (_s, warm, fresh, brightened) = with_versions(&r5);
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let rows = version_rows(&lib, &dir, &r5);
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert_eq!(
            (rows[0].id.as_str(), rows[0].name.as_str()),
            (warm.as_str(), "Warm")
        );
        assert_eq!(
            (rows[1].id.as_str(), rows[1].name.as_str()),
            (fresh.as_str(), "Version 3")
        );
        assert!(rows[0].edited, "a copy of an edit is edited");
        assert!(!rows[1].edited, "the defaults are not");
        assert!(!rows[0].exported && !rows[1].exported);
        assert_eq!(
            rows[0].develop_key,
            Some(greycard_edit::key::decode_key(
                greycard_edit_io::key::develop_key(&brightened, None),
                &r5
            ))
        );
        assert_eq!(
            rows[1].develop_key, None,
            "nobody developed it: no state to key (§724)"
        );
        assert!(rows[0].made > 0);
        let entry = lib.by_path(&r5).unwrap().unwrap();
        assert!(
            entry.edited && entry.meta.rating == 3,
            "the row is version 0's"
        );
        assert_eq!(names(&lib, "has:versions"), ["r5.tif"]);
        let mut others = names(&lib, "has!=versions");
        others.sort();
        assert_eq!(others, ["a7.tif", "r6.tif"]);
        // The other files have none.
        assert!(version_rows(&lib, &dir, &dir.join("a7.tif")).is_empty());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Index rows store crop and learned-denoise flags for both the file and its versions.
    #[test]
    fn edit_marks_are_stored_on_file_and_version_rows() {
        let _held = lens_name_held();
        let dir = scratch("edit-marks");
        let (r5, r6, _a7) = shoot(&dir);
        let mut cropped = greycard_edit::Edit::for_picture();
        cropped.geometry.crop = Some(greycard_edit::geometry::Crop {
            x: 0.1,
            y: 0.1,
            w: 0.8,
            h: 0.8,
        });
        let mut cleaned = greycard_edit::Edit::for_picture();
        cleaned.noise.enabled = true;
        cleaned.noise.learned = greycard_edit::Learned::Fast;
        // Create a denoised version, then replace the file's own edit with a crop.
        let mut s = Sidecar {
            line: greycard_edit::Line::of(cleaned, 0).unwrap(),
            ..Sidecar::default()
        };
        let clean = s.new_version(None, Some("Clean")).unwrap();
        assert!(s.record(cropped));
        s.save(&r5).unwrap();
        let mut lit = greycard_edit::Edit::for_picture();
        lit.light.exposure = 0.5;
        Sidecar {
            line: greycard_edit::Line::of(lit, 0).unwrap(),
            ..Sidecar::default()
        }
        .save(&r6)
        .unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let marks = |cropped, denoised| crate::EditMarks { cropped, denoised };
        assert_eq!(row_of(&lib, &r5).marks, marks(true, false));
        let versions = version_rows(&lib, &dir, &r5);
        assert_eq!(versions.len(), 1);
        assert_eq!(versions[0].id, clean);
        assert_eq!(versions[0].marks, marks(false, true));
        assert_eq!(row_of(&lib, &r6).marks, marks(false, false));
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Upgrading from schema 38 adds `edit_marks` to `files` and `versions` and re-indexes sidecars once.
    #[test]
    fn schema_38_migration_adds_and_backfills_edit_marks() {
        let _held = lens_name_held();
        let dir = scratch("migrate-edit-marks");
        let (r5, _r6, _a7) = shoot(&dir);
        let mut cleaned = greycard_edit::Edit::for_picture();
        cleaned.noise.enabled = true;
        cleaned.noise.learned = greycard_edit::Learned::Fast;
        let mut cropped = greycard_edit::Edit::for_picture();
        cropped.geometry.angle = 2.0;
        let mut s = Sidecar {
            line: greycard_edit::Line::of(cleaned, 0).unwrap(),
            ..Sidecar::default()
        };
        let clean = s.new_version(None, Some("Clean")).unwrap();
        assert!(s.record(cropped));
        s.save(&r5).unwrap();
        let db = dir.join("library.sqlite");
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&dir, &mut quiet()).unwrap();
            assert!(row_of(&lib, &r5).marks.cropped);
            assert!(version_rows(&lib, &dir, &r5)[0].marks.denoised);
            // Simulate a schema 38 database without edit_marks.
            lib.conn
                .execute_batch(
                    "ALTER TABLE files DROP COLUMN edit_marks;
                     ALTER TABLE versions DROP COLUMN edit_marks;
                     PRAGMA user_version = 38;",
                )
                .unwrap();
        }
        let mut lib = Library::open(&db).unwrap();
        let version: i32 = lib
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, crate::SCHEMA_VERSION);
        assert!(!row_of(&lib, &r5).marks.cropped, "not filled yet");
        assert!(
            !version_rows(&lib, &dir, &r5)[0].marks.denoised,
            "not filled yet"
        );
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert!(row_of(&lib, &r5).marks.cropped, "filled by re-index");
        let versions = version_rows(&lib, &dir, &r5);
        assert_eq!(versions.len(), 1);
        assert_eq!(versions[0].id, clean);
        assert!(versions[0].marks.denoised, "version filled by re-index");
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A library from before `edit_marks` (schemas 35 to 38) comes up to
    /// this schema with the columns added on `files` and `versions`, and
    /// the next pass fills them: the sidecar of an edited frame, or one
    /// with versions, is read again once, and a sidecar with no edit is
    /// left as it was. A library a test build stamped 37 with
    /// `edit_marks` and without step 36's columns, or that a build of
    /// master then stamped 38, is walked again from step 36: it gets
    /// those columns and step 36's read again of a picture beside its
    /// raw, and keeps its marks. Its sidecars are not marked to read
    /// again for the marks, but the next pass reads each `.gcd` once all
    /// the same, as `sidecar_size` comes in NULL.
    #[test]
    fn libraries_before_edit_marks_come_up_and_fill_them() {
        const STEP_36: &str = "ALTER TABLE files DROP COLUMN made_from; \
             ALTER TABLE files DROP COLUMN sidecar_size; \
             ALTER TABLE files DROP COLUMN sidecar_unsure;";
        const STEP_35: &str = "ALTER TABLE files DROP COLUMN gps_lat; \
             ALTER TABLE files DROP COLUMN gps_lon; ALTER TABLE files DROP COLUMN gps_alt;";
        const MARKS: &str = "ALTER TABLE files DROP COLUMN edit_marks; \
             ALTER TABLE versions DROP COLUMN edit_marks;";
        // (version, the columns its library lacks, whether it lacks the
        // marks, whether step 36 runs on it)
        let cases = [
            (
                35,
                format!("{DROP_POSITION} {STEP_35} {STEP_36} {MARKS}"),
                true,
                true,
            ),
            (36, format!("{STEP_36} {MARKS}"), true, true),
            // Master's own 37 and 38, with step 36's columns: brought up
            // from their own version, the repair rewinding neither.
            (crate::KEYWORD_PATHS_FROM, MARKS.to_string(), true, false),
            (crate::EDIT_MARKS_FROM, MARKS.to_string(), true, false),
            // The test build's 37, and master's 38 over it.
            (crate::KEYWORD_PATHS_FROM, STEP_36.to_string(), false, true),
            (crate::EDIT_MARKS_FROM, STEP_36.to_string(), false, true),
        ];
        for (from, drops, lacks_marks, runs_36) in cases {
            let _held = lens_name_held();
            let dir = scratch("edit-marks-step");
            let (r5, r6, _a7) = shoot(&dir);
            // A picture beside its raw, which step 36 marks to read again.
            let (raw, jpeg) = (dir.join("IMG_1.dng"), dir.join("IMG_1.jpg"));
            crate::fixture::write_mosaic_dng(&raw, "RGGB");
            std::fs::write(&jpeg, greycard_core::testing::exports::plain_jpeg()).unwrap();
            let words_unread = |lib: &Library| -> bool {
                lib.conn
                    .query_row(
                        "SELECT camera_words IS NULL FROM files WHERE path = ?",
                        params![path_bytes(&jpeg)],
                        |r| r.get(0),
                    )
                    .unwrap()
            };
            let mut cleaned = greycard_edit::Edit::for_picture();
            cleaned.noise.enabled = true;
            cleaned.noise.learned = greycard_edit::Learned::Fast;
            let mut cropped = greycard_edit::Edit::for_picture();
            cropped.geometry.angle = 2.0;
            let mut s = Sidecar {
                line: greycard_edit::Line::of(cleaned, 0).unwrap(),
                ..Sidecar::default()
            };
            let clean = s.new_version(None, Some("Clean")).unwrap();
            assert!(s.record(cropped));
            s.save(&r5).unwrap();
            let db = dir.join("library.sqlite");
            let unread = |lib: &Library, path: &Path| -> bool {
                lib.conn
                    .query_row(
                        "SELECT sidecar_hash IS NULL FROM files WHERE path = ?",
                        params![path_bytes(path)],
                        |r| r.get(0),
                    )
                    .unwrap()
            };
            {
                let mut lib = Library::open(&db).unwrap();
                lib.index_folder(&dir, &mut quiet()).unwrap();
                assert!(row_of(&lib, &r5).marks.cropped);
                assert!(version_rows(&lib, &dir, &r5)[0].marks.denoised);
                // The R6's sidecar holds a rating and a label, no edit.
                assert!(!unread(&lib, &r6) && !row_of(&lib, &r6).edited);
                assert!(!words_unread(&lib), "the picture's words read");
                lib.conn
                    .execute_batch(&format!("{drops} PRAGMA user_version = {from};"))
                    .unwrap();
            }
            let mut lib = Library::open(&db).unwrap();
            let version: i32 = lib
                .conn
                .query_row("PRAGMA user_version", [], |r| r.get(0))
                .unwrap();
            assert_eq!(version, crate::SCHEMA_VERSION, "from {from}");
            for (table, column) in [
                ("files", "gps_alt"),
                ("files", "made_from"),
                ("files", "sidecar_size"),
                ("files", "sidecar_unsure"),
                ("files", "edit_marks"),
                ("versions", "edit_marks"),
            ] {
                let there: bool = lib
                    .conn
                    .query_row(
                        "SELECT EXISTS (SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2)",
                        [table, column],
                        |r| r.get(0),
                    )
                    .unwrap();
                assert!(there, "{table}.{column} from {from}");
            }
            // Case 35 dropped the position columns so `gps_*` could drop,
            // so `POSITION_FROM` reads every sidecar again there. The
            // rest keep them and leave an unedited sidecar untouched.
            assert_eq!(
                unread(&lib, &r6),
                from == 35,
                "a sidecar with no edit, from {from}"
            );
            assert_eq!(words_unread(&lib), runs_36, "step 36, from {from}");
            if lacks_marks {
                assert!(unread(&lib, &r5), "an edited frame's sidecar, from {from}");
                assert!(!row_of(&lib, &r5).marks.cropped, "not filled yet");
                assert!(
                    !version_rows(&lib, &dir, &r5)[0].marks.denoised,
                    "not filled yet"
                );
            } else {
                assert!(!unread(&lib, &r5), "marks kept, from {from}");
                assert!(row_of(&lib, &r5).marks.cropped, "kept");
            }
            lib.index_folder(&dir, &mut quiet()).unwrap();
            assert!(row_of(&lib, &r5).marks.cropped, "filled, from {from}");
            let versions = version_rows(&lib, &dir, &r5);
            assert_eq!(versions.len(), 1);
            assert_eq!(versions[0].id, clean);
            assert!(versions[0].marks.denoised, "version filled, from {from}");
            drop(lib);
            greycard_core::testing::remove_dir_retry(&dir);
        }
    }

    /// A version deleted from the sidecar drops its row at the next
    /// pass, the last one deleted leaves none, and a file forgotten
    /// takes its versions' rows with it.
    #[test]
    fn a_version_deleted_drops_its_row() {
        let dir = scratch("version-deleted");
        let (r5, _r6, _a7) = shoot(&dir);
        let (mut s, warm, fresh, _) = with_versions(&r5);
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(versions_in_table(&mut lib), 2);
        s.delete_version(&warm).unwrap();
        s.save(&r5).unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let rows = version_rows(&lib, &dir, &r5);
        assert_eq!(
            rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            [fresh.as_str()]
        );
        // The save's own word to the index does the same.
        s.delete_version(&fresh).unwrap();
        s.save(&r5).unwrap();
        lib.index_file(&r5).unwrap();
        assert!(version_rows(&lib, &dir, &r5).is_empty());
        assert_eq!(versions_in_table(&mut lib), 0);
        // Forgetting the file takes its versions.
        let (_s, _, _, _) = with_versions(&r5);
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(versions_in_table(&mut lib), 2);
        lib.forget(std::slice::from_ref(&r5)).unwrap();
        assert_eq!(versions_in_table(&mut lib), 0, "cascaded with the file");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A schema 9 library gains the `versions` table empty, and the
    /// next pass reads every sidecar again (as schema 8's did) and
    /// fills it, and nothing else of the folder.
    #[test]
    fn a_schema_9_library_gains_the_versions_table_on_the_next_pass() {
        let dir = scratch("schema9");
        let (r5, _r6, _a7) = shoot(&dir);
        let (_s, warm, _fresh, _) = with_versions(&r5);
        let db = dir.join("library.sqlite");
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&dir, &mut quiet()).unwrap();
            lib.conn_mut()
                .execute_batch("DROP TABLE versions; ALTER TABLE files DROP COLUMN mosaic; DROP INDEX files_taken_at; ALTER TABLE files DROP COLUMN taken_at; ALTER TABLE files DROP COLUMN shift; ALTER TABLE files DROP COLUMN focus; PRAGMA user_version = 9;")
                .unwrap();
        }
        let mut lib = Library::open(&db).unwrap();
        let version: i32 = lib
            .conn_mut()
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, crate::SCHEMA_VERSION);
        assert_eq!(versions_in_table(&mut lib), 0, "the table comes empty");
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(
            (report.meta_refreshed, report.added),
            (2, 0),
            "the two sidecars alone: {report:?}"
        );
        let rows = version_rows(&lib, &dir, &r5);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id, warm);
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.meta_refreshed, 0, "{report:?}");
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// What the rows' develop keys were made under is kept in the
    /// index, and a library settled under anything else (a look
    /// refitted, the lens database's cache wiped, the recipe raised)
    /// has every key cleared, for the next pass to make anew; settled
    /// under the same, before or after a reopen, it keeps them.
    #[test]
    fn the_develop_keys_go_when_what_they_were_made_under_moves() {
        use greycard_edit::Edit;
        let dir = scratch("made-under");
        let (edited, _rated, _plain) = shoot(&dir);
        let mut brightened = Edit::for_picture();
        brightened.light.exposure = 0.7;
        Sidecar {
            line: greycard_edit::Line::of(brightened, 0).unwrap(),
            ..Sidecar::default()
        }
        .save(&edited)
        .unwrap();
        let db = dir.join("library.sqlite");
        let key_of = |lib: &mut Library| -> Option<i64> {
            lib.conn_mut()
                .query_row(
                    "SELECT develop_key FROM files WHERE path = ?",
                    params![path_bytes(&edited)],
                    |r| r.get(0),
                )
                .unwrap()
        };
        let first = "recipe 1; lenses None; files 00";
        let mut lib = Library::open(&db).unwrap();
        assert_eq!(
            lib.settle_develop_keys_under(first).unwrap(),
            Some(0),
            "nothing to clear in a new library, and what it is under kept"
        );
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert!(key_of(&mut lib).is_some());
        assert_eq!(lib.settle_develop_keys_under(first).unwrap(), None);
        drop(lib);
        let mut lib = Library::open(&db).unwrap();
        assert_eq!(lib.settle_develop_keys_under(first).unwrap(), None);
        assert!(
            key_of(&mut lib).is_some(),
            "a reopen under the same keeps them"
        );
        for (under, why) in [
            ("recipe 1; lenses None; files 01", "a look refitted"),
            (
                "recipe 1; lenses Some(\"/x/lensfun 2026\"); files 01",
                "the lens database fetched",
            ),
            ("recipe 1; lenses None; files 01", "its cache wiped"),
            ("recipe 2; lenses None; files 01", "the recipe raised"),
        ] {
            assert_eq!(
                lib.settle_develop_keys_under(under).unwrap(),
                Some(1),
                "{why}: the edited row's key goes"
            );
            assert_eq!(key_of(&mut lib), None, "{why}");
            let report = lib.index_folder(&dir, &mut quiet()).unwrap();
            assert_eq!(report.meta_refreshed, 1, "{why}: {report:?}");
            assert!(key_of(&mut lib).is_some(), "{why}: made anew");
        }
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A schema 7 library comes up with the exports its sidecars
    /// record and without the develop a history-only reset made.
    #[test]
    fn a_schema_7_library_reads_its_sidecars_for_exports_and_resets() {
        use greycard_edit::{Edit, Exported};
        let dir = scratch("schema7");
        let (exported, reset, _) = shoot(&dir);
        let base = |p: &Path| {
            if greycard_core::picture::is_picture_path(p) {
                Edit::for_picture()
            } else {
                Edit::default()
            }
        };
        let mut moved = base(&exported);
        moved.light.exposure = 0.5;
        let mut s = Sidecar {
            line: greycard_edit::Line::of(base(&exported), 0).unwrap(),
            ..Sidecar::default()
        };
        s.record(moved.clone());
        assert!(s.record_export(&moved, Exported::default()));
        s.save(&exported).unwrap();
        let mut s = Sidecar {
            line: greycard_edit::Line::of(base(&reset), 0).unwrap(),
            ..Sidecar::default()
        };
        s.record(moved);
        s.record(base(&reset));
        s.save(&reset).unwrap();
        let db = dir.join("library.sqlite");
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&dir, &mut quiet()).unwrap();
            // As schema 7 left them: the reset's history made it edited,
            // and there was no column for the export.
            lib.conn_mut()
                .execute(
                    "UPDATE files SET edited = 1 WHERE path = ?",
                    params![path_bytes(&reset)],
                )
                .unwrap();
            lib.conn_mut()
                .execute_batch("ALTER TABLE files DROP COLUMN exported; ALTER TABLE files DROP COLUMN develop_key; ALTER TABLE files DROP COLUMN mosaic; DROP INDEX files_taken_at; ALTER TABLE files DROP COLUMN taken_at; ALTER TABLE files DROP COLUMN shift; ALTER TABLE files DROP COLUMN focus; PRAGMA user_version = 7;")
                .unwrap();
        }
        let mut lib = Library::open(&db).unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.meta_refreshed, 2, "{report:?}");
        let a = lib.by_path(&exported).unwrap().unwrap();
        assert_eq!((a.edited, a.exported), (true, true));
        let b = lib.by_path(&reset).unwrap().unwrap();
        assert_eq!((b.edited, b.exported), (false, false));
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A row's key takes the headroom's version in for a CR3, as the
    /// engine's does, and for no other raw; its versions' keys too.
    #[test]
    fn a_cr3_rows_key_takes_the_headroom_in() {
        let _held = lens_name_held();
        let mut sidecar = greycard_edit::Sidecar::default();
        {
            let mut e = sidecar.current().clone();
            e.light.exposure = 0.5;
            sidecar.record(e);
        }
        let json = serde_json::to_vec(&sidecar).unwrap();
        let own = greycard_edit_io::key::develop_key(
            sidecar.line.current(),
            crate::lens_database().as_deref(),
        );
        let nef = summary_from_json(&json, Path::new("x.gcd"), Some(Path::new("x.nef")));
        assert_eq!(nef.develop_key, Some(own));
        let cr3 = summary_from_json(&json, Path::new("x.gcd"), Some(Path::new("x.CR3")));
        assert_eq!(
            cr3.develop_key,
            Some(greycard_edit::key::headroom_key(own, true))
        );
        assert_ne!(cr3.develop_key, nef.develop_key);
    }

    /// A row's key takes the DNG decode's version in for a DNG, and the
    /// Sony decode's for an ARW, and the picture decode's for a picture
    /// file, as the engine's does, and for a CR3 or a RAF none.
    #[test]
    fn a_dng_rows_key_takes_the_dng_decode_in() {
        let _held = lens_name_held();
        let mut sidecar = greycard_edit::Sidecar::default();
        {
            let mut e = sidecar.current().clone();
            e.light.exposure = 0.5;
            sidecar.record(e);
        }
        let json = serde_json::to_vec(&sidecar).unwrap();
        let own = greycard_edit_io::key::develop_key(
            sidecar.line.current(),
            crate::lens_database().as_deref(),
        );
        let row = |raw: &str| summary_from_json(&json, Path::new("x.gcd"), Some(Path::new(raw)));
        assert_eq!(
            row("x.DNG").develop_key,
            Some(greycard_edit::key::dng_decode_key(own, true))
        );
        assert_eq!(row("x.RAF").develop_key, Some(own));
        assert_eq!(
            row("x.cr3").develop_key,
            Some(greycard_edit::key::headroom_key(own, true))
        );
        assert_eq!(
            row("x.ARW").develop_key,
            Some(greycard_edit::key::sony_decode_key(own, true))
        );
        assert_eq!(
            row("x.tif").develop_key,
            Some(greycard_edit::key::picture_decode_key(own, true))
        );
    }

    /// A version's key takes the same decodes in over its own edit's key,
    /// not the frame's: the DNG's for a DNG, the Sony's for an ARW, and
    /// none for a RAF.
    #[test]
    fn a_versions_key_takes_the_dng_and_sony_decodes_in() {
        let _held = lens_name_held();
        let mut sidecar = greycard_edit::Sidecar::default();
        let mut e = sidecar.current().clone();
        e.light.exposure = 0.5;
        sidecar.record(e.clone());
        let id = sidecar.new_version(None, None).unwrap();
        // The frame's edit moves on, so its key is not the version's.
        e.light.exposure = 0.9;
        sidecar.record(e);
        let json = serde_json::to_vec(&sidecar).unwrap();
        let own = greycard_edit_io::key::develop_key(
            sidecar.line(Some(&id)).unwrap().current(),
            crate::lens_database().as_deref(),
        );
        let key = |raw: &str| {
            let s = summary_from_json(&json, Path::new("x.gcd"), Some(Path::new(raw)));
            assert_eq!(s.versions.len(), 1);
            assert_ne!(s.versions[0].develop_key, s.develop_key);
            s.versions[0].develop_key
        };
        assert_eq!(
            key("x.DNG"),
            Some(greycard_edit::key::dng_decode_key(own, true))
        );
        assert_eq!(
            key("x.ARW"),
            Some(greycard_edit::key::sony_decode_key(own, true))
        );
        assert_eq!(key("x.RAF"), Some(own));
    }

    /// A sidecar whose edit this build cannot read still gives up its
    /// stars, counts as edited, and shows its picture by the frame's
    /// own turn alone.
    #[test]
    fn an_unreadable_edit_is_an_edit_with_its_stars_kept() {
        let json = br#"{"version": 99, "current": {"light": "nonsense"}, "meta": {"rating": 4}, "turn": 3}"#;
        let s = summary_from_json(json, Path::new("x.gcd"), Some(Path::new("x.cr3")));
        assert_eq!(s.meta.rating, 4);
        assert!(s.edited);
        assert_eq!(crate::unpack_turns(s.turns), (1, false));
        assert!(s.sidecar_unsure, "its exports not this build's to say");
        // Nothing but meta: no develop, and a raw's default is the
        // raw's.
        let s = summary_from_json(br#"{"meta": {"rating": 1}}"#, Path::new("x.gcd"), None);
        assert_eq!((s.meta.rating, s.edited, s.turns), (1, false, 0));
        assert!(!s.sidecar_unsure);
        // Not JSON at all: there is something in it, and it counts as
        // a develop; nothing else is known of it.
        let s = summary_from_json(b"not json", Path::new("x.gcd"), None);
        assert_eq!(
            s,
            Summary {
                edited: true,
                // The mark for a develop whose edit cannot be read: the
                // row is not read again for a key every pass.
                develop_key: Some(0),
                sidecar_unsure: true,
                ..Summary::default()
            }
        );
    }

    /// A library at schema 3 is brought up in place: the two columns
    /// added, and every row with a sidecar marked for the next pass
    /// to read the sidecar again and fill them, nothing else of the
    /// file read.
    #[test]
    fn a_schema_3_library_is_brought_up_and_its_sidecars_read_again() {
        let dir = scratch("migrate-3");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let (r5, _, _) = shoot(&shoot_dir);
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
            lib.conn_mut()
                .execute_batch(
                    "ALTER TABLE files DROP COLUMN edited;
                     ALTER TABLE files DROP COLUMN turns;
                     ALTER TABLE files DROP COLUMN whole_hash;
                     ALTER TABLE files DROP COLUMN exported; ALTER TABLE files DROP COLUMN develop_key;
                     ALTER TABLE files DROP COLUMN mosaic; DROP INDEX files_taken_at; ALTER TABLE files DROP COLUMN taken_at; ALTER TABLE files DROP COLUMN shift; ALTER TABLE files DROP COLUMN focus; PRAGMA user_version = 3;",
                )
                .unwrap();
        }
        assert!(matches!(
            Library::open_read_only(&db),
            Err(Error::NeedsRebuild(_))
        ));
        let mut lib = Library::open(&db).unwrap();
        let version: i32 = lib
            .conn_mut()
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, crate::SCHEMA_VERSION);
        assert_eq!(lib.len().unwrap(), 3);
        let e = lib.by_path(&r5).unwrap().unwrap();
        assert_eq!(
            (e.meta.rating, e.edited),
            (4, false),
            "the meta kept, the develop not known yet"
        );
        let waiting: i64 = lib
            .conn_mut()
            .query_row(
                "SELECT count(*) FROM files WHERE sidecar IS NOT NULL AND sidecar_hash IS NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            waiting, 2,
            "the two rows with a sidecar wait for it to be read again"
        );
        // The next pass reads those two sidecars and nothing else.
        let report = lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        assert_eq!(
            (report.meta_refreshed, report.unchanged),
            (2, 1),
            "{report:?}"
        );
        assert_eq!(report.added + report.changed, 0);
        let e = lib.by_path(&r5).unwrap().unwrap();
        // The shoot's sidecars hold a rating and no state (§724): no
        // develop.
        assert_eq!((e.meta.rating, e.edited), (4, false));
        let report = lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        assert_eq!(report.meta_refreshed, 0, "{report:?}");
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A raw at a default preset's start, recorded (an export's root, or
    /// a reset), is no edit in its row or its version's, whatever the
    /// setting is when the pass runs, and has no date edited; away from
    /// it, it is one.
    #[test]
    fn a_row_at_a_default_preset_s_start_is_not_edited() {
        use greycard_edit::{DisplayCurve, Edit};
        let dir = scratch("default-start");
        let start = Edit {
            display_curve: DisplayCurve::Agx,
            ..Edit::default()
        };
        let mut brighter = start.clone();
        brighter.light.exposure = 0.5;
        let mut s = Sidecar::starting_at(&start);
        s.record(brighter);
        let edited = dir.join("edited.CR3");
        std::fs::write(&edited, b"not a raw").unwrap();
        s.save(&edited).unwrap();
        s.record(start.clone());
        let copy = s.new_version(None, Some("Copy")).unwrap();
        let reset = dir.join("reset.CR3");
        std::fs::write(&reset, b"not a raw").unwrap();
        s.save(&reset).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let e = lib.by_path(&edited).unwrap().unwrap();
        assert!(e.edited);
        let e = lib.by_path(&reset).unwrap().unwrap();
        assert!(!e.edited);
        let edited: bool = lib
            .conn_mut()
            .query_row(
                "SELECT edited FROM versions WHERE version = ?",
                [&copy],
                |r| r.get(0),
            )
            .unwrap();
        assert!(!edited, "nor its version");
    }

    /// A raw with a Lightroom develop in the XMP beside it and nothing
    /// of ours is taken by the pass as an open takes it: a `.gcd` with
    /// one state, "Imported from Lightroom", which the row reads as an
    /// edit. A pass again, or over a fresh index, takes nothing twice;
    /// an edit of ours is left alone.
    #[test]
    fn a_pass_takes_a_lightroom_develop_beside_a_raw_once() {
        use greycard_edit_io::xmp;
        // Written by hand: a stop brighter, three stars, one keyword path.
        const PACKET: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:lr="http://ns.adobe.com/lightroom/1.0/"
    xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
   xmp:Rating="3" crs:Exposure2012="+1.00" crs:HasSettings="True">
   <lr:hierarchicalSubject><rdf:Bag><rdf:li>Places|Skye</rdf:li></rdf:Bag></lr:hierarchicalSubject>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>"#;
        let dir = scratch("lightroom-xmp");
        let (taken, ours, rated, bare) = (
            dir.join("taken.CR3"),
            dir.join("ours.CR3"),
            dir.join("rated.CR3"),
            dir.join("bare.CR3"),
        );
        for p in [&taken, &ours, &rated, &bare] {
            std::fs::write(p, b"not a raw").unwrap();
        }
        for p in [&taken, &ours, &rated] {
            std::fs::write(xmp::short_path(p), PACKET).unwrap();
        }
        // Rated here, nothing developed: takes the develop.
        let mut one = Sidecar::default();
        one.meta.rating = 1;
        one.save(&rated).unwrap();
        let mut s = Sidecar::default();
        let mut edit = greycard_edit::Edit::default();
        edit.light.exposure = -0.5;
        assert!(s.record(edit));
        s.save(&ours).unwrap();

        let steps = |p: &Path| {
            Sidecar::load_as_file(p)
                .unwrap()
                .map(|s| s.line.history.len())
        };
        // A library not told where sidecars go takes nothing, and does
        // not count the XMPs looked at: told, its next pass takes.
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(steps(&taken), None);
        assert_eq!(steps(&rated), Some(0));
        assert!(!lib.by_path(&taken).unwrap().unwrap().edited);
        lib.set_lightroom_takes(Some(greycard_edit::Placement::Beside));
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(steps(&taken), Some(1));
        assert_eq!(steps(&rated), Some(1));
        assert!(lib.by_path(&taken).unwrap().unwrap().edited);
        drop(lib);
        for _ in 0..2 {
            let mut lib = Library::open_in_memory().unwrap();
            lib.set_lightroom_takes(Some(greycard_edit::Placement::Beside));
            lib.index_folder(&dir, &mut quiet()).unwrap();
            lib.index_folder(&dir, &mut quiet()).unwrap();
            let e = lib.by_path(&taken).unwrap().unwrap();
            assert_eq!((e.meta.rating, e.edited), (3, true));
            assert_eq!(e.meta.keywords, ["Places/Skye"]);
            assert!(e.sidecar.is_some(), "the .gcd the pass wrote");
            assert_eq!(steps(&taken), Some(1));
            let s = Sidecar::load_as_file(&taken).unwrap().unwrap();
            assert_eq!(s.line.current_label(), Some("Imported from Lightroom"));
            assert!((s.line.current().light.exposure - 1.0).abs() < 1e-6);
            let s = Sidecar::load_as_file(&ours).unwrap().unwrap();
            assert_eq!(
                (s.line.history.len(), s.line.current().light.exposure),
                (1, -0.5)
            );
            assert_eq!(steps(&bare), None, "nothing beside it, nothing written");
            // Its `.gcd` never took this XMP's word, so the XMP's
            // rating wins, as an open's adoption has it.
            let e = lib.by_path(&rated).unwrap().unwrap();
            assert_eq!((e.meta.rating, e.edited), (3, true));
            assert_eq!(steps(&rated), Some(1));
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A Lightroom develop written by hand: a stop brighter, three
    /// stars, one keyword path, and the frame upright, which has the
    /// adoption ask the raw for its own orientation.
    const LIGHTROOM: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:tiff="http://ns.adobe.com/tiff/1.0/"
    xmlns:lr="http://ns.adobe.com/lightroom/1.0/"
    xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
   xmp:Rating="3" tiff:Orientation="1" crs:Exposure2012="+1.00" crs:HasSettings="True">
   <lr:hierarchicalSubject><rdf:Bag><rdf:li>Places|Skye</rdf:li></rdf:Bag></lr:hierarchicalSubject>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>"#;

    /// `n` raws in `dir`, each a small DNG its camera gave four stars
    /// with Lightroom's XMP beside it under the stem's name, as
    /// Lightroom writes one, and no `.gcd`: the raws and their XMPs,
    /// every file of one time.
    fn lightroom_shoot(dir: &Path, n: usize) -> Vec<(PathBuf, PathBuf)> {
        let when = std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let four = crate::fixture::camera_packet("4");
        let rated = crate::fixture::Rated {
            packet: Some(&four),
            tag: None,
        };
        (0..n)
            .map(|i| {
                let raw = dir.join(format!("IMG_{i:04}.dng"));
                crate::fixture::write_rated_dng(&raw, BIG, &rated);
                let xmp = greycard_edit_io::xmp::short_path(&raw);
                std::fs::write(&xmp, LIGHTROOM).unwrap();
                for p in [&raw, &xmp] {
                    std::fs::File::options()
                        .write(true)
                        .open(p)
                        .unwrap()
                        .set_modified(when)
                        .unwrap();
                }
                (raw, xmp)
            })
            .collect()
    }

    /// A DNG's samples that make it some times the head a metadata read
    /// starts with, so the read brings in its pieces.
    const BIG: (usize, usize) = (320, 240);

    /// The pieces of a raw its index read kept give a probe and a stance
    /// after it, and the orientation, what a fresh read of the file
    /// gives, and the file is read once for all of them.
    #[test]
    fn a_raw_s_pieces_kept_give_what_a_fresh_read_does() {
        use greycard_core::decode::{index_read_path, orientation_path, probe_and_stance_counted};
        use greycard_core::kept::{Kept, reads_of, unwatch_reads_under, watch_reads_under};
        let dir = scratch("kept-pieces");
        let raw = dir.join("IMG_0001.dng");
        crate::fixture::write_mosaic_dng_of(&raw, "RGGB", "Canon", "Canon EOS R5", BIG);
        assert!(std::fs::metadata(&raw).unwrap().len() > 2 * 64 * 1024);
        let (probe, stance, _) = probe_and_stance_counted(&raw).unwrap();
        let orientation = orientation_path(&raw).unwrap();
        assert!(stance.size.is_some());
        watch_reads_under(&dir, Duration::ZERO);
        let kept = Kept::default().keep(|| {
            let _ = index_read_path(&raw).unwrap();
            let (p, s, read) = probe_and_stance_counted(&raw).unwrap();
            (p, s, read, orientation_path(&raw).unwrap())
        });
        let reads = reads_of(&raw);
        unwatch_reads_under(&dir);
        assert_eq!(kept, (probe, stance, 0, orientation));
        assert_eq!(reads, 1, "the index read alone");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A library that takes Lightroom's develops and reads `dir` as a
    /// share, `at_once` files at a time.
    fn taking_over_network(dir: &Path, limit: Duration, at_once: usize) -> Library {
        let mut lib = over_network(dir, limit, at_once);
        lib.set_lightroom_takes(Some(Placement::Beside));
        lib
    }

    /// A first pass over a share of raws with Lightroom's XMPs beside
    /// them reads each XMP once, each raw's metadata once, and the
    /// folder's names twice a frame, before the take writes into it and
    /// after: the take after the read ahead reads
    /// again from what it read. It read each XMP seven times, each raw
    /// four, and the folder seven (issue 231). The camera's stars come
    /// out of that one read of the raw: under an XMP that gives no
    /// rating they are the frame's, and its `.gcd`'s.
    #[test]
    fn a_first_pass_over_a_share_reads_each_xmp_and_raw_once() {
        use greycard_core::kept::{reads_of, unwatch_reads_under, watch_reads_under};
        let dir = scratch("lightroom-reads");
        let shoot = lightroom_shoot(&dir, 4);
        // Every other XMP says nothing of the rating.
        for (_, xmp) in shoot.iter().skip(1).step_by(2) {
            let text = std::fs::read_to_string(xmp).unwrap();
            let unrated = text.replacen(r#"xmp:Rating="3" "#, "", 1);
            assert_ne!(text, unrated);
            std::fs::write(xmp, unrated).unwrap();
        }
        let mut lib = taking_over_network(&dir, Duration::from_secs(20), 4);
        watch_reads_under(&dir, Duration::ZERO);
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        let reads: Vec<(u64, u64)> = shoot
            .iter()
            .map(|(raw, xmp)| (reads_of(xmp), reads_of(raw)))
            .collect();
        let listings = reads_of(&dir);
        unwatch_reads_under(&dir);
        eprintln!("reads a frame (XMP, raw): {reads:?}; listings: {listings}");
        assert_eq!(report.added, 4, "{report:?}");
        assert!(report.errors.is_empty(), "{report:?}");
        for (i, (raw, _)) in shoot.iter().enumerate() {
            let stars = if i % 2 == 0 { 3 } else { 4 };
            let e = lib.by_path(raw).unwrap().unwrap();
            assert_eq!(
                (e.meta.rating, e.edited),
                (stars, true),
                "{}",
                raw.display()
            );
            let s = Sidecar::load_as_file(raw).unwrap().unwrap();
            assert_eq!(s.line.current_label(), Some("Imported from Lightroom"));
            assert_eq!(s.meta.rating, stars, "{}", raw.display());
        }
        assert_eq!(reads, [(1, 1); 4], "each XMP and raw read once");
        // Once for the take and once after the `.gcd` it wrote.
        assert_eq!(listings, 8, "the folder listed twice a frame");
        // The next pass finds the edits and reads no raw again.
        watch_reads_under(&dir, Duration::ZERO);
        let again = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(again.unchanged, 4, "{again:?}");
        for (raw, _) in &shoot {
            assert_eq!(reads_of(raw), 0, "{}", raw.display());
        }
        unwatch_reads_under(&dir);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A pass over a share after another tool rewrote the XMPs beside
    /// its raws, which have no `.gcd`: a frame its XMP no longer rates
    /// takes the camera's stars the row kept from its probe, and no raw
    /// is read.
    #[test]
    fn a_pass_after_xmps_are_rewritten_takes_the_row_s_camera_stars() {
        use greycard_core::kept::{reads_of, unwatch_reads_under, watch_reads_under};
        let dir = scratch("rewritten-xmps");
        let four = crate::fixture::camera_packet("4");
        let rated = crate::fixture::Rated {
            packet: Some(&four),
            tag: None,
        };
        let xmp = |said: &str| {
            format!(
                r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/" {said}/></rdf:RDF></x:xmpmeta>"#
            )
        };
        let frames: Vec<(PathBuf, PathBuf)> = (0..4)
            .map(|i| {
                let raw = dir.join(format!("IMG_{i:04}.dng"));
                crate::fixture::write_rated_dng(&raw, BIG, &rated);
                let beside = greycard_edit_io::xmp::short_path(&raw);
                std::fs::write(&beside, xmp(r#"xmp:Rating="2""#)).unwrap();
                (raw, beside)
            })
            .collect();
        let mut lib = over_network(&dir, Duration::from_secs(20), 4);
        lib.index_folder(&dir, &mut quiet()).unwrap();
        for (raw, _) in &frames {
            assert_eq!(lib.by_path(raw).unwrap().unwrap().meta.rating, 2);
        }
        // Rewritten: every other one rated anew, the rest with a label
        // and no rating.
        for (i, (_, beside)) in frames.iter().enumerate() {
            let said = if i % 2 == 0 {
                r#"xmp:Rating="5""#
            } else {
                r#"xmp:Label="Red""#
            };
            std::fs::write(beside, xmp(said)).unwrap();
        }
        watch_reads_under(&dir, Duration::ZERO);
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let reads: Vec<u64> = frames.iter().map(|(raw, _)| reads_of(raw)).collect();
        unwatch_reads_under(&dir);
        assert_eq!(
            reads, [0; 4],
            "the stars from the row, kept since its probe"
        );
        for (i, (raw, _)) in frames.iter().enumerate() {
            let want = if i % 2 == 0 { 5 } else { 4 };
            let e = lib.by_path(raw).unwrap().unwrap();
            assert_eq!(e.meta.rating, want, "{}", raw.display());
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Another program's XMP that rates a frame and says how it stands,
    /// with no develop in it: nothing a pass takes into a `.gcd`.
    fn rated_xmp(rating: u8) -> String {
        format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmlns:tiff="http://ns.adobe.com/tiff/1.0/" xmp:Rating="{rating}" tiff:Orientation="1"/></rdf:RDF></x:xmpmeta>"#
        )
    }

    /// A pass over raws that are as their rows have them, each with
    /// another program's XMP beside it and no `.gcd`, opens no raw and
    /// reads each XMP once, to hash it: one that will not parse too, so it
    /// is not warned of again. On a local disk and over a share, by a
    /// library that takes Lightroom's develops and one that does not.
    #[test]
    fn a_pass_over_unchanged_raws_with_xmps_opens_no_raw() {
        use greycard_core::kept::{reads_of, unwatch_reads_under, watch_reads_under};
        for (far, takes) in [(false, false), (false, true), (true, false), (true, true)] {
            let dir = scratch("unchanged-xmps");
            let frames: Vec<(PathBuf, PathBuf)> = (0..4)
                .map(|i| {
                    let raw = dir.join(format!("IMG_{i:04}.dng"));
                    crate::fixture::write_mosaic_dng_of(&raw, "RGGB", "Canon", "Canon EOS R5", BIG);
                    let xmp = greycard_edit_io::xmp::short_path(&raw);
                    let said = if i == 3 {
                        "<x:xmpmeta".into()
                    } else {
                        rated_xmp(2)
                    };
                    std::fs::write(&xmp, said).unwrap();
                    (raw, xmp)
                })
                .collect();
            let mut lib = if far {
                over_network(&dir, Duration::from_secs(20), 2)
            } else {
                Library::open_in_memory().unwrap()
            };
            lib.set_lightroom_takes(takes.then_some(Placement::Beside));
            lib.index_folder(&dir, &mut quiet()).unwrap();
            let ratings = |lib: &Library| -> Vec<u8> {
                frames
                    .iter()
                    .map(|(raw, _)| lib.by_path(raw).unwrap().unwrap().meta.rating)
                    .collect()
            };
            assert_eq!(ratings(&lib), [2, 2, 2, 0]);
            watch_reads_under(&dir, Duration::ZERO);
            let report = lib.index_folder(&dir, &mut quiet()).unwrap();
            let reads: Vec<(u64, u64)> = frames
                .iter()
                .map(|(raw, xmp)| (reads_of(raw), reads_of(xmp)))
                .collect();
            unwatch_reads_under(&dir);
            assert_eq!(reads, [(0, 1); 4], "far {far}, takes {takes}");
            assert_eq!(
                (report.unchanged, report.meta_refreshed),
                (4, 0),
                "{report:?}"
            );
            assert_eq!(ratings(&lib), [2, 2, 2, 0]);
            // Edited in place, the broken one mended among them: seen.
            std::fs::write(&frames[0].1, rated_xmp(5)).unwrap();
            std::fs::write(&frames[3].1, rated_xmp(4)).unwrap();
            // Broken, and gone.
            std::fs::write(&frames[1].1, "<x:xmpmeta").unwrap();
            std::fs::remove_file(&frames[2].1).unwrap();
            let report = lib.index_folder(&dir, &mut quiet()).unwrap();
            assert_eq!(
                (report.unchanged, report.meta_refreshed),
                (0, 4),
                "{report:?}"
            );
            assert_eq!(ratings(&lib), [5, 0, 0, 4], "far {far}, takes {takes}");
            greycard_core::testing::remove_dir_retry(&dir);
        }
    }

    /// A pass lists its folder once, whoever shares a stem in it, and
    /// reads who owns each short XMP as a listing a frame would say it: a
    /// raw alone, a raw and its JPEG with a culling tool's XMP or with a
    /// fuller one, two raws of one stem, and an ORF beside its ORI. A
    /// sharer come or gone is seen by the next pass. On a local disk and
    /// over a share.
    #[test]
    fn a_pass_asks_its_one_listing_who_shares_a_stem() {
        use greycard_core::kept::{reads_of, unwatch_reads_under, watch_reads_under};
        const NAMES: [&str; 10] = [
            "alone.NEF",
            "pair.NEF",
            "PAIR.jpg",
            "said.NEF",
            "said.JPG",
            "two.RAF",
            "two.DNG",
            "high.ORF",
            "high.ORI",
            "later.NEF",
        ];
        for far in [false, true] {
            let dir = scratch("one-listing");
            // Each its own bytes, or one gone would be another's move.
            let put = |name: &str| std::fs::write(dir.join(name), name).unwrap();
            for name in NAMES {
                put(name);
            }
            let fuller = rated_xmp(4).replace("tiff:Orientation", "tiff:Artist");
            for (stem, said) in [
                ("alone", rated_xmp(4)),
                ("pair", rated_xmp(4)),
                ("said", fuller.clone()),
                ("two", rated_xmp(4)),
                ("high", rated_xmp(4)),
                ("later", fuller),
            ] {
                std::fs::write(dir.join(format!("{stem}.xmp")), said).unwrap();
            }
            let mut lib = if far {
                over_network(&dir, Duration::from_secs(20), 2)
            } else {
                Library::open_in_memory().unwrap()
            };
            let ratings = |lib: &Library| {
                NAMES.map(|name| {
                    let e = lib.by_path(&dir.join(name)).unwrap().unwrap();
                    (name, e.meta.rating)
                })
            };
            watch_reads_under(&dir, Duration::ZERO);
            lib.index_folder(&dir, &mut quiet()).unwrap();
            let first = ratings(&lib);
            let again = lib.index_folder(&dir, &mut quiet()).unwrap();
            let listed = reads_of(&dir);
            unwatch_reads_under(&dir);
            assert_eq!(listed, 0, "far {far}: no listing past the pass's own");
            let want = [
                ("alone.NEF", 4),
                ("pair.NEF", 4),
                ("PAIR.jpg", 0),
                ("said.NEF", 0),
                ("said.JPG", 0),
                ("two.RAF", 0),
                ("two.DNG", 0),
                ("high.ORF", 4),
                ("high.ORI", 0),
                ("later.NEF", 4),
            ];
            assert_eq!(first, want, "far {far}");
            assert_eq!((again.unchanged, again.meta_refreshed), (10, 0));
            put("later.JPG");
            std::fs::remove_file(dir.join("two.DNG")).unwrap();
            lib.index_folder(&dir, &mut quiet()).unwrap();
            let now: HashMap<&str, u8> = ratings(&lib).into_iter().collect();
            assert_eq!((now["later.NEF"], now["two.RAF"]), (0, 4), "far {far}");
            greycard_core::testing::remove_dir_retry(&dir);
        }
    }

    /// A Lightroom take asks the disk who owns the short XMP, not the
    /// pass's listing: another raw of the stem come since the folder was
    /// listed keeps it from being taken, and nothing is written beside
    /// either. The takes of the frames before it write into the folder and
    /// change nothing for those after.
    #[test]
    fn a_take_sees_a_raw_come_since_the_pass_listed_its_folder() {
        for far in [false, true] {
            let dir = scratch("take-fresh");
            let shoot = lightroom_shoot(&dir, 4);
            let (held, other) = (&shoot[2].0, shoot[2].0.with_extension("NEF"));
            let mut lib = if far {
                // One at a time: the frame's read comes after the raw does.
                taking_over_network(&dir, Duration::from_secs(20), 1)
            } else {
                let mut lib = Library::open_in_memory().unwrap();
                lib.set_lightroom_takes(Some(Placement::Beside));
                lib
            };
            let mut progress = |p: Progress<'_>| {
                if p.done == 0 {
                    std::fs::write(&other, b"not a raw").unwrap();
                }
            };
            lib.index_folder(&dir, &mut progress).unwrap();
            for (raw, _) in &shoot {
                let taken = Sidecar::find(raw).is_some();
                assert_eq!(taken, raw != held, "far {far}: {}", raw.display());
            }
            lib.index_folder(&dir, &mut quiet()).unwrap();
            for (raw, _) in &shoot {
                let e = lib.by_path(raw).unwrap().unwrap();
                // Its camera's stars, the XMP being neither raw's.
                let want = if raw == held { (4, false) } else { (3, true) };
                assert_eq!((e.meta.rating, e.edited), want, "far {far}");
            }
            assert!(Sidecar::find(held).is_none() && Sidecar::find(&other).is_none());
            greycard_core::testing::remove_dir_retry(&dir);
        }
    }

    /// The rows a pass still owes something are summed up though their
    /// files and sidecars are as they were: one whose words were never
    /// read, one marked for its EXIF to be read again, and an edited one
    /// with no develop key. A `.gcd` come or gone beside an unchanged XMP
    /// is seen, and so is an XMP rewritten beside an unchanged `.gcd`.
    #[test]
    fn an_unchanged_row_owed_something_is_still_completed() {
        // Two passes' keys are compared, made under one lens database.
        let _held = lens_name_held();
        let dir = scratch("unchanged-owed");
        let raws: Vec<PathBuf> = (0..4)
            .map(|i| {
                let raw = dir.join(format!("IMG_{i:04}.dng"));
                crate::fixture::write_mosaic_dng_of(&raw, "RGGB", "Canon", "Canon EOS R5", BIG);
                std::fs::write(greycard_edit_io::xmp::short_path(&raw), rated_xmp(2)).unwrap();
                raw
            })
            .collect();
        let mut edited = Sidecar::default();
        let mut edit = greycard_edit::Edit::default();
        edit.light.exposure = -0.5;
        assert!(edited.record(edit));
        edited.save(&raws[2]).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let all = |lib: &Library| -> Vec<String> {
            let mut stmt = lib
                .conn
                .prepare(
                    "SELECT rating, edited, develop_key, camera_stars, camera_words, make, \
                     camera_frame, sidecar_hash, exif_unread FROM files ORDER BY path",
                )
                .unwrap();
            stmt.query_map([], |r| {
                (0..9)
                    .map(|i| r.get::<_, rusqlite::types::Value>(i))
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .map(|v| format!("{v:?}"))
            })
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
        };
        let whole = all(&lib);
        for (raw, owed) in raws.iter().zip([
            "camera_words = NULL, camera_stars = NULL",
            "make = NULL, exif_unread = 1",
            "develop_key = NULL",
        ]) {
            lib.conn
                .execute(
                    &format!("UPDATE files SET {owed} WHERE path = ?"),
                    params![path_bytes(raw)],
                )
                .unwrap();
        }
        assert_ne!(all(&lib), whole);
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(all(&lib), whole);

        let rating = |lib: &Library| lib.by_path(&raws[3]).unwrap().unwrap().meta.rating;
        let gcd = Sidecar::path_for(&raws[3]);
        let mut ours = Sidecar::default();
        ours.meta.rating = 1;
        ours.save(&raws[3]).unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.meta_refreshed, 1, "{report:?}");
        assert!(lib.by_path(&raws[3]).unwrap().unwrap().sidecar.is_some());
        let xmp = greycard_edit_io::xmp::short_path(&raws[3]);
        std::fs::write(&xmp, rated_xmp(5)).unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!((report.meta_refreshed, rating(&lib)), (1, 5), "{report:?}");
        std::fs::remove_file(&gcd).unwrap();
        std::fs::write(&xmp, rated_xmp(3)).unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!((report.meta_refreshed, rating(&lib)), (1, 3), "{report:?}");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// An index made by a build before the camera's stars holds a row of
    /// rating 0 for a raw its camera rated and that has no `.gcd`, and
    /// the step to schema 23 adds its `camera_stars` NULL. The next pass
    /// over the unchanged folder reads its raw's head once and brings
    /// the stars into the row, or the window, standing in from it, would
    /// show 0 and write the first `.gcd` at 0. A row beside it whose
    /// `.gcd` gives a rating of none keeps it, its raw read once to
    /// settle the row's words and stars; and a pass after reads no raw
    /// at all.
    #[test]
    fn a_row_from_before_the_camera_s_stars_gains_them_once() {
        use crate::fixture::{Rated, camera_packet, write_rated_dng};
        use greycard_core::kept::{reads_of, unwatch_reads_under, watch_reads_under};
        let dir = scratch("old-row-stars");
        let three = camera_packet("3");
        let rated = Rated {
            packet: Some(&three),
            tag: None,
        };
        let raw = dir.join("IMG_0001.dng");
        let cleared = dir.join("IMG_0002.dng");
        write_rated_dng(&raw, BIG, &rated);
        write_rated_dng(&cleared, BIG, &rated);
        Sidecar::default().save(&cleared).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let rating = |lib: &Library, raw: &Path| lib.by_path(raw).unwrap().unwrap().meta.rating;
        assert_eq!((rating(&lib, &raw), rating(&lib, &cleared)), (3, 0));
        // The rows as the build before this one left them, after the
        // schema's step.
        lib.conn
            .execute_batch("UPDATE files SET rating = 0, camera_stars = NULL")
            .unwrap();
        watch_reads_under(&dir, Duration::ZERO);
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let first = (reads_of(&raw), reads_of(&cleared));
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let again = (reads_of(&raw), reads_of(&cleared));
        unwatch_reads_under(&dir);
        let after = (rating(&lib, &raw), rating(&lib, &cleared));
        greycard_core::testing::remove_dir_retry(&dir);
        assert_eq!(after, (3, 0), "the camera's stars, and the 0 given");
        // Every row settles what its file says inside it once, the one
        // with a `.gcd` too, whose 0 stands over the stars it reads.
        assert_eq!(first, (1, 1), "one head read each");
        assert_eq!(again, first, "read once");
    }

    /// The row keeps the camera's own stars apart from the frame's
    /// rating: a frame whose `.gcd` rates it 5 is rated 5 and keeps the
    /// camera's 3, from the probe that made the row, with no read more.
    #[test]
    fn a_row_keeps_the_camera_s_stars_apart_from_the_rating() {
        use crate::fixture::{Rated, camera_packet, write_rated_dng};
        let dir = scratch("camera-stars-apart");
        let three = camera_packet("3");
        let rated = Rated {
            packet: Some(&three),
            tag: None,
        };
        let (gcd, none) = (dir.join("IMG_0001.dng"), dir.join("IMG_0002.dng"));
        write_rated_dng(&gcd, BIG, &rated);
        write_rated_dng(&none, BIG, &rated);
        let mut five = Sidecar::default();
        five.meta.set_rating(5);
        five.save(&gcd).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let row = |raw: &Path| {
            let rows = lib
                .rows_of_with(&[raw.to_path_buf()], &mut |p| p.to_path_buf())
                .unwrap();
            let row = rows[0].clone().unwrap();
            (row.meta.rating, row.camera_stars)
        };
        let (a, b) = (row(&gcd), row(&none));
        greycard_core::testing::remove_dir_retry(&dir);
        assert_eq!(
            a,
            (5, Some(3)),
            "the .gcd's rating, the camera's stars apart"
        );
        assert_eq!(b, (3, Some(3)));
    }

    /// A real schema 22 library (no `camera_stars` column, its
    /// rows at the rating the build before wrote) opened by this build:
    /// brought up to 23, the column added NULL, and its columns those of
    /// a fresh library (as sets: a step adds at the end); the next pass
    /// brings the camera's stars into the row.
    #[test]
    fn a_schema_22_library_gains_the_camera_s_stars() {
        use crate::fixture::{Rated, camera_packet, write_rated_dng};
        let dir = scratch("migrate-22");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let three = camera_packet("3");
        let rated = Rated {
            packet: Some(&three),
            tag: None,
        };
        let raw = shoot_dir.join("IMG_0001.dng");
        write_rated_dng(&raw, BIG, &rated);
        let columns = |lib: &Library| -> Vec<String> {
            let mut c: Vec<String> = lib
                .conn
                .prepare("SELECT name FROM pragma_table_info('files')")
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap();
            c.sort();
            c
        };
        let fresh = columns(&Library::open_in_memory().unwrap());
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
            lib.conn
                .execute_batch(
                    "UPDATE files SET rating = 0; ALTER TABLE files DROP COLUMN camera_stars; \
                     PRAGMA user_version = 22;",
                )
                .unwrap();
        }
        let mut lib = Library::open(&db).unwrap();
        let version: i32 = lib
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        let migrated = columns(&lib);
        let unread: i64 = lib
            .conn
            .query_row(
                "SELECT count(*) FROM files WHERE camera_stars IS NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        let rating = lib.by_path(&raw).unwrap().unwrap().meta.rating;
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
        assert_eq!(version, crate::SCHEMA_VERSION);
        assert_eq!(migrated, fresh);
        assert_eq!(unread, 1);
        assert_eq!(rating, 3);
    }

    /// A row from before the camera's stars whose raw cannot be
    /// opened at the pass after the step (no permission; the file still
    /// stats as unchanged) is not marked read at 0 for good: once the raw
    /// opens again, a later pass brings its stars in.
    #[cfg(unix)]
    #[test]
    fn a_row_whose_raw_would_not_open_is_read_again_later() {
        use crate::fixture::{Rated, camera_packet, write_rated_dng};
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("old-row-stars-unreadable");
        let three = camera_packet("3");
        let rated = Rated {
            packet: Some(&three),
            tag: None,
        };
        let raw = dir.join("IMG_0001.dng");
        write_rated_dng(&raw, BIG, &rated);
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        lib.conn
            .execute_batch("UPDATE files SET rating = 0, camera_stars = NULL")
            .unwrap();
        let mode = std::fs::metadata(&raw).unwrap().permissions();
        std::fs::set_permissions(&raw, std::fs::Permissions::from_mode(0o000)).unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        std::fs::set_permissions(&raw, mode).unwrap();
        let marked: i64 = lib
            .conn
            .query_row("SELECT camera_stars IS NOT NULL FROM files", [], |r| {
                r.get(0)
            })
            .unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let rating = lib.by_path(&raw).unwrap().unwrap().meta.rating;
        greycard_core::testing::remove_dir_retry(&dir);
        assert_eq!(
            (marked, rating),
            (0, 3),
            "left unread while the raw would not open, then its stars"
        );
    }

    /// Two copies of a frame its camera rated, each holding the
    /// camera's stars as read: one sets a rating and saves, then the
    /// other saves a label. The rating set stands, a rating of none as
    /// much as five, since the stars held were read and not set.
    #[test]
    fn a_rating_set_on_another_copy_beats_the_camera_s_stars_held() {
        use crate::fixture::{Rated, camera_packet, write_rated_dng};
        for given in [0u8, 5] {
            let dir = scratch(&format!("camera-stars-two-copies-{given}"));
            let three = camera_packet("3");
            let rated = Rated {
                packet: Some(&three),
                tag: None,
            };
            let raw = dir.join("frame.dng");
            write_rated_dng(&raw, BIG, &rated);
            let read = || {
                greycard_edit_io::on_disk::load_sidecar_said(
                    &raw,
                    Some(Placement::Beside),
                    &greycard_edit_io::on_disk::Fresh::default(),
                    greycard_edit_io::on_disk::frame_shape,
                    greycard_edit_io::on_disk::Lift::Read,
                )
                .0
            };
            let (mut here, mut there) = (read(), read());
            assert_eq!((here.meta.rating, there.meta.rating), (3, 3));
            there.meta.set_rating(given);
            let stamp = greycard_edit::sync::Stamp::now();
            there
                .save_checked_said(&raw, Placement::Beside, &stamp)
                .unwrap();
            here.meta.label = Label::Green;
            let stamp = greycard_edit::sync::Stamp::now();
            here.save_checked_said(&raw, Placement::Beside, &stamp)
                .unwrap();
            let back = Sidecar::load_as_file(&raw).unwrap().unwrap();
            assert_eq!(
                (back.meta.rating, back.meta.label),
                (given, Label::Green),
                "{given}"
            );
            greycard_core::testing::remove_dir_retry(&dir);
        }
    }

    /// As above, the two copies files that meet in a join once both are
    /// saved (an archive's copy and one here, each read back): the one
    /// that cleared the camera's stars saved first, the other a label
    /// later. The clear stands either way round, since the stars the
    /// other wrote were read, not set.
    #[test]
    fn a_clear_of_the_camera_s_stars_stands_in_a_join_of_saved_copies() {
        use crate::fixture::{Rated, camera_packet, write_rated_dng};
        let dir = scratch("camera-stars-two-files");
        let three = camera_packet("3");
        let rated = Rated {
            packet: Some(&three),
            tag: None,
        };
        let (a, b) = (dir.join("a"), dir.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let (raw_a, raw_b) = (a.join("frame.dng"), b.join("frame.dng"));
        write_rated_dng(&raw_a, BIG, &rated);
        write_rated_dng(&raw_b, BIG, &rated);
        let read = |raw: &Path| {
            greycard_edit_io::on_disk::load_sidecar_said(
                raw,
                Some(Placement::Beside),
                &greycard_edit_io::on_disk::Fresh::default(),
                greycard_edit_io::on_disk::frame_shape,
                greycard_edit_io::on_disk::Lift::Read,
            )
            .0
        };
        let (mut here, mut there) = (read(&raw_a), read(&raw_b));
        there.meta.set_rating(0);
        let at = |at: u64| greycard_edit::sync::Stamp {
            at,
            host: "h".into(),
        };
        there
            .save_checked_said(&raw_b, Placement::Beside, &at(1_000))
            .unwrap();
        here.meta.label = Label::Green;
        here.save_checked_said(&raw_a, Placement::Beside, &at(2_000))
            .unwrap();
        let ha = Sidecar::load_as_file(&raw_a).unwrap().unwrap();
        let hb = Sidecar::load_as_file(&raw_b).unwrap().unwrap();
        let joined = greycard_edit::sync::join(&ha, &hb);
        let back = greycard_edit::sync::join(&hb, &ha);
        greycard_core::testing::remove_dir_retry(&dir);
        assert_eq!(
            (joined.meta.rating, back.meta.rating, joined.meta.label),
            (0, 0, Label::Green)
        );
    }

    /// Raws whose cameras rated them, each with what its camera wrote
    /// and nothing beside it: a CR3's packet, a DNG's packet, a DNG's
    /// EXIF tag, and the packets that rate nothing (0, a reject's -1, a
    /// nine, one that will not parse) and a raw with none.
    fn camera_rated(dir: &Path) -> Vec<(PathBuf, u8)> {
        use crate::fixture::{Rated, camera_packet, write_cr3_head, write_rated_dng};
        let cr3 = dir.join("IMG_0001.CR3");
        write_cr3_head(&cr3, Some(&camera_packet("3")));
        let mut out = vec![(cr3, 3)];
        let unrated = dir.join("IMG_0002.CR3");
        write_cr3_head(&unrated, None);
        out.push((unrated, 0));
        let broken = b"<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF><xmp:Rating>3".to_vec();
        let packets = [
            ("three", Some(camera_packet("3")), None, 3),
            ("tagged", None, Some(4), 4),
            ("zero", Some(camera_packet("0")), Some(2), 0),
            ("reject", Some(camera_packet("-1")), None, 0),
            ("nine", Some(camera_packet("9")), None, 0),
            ("broken", Some(broken), None, 0),
            ("none", None, None, 0),
        ];
        for (name, packet, tag, stars) in packets {
            let raw = dir.join(format!("{name}.dng"));
            let rated = Rated {
                packet: packet.as_deref(),
                tag,
            };
            write_rated_dng(&raw, BIG, &rated);
            out.push((raw, stars));
        }
        out
    }

    /// A raw comes into the library with the stars its camera wrote into
    /// it, 1 to 5; 0, a reject, a rating past five, a packet that will
    /// not parse, and none at all come in unrated, and none of them
    /// panics. A read of its sidecar, as an open makes, says the same,
    /// and so does a pass over a share.
    #[test]
    fn a_raw_comes_in_with_the_stars_its_camera_gave_it() {
        let near = scratch("camera-stars");
        let far = scratch("camera-stars-far");
        let rated = camera_rated(&near);
        camera_rated(&far);
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&near, &mut quiet()).unwrap();
        let mut shared = over_network(&far, Duration::from_secs(20), 4);
        shared.index_folder(&far, &mut quiet()).unwrap();
        for (raw, stars) in &rated {
            let e = lib.by_path(raw).unwrap().unwrap();
            assert_eq!(e.meta.rating, *stars, "{}", raw.display());
            assert_eq!(e.meta.flag, Flag::None, "{}", raw.display());
            let there = far.join(raw.file_name().unwrap());
            let e = shared.by_path(&there).unwrap().unwrap();
            assert_eq!(e.meta.rating, *stars, "over a share: {}", raw.display());
            let (s, _) = greycard_edit_io::on_disk::load_sidecar_said(
                raw,
                Some(Placement::Beside),
                &greycard_edit_io::on_disk::Fresh::default(),
                greycard_edit_io::on_disk::frame_shape,
                greycard_edit_io::on_disk::Lift::Read,
            );
            assert_eq!(s.meta.rating, *stars, "an open's read: {}", raw.display());
            assert!(Sidecar::find(raw).is_none(), "nothing written");
        }
        // The next pass finds the frames as they were and reads no raw.
        let again = lib.index_folder(&near, &mut quiet()).unwrap();
        assert_eq!(again.unchanged, rated.len(), "{again:?}");
        greycard_core::testing::remove_dir_retry(&near);
        greycard_core::testing::remove_dir_retry(&far);
    }

    /// The order a rating is believed in: one given here first, then an
    /// XMP beside the raw, then the camera's. An XMP's rating, none
    /// included, is laid over the camera's; one that says nothing of the
    /// rating leaves the camera's; a `.gcd`'s stands over both.
    #[test]
    fn a_rating_here_or_beside_the_raw_is_believed_over_the_camera_s() {
        use crate::fixture::{Rated, camera_packet, write_rated_dng};
        let dir = scratch("camera-stars-order");
        let three = camera_packet("3");
        let rated = Rated {
            packet: Some(&three),
            tag: None,
        };
        let xmp = |rating: &str| {
            format!(
                r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/" {rating}xmp:Label="Red"/></rdf:RDF></x:xmpmeta>"#
            )
        };
        let frames = [
            ("one", Some(xmp(r#"xmp:Rating="1" "#)), None, 1),
            ("cleared", Some(xmp(r#"xmp:Rating="0" "#)), None, 0),
            ("silent", Some(xmp("")), None, 3),
            ("ours", None, Some(5), 5),
        ];
        for (name, beside, ours, _) in &frames {
            let raw = dir.join(format!("{name}.dng"));
            write_rated_dng(&raw, BIG, &rated);
            if let Some(text) = beside {
                std::fs::write(greycard_edit_io::xmp::short_path(&raw), text).unwrap();
            }
            if let Some(stars) = ours {
                let mut s = Sidecar::default();
                s.meta.set_rating(*stars);
                s.save(&raw).unwrap();
            }
        }
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        for (name, beside, _, stars) in &frames {
            let raw = dir.join(format!("{name}.dng"));
            let e = lib.by_path(&raw).unwrap().unwrap();
            assert_eq!(e.meta.rating, *stars, "{name}");
            if beside.is_some() {
                assert_eq!(e.meta.label, Label::Red, "{name}: the XMP's label");
            }
            let (s, _) = greycard_edit_io::on_disk::load_sidecar_said(
                &raw,
                Some(Placement::Beside),
                &greycard_edit_io::on_disk::Fresh::default(),
                greycard_edit_io::on_disk::frame_shape,
                greycard_edit_io::on_disk::Lift::Read,
            );
            assert_eq!(s.meta.rating, *stars, "an open's read: {name}");
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A frame its camera rated, set to no stars here, stays at none:
    /// on the next pass, after a move, and in a library built again,
    /// since its `.gcd` says what was set here. The stars an open took
    /// from the camera are what a save writes for a frame rated nothing
    /// else.
    #[test]
    fn a_frame_set_to_no_stars_here_never_takes_the_camera_s_back() {
        use crate::fixture::{Rated, camera_packet, write_rated_dng};
        let dir = scratch("camera-stars-cleared");
        let three = camera_packet("3");
        let rated = Rated {
            packet: Some(&three),
            tag: None,
        };
        let (cleared, kept) = (dir.join("cleared.dng"), dir.join("kept.dng"));
        for raw in [&cleared, &kept] {
            write_rated_dng(raw, BIG, &rated);
        }
        let db = dir.join("library.sqlite");
        let mut lib = Library::open(&db).unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(lib.by_path(&cleared).unwrap().unwrap().meta.rating, 3);
        // As the window saves a key pressed on each: no stars on one, a
        // label on the other.
        let stamp = greycard_edit::sync::Stamp::now();
        for (raw, clear) in [(&cleared, true), (&kept, false)] {
            let (mut s, _) = greycard_edit_io::on_disk::load_sidecar_said(
                raw,
                Some(Placement::Beside),
                &greycard_edit_io::on_disk::Fresh::default(),
                greycard_edit_io::on_disk::frame_shape,
                greycard_edit_io::on_disk::Lift::Read,
            );
            assert_eq!(s.meta.rating, 3);
            if clear {
                s.meta.set_rating(0);
            } else {
                s.meta.label = Label::Green;
            }
            s.save_checked_said(raw, Placement::Beside, &stamp).unwrap();
            lib.index_file(raw).unwrap();
        }
        let ratings = |lib: &Library, cleared: &Path, kept: &Path| {
            (
                lib.by_path(cleared).unwrap().unwrap().meta.rating,
                lib.by_path(kept).unwrap().unwrap().meta.rating,
            )
        };
        assert_eq!(ratings(&lib, &cleared, &kept), (0, 3));
        assert_eq!(
            Sidecar::load_as_file(&kept).unwrap().unwrap().meta.rating,
            3
        );
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(ratings(&lib, &cleared, &kept), (0, 3), "the next pass");
        // Both moved, with their `.gcd`s, into a folder of their own.
        let moved = dir.join("moved");
        std::fs::create_dir_all(&moved).unwrap();
        let to = |p: &Path| moved.join(p.file_name().unwrap());
        for raw in [&cleared, &kept] {
            std::fs::rename(raw, to(raw)).unwrap();
            let gcd = Sidecar::path_for(raw);
            std::fs::rename(&gcd, to(&gcd)).unwrap();
        }
        lib.index_tree(&dir, &mut quiet()).unwrap();
        let (cleared, kept) = (to(&cleared), to(&kept));
        assert_eq!(ratings(&lib, &cleared, &kept), (0, 3), "after a move");
        drop(lib);
        std::fs::remove_file(&db).unwrap();
        let mut built = Library::open(&db).unwrap();
        built.index_tree(&dir, &mut quiet()).unwrap();
        assert_eq!(ratings(&built, &cleared, &kept), (0, 3), "built again");
        drop(built);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The rows and the `.gcd`s a first pass over a share writes for
    /// raws with Lightroom's XMPs beside them, its takes made beside the
    /// reads ahead from what they read, are what a pass over a local
    /// disk writes taking them one at a time from the disk: every column
    /// but the paths and the `.gcd`'s time and hash, and every field of
    /// the `.gcd` but the time it was written.
    #[test]
    fn a_take_over_a_share_writes_what_a_local_take_does() {
        let _held = lens_name_held();
        let near = scratch("lightroom-near");
        let far = scratch("lightroom-far");
        let shoot = lightroom_shoot(&near, 6);
        lightroom_shoot(&far, 6);
        let mut local = Library::open_in_memory().unwrap();
        local.set_lightroom_takes(Some(Placement::Beside));
        let mut remote = taking_over_network(&far, Duration::from_secs(20), 2);
        let a = local.index_folder(&near, &mut quiet()).unwrap();
        let b = remote.index_folder(&far, &mut quiet()).unwrap();
        assert_eq!(format!("{a:?}"), format!("{b:?}"));
        let rows = |lib: &Library| {
            let skip = [
                "id",
                "path",
                "folder",
                "folder_text",
                "sidecar",
                "sidecar_hash",
                "sidecar_mtime",
            ];
            let mut stmt = lib
                .conn
                .prepare("SELECT * FROM files ORDER BY name")
                .unwrap();
            let names: Vec<String> = stmt.column_names().map(str::to_string).collect();
            stmt.query_map([], |r| {
                Ok(names
                    .iter()
                    .enumerate()
                    .filter(|(_, n)| !skip.contains(&n.as_str()))
                    .map(|(i, n)| (n.clone(), r.get::<_, rusqlite::types::Value>(i).unwrap()))
                    .collect::<Vec<_>>())
            })
            .unwrap()
            .map(|r| r.unwrap())
            .collect::<Vec<_>>()
        };
        let near_rows = rows(&local);
        assert_eq!(near_rows.len(), 6);
        assert_eq!(near_rows, rows(&remote));
        let keywords = |lib: &Library| {
            lib.conn
                .prepare(
                    "SELECT f.name, k.word FROM keywords k JOIN files f ON f.id = k.file \
                     ORDER BY 1, 2",
                )
                .unwrap()
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .unwrap()
                .map(|r| r.unwrap())
                .collect::<Vec<_>>()
        };
        // Each row's sidecar hash is its `.gcd`'s as it is on disk.
        for lib in [&local, &remote] {
            let mut stmt = lib
                .conn
                .prepare("SELECT path, sidecar_hash FROM files")
                .unwrap();
            let hashes = stmt
                .query_map([], |r| {
                    Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Option<String>>(1)?))
                })
                .unwrap()
                .map(|r| r.unwrap())
                .collect::<Vec<_>>();
            assert_eq!(hashes.len(), 6);
            for (path, hash) in hashes {
                let raw = path_from_bytes(&path);
                assert_eq!(
                    hash,
                    sidecar_of(&raw, true).now.map(|s| s.hash),
                    "{}",
                    raw.display()
                );
            }
        }
        assert_eq!(keywords(&local).len(), 6);
        assert_eq!(keywords(&local), keywords(&remote));
        let gcd = |raw: &Path| {
            let mut v: serde_json::Value =
                serde_json::from_slice(&std::fs::read(Sidecar::find(raw).unwrap()).unwrap())
                    .unwrap();
            unstamped(&mut v);
            v
        };
        for (raw, _) in &shoot {
            assert_eq!(gcd(raw), gcd(&far.join(raw.file_name().unwrap())));
        }
        greycard_core::testing::remove_dir_retry(&near);
        greycard_core::testing::remove_dir_retry(&far);
    }

    /// A `.gcd`'s JSON with the time it was written taken out.
    fn unstamped(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::Object(m) => {
                // `head_at` is the second the head was set: two takes may
                // straddle one. `meta_at` and `revisions` carry the
                // second too, and a revision's id made from it.
                m.retain(|k, _| {
                    !matches!(k.as_str(), "stamp" | "head_at" | "meta_at" | "revisions")
                });
                m.values_mut().for_each(unstamped);
            }
            serde_json::Value::Array(a) => a.iter_mut().for_each(unstamped),
            _ => {}
        }
    }

    /// A share whose every read takes a while: a first pass over raws
    /// with Lightroom's XMPs beside them waits on it for less than three
    /// reads a frame one after another, the reads of a frame made ahead
    /// a few frames at once and its take reading again from them. The
    /// take read the share a dozen times a frame, one frame after
    /// another, after the reads ahead (issue 231).
    #[test]
    fn a_first_pass_over_a_slow_share_does_not_wait_on_each_read_in_turn() {
        const FRAMES: u32 = 8;
        const READ: Duration = Duration::from_millis(200);
        let dir = scratch("lightroom-slow");
        let shoot = lightroom_shoot(&dir, FRAMES as usize);
        let mut lib = taking_over_network(&dir, Duration::from_secs(20), 4);
        greycard_core::kept::watch_reads_under(&dir, READ);
        let started = Instant::now();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        let took = started.elapsed();
        greycard_core::kept::unwatch_reads_under(&dir);
        eprintln!("{FRAMES} frames at {READ:?} a read: {took:?}");
        assert_eq!(report.added, FRAMES as usize, "{report:?}");
        for (raw, _) in &shoot {
            assert!(lib.by_path(raw).unwrap().unwrap().edited);
        }
        assert!(took < READ * FRAMES * 3, "{took:?}");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The takes out after one that stops the pass are let go as reads
    /// given up on: while one of them is still out the share is asked
    /// nothing new, though the take that stopped the pass is back, and
    /// once all are back the pass is taken up and finishes.
    #[test]
    fn takes_let_go_at_a_stop_hold_the_share_until_they_are_back() {
        use std::collections::HashMap;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
        let dir = scratch("lightroom-let-go");
        let shoot = lightroom_shoot(&dir, 6);
        let stops = canonical(&shoot[2].0).unwrap();
        let after = canonical(&shoot[3].0).unwrap();
        let mut lib = taking_over_network(&dir, Duration::from_secs(1), 3);
        // Each frame's first hold is its read ahead's, its second its
        // take's: the takes of the frame that stops the pass and of the
        // one after it sleep until woken, each on its own.
        let asleep = Arc::new([AtomicBool::new(true), AtomicBool::new(true)]);
        let back = Arc::new(AtomicBool::new(false));
        let asked = Arc::new(AtomicUsize::new(0));
        let holds = Arc::new(std::sync::Mutex::new(HashMap::<PathBuf, usize>::new()));
        let (a, b, k, h) = (asleep.clone(), back.clone(), asked.clone(), holds.clone());
        let _holding = hold(
            &dir,
            Arc::new(move |p: &Path| {
                k.fetch_add(1, SeqCst);
                let n = {
                    let mut h = h.lock().unwrap();
                    let n = h.entry(p.to_path_buf()).or_default();
                    *n += 1;
                    *n
                };
                let which = if p == stops {
                    0
                } else if p == after {
                    1
                } else {
                    return;
                };
                while n == 2 && a[which].load(SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                if which == 0 && n == 2 {
                    b.store(true, SeqCst);
                }
            }),
        );
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(
            report.unanswered.as_deref(),
            Some(shoot[2].0.as_path()),
            "{report:?}"
        );
        // The take that stopped the pass comes back; the one after it,
        // let go, is still out.
        asleep[0].store(false, SeqCst);
        let until = Instant::now() + Duration::from_secs(10);
        while !back.load(SeqCst) {
            assert!(Instant::now() < until, "the take came back");
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(500));
        assert!(crate::reads_out(&dir), "the take let go is counted out");
        let before = asked.load(SeqCst);
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert!(report.unanswered.is_some(), "{report:?}");
        assert_eq!(report.added, 0, "{report:?}");
        assert_eq!(asked.load(SeqCst), before, "nothing new asked");
        // Back: the pass finishes, each frame taken once.
        asleep[1].store(false, SeqCst);
        settled(&dir);
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert!(!report.stopped && report.errors.is_empty(), "{report:?}");
        for (raw, _) in &shoot {
            let e = lib.by_path(raw).unwrap().unwrap();
            assert_eq!((e.meta.rating, e.edited), (3, true), "{}", raw.display());
            let s = Sidecar::load_as_file(raw).unwrap().unwrap();
            assert_eq!(s.line.history.len(), 1, "taken once: {}", raw.display());
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A pass stopped by a take that did not answer says nothing of the
    /// files after it: a sidecar carried for a move past the stop is not
    /// counted, as the move is not recorded.
    #[test]
    fn a_stop_at_a_take_counts_no_carry_past_it() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        let root = scratch("lightroom-carry");
        let (old, shoot_dir) = (root.join("old"), root.join("shoot"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let shoot = lightroom_shoot(&shoot_dir, 4);
        // A frame indexed in another folder, then moved by hand in
        // among the raws, after the one whose take does not answer.
        let was = old.join("m.tif");
        write_frame(&was, &R5, 7);
        write_frame(&old.join("stays.tif"), &R6, 8);
        let mut s = Sidecar::default();
        s.meta.rating = 4;
        s.save(&was).unwrap();
        let mut lib = taking_over_network(&root, Duration::from_secs(1), 2);
        assert_eq!(lib.index_folder(&old, &mut quiet()).unwrap().added, 2);
        let moved = shoot_dir.join("IMG_0002m.tif");
        greycard_core::testing::rename_retry(&was, &moved);
        let stops = canonical(&shoot[2].0).unwrap();
        let asleep = Arc::new(AtomicBool::new(true));
        let holds = Arc::new(std::sync::Mutex::new(0));
        let (a, h) = (asleep.clone(), holds.clone());
        let _holding = hold(
            &root,
            Arc::new(move |p: &Path| {
                if p != stops {
                    return;
                }
                let take = {
                    let mut h = h.lock().unwrap();
                    *h += 1;
                    *h == 2
                };
                while take && a.load(SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }),
        );
        let report = lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        assert_eq!(
            report.unanswered.as_deref(),
            Some(shoot[2].0.as_path()),
            "{report:?}"
        );
        assert_eq!((report.moved, report.carried), (0, 0), "{report:?}");
        asleep.store(false, SeqCst);
        settled(&root);
        let report = lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        assert!(!report.stopped && report.errors.is_empty(), "{report:?}");
        assert_eq!(report.moved, 1, "{report:?}");
        assert_eq!(lib.by_path(&moved).unwrap().unwrap().meta.rating, 4);
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// A take over a share that does not answer stops the pass at its
    /// frame, as a read ahead does: the frames before it written and
    /// taken, its row and the rows after it not written, nothing missing
    /// and no error. Taken up once the share answers, the pass writes
    /// the rest, and no frame is taken twice.
    #[test]
    fn a_take_that_stalls_stops_the_pass_at_its_frame() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        let dir = scratch("lightroom-stall");
        let shoot = lightroom_shoot(&dir, 6);
        let asleep_at = canonical(&shoot[2].0).unwrap();
        let mut lib = taking_over_network(&dir, Duration::from_secs(1), 2);
        // The frame's first hold is its read ahead's, its second its
        // take's.
        let asleep = Arc::new(AtomicBool::new(true));
        let holds = Arc::new(std::sync::Mutex::new(0));
        let (a, n) = (asleep.clone(), holds.clone());
        let _holding = hold(
            &dir,
            Arc::new(move |p: &Path| {
                if p != asleep_at {
                    return;
                }
                let take = {
                    let mut n = n.lock().unwrap();
                    *n += 1;
                    *n == 2
                };
                while take && a.load(SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }),
        );
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(
            report.unanswered.as_deref(),
            Some(shoot[2].0.as_path()),
            "{report:?}"
        );
        assert!(report.stopped && report.errors.is_empty(), "{report:?}");
        assert_eq!((report.added, report.missing), (2, 0), "{report:?}");
        for (i, (raw, _)) in shoot.iter().enumerate() {
            let row = lib.by_path(raw).unwrap();
            assert_eq!(row.is_some(), i < 2, "{}", raw.display());
            if let Some(e) = row {
                assert!(e.edited, "{}", raw.display());
            }
        }
        asleep.store(false, SeqCst);
        settled(&dir);
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert!(!report.stopped && report.errors.is_empty(), "{report:?}");
        assert_eq!(report.added, 4, "{report:?}");
        for (raw, _) in &shoot {
            let e = lib.by_path(raw).unwrap().unwrap();
            assert_eq!((e.meta.rating, e.edited), (3, true), "{}", raw.display());
            let s = Sidecar::load_as_file(raw).unwrap().unwrap();
            assert_eq!(s.line.history.len(), 1, "taken once: {}", raw.display());
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The row takes an XMP beside the frame the way the editor takes
    /// it when it opens the frame: an XMP alone gives its rating and
    /// keywords; an XMP the `.gcd` has not taken from yet lays its
    /// fields over the `.gcd`'s meta, whatever the two files' times;
    /// one the `.gcd` has taken from already (its mark) says nothing
    /// more, so a rating cleared here is not undone by an older
    /// opinion; and a change to the XMP is a change to the row.
    #[test]
    fn a_row_takes_the_xmp_beside_the_frame_as_the_editor_does() {
        use greycard_edit_io::xmp;
        let dir = scratch("xmp");
        let only = dir.join("only.tif");
        let both = dir.join("both.tif");
        let taken = dir.join("taken.tif");
        let bare = dir.join("bare.tif");
        for (i, p) in [&only, &both, &taken, &bare].iter().enumerate() {
            write_frame(p, &R6, i as u16 + 1);
        }
        let three = Meta {
            rating: 3,
            keywords: vec!["Harbor".into()],
            ..Meta::default()
        };
        // Rated in another tool, never opened here.
        std::fs::write(xmp::short_path(&only), xmp::fresh(&three, None)).unwrap();
        // A `.gcd` with two stars and a label, and an XMP it has not
        // taken from: the XMP's rating and keywords over it, the label
        // kept (the XMP does not name one).
        let mut s = Sidecar::default();
        s.meta.rating = 2;
        s.meta.label = Label::Red;
        s.save(&both).unwrap();
        std::fs::write(xmp::short_path(&both), xmp::fresh(&three, None)).unwrap();
        // Taken from and then cleared here: the same XMP has nothing
        // new to say, however its time compares.
        let mut s = Sidecar::default();
        std::fs::write(xmp::short_path(&taken), xmp::fresh(&three, None)).unwrap();
        assert!(xmp::adopt(&taken, &mut s, || None).moved());
        s.meta.set_rating(0);
        s.save(&taken).unwrap();

        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let row = |lib: &Library, p: &Path| lib.by_path(p).unwrap().unwrap();
        let e = row(&lib, &only);
        assert_eq!((e.meta.rating, e.edited), (3, false));
        assert_eq!(e.meta.keywords, ["Harbor"]);
        assert!(e.sidecar.is_none(), "no .gcd; the XMP is what the row read");
        let e = row(&lib, &both);
        assert_eq!((e.meta.rating, e.meta.label), (3, Label::Red));
        assert_eq!(e.meta.keywords, ["Harbor"]);
        assert_eq!(row(&lib, &taken).meta.rating, 0, "already taken from");
        assert_eq!(row(&lib, &bare).meta.rating, 0);
        // The same, through the filter and the rows.
        assert_eq!(names(&lib, "rating>=3"), ["both.tif", "only.tif"]);
        let rows = lib
            .rows_under_canonical(std::slice::from_ref(&dir.to_path_buf()), crate::Order::NAME)
            .unwrap();
        assert_eq!(rows.len(), 4);

        // The other tool rates `only` five: the XMP changed, and the
        // next pass reads it again.
        let five = Meta {
            rating: 5,
            ..Meta::default()
        };
        std::fs::write(xmp::short_path(&only), xmp::fresh(&five, None)).unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(
            (report.meta_refreshed, report.unchanged),
            (1, 3),
            "{report:?}"
        );
        assert_eq!(row(&lib, &only).meta.rating, 5);
        // A `.gcd` appearing beside the XMP is a change too.
        let mut s = Sidecar::default();
        s.meta.rating = 1;
        s.save(&only).unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.meta_refreshed, 1, "{report:?}");
        // The `.gcd` has no mark, so the XMP is taken over it, as the
        // editor would take it on opening.
        assert_eq!(row(&lib, &only).meta.rating, 5);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Issue 229: a frame a build before the fix indexed beside another
    /// program's sidecar of its stem, its short XMP passed over, so the
    /// row's hash is the `.gcd`'s alone. The next pass finds the XMP, reads
    /// the row again with nothing done, and takes the XMP as the editor
    /// does one it never met: laid over the `.gcd`'s meta.
    #[test]
    fn a_frame_whose_short_xmp_an_earlier_build_passed_over_is_read_again() {
        use greycard_edit_io::xmp;
        let dir = scratch("issue-229");
        let frame = dir.join("a.tif");
        write_frame(&frame, &R6, 1);
        let mut s = Sidecar::default();
        s.meta.rating = 2;
        s.save(&frame).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let row = |lib: &Library, p: &Path| lib.by_path(p).unwrap().unwrap();
        assert_eq!(row(&lib, &frame).meta.rating, 2);
        // The row as such a build left it, then the fix: the XMP was
        // there all along, and is seen now.
        std::fs::write(dir.join("a.on1"), b"theirs").unwrap();
        let theirs = Meta {
            rating: 5,
            keywords: vec!["Harbor".into()],
            ..Meta::default()
        };
        std::fs::write(xmp::short_path(&frame), xmp::fresh(&theirs, None)).unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.meta_refreshed, 1, "{report:?}");
        let e = row(&lib, &frame);
        assert_eq!(
            (e.meta.rating, &e.meta.keywords[..]),
            (5, &["Harbor".to_string()][..])
        );
        // Reading wrote nothing.
        assert!(!xmp::long_path(&frame).exists());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// An XMP past the most read is passed over by the pass as an
    /// unreadable one is: the frame alone is as bare, the `.gcd`
    /// beside one is what the row reads. Sparse, so no 64 MB is
    /// written.
    #[test]
    fn a_row_passes_over_an_xmp_past_the_most_read() {
        use greycard_edit_io::xmp;
        let dir = scratch("xmp-most");
        let alone = dir.join("alone.tif");
        let rated = dir.join("rated.tif");
        for (i, p) in [&alone, &rated].iter().enumerate() {
            write_frame(p, &R6, i as u16 + 1);
            let file = std::fs::File::create(xmp::short_path(p)).unwrap();
            file.set_len(xmp::BESIDE_MOST as u64 + 1).unwrap();
        }
        let mut s = Sidecar::default();
        s.meta.rating = 2;
        s.save(&rated).unwrap();
        assert!(sidecar_of(&alone, true).now.is_none());
        let now = sidecar_of(&rated, true).now.expect("the .gcd");
        assert!(now.json.is_some());

        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let row = |p: &Path| lib.by_path(p).unwrap().unwrap();
        assert_eq!(row(&alone).meta.rating, 0);
        assert_eq!(row(&rated).meta.rating, 2);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Pipes in the places of a frame's `.gcd` and XMP: the pass goes by
    /// them at once, says the `.gcd` was not looked at, as for any that
    /// will not read, and reads the frame beside them. On a thread of its
    /// own, so a pass that waits fails the test.
    #[cfg(unix)]
    #[test]
    fn a_pass_waits_on_no_pipe_in_a_sidecars_place() {
        use greycard_edit_io::xmp;
        let dir = scratch("sidecar-pipe");
        let (piped, rated) = (dir.join("piped.tif"), dir.join("rated.tif"));
        for (i, p) in [&piped, &rated].iter().enumerate() {
            write_frame(p, &R6, i as u16 + 1);
        }
        let gcd = Sidecar::path_for(&piped);
        for path in [&gcd, &xmp::short_path(&piped), &xmp::short_path(&rated)] {
            let made = std::process::Command::new("mkfifo").arg(path).status();
            assert!(made.expect("mkfifo runs").success());
        }
        let mut s = Sidecar::default();
        s.meta.rating = 2;
        s.save(&rated).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let (d, g) = (dir.to_path_buf(), gcd.clone());
        std::thread::spawn(move || {
            let read = sidecar_of(&d.join("piped.tif"), true);
            assert!(read.now.is_none() && read.unlooked.is_some());
            assert_eq!(read_meta(&g), Meta::default());
            assert!(copy_new(&g, &d.join("copy.gcd"), |_, _| Ok(())).is_err());
            let mut lib = Library::open_in_memory().unwrap();
            lib.index_folder(&d, &mut quiet()).unwrap();
            let rating = |n: &str| lib.by_path(&d.join(n)).unwrap().unwrap().meta.rating;
            tx.send((rating("piped.tif"), rating("rated.tif"))).unwrap();
        });
        let ratings = rx
            .recv_timeout(Duration::from_secs(30))
            .expect("the pass goes by the pipes");
        assert_eq!(ratings, (0, 2));
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A culling tool's `IMG.xmp` beside a raw and its JPEG rates the
    /// raw's row, and the JPEG's row reads nothing of it.
    #[test]
    fn a_culling_tools_shared_xmp_rates_the_raw_and_not_its_jpeg() {
        use greycard_edit_io::xmp;
        let dir = scratch("culled");
        let raw = dir.join("IMG_0001.CR3");
        std::fs::write(&raw, b"not a raw").unwrap();
        let jpeg = dir.join("IMG_0001.JPG");
        image::RgbImage::from_pixel(4, 3, image::Rgb([90, 120, 150]))
            .save(&jpeg)
            .unwrap();
        let packet = |rating: i32| {
            format!(
                r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF
                xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description
                rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/"
                xmp:Rating="{rating}" xmp:Label="Red"/></rdf:RDF></x:xmpmeta>"#
            )
        };
        std::fs::write(xmp::short_path(&raw), packet(4)).unwrap();

        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let row = |lib: &Library, p: &Path| lib.by_path(p).unwrap().unwrap();
        let e = row(&lib, &raw);
        assert_eq!((e.meta.rating, e.meta.label), (4, Label::Red));
        let e = row(&lib, &jpeg);
        assert_eq!((e.meta.rating, e.meta.label), (0, Label::None));

        // Rated again there: the next pass sees it.
        std::fs::write(xmp::short_path(&raw), packet(5)).unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.meta_refreshed, 1, "{report:?}");
        assert_eq!(row(&lib, &raw).meta.rating, 5);
        assert_eq!(row(&lib, &jpeg).meta.rating, 0);
        // Reading wrote nothing into the folder.
        assert!(Sidecar::find(&raw).is_none());
        assert!(!xmp::long_path(&raw).exists());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A copy of a frame under another root is found by its hash there,
    /// whatever its path, the missing left out; and the whole file's
    /// hash a backup took is kept on the row until the file changes.
    #[test]
    fn a_copy_is_found_by_hash_under_a_root_and_keeps_its_whole_hash() {
        let dir = scratch("by-hash-under");
        let (local, nas) = (dir.join("local"), dir.join("nas"));
        std::fs::create_dir_all(local.join("shoot")).unwrap();
        std::fs::create_dir_all(nas.join("elsewhere").join("deeper")).unwrap();
        let (r5, r6, a7) = shoot(&local.join("shoot"));
        let copy = nas.join("elsewhere").join("deeper").join("renamed.tif");
        std::fs::copy(&r5, &copy).unwrap();
        // A neighbor, so the folder is not left empty when the copy goes.
        std::fs::copy(&r6, nas.join("elsewhere").join("deeper").join("r6.tif")).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_tree(&local, &mut quiet()).unwrap();
        lib.index_tree(&nas, &mut quiet()).unwrap();
        let hash = lib.by_path(&r5).unwrap().unwrap().hash;
        let under: Vec<PathBuf> = lib
            .by_hash_under(&hash, std::slice::from_ref(&nas))
            .unwrap()
            .into_iter()
            .map(|e| e.path)
            .collect();
        assert_eq!(under, std::slice::from_ref(&copy));
        assert_eq!(
            lib.by_hash_under(&hash, std::slice::from_ref(&local))
                .unwrap()
                .len(),
            1
        );
        assert!(lib.by_hash_under(&hash, &[]).unwrap().is_empty());
        let a7_hash = lib.by_path(&a7).unwrap().unwrap().hash;
        assert!(
            lib.by_hash_under(&a7_hash, std::slice::from_ref(&nas))
                .unwrap()
                .is_empty()
        );
        // Gone from the archive: missing, and not found there.
        std::fs::remove_file(&copy).unwrap();
        lib.index_tree(&nas, &mut quiet()).unwrap();
        assert!(
            lib.by_hash_under(&hash, std::slice::from_ref(&nas))
                .unwrap()
                .is_empty()
        );

        // The whole hash: kept only at the size it was taken at, and
        // gone when the file changes.
        let size = std::fs::metadata(&r5).unwrap().len();
        assert_eq!(lib.whole_hash(&r5).unwrap(), None);
        assert!(!lib.set_whole_hash(&r5, size + 1, "x").unwrap());
        assert!(lib.set_whole_hash(&r5, size, "abc").unwrap());
        assert_eq!(lib.whole_hash(&r5).unwrap().as_deref(), Some("abc"));
        lib.index_tree(&local, &mut quiet()).unwrap();
        assert_eq!(
            lib.whole_hash(&r5).unwrap().as_deref(),
            Some("abc"),
            "an unchanged file keeps it"
        );
        let mut bytes = std::fs::read(&r5).unwrap();
        bytes.extend_from_slice(b"more");
        std::fs::write(&r5, &bytes).unwrap();
        lib.index_tree(&local, &mut quiet()).unwrap();
        assert_eq!(lib.whole_hash(&r5).unwrap(), None);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A schema 5 library gains the two sync tables empty, in place,
    /// and its rows are kept.
    #[test]
    fn a_schema_5_library_gains_the_sync_tables() {
        let dir = scratch("schema5");
        let (_, _, _) = shoot(&dir);
        let db = dir.join("library.sqlite");
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&dir, &mut quiet()).unwrap();
            lib.conn_mut()
                .execute_batch(
                    "DROP TABLE pending; DROP TABLE archive_writes;
                     ALTER TABLE files DROP COLUMN exported; ALTER TABLE files DROP COLUMN develop_key;
                     ALTER TABLE files DROP COLUMN mosaic; DROP INDEX files_taken_at; ALTER TABLE files DROP COLUMN taken_at; ALTER TABLE files DROP COLUMN shift; ALTER TABLE files DROP COLUMN focus; PRAGMA user_version = 5;",
                )
                .unwrap();
        }
        let mut lib = Library::open(&db).unwrap();
        let version: i32 = lib
            .conn_mut()
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, crate::SCHEMA_VERSION);
        assert!(lib.pending_all().unwrap().is_empty());
        assert_eq!(lib.archive_write("abc", &dir, &dir).unwrap(), None);
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        // Schema 8 asks the two sidecars again for the exports in them;
        // the file with none is not read.
        assert_eq!(
            (report.meta_refreshed, report.unchanged),
            (2, 1),
            "{report:?}"
        );
        // Windows holds the file while the library is open.
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A schema 6 library's rows with a maker's tags are marked to be
    /// read again: the reader learned three makers and changed which
    /// frames group. A row whose tags gave no maker is left as it was.
    #[test]
    fn a_schema_6_library_reads_the_makers_tags_again() {
        let dir = scratch("schema6");
        let (r5, r6, _) = shoot(&dir);
        let db = dir.join("library.sqlite");
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&dir, &mut quiet()).unwrap();
            lib.conn_mut()
                .execute(
                    "UPDATE files SET maker = 'Nikon' WHERE path = ?",
                    params![path_bytes(&r5)],
                )
                .unwrap();
            lib.conn_mut()
                .execute(
                    "UPDATE files SET maker = 'Canon' WHERE path = ?",
                    params![path_bytes(&r6)],
                )
                .unwrap();
            lib.conn_mut()
                .execute_batch("ALTER TABLE files DROP COLUMN exported; ALTER TABLE files DROP COLUMN develop_key; ALTER TABLE files DROP COLUMN mosaic; DROP INDEX files_taken_at; ALTER TABLE files DROP COLUMN taken_at; ALTER TABLE files DROP COLUMN shift; ALTER TABLE files DROP COLUMN focus; PRAGMA user_version = 6;")
                .unwrap();
        }
        let mut lib = Library::open(&db).unwrap();
        let version: i32 = lib
            .conn_mut()
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, crate::SCHEMA_VERSION);
        let unread: Vec<(String, i64)> = lib
            .conn_mut()
            .prepare("SELECT name, style_read FROM files ORDER BY name")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        let name = |p: &Path| p.file_name().unwrap().to_string_lossy().into_owned();
        for (row, read) in &unread {
            assert_eq!(*read == 0, *row == name(&r5) || *row == name(&r6), "{row}");
        }
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.styled, 2, "{report:?}");
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// What we last wrote to an archive copy, and the writes that
    /// wait: keyed by the frame's hash and the archive, a frame once
    /// each, the archive's path as the index keeps roots.
    #[test]
    fn archive_writes_and_pending_are_kept_per_frame_archive_and_copy() {
        let dir = scratch("sync-tables");
        let archive = dir.join("nas");
        let other = dir.join("disk");
        std::fs::create_dir_all(&archive).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let frame = dir.join("IMG_0001.CR3");
        std::fs::write(&frame, b"raw").unwrap();
        let copy = archive.join("shoot").join("IMG_0001.CR3");
        let selects = archive.join("selects").join("IMG_0001.CR3");
        let mut lib = Library::open_in_memory().unwrap();
        assert_eq!(lib.archive_write("h1", &archive, &copy).unwrap(), None);
        lib.record_archive_write(
            "h1",
            &archive,
            &copy,
            &ArchiveWrite {
                path: copy.with_extension("CR3.gcd"),
                revision: "r1".into(),
                size: 10,
                mtime: 100,
                written: 0,
            },
        )
        .unwrap();
        let w = lib.archive_write("h1", &archive, &copy).unwrap().unwrap();
        assert_eq!((w.revision.as_str(), w.size, w.mtime), ("r1", 10, 100));
        assert_eq!(w.path, copy.with_extension("CR3.gcd"));
        assert!(w.written > 0);
        // Written again: one row, the latest. Another copy of the same
        // hash on the same archive is its own row.
        lib.record_archive_write(
            "h1",
            &archive,
            &copy,
            &ArchiveWrite {
                path: copy.with_extension("CR3.gcd"),
                revision: "r2".into(),
                size: 12,
                mtime: 200,
                written: 0,
            },
        )
        .unwrap();
        lib.record_archive_write(
            "h1",
            &archive,
            &selects,
            &ArchiveWrite {
                path: selects.with_extension("CR3.gcd"),
                revision: "r9".into(),
                size: 1,
                mtime: 1,
                written: 0,
            },
        )
        .unwrap();
        let w = lib.archive_write("h1", &archive, &copy).unwrap().unwrap();
        assert_eq!((w.revision.as_str(), w.size, w.mtime), ("r2", 12, 200));
        assert_eq!(
            lib.archive_write("h1", &archive, &selects)
                .unwrap()
                .unwrap()
                .revision,
            "r9"
        );
        assert_eq!(lib.archive_write("h1", &other, &copy).unwrap(), None);

        assert!(!lib.is_pending("h1").unwrap());
        lib.add_pending("h1", &archive, &copy, &frame, "offline")
            .unwrap();
        lib.add_pending("h2", &archive, &copy, &frame, "offline")
            .unwrap();
        lib.add_pending("h1", &other, &copy, &frame, "quiet")
            .unwrap();
        lib.add_pending("h1", &archive, Path::new(""), &frame, "two copies")
            .unwrap();
        assert!(lib.is_pending("h1").unwrap());
        let for_archive = lib.pending_for(&archive).unwrap();
        assert_eq!(for_archive.len(), 3);
        let first = for_archive
            .iter()
            .find(|p| p.hash == "h1" && p.copy == copy)
            .unwrap();
        assert_eq!(first.archive, crate::canonical(&archive).unwrap());
        assert_eq!(first.frame, crate::canonical(&frame).unwrap());
        assert_eq!((first.tries, first.reason.as_str()), (1, "offline"));
        let since = first.since;
        assert!(
            for_archive
                .iter()
                .any(|p| p.copy.as_os_str().is_empty() && p.reason == "two copies")
        );
        // Queued again: the same row, one more try, the new reason.
        lib.add_pending("h1", &archive, &copy, &frame, "diverged")
            .unwrap();
        let again = lib.pending_for(&archive).unwrap();
        let row = again
            .iter()
            .find(|p| p.hash == "h1" && p.copy == copy)
            .unwrap();
        assert_eq!((row.tries, row.reason.as_str()), (2, "diverged"));
        assert_eq!(row.since, since);
        lib.note_pending("h1", &archive, &copy, &frame, "unreadable")
            .unwrap();
        let row = lib
            .pending_for(&archive)
            .unwrap()
            .into_iter()
            .find(|p| p.hash == "h1" && p.copy == copy)
            .unwrap();
        assert_eq!((row.tries, row.reason.as_str()), (2, "unreadable"));
        let moved = dir.join("IMG_0002.CR3");
        std::fs::write(&moved, b"raw").unwrap();
        lib.move_pending("h1", &archive, &copy, &frame, &moved)
            .unwrap();
        let row = lib
            .pending_for(&archive)
            .unwrap()
            .into_iter()
            .find(|p| p.hash == "h1" && p.copy == copy)
            .unwrap();
        assert_eq!(row.frame, crate::canonical(&moved).unwrap());
        // A second frame of the same hash waits on a row of its own,
        // its copy unknown too; the first's rows are not touched.
        let twin = dir.join("selects").join("IMG_0001.CR3");
        std::fs::create_dir_all(twin.parent().unwrap()).unwrap();
        std::fs::write(&twin, b"raw").unwrap();
        lib.add_pending("h1", &archive, Path::new(""), &twin, "two copies")
            .unwrap();
        let mut counts = lib.pending_counts().unwrap();
        counts.sort();
        let mut expect = vec![
            PendingCount {
                archive: crate::canonical(&other).unwrap(),
                total: 1,
                unknown: 0,
            },
            PendingCount {
                archive: crate::canonical(&archive).unwrap(),
                total: 4,
                unknown: 2,
            },
        ];
        expect.sort();
        assert_eq!(counts, expect);
        assert_eq!(lib.pending_all().unwrap().len(), 5);
        assert!(lib.clear_pending("h1", &archive, &copy, &moved).unwrap());
        assert!(!lib.clear_pending("h1", &archive, &copy, &moved).unwrap());
        assert!(lib.is_pending("h1").unwrap(), "still pending elsewhere");
        assert!(lib.clear_pending("h1", &other, &copy, &frame).unwrap());
        assert!(
            lib.clear_pending("h1", &archive, Path::new(""), &frame)
                .unwrap()
        );
        assert!(lib.is_pending("h1").unwrap(), "the twin's row is its own");
        assert!(
            lib.clear_pending("h1", &archive, Path::new(""), &twin)
                .unwrap()
        );
        assert!(!lib.is_pending("h1").unwrap());
        assert_eq!(lib.pending_for(&archive).unwrap().len(), 1);
        // Moved onto a frame that waits already: one row, not two.
        lib.add_pending("h2", &archive, &copy, &moved, "offline")
            .unwrap();
        lib.move_pending("h2", &archive, &copy, &frame, &moved)
            .unwrap();
        assert_eq!(lib.pending_for(&archive).unwrap().len(), 1);
        // The frame deleted by the editor: its rows go with its row.
        lib.add_pending("h2", &other, &copy, &moved, "offline")
            .unwrap();
        lib.forget(std::slice::from_ref(&moved)).unwrap();
        assert!(!lib.is_pending("h2").unwrap());
        // A root taken out of the library: the rows of frames under
        // it, and the rows owed to it as an archive, go; the rest stay.
        let kept = dir.join("kept").join("IMG_0003.CR3");
        std::fs::create_dir_all(kept.parent().unwrap()).unwrap();
        std::fs::write(&kept, b"raw").unwrap();
        lib.add_pending("h3", &archive, &copy, &frame, "offline")
            .unwrap();
        lib.add_pending("h4", &other, &copy, &kept, "offline")
            .unwrap();
        lib.add_pending("h5", &archive, &copy, &kept, "offline")
            .unwrap();
        assert_eq!(lib.clear_pending_under(&archive).unwrap(), 2, "h3 and h5");
        assert_eq!(
            lib.clear_pending_under(dir.join("kept").as_path()).unwrap(),
            1,
            "h4"
        );
        assert!(!lib.is_pending("h3").unwrap() && !lib.is_pending("h5").unwrap());
        assert!(!lib.is_pending("h4").unwrap());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// `open_current` opens a library at this build's schema for
    /// writing and refuses anything else without a byte changed: an
    /// older library (the window's to bring up), one that is not
    /// there (nothing made), a file that is not a library.
    #[test]
    fn open_current_refuses_an_older_library_untouched_and_makes_nothing() {
        let dir = scratch("open-current");
        let db = dir.join("library.sqlite");
        let wait = std::time::Duration::from_millis(50);
        // Not there: nothing made.
        assert!(Library::open_current(&db, wait).is_err());
        assert!(!db.exists());
        // At schema 5: refused, and the file is as it was.
        {
            let conn = rusqlite::Connection::open(&db).unwrap();
            conn.execute_batch(crate::SCHEMA).unwrap();
            conn.execute_batch("ALTER TABLE files DROP COLUMN exported; ALTER TABLE files DROP COLUMN develop_key;")
                .unwrap();
            conn.pragma_update(None, "application_id", crate::APPLICATION_ID)
                .unwrap();
            conn.execute_batch(
                "ALTER TABLE files DROP COLUMN mosaic; DROP INDEX files_taken_at;
                 ALTER TABLE files DROP COLUMN taken_at; ALTER TABLE files DROP COLUMN shift; ALTER TABLE files DROP COLUMN focus;",
            )
            .unwrap();
            conn.pragma_update(None, "user_version", 5).unwrap();
        }
        let before = std::fs::read(&db).unwrap();
        assert!(matches!(
            Library::open_current(&db, wait),
            Err(crate::Error::NeedsRebuild(_))
        ));
        assert_eq!(std::fs::read(&db).unwrap(), before, "not a byte changed");
        let version: i32 = rusqlite::Connection::open(&db)
            .unwrap()
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(version, 5);
        // Brought up by the editor's open: then it opens, and writes.
        drop(Library::open(&db).unwrap());
        let mut lib = Library::open_current(&db, wait).unwrap();
        let frame = dir.join("IMG_0001.CR3");
        std::fs::write(&frame, b"raw").unwrap();
        lib.add_pending("h1", &dir, Path::new(""), &frame, "x")
            .unwrap();
        assert!(lib.is_pending("h1").unwrap());
        // Not a library at all.
        let other = dir.join("other.sqlite");
        rusqlite::Connection::open(&other)
            .unwrap()
            .execute_batch("CREATE TABLE t (x)")
            .unwrap();
        assert!(matches!(
            Library::open_current(&other, wait),
            Err(crate::Error::NotALibrary(_))
        ));
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A schema 4 library is brought up in place with the whole hash's
    /// column, every row without one.
    #[test]
    fn a_schema_4_library_gains_the_whole_hash_column() {
        let dir = scratch("migrate-4");
        let db = dir.join("library.sqlite");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let (r5, _, _) = shoot(&shoot_dir);
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
            lib.conn_mut()
                .execute_batch(
                    "ALTER TABLE files DROP COLUMN whole_hash;
                     ALTER TABLE files DROP COLUMN exported; ALTER TABLE files DROP COLUMN develop_key;
                     ALTER TABLE files DROP COLUMN mosaic; DROP INDEX files_taken_at; ALTER TABLE files DROP COLUMN taken_at; ALTER TABLE files DROP COLUMN shift; ALTER TABLE files DROP COLUMN focus; PRAGMA user_version = 4;",
                )
                .unwrap();
        }
        let mut lib = Library::open(&db).unwrap();
        let version: i32 = lib
            .conn_mut()
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, crate::SCHEMA_VERSION);
        assert_eq!(lib.len().unwrap(), 3);
        assert_eq!(lib.whole_hash(&r5).unwrap(), None);
        let report = lib.index_folder(&shoot_dir, &mut quiet()).unwrap();
        // Only the sidecars are asked again, for schema 8's exports.
        assert_eq!(
            (report.meta_refreshed, report.unchanged),
            (2, 1),
            "{report:?}"
        );
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A copy whose reading falls back to the whole file (a raw whose
    /// pieces will not read, a TIFF whose directory will not) reads
    /// it a quarter megabyte at a time under a beat, so a job indexing
    /// a copy it landed on a slow share says it is moving; the plain
    /// index_file is as it was.
    #[test]
    fn a_whole_read_under_a_beat_beats_as_it_reads() {
        let dir = scratch("beating-index");
        let n = 3 << 20;
        let mut tiff = b"II*\0\x08\0\0\0".to_vec();
        tiff.resize(n, 0x5a);
        for (name, bytes) in [("IMG_0001.CR3", vec![0x5a; n]), ("scan.tif", tiff)] {
            let junk = dir.join(name);
            std::fs::write(&junk, bytes).unwrap();
            let mut lib = Library::open_in_memory().unwrap();
            let beats = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let counted = beats.clone();
            let _ = lib.index_file_beating(
                &junk,
                std::sync::Arc::new(move || {
                    counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }),
            );
            let beaten = beats.load(std::sync::atomic::Ordering::Relaxed);
            assert!(beaten >= n / (256 << 10), "{name}: {beaten} beats");
            // Set for that call alone.
            let _ = lib.index_file(&junk);
            assert_eq!(beats.load(std::sync::atomic::Ordering::Relaxed), beaten);
            drop(lib);
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The words Lightroom saves into a picture's packet: a title, a
    /// caption, two keywords, four stars, and a green label.
    fn their_words() -> Vec<u8> {
        crate::fixture::words_packet("Dusk", "From the quay", &["sea", "rocks"], 4, "Green")
    }

    /// The row of `path`, as a listing reads it.
    fn row_of(lib: &Library, path: &Path) -> crate::RowMeta {
        lib.rows_of_with(&[path.to_path_buf()], &mut |p| p.to_path_buf())
            .unwrap()[0]
            .clone()
            .unwrap()
    }

    /// A JPEG with Lightroom's words in its packet and nothing beside it
    /// is indexed with them: its keywords searched and counted, its
    /// stars and label, and the title and caption kept for a load. One
    /// with an XMP beside it takes the XMP's words alone, the packet's
    /// keywords and label left out; one with a `.gcd` takes the `.gcd`'s.
    #[test]
    fn a_jpeg_s_own_words_reach_its_row_and_a_sidecar_beside_wins() {
        use crate::fixture::write_jpeg_with_packet;
        let dir = scratch("words-inside");
        let packet = their_words();
        let (bare, beside, ours) = (dir.join("a.jpg"), dir.join("b.jpg"), dir.join("c.jpg"));
        for p in [&bare, &beside, &ours] {
            write_jpeg_with_packet(p, Some(&packet));
        }
        std::fs::write(
            greycard_edit_io::xmp::short_path(&beside),
            crate::fixture::words_packet("", "", &["harbor"], 0, ""),
        )
        .unwrap();
        let mut gcd = Sidecar::default();
        gcd.meta.set_keywords(vec!["ours".into()]);
        gcd.save(&ours).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let (a, b, c) = (
            row_of(&lib, &bare),
            row_of(&lib, &beside),
            row_of(&lib, &ours),
        );
        let counts = lib.keyword_counts().unwrap();
        greycard_core::testing::remove_dir_retry(&dir);

        assert_eq!(a.meta.keywords, ["sea", "rocks"]);
        assert_eq!((a.meta.rating, a.meta.label), (4, Label::Green));
        let words = a.camera_words.expect("read");
        assert_eq!(
            (words.title.as_str(), words.caption.as_str()),
            ("Dusk", "From the quay")
        );
        assert_eq!(a.camera_stars, Some(4));
        assert_eq!(b.meta.keywords, ["harbor"], "the XMP beside wins");
        assert_eq!(b.meta.label, Label::None);
        assert_eq!(c.meta.keywords, ["ours"], "the .gcd's");
        let count = |w: &str| counts.iter().find(|(k, _)| k == w).map(|(_, n)| *n);
        assert_eq!(
            (count("sea"), count("harbor"), count("ours")),
            (Some(1), Some(1), Some(1))
        );
    }

    /// A keyword taken off a frame whose words came from inside its
    /// file stays off: the window's load lays the packet's words, the
    /// change is saved to the frame's first `.gcd`, and every pass and
    /// load after takes the `.gcd`'s, the packet unread for words.
    #[test]
    fn a_keyword_taken_off_a_frame_s_own_words_stays_off() {
        use greycard_edit::meta::Change;
        use greycard_edit_io::on_disk::{Lift, frame_shape, load_sidecar_said};
        let dir = scratch("words-inside-edited");
        let jpeg = dir.join("a.jpg");
        crate::fixture::write_jpeg_with_packet(&jpeg, Some(&their_words()));
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(row_of(&lib, &jpeg).meta.keywords, ["sea", "rocks"]);
        let load = || {
            let beside = Some(greycard_edit::Placement::Beside);
            load_sidecar_said(&jpeg, beside, &Default::default(), frame_shape, Lift::Read).0
        };
        let opened = load();
        assert_eq!(opened.meta.title, "Dusk", "the open shows the title");
        assert_eq!(opened.meta.caption, "From the quay");
        let mut all = [opened];
        greycard_edit::meta_into(&mut all, &[0], Change::RemoveKeyword("sea".into()));
        let [mut edited] = all;
        edited.save(&jpeg).unwrap();
        for _ in 0..2 {
            lib.index_folder(&dir, &mut quiet()).unwrap();
            assert_eq!(row_of(&lib, &jpeg).meta.keywords, ["rocks"]);
        }
        let again = load();
        greycard_core::testing::remove_dir_retry(&dir);
        assert_eq!(again.meta.keywords, ["rocks"], "the edit stands");
        assert_eq!(again.meta.title, "Dusk", "the rest kept in the .gcd");
    }

    /// A library from before the words inside a file (schema 28) brings
    /// them into its rows on the next pass over the unchanged folder,
    /// with no rehash: one head read for the JPEG with nothing beside
    /// it, none for a raw that is not a DNG (the step marks it read), and
    /// none on the pass after.
    #[test]
    fn a_library_from_before_the_words_inside_gains_them_once() {
        use greycard_core::kept::{reads_of, unwatch_reads_under, watch_reads_under};
        let dir = scratch("words-inside-migrate");
        let db = dir.join("library.sqlite");
        let shoot = dir.join("shoot");
        let jpeg = shoot.join("a.jpg");
        crate::fixture::write_jpeg_with_packet(&jpeg, Some(&their_words()));
        let cr3 = shoot.join("IMG_0001.CR3");
        crate::fixture::write_cr3_head(&cr3, Some(&crate::fixture::camera_packet("3")));
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot, &mut quiet()).unwrap();
            assert_eq!(row_of(&lib, &jpeg).meta.keywords, ["sea", "rocks"]);
            // As the build before left them.
            lib.conn
                .execute_batch(
                    "UPDATE files SET keywords = '[]', label = 'none', camera_words = NULL; \
                     DELETE FROM keywords; PRAGMA user_version = 28;",
                )
                .unwrap();
        }
        let mut lib = Library::open(&db).unwrap();
        let marked: Option<String> = lib
            .conn
            .query_row(
                "SELECT camera_words FROM files WHERE name = 'IMG_0001.CR3'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(marked.as_deref(), Some("{}"), "a CR3 read for none");
        assert!(row_of(&lib, &jpeg).meta.keywords.is_empty());
        watch_reads_under(&shoot, Duration::ZERO);
        lib.index_folder(&shoot, &mut quiet()).unwrap();
        let first = (reads_of(&jpeg), reads_of(&cr3));
        lib.index_folder(&shoot, &mut quiet()).unwrap();
        let again = (reads_of(&jpeg), reads_of(&cr3));
        unwatch_reads_under(&shoot);
        let row = row_of(&lib, &jpeg);
        let counts = lib.keyword_counts().unwrap();
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
        assert_eq!(row.meta.keywords, ["sea", "rocks"]);
        assert_eq!(row.meta.label, Label::Green);
        assert!(counts.iter().any(|(k, n)| k == "sea" && *n == 1));
        assert_eq!(first, (1, 0), "one head read, for the JPEG");
        assert_eq!(again, first, "read once");
    }

    /// A JPEG another program rewrote with new words in its packet, and
    /// nothing beside it, is indexed with the new words: its meta is the
    /// file's own.
    #[test]
    fn a_jpeg_rewritten_with_new_words_takes_them() {
        let dir = scratch("words-inside-rewritten");
        let jpeg = dir.join("a.jpg");
        crate::fixture::write_jpeg_with_packet(&jpeg, Some(&their_words()));
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let later = crate::fixture::words_packet("", "", &["tide"], 2, "");
        crate::fixture::write_jpeg_with_packet(&jpeg, Some(&later));
        std::fs::File::options()
            .write(true)
            .open(&jpeg)
            .unwrap()
            .set_modified(SystemTime::now() + Duration::from_secs(5))
            .unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let row = row_of(&lib, &jpeg);
        greycard_core::testing::remove_dir_retry(&dir);
        assert_eq!(row.meta.keywords, ["tide"]);
        assert_eq!((row.meta.rating, row.meta.label), (2, Label::None));
    }

    /// The bytes and the mtime of `frame`'s `.gcd`.
    fn gcd_on_disk(frame: &Path) -> (Vec<u8>, SystemTime) {
        let path = Sidecar::find(frame).expect("a .gcd");
        let m = std::fs::metadata(&path).unwrap();
        (std::fs::read(&path).unwrap(), m.modified().unwrap())
    }

    /// A JPEG rated in greycard, its `.gcd` saying nothing of its words,
    /// with Lightroom's words in its packet and no XMP beside it: the
    /// row and a load show the packet's keywords, title, and label under
    /// the `.gcd`'s own rating, and neither writes the `.gcd`.
    #[test]
    fn a_gcd_s_unsaid_words_are_filled_from_inside_its_file() {
        use greycard_edit_io::on_disk::{Lift, frame_shape, load_sidecar_said};
        let dir = scratch("words-inside-gcd");
        let jpeg = dir.join("a.jpg");
        crate::fixture::write_jpeg_with_packet(&jpeg, Some(&their_words()));
        let mut rated = Sidecar::default();
        rated.meta.set_rating(2);
        rated.meta.set_caption("Ours");
        rated.save(&jpeg).unwrap();
        let before = gcd_on_disk(&jpeg);
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let row = row_of(&lib, &jpeg);
        let beside = Some(greycard_edit::Placement::Beside);
        let (opened, _) =
            load_sidecar_said(&jpeg, beside, &Default::default(), frame_shape, Lift::Read);
        let after = gcd_on_disk(&jpeg);
        greycard_core::testing::remove_dir_retry(&dir);
        assert_eq!(row.meta.keywords, ["sea", "rocks"]);
        assert_eq!((row.meta.rating, row.meta.label), (2, Label::Green));
        assert_eq!(opened.meta.keywords, ["sea", "rocks"]);
        assert_eq!(opened.meta.title, "Dusk");
        assert_eq!(opened.meta.caption, "Ours", "the .gcd's own word");
        assert_eq!(opened.meta.rating, 2, "the .gcd's rating");
        assert_eq!(before, after, "nothing written");
    }

    /// A keyword list cleared in greycard over words from inside the
    /// file stays empty: the clear is stamped in the `.gcd`, and passes
    /// and loads after leave it so.
    #[test]
    fn a_keyword_list_cleared_over_the_file_s_own_stays_empty() {
        use greycard_edit::meta::Change;
        use greycard_edit_io::on_disk::{Lift, frame_shape, load_sidecar_said};
        let dir = scratch("words-inside-cleared");
        let jpeg = dir.join("a.jpg");
        crate::fixture::write_jpeg_with_packet(&jpeg, Some(&their_words()));
        let load = || {
            let beside = Some(greycard_edit::Placement::Beside);
            load_sidecar_said(&jpeg, beside, &Default::default(), frame_shape, Lift::Read).0
        };
        let mut all = [load()];
        for word in ["sea", "rocks"] {
            greycard_edit::meta_into(&mut all, &[0], Change::RemoveKeyword(word.into()));
        }
        let [mut cleared] = all;
        cleared.save(&jpeg).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        for _ in 0..2 {
            lib.index_folder(&dir, &mut quiet()).unwrap();
            assert!(row_of(&lib, &jpeg).meta.keywords.is_empty());
        }
        let again = load();
        greycard_core::testing::remove_dir_retry(&dir);
        assert!(again.meta.keywords.is_empty(), "cleared stays clear");
        assert_eq!(again.meta.title, "Dusk", "the title kept as read");
    }

    /// Rows from before the words inside a file (schema 28) whose frame
    /// has a `.gcd`, or an XMP beside it that gives a rating, are read
    /// for them once by the next pass, never again, and a listing with
    /// sidecars off then reads no head: every row's words are settled by
    /// the index, whatever lies beside the frame.
    #[test]
    fn rows_with_a_gcd_or_a_rating_beside_settle_their_words_once() {
        use greycard_core::kept::{reads_of, unwatch_reads_under, watch_reads_under};
        let dir = scratch("words-inside-settle");
        let db = dir.join("library.sqlite");
        let shoot = dir.join("shoot");
        let (gcd, rated) = (shoot.join("a.jpg"), shoot.join("b.jpg"));
        for p in [&gcd, &rated] {
            crate::fixture::write_jpeg_with_packet(p, Some(&their_words()));
        }
        let mut ours = Sidecar::default();
        ours.meta.set_rating(5);
        ours.save(&gcd).unwrap();
        std::fs::write(
            greycard_edit_io::xmp::short_path(&rated),
            crate::fixture::words_packet("", "", &[], 3, ""),
        )
        .unwrap();
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_folder(&shoot, &mut quiet()).unwrap();
            lib.conn
                .execute_batch("UPDATE files SET camera_words = NULL; PRAGMA user_version = 28;")
                .unwrap();
        }
        let mut lib = Library::open(&db).unwrap();
        watch_reads_under(&shoot, Duration::ZERO);
        lib.index_folder(&shoot, &mut quiet()).unwrap();
        let first = (reads_of(&gcd), reads_of(&rated));
        lib.index_folder(&shoot, &mut quiet()).unwrap();
        let again = (reads_of(&gcd), reads_of(&rated));
        let rows = (row_of(&lib, &gcd), row_of(&lib, &rated));
        for (p, row) in [(&gcd, &rows.0), (&rated, &rows.1)] {
            crate::held::from_row(p, row, false, &Default::default());
        }
        let listed = (reads_of(&gcd), reads_of(&rated));
        unwatch_reads_under(&shoot);
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
        assert_eq!(first, (1, 1), "one head read each");
        assert_eq!(again, first, "read once");
        assert_eq!(listed, first, "a listing with sidecars off reads none");
        assert!(rows.0.camera_words.is_some() && rows.1.camera_words.is_some());
        assert_eq!(
            rows.0.meta.keywords,
            ["sea", "rocks"],
            "filled under the .gcd"
        );
        assert_eq!(rows.0.meta.rating, 5);
        assert!(rows.1.meta.keywords.is_empty(), "the XMP beside wins");
        assert_eq!(rows.1.meta.rating, 3);
    }

    /// A camera's raw with a `.gcd`, loaded with no row to say what it
    /// embeds: its head is not read for words it cannot hold, whatever
    /// its packet; a DNG beside it in the same state is, once.
    #[test]
    fn an_edited_camera_raw_with_no_row_reads_no_head_for_words() {
        use greycard_core::kept::{reads_of, unwatch_reads_under, watch_reads_under};
        use greycard_edit_io::on_disk::Lift;
        let dir = scratch("words-inside-cr3");
        let cr3 = dir.join("IMG_0001.CR3");
        crate::fixture::write_cr3_head(&cr3, Some(&their_words()));
        let mut edited = Sidecar::default();
        edited.meta.set_rating(4);
        edited.save(&cr3).unwrap();
        let dng = dir.join("IMG_0002.dng");
        let words = their_words();
        let rated = crate::fixture::Rated {
            packet: Some(&words),
            tag: None,
        };
        crate::fixture::write_rated_dng(&dng, BIG, &rated);
        edited.save(&dng).unwrap();
        watch_reads_under(&dir, Duration::ZERO);
        let load = |p: &Path| {
            let beside = Some(greycard_edit::Placement::Beside);
            crate::held::from_disk(p, beside, &Default::default(), |_, _| None, Lift::Left)
        };
        let (raw, made) = (load(&cr3), load(&dng));
        let reads = (reads_of(&cr3), reads_of(&dng));
        unwatch_reads_under(&dir);
        greycard_core::testing::remove_dir_retry(&dir);
        assert_eq!(reads, (0, 1), "the CR3 never read, the DNG once");
        assert!(raw.sidecar.meta.keywords.is_empty());
        assert_eq!(made.sidecar.meta.keywords, ["sea", "rocks"]);
        assert_eq!(made.sidecar.meta.rating, 4, "the .gcd's rating");
    }

    /// A row says whether the last pass found a `.gcd` for its frame
    /// (`RowMeta::gcd`): a `.gcd` with marks alone does, an XMP alone
    /// and nothing at all do not.
    #[test]
    fn a_row_says_whether_its_frame_has_a_gcd() {
        let dir = scratch("row-gcd");
        let (marked, xmp_only, bare) = (dir.join("a.tif"), dir.join("b.tif"), dir.join("c.tif"));
        for (i, p) in [&marked, &xmp_only, &bare].iter().enumerate() {
            write_frame(p, &R6, i as u16 + 1);
        }
        let mut s = Sidecar::default();
        s.meta.rating = 3;
        s.save(&marked).unwrap();
        std::fs::write(
            greycard_edit_io::xmp::short_path(&xmp_only),
            br#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="2"/></rdf:RDF></x:xmpmeta>"#,
        )
        .unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let (m, x, b) = (
            row_of(&lib, &marked),
            row_of(&lib, &xmp_only),
            row_of(&lib, &bare),
        );
        greycard_core::testing::remove_dir_retry(&dir);
        assert!(!m.edited && m.meta.rating == 3 && m.gcd, "{m:?}");
        assert_eq!((x.meta.rating, x.gcd), (2, false), "{x:?}");
        assert!(!b.gcd, "{b:?}");
    }

    /// Paths given a mode for a test, each put back to its own when the
    /// guard goes, a failed assert included, so the scratch folder can
    /// always be removed.
    #[cfg(unix)]
    struct Modes(Vec<(PathBuf, u32)>);

    #[cfg(unix)]
    impl Modes {
        fn set(paths: &[&Path], mode: u32) -> Modes {
            use std::os::unix::fs::PermissionsExt;
            let mut kept = Vec::new();
            for p in paths {
                let was = std::fs::metadata(p).unwrap().permissions().mode();
                std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
                kept.push((p.to_path_buf(), was));
            }
            Modes(kept)
        }
    }

    #[cfg(unix)]
    impl Drop for Modes {
        fn drop(&mut self) {
            use std::os::unix::fs::PermissionsExt;
            for (p, mode) in &self.0 {
                let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(*mode));
            }
        }
    }

    /// Whether this run reads what a mode of 000 shuts (as root).
    #[cfg(unix)]
    fn reads_shut(p: &Path) -> bool {
        std::fs::read_dir(p).is_ok() || std::fs::read(p).is_ok()
    }

    /// A file its folder lists but whose own stat fails, not for being
    /// gone, is an error of the pass and no more: its row is not marked
    /// missing, which would take the frame out of every list and let a
    /// prune forget it.
    #[cfg(unix)]
    #[test]
    fn a_listed_file_whose_stat_fails_is_not_marked_missing() {
        let dir = scratch("stat-fails");
        let folder = dir.join("shoot");
        std::fs::create_dir_all(&folder).unwrap();
        let frame = folder.join("a.tif");
        write_frame(&frame, &R5, 1);
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&folder, &mut quiet()).unwrap();
        // Readable and not searchable: the names list, no stat answers.
        let modes = Modes::set(&[&folder], 0o400);
        let stat = std::fs::metadata(&frame);
        let passed = lib.index_folder(&folder, &mut quiet());
        // The same of the row's own pass, after a save.
        let alone = lib.index_file(&frame);
        // And of a read ahead, as a pass over a share makes it.
        let ahead = read_ahead(&frame, None, false).stat;
        drop(modes);
        // Run as root, the mode stops nothing, and there is nothing to test.
        if stat.is_err() {
            for report in [passed.unwrap(), alone.unwrap()] {
                assert_eq!(report.errors.len(), 1, "{report:?}");
                assert_eq!(report.missing, 0, "{report:?}");
            }
            assert!(ahead.is_err_and(|e| !e.not_there));
            assert!(!lib.by_path(&frame).unwrap().unwrap().missing);
        }
        // One surely gone is still marked.
        std::fs::remove_file(&frame).unwrap();
        assert_eq!(lib.index_file(&frame).unwrap().missing, 1);
        assert!(lib.by_path(&frame).unwrap().unwrap().missing);
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A link whose target cannot be looked at stays listed, its row
    /// kept and the pass saying so; one whose target is gone is missing.
    #[cfg(unix)]
    #[test]
    fn a_link_whose_target_cannot_be_looked_at_keeps_its_row() {
        let dir = scratch("link-shut");
        let (folder, store) = (dir.join("shoot"), dir.join("store"));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::create_dir_all(&store).unwrap();
        let (target, link) = (store.join("a.tif"), folder.join("a.tif"));
        write_frame(&target, &R5, 1);
        write_frame(&folder.join("b.tif"), &R5, 2);
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&folder, &mut quiet()).unwrap();
        let modes = Modes::set(&[&store], 0o000);
        let shut = std::fs::metadata(&link).is_err();
        let report = lib.index_folder(&folder, &mut quiet()).unwrap();
        drop(modes);
        // Run as root, the mode stops nothing, and there is nothing to test.
        if shut {
            assert_eq!(report.missing, 0, "{report:?}");
            assert_eq!(report.errors.len(), 1, "{report:?}");
            assert!(!lib.by_path(&link).unwrap().unwrap().missing);
        }
        std::fs::remove_file(&target).unwrap();
        let report = lib.index_folder(&folder, &mut quiet()).unwrap();
        assert_eq!(report.missing, 1, "{report:?}");
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A folder with an entry that will not read is indexed all the same,
    /// its new files too, and no row of it is marked missing: the entry
    /// has no name, and may be any of them. A walk goes on past it, at
    /// its root included. Read whole again, what is gone is missing.
    #[test]
    fn an_entry_that_will_not_read_marks_nothing_missing() {
        let dir = canonical(&scratch("cut-listing")).unwrap();
        let under = dir.join("under");
        std::fs::create_dir_all(&under).unwrap();
        let (gone, new) = (dir.join("a.tif"), dir.join("b.tif"));
        write_frame(&gone, &R5, 1);
        write_frame(&dir.join("c.tif"), &R5, 2);
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        std::fs::remove_file(&gone).unwrap();
        write_frame(&new, &R5, 3);
        write_frame(&under.join("d.tif"), &R5, 4);
        LISTING_CUT.lock().unwrap().insert(dir.clone());
        let report = lib.index_tree(&dir, &mut quiet());
        LISTING_CUT.lock().unwrap().remove(&dir);
        let report = report.unwrap();
        assert_eq!((report.added, report.missing), (2, 0), "{report:?}");
        assert!(!lib.by_path(&gone).unwrap().unwrap().missing);
        assert!(lib.by_path(&new).unwrap().is_some());
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        assert_eq!(report.missing, 1, "{report:?}");
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A copy of a frame whose own stat fails is a copy, and not taken
    /// for where the frame moved to.
    #[cfg(unix)]
    #[test]
    fn a_copy_of_a_frame_out_of_reach_is_not_its_move() {
        let dir = scratch("copy-of-shut");
        let (from, to) = (dir.join("from"), dir.join("to"));
        std::fs::create_dir_all(&from).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        let frame = from.join("a.tif");
        write_frame(&frame, &R5, 1);
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&from, &mut quiet()).unwrap();
        std::fs::copy(&frame, to.join("a.tif")).unwrap();
        // Readable and not searchable: in use, and no stat answers.
        let modes = Modes::set(&[&from], 0o400);
        let shut = std::fs::metadata(&frame).is_err();
        let report = lib.index_folder(&to, &mut quiet()).unwrap();
        drop(modes);
        if shut {
            assert_eq!((report.moved, report.added), (0, 1), "{report:?}");
            assert!(lib.by_path(&frame).unwrap().is_some());
        }
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A pass that cannot look at a frame's `.gcd` (its hidden folder
    /// locked, or a `.gcd` that will not read) keeps the meta of a row
    /// with one on record: the column that says the frame has one, and
    /// its marks, stand, and nothing is an error. A `.gcd` surely
    /// deleted clears it.
    #[cfg(unix)]
    #[test]
    fn a_pass_that_cannot_look_at_a_gcd_keeps_the_row() {
        let dir = scratch("gcd-out-of-reach");
        let (hidden, beside) = (dir.join("a.tif"), dir.join("b.tif"));
        write_frame(&hidden, &R6, 1);
        write_frame(&beside, &R5, 2);
        let mut s = Sidecar::default();
        s.meta.rating = 4;
        s.save_unchecked(&hidden, Placement::Folder).unwrap();
        s.save_unchecked(&beside, Placement::Beside).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        assert!(row_of(&lib, &hidden).gcd && row_of(&lib, &beside).gcd);
        let folder = dir.join(greycard_edit::SIDECAR_FOLDER);
        let gcd = Sidecar::path_in(&beside, Placement::Beside);
        let report = {
            let modes = Modes::set(&[&folder, &gcd], 0o000);
            if reads_shut(&gcd) {
                drop(modes);
                greycard_core::testing::remove_dir_retry(&dir);
                return;
            }
            lib.index_folder(&dir, &mut quiet()).unwrap()
        };
        let (h, b) = (row_of(&lib, &hidden), row_of(&lib, &beside));
        assert!(report.errors.is_empty(), "{report:?}");
        assert_eq!(report.missing, 0, "{report:?}");
        assert_eq!((h.gcd, h.meta.rating), (true, 4), "{h:?}");
        assert_eq!((b.gcd, b.meta.rating), (true, 4), "{b:?}");
        // Back, and one deleted: that one's row says so.
        std::fs::remove_file(Sidecar::path_in(&hidden, Placement::Folder)).unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let (h, b) = (row_of(&lib, &hidden), row_of(&lib, &beside));
        greycard_core::testing::remove_dir_retry(&dir);
        assert_eq!((h.gcd, h.meta.rating), (false, 0), "{h:?}");
        assert!(b.gcd);
    }

    /// A frame new to the index whose `.gcd` cannot be looked at (its
    /// hidden folder another account's) gets its row all the same, its
    /// marks from what could be read (the XMP beside it), and no error:
    /// a fresh row has nothing to keep. A `.gcd` beside the frame that
    /// reads is found whatever the hidden folder says.
    #[cfg(unix)]
    #[test]
    fn a_new_frame_whose_gcd_cannot_be_looked_at_gets_its_row() {
        let dir = scratch("gcd-fresh-out-of-reach");
        let folder = dir.join(greycard_edit::SIDECAR_FOLDER);
        std::fs::create_dir_all(&folder).unwrap();
        let (bare, xmp, ours) = (dir.join("a.tif"), dir.join("b.tif"), dir.join("c.tif"));
        for (i, p) in [&bare, &xmp, &ours].iter().enumerate() {
            write_frame(p, &R6, i as u16 + 1);
        }
        std::fs::write(
            greycard_edit_io::xmp::short_path(&xmp),
            br#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="2"/></rdf:RDF></x:xmpmeta>"#,
        )
        .unwrap();
        let mut s = Sidecar::default();
        s.meta.rating = 5;
        s.save_unchecked(&ours, Placement::Beside).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        let report = {
            let modes = Modes::set(&[&folder], 0o000);
            if reads_shut(&folder) {
                drop(modes);
                greycard_core::testing::remove_dir_retry(&dir);
                return;
            }
            lib.index_folder(&dir, &mut quiet()).unwrap()
        };
        let rows: Vec<_> = [&bare, &xmp, &ours]
            .iter()
            .map(|p| row_of(&lib, p))
            .collect();
        greycard_core::testing::remove_dir_retry(&dir);
        assert_eq!(report.added, 3, "{report:?}");
        assert!(report.errors.is_empty(), "{report:?}");
        let got: Vec<(bool, u8)> = rows.iter().map(|r| (r.gcd, r.meta.rating)).collect();
        assert_eq!(got, [(false, 0), (false, 2), (true, 5)]);
    }

    /// A raw whose `.gcd`'s name would be too long for any file (the
    /// raw's own name at the limit) has no `.gcd`: its row is written, and
    /// its look is no error.
    #[cfg(unix)]
    #[test]
    fn a_raw_whose_gcd_name_is_too_long_has_none() {
        let dir = scratch("gcd-name-too-long");
        let raw = dir.join(format!("{}.tif", "a".repeat(248)));
        write_frame(&raw, &R6, 1);
        assert!(Sidecar::look(&raw).unwrap().is_none());
        let read = sidecar_of(&raw, false);
        assert!(read.now.is_none() && read.unlooked.is_none());
        let mut lib = Library::open_in_memory().unwrap();
        let report = lib.index_folder(&dir, &mut quiet()).unwrap();
        greycard_core::testing::remove_dir_retry(&dir);
        assert_eq!(report.added, 1, "{report:?}");
        assert!(report.errors.is_empty(), "{report:?}");
    }

    /// A raw that changed while its `.gcd` on record cannot be looked at
    /// has its own hash and EXIF written, so the next pass does not hash
    /// it again; its marks are kept as they were.
    #[cfg(unix)]
    #[test]
    fn a_changed_raw_whose_gcd_cannot_be_looked_at_is_hashed_once() {
        let dir = scratch("gcd-changed-out-of-reach");
        let raw = dir.join("a.tif");
        write_frame(&raw, &R6, 1);
        let mut s = Sidecar::default();
        s.meta.rating = 3;
        s.save_unchecked(&raw, Placement::Folder).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut quiet()).unwrap();
        let before = row_of(&lib, &raw).hash;
        let folder = dir.join(greycard_edit::SIDECAR_FOLDER);
        let (first, second) = {
            let modes = Modes::set(&[&folder], 0o000);
            if reads_shut(&folder) {
                drop(modes);
                greycard_core::testing::remove_dir_retry(&dir);
                return;
            }
            write_frame(&raw, &R5, 7);
            let first = lib.index_folder(&dir, &mut quiet()).unwrap();
            let second = lib.index_folder(&dir, &mut quiet()).unwrap();
            (first, second)
        };
        let row = row_of(&lib, &raw);
        greycard_core::testing::remove_dir_retry(&dir);
        assert_eq!(first.changed, 1, "{first:?}");
        assert_eq!(second.changed, 0, "not hashed again: {second:?}");
        assert_ne!(row.hash, before, "the raw's own hash");
        assert_eq!((row.gcd, row.meta.rating), (true, 3), "{row:?}");
    }
}
