//! Many files' sidecars saved at once, off the window's thread: a
//! paste, a sync, or a preset over a selection, a rating over one. A
//! save syncs its file before the rename, which costs milliseconds a
//! file on a local disk and more on a share, and a few hundred of them
//! held the window for seconds.
//!
//! The window makes each save in memory (the sidecar advanced to its
//! new revision) and hands a copy of each to a thread of the batch's
//! own, which writes and syncs every file under a temporary name first
//! and then renames each into place: a file either lands whole or
//! keeps its old sidecar, whatever happens to the others. The window
//! marks the files saved (the index told, the pictures of the edit
//! kept, an archive's copy queued) when the renames are done, and
//! shows meanwhile what it showed before.
//!
//! A file saved again on the window's thread while its batch is out
//! (an undo, a rating, a second paste) takes it back from the batch
//! first ([`take_back`]): the batch then renames nothing over it, and
//! the newer save is the one on disk. A move or a delete of frames, and
//! the quit, wait for the batches out ([`finish`]).
//!
//! A single frame's save goes the same way ([`save_one`]), on a writer
//! thread the window keeps for each root rather than a thread a save,
//! so a slider's rest on a network share never holds the window for the
//! write (issue 470), and a share that stops answering holds no other
//! root's saves. A writer's saves are written in the order they were
//! made, and each claims its file over any still waiting, so a save
//! queued behind a slow one is skipped unwritten when a newer save of
//! the same file is queued behind it: the newest is written, with the
//! XMP when any save it stands for asked for one ([`Saves::xmp_owed`]),
//! and knowing the file as the save before it left it ([`Carried`]).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc};
use std::time::{Duration, Instant};

use greycard_edit::Sidecar;
use greycard_edit::meta::Meta;
use greycard_edit_io::xmp;

use crate::State;
use crate::sidecars::Why;

/// The batches out and the files they still hold.
#[derive(Default)]
pub(crate) struct Saves {
    next: u64,
    /// Each file a batch still holds or is committing, by its frame's
    /// path. A batch takes its files when it is sent and commits each
    /// under a per-path gate without holding the map lock across disk
    /// I/O; a save on the window's thread takes its file back and waits
    /// only if a commit of that same file is under way.
    claims: Arc<Claims>,
    out: HashMap<u64, Out>,
    /// The threads that write single saves, one a root (or, for a frame
    /// under none, a folder), each started at its first save.
    writers: HashMap<PathBuf, Writer>,
    /// Each file whose XMP a save sent and not yet landed is to write,
    /// with the newest such save: a save of the file made after it
    /// writes the XMP too, so one that takes its place on the writer
    /// (a slider's rest after a rating) never leaves it behind. Gone
    /// when that save lands with the XMP written.
    xmp_owed: HashMap<PathBuf, u64>,
}

/// A writer of single saves: one thread, its saves taken in order.
struct Writer {
    send: mpsc::Sender<Job>,
    /// Files written and renamed by every save it has taken: whether it
    /// is still moving, for a wait that gives up only on one that is not.
    moved: Arc<AtomicUsize>,
    /// Set when its thread was lost (a save of it ended with no
    /// outcome), before that save says it is done: the next save starts
    /// a new writer rather than send to one nobody reads.
    dead: Arc<AtomicBool>,
}

/// One single save handed to a writer.
struct Job {
    items: Vec<Item>,
    placement: greycard_edit::Placement,
    end: JobEnd,
}

/// A writer's save ending, however it ends: its outcome put where the
/// window lands it, the wait on it told, and the landing asked for.
/// Dropped with no outcome (its writer's thread gone before it was
/// done, with every save queued behind it), its files are said failed,
/// so they reach the edits not saved, the retry, and the quit's word.
struct JobEnd {
    id: u64,
    done: Arc<Mutex<Option<Vec<Done>>>>,
    /// Said once the save's work is done, for a wait on it.
    finished: mpsc::Sender<()>,
    each: Vec<(usize, PathBuf, u64)>,
    /// Its writer's [`Writer::dead`], once it is sent to one.
    dead: Option<Arc<AtomicBool>>,
}

impl JobEnd {
    fn done(self, done: Vec<Done>) {
        *self.done.lock().unwrap_or_else(PoisonError::into_inner) = Some(done);
    }
}

impl Drop for JobEnd {
    fn drop(&mut self) {
        {
            let mut slot = self.done.lock().unwrap_or_else(PoisonError::into_inner);
            if slot.is_none() {
                *slot = Some(failed_each(&self.each, "the writer's thread ended"));
                if let Some(dead) = &self.dead {
                    dead.store(true, Ordering::SeqCst);
                }
            }
        }
        let _ = self.finished.send(());
        #[cfg(not(test))]
        {
            let id = self.id;
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(state) = crate::STATE.with(|s| s.borrow().clone()) {
                    land(&mut state.borrow_mut(), id);
                }
            });
        }
        #[cfg(test)]
        let _ = self.id;
    }
}

/// Each of `each` (its file, path, and save) said failed for `why`.
fn failed_each(each: &[(usize, PathBuf, u64)], why: &str) -> Vec<Done> {
    each.iter()
        .map(|(file, raw, saved)| Done {
            file: *file,
            raw: raw.clone(),
            saved: *saved,
            known: None,
            asides: Default::default(),
            started: None,
            xmp: false,
            outcome: Outcome::Failed(why.into(), Why::Other),
        })
        .collect()
}

/// What a writer's last save of a file left on disk, for the next save
/// of it made from the same sidecar before that one landed: the file as
/// it wrote it, and the XMP's mark, in place of what the sidecar knew
/// when both were saved from it (`from`), so the next save finds the
/// file as known and reads nothing, and names the XMP that is there.
struct Carried {
    from: Option<greycard_edit::OnDisk>,
    xmp_from: Option<xmp::Adopted>,
    to: Option<greycard_edit::OnDisk>,
    xmp_to: Option<xmp::Adopted>,
}

/// Whether two sidecars' knowledge of their file is one and the same.
fn same_known(a: Option<&greycard_edit::OnDisk>, b: Option<&greycard_edit::OnDisk>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => a.same_as(b),
        _ => false,
    }
}

/// Per-path claim and in-flight commit state shared across batch threads
/// and the window's thread.
///
/// `state` is held only for short in-memory map updates, never across
/// disk I/O (`checked_commit`). A slow or stalled commit on one path
/// therefore never blocks `prepare`, `take_back`, or another batch's
/// commit on any unrelated path.
#[derive(Default)]
struct Claims {
    state: Mutex<ClaimsState>,
    done: Condvar,
    /// What the last save written of each file left ([`Carried`]).
    carried: Mutex<HashMap<PathBuf, Carried>>,
}

#[derive(Default)]
struct ClaimsState {
    entries: HashMap<PathBuf, Claim>,
    waiters: usize,
}

struct Claim {
    /// Batch currently allowed to commit this path, if any.
    owner: Option<u64>,
    /// True while a batch is inside `checked_commit` for this path.
    committing: bool,
}

/// RAII guard for an in-flight `checked_commit` on one path; clears
/// `committing` and wakes waiters even if `checked_commit` panics.
struct CommitGuard<'a> {
    claims: &'a Claims,
    path: PathBuf,
}

impl Drop for CommitGuard<'_> {
    fn drop(&mut self) {
        let mut state = self
            .claims
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(c) = state.entries.get_mut(&self.path) {
            c.committing = false;
            if c.owner.is_none() {
                state.entries.remove(&self.path);
            }
        }
        let notify = state.waiters > 0;
        drop(state);
        if notify {
            self.claims.done.notify_all();
        }
    }
}

impl Claims {
    fn wait<'a>(&self, mut state: MutexGuard<'a, ClaimsState>) -> MutexGuard<'a, ClaimsState> {
        state.waiters += 1;
        let mut state = self
            .done
            .wait(state)
            .unwrap_or_else(PoisonError::into_inner);
        state.waiters -= 1;
        state
    }

    /// Claim `paths` for batch `id`, superseding any earlier batch that
    /// has not started committing them. Never waits on an in-flight
    /// commit.
    fn claim<'a>(&self, id: u64, paths: impl IntoIterator<Item = &'a Path>) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let mut superseded_committing = false;
        for path in paths {
            if let Some(c) = state.entries.get_mut(path) {
                if c.committing && c.owner.is_some_and(|prev| prev != id) {
                    superseded_committing = true;
                }
                c.owner = Some(id);
            } else {
                state.entries.insert(
                    path.to_path_buf(),
                    Claim {
                        owner: Some(id),
                        committing: false,
                    },
                );
            }
        }
        let notify = superseded_committing && state.waiters > 0;
        drop(state);
        if notify {
            self.done.notify_all();
        }
    }

    /// Begin committing `path` for batch `id`, waiting if an earlier
    /// batch's commit of `path` is still in flight. Returns `None` if
    /// `id` no longer owns `path`.
    fn begin_commit(&self, id: u64, path: &Path) -> Option<CommitGuard<'_>> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            let c = state.entries.get_mut(path)?;
            if c.owner != Some(id) {
                return None;
            }
            if !c.committing {
                c.owner = None;
                c.committing = true;
                return Some(CommitGuard {
                    claims: self,
                    path: path.to_path_buf(),
                });
            }
            state = self.wait(state);
        }
    }

    /// Give up `id`'s claim on `path` without committing (when staging
    /// failed). Returns whether `id` still held the claim.
    fn release_if_owner(&self, id: u64, path: &Path) -> bool {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(c) = state.entries.get_mut(path) else {
            return false;
        };
        if c.owner != Some(id) {
            return false;
        }
        c.owner = None;
        if !c.committing {
            state.entries.remove(path);
        }
        true
    }

    /// Release every unstarted claim still held by batch `id` (after a
    /// panic).
    fn release_batch(&self, id: u64) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.entries.retain(|_, c| {
            if c.owner == Some(id) {
                c.owner = None;
            }
            c.owner.is_some() || c.committing
        });
    }

    /// Take `path` back from any batch that holds it, waiting only if a
    /// commit of `path` itself is currently in flight.
    fn take_back(&self, path: &Path) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            let Some(c) = state.entries.get_mut(path) else {
                return;
            };
            let took = c.owner.take().is_some();
            if !c.committing {
                state.entries.remove(path);
                return;
            }
            if took && state.waiters > 0 {
                self.done.notify_all();
            }
            state = self.wait(state);
        }
    }

    /// Whether batch `id` still holds `path`: a save queued behind
    /// another and superseded by a newer save of its file writes
    /// nothing at all.
    fn owns(&self, id: u64, path: &Path) -> bool {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entries
            .get(path)
            .is_some_and(|c| c.owner == Some(id))
    }

    /// `sidecar`, about to be saved to `raw`, told what the last save
    /// written of the file left, when it was saved from the very
    /// sidecar that save was.
    /// `from` is what the window's sidecar knew of the file when the
    /// save was made, before anything was carried into it; with `xmp`
    /// the XMP's mark is carried too, which only a save not yet staged
    /// can take (the mark is written in the sidecar).
    fn carry_into(
        &self,
        raw: &Path,
        from: Option<&greycard_edit::OnDisk>,
        xmp_from: Option<&xmp::Adopted>,
        sidecar: &mut Sidecar,
        xmp: bool,
    ) {
        let carried = self.carried.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(c) = carried.get(raw) else {
            return;
        };
        if !same_known(c.from.as_ref(), from) {
            return;
        }
        sidecar.on_disk = c.to.clone();
        if xmp && xmp_from == c.xmp_from.as_ref() {
            sidecar.xmp = c.xmp_to.clone();
        }
    }

    /// The record of `raw`'s last save let go: the file now holds a
    /// join, which the next save meets for itself.
    fn forget(&self, raw: &Path) {
        self.carried
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(raw);
    }

    /// What the save of `item` left on disk recorded for the next save
    /// of its file, while its commit is still held ([`CommitGuard`]):
    /// a save made here that waits on the commit, or a later save's
    /// commit, finds it there, in the order the commits were made.
    fn record(&self, item: &Item, to: Option<greycard_edit::OnDisk>) {
        self.carried
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                item.raw.clone(),
                Carried {
                    from: item.from.clone(),
                    xmp_from: item.xmp_from.clone(),
                    to,
                    xmp_to: item.sidecar.xmp.clone(),
                },
            );
    }

    #[cfg(test)]
    fn is_empty(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entries
            .is_empty()
    }
}

struct Out {
    /// What is doing its work, none once it is done or ran in place.
    running: Option<Running>,
    done: Arc<Mutex<Option<Vec<Done>>>>,
    /// Files written and files renamed so far: whether a batch is still
    /// moving, for a wait that gives up only on one that is not.
    moved: Arc<AtomicUsize>,
    sent: Instant,
    /// What the batch is, for a caller that has the landing say what
    /// reached the disk ([`save_for`]); none says only the failures.
    what: Option<&'static str>,
    /// Its files, for the log when it is given up.
    files: Vec<PathBuf>,
    /// Each file, its path, and its save, for one given up or lost.
    each: Vec<(usize, PathBuf, u64)>,
    /// The writer it is on, by its root; none for a batch.
    writer: Option<PathBuf>,
}

/// What does a save's work: a batch's own thread, or the writer.
enum Running {
    Thread(std::thread::JoinHandle<()>),
    /// Says once the writer has done the save.
    Writer(mpsc::Receiver<()>),
}

impl Running {
    /// Wait up to `wait` for the work to end; true when it has.
    fn ended_within(&self, wait: Duration) -> bool {
        match self {
            Self::Thread(thread) => {
                if !thread.is_finished() {
                    std::thread::sleep(wait);
                }
                thread.is_finished()
            }
            Self::Writer(said) => !matches!(
                said.recv_timeout(wait),
                Err(mpsc::RecvTimeoutError::Timeout)
            ),
        }
    }

    /// Wait for the writer's work to end, however long; a batch's
    /// thread is waited for as it is joined ([`Self::end`]).
    fn wait(&self) {
        if let Self::Writer(said) = self {
            let _ = said.recv();
        }
    }

    /// Let its thread go, the work ended: a batch's joined, the writer
    /// left to take the next save.
    fn end(self) {
        if let Self::Thread(thread) = self {
            let _ = thread.join();
        }
    }
}

/// One file's save, as the window made it.
struct Item {
    file: usize,
    raw: PathBuf,
    sidecar: Sidecar,
    xmp: Option<XmpAsk>,
    /// What the window's sidecar knew of the file and of its XMP when
    /// the save was made, before anything was carried into it.
    from: Option<greycard_edit::OnDisk>,
    xmp_from: Option<xmp::Adopted>,
}

/// What the XMP beside a file is written from, read on the window's
/// thread from what it already knows.
struct XmpAsk {
    meta: Meta,
    quarters: u8,
    /// The camera's orientation tag when the window has it; read from
    /// the file on the batch's thread when not.
    tag: Option<greycard_core::raw::Orientation>,
    /// The camera's time as the window has it already; read from the
    /// file on the batch's thread when the XMP asks and it has not.
    taken: Option<String>,
}

#[derive(Debug)]
enum Outcome {
    /// Renamed into place, with the mark for the XMP written beside it.
    Saved(Option<xmp::Adopted>),
    /// The file was saved by another writer since the window read it or
    /// last wrote it: what the check made of the two (the file taken,
    /// the meta joined, or the batch's with the kept file in its lineage:
    /// [`Checked`]) written in its place with the XMP from it, and to be
    /// the window's.
    ///
    /// [`Checked`]: greycard_edit::Checked
    Remade(Box<Sidecar>, greycard_edit::Checked),
    /// The file was saved by another writer since, and the batch's was
    /// behind it: nothing written, the file's to be the window's.
    Took(Box<Sidecar>),
    /// Saved again on the window's thread before the rename: the
    /// batch's copy was dropped.
    TakenBack,
    Failed(String, Why),
}

#[derive(Debug)]
struct Done {
    file: usize,
    raw: PathBuf,
    /// The save count the batch wrote: the window's sidecar takes the
    /// XMP's mark only while it is still that save.
    saved: u64,
    /// What the batch left on disk, as the window's sidecar is to know
    /// it: what the window's next save asks the disk about.
    known: Option<greycard_edit::OnDisk>,
    /// The sidecars that would not parse, set aside on the way, and
    /// other writers' files kept beside their frames.
    asides: greycard_edit::Asides,
    /// For a join or a file taken, the sidecar the batch started from:
    /// the window's takes the result only while it is still exactly
    /// that one.
    started: Option<Box<Sidecar>>,
    /// Whether the save was to write the XMP.
    xmp: bool,
    outcome: Outcome,
}

/// Save `files`' sidecars as one batch off the window's thread: those
/// the window does not write left alone, as a single save leaves
/// them, and those it follows on an archive's copy saved as they are
/// one at a time (in memory, the copy written by the archive write).
pub(crate) fn save(st: &mut State, files: &[usize]) {
    save_for(st, files, None);
}

/// [`save`], the landing saying in the log under `what` how many files
/// were written and naming those that were not.
pub(crate) fn save_for(st: &mut State, files: &[usize], what: Option<&'static str>) {
    send_batch(st, files, what);
}

/// File `file`'s save made in memory, as [`save`] makes each, and its
/// write handed to the window's one writer thread ([`Writer`]): the
/// window goes on at once, and marks the file saved, or says it is not
/// (the status line's word and the note, as a save here says them),
/// when the write lands. With `xmp` the XMP beside it goes with it,
/// when XMPs are written. True when the save was made; a file the
/// window does not write is left as [`save`] leaves it, and one it
/// follows on an archive's copy is saved as [`save`] saves it.
pub(crate) fn save_one(st: &mut State, file: usize, xmp: bool) -> bool {
    if crate::sync::followed(st, file) {
        return crate::sidecars::save_file_now(st, file);
    }
    let started = Instant::now();
    let Some((id, items)) = prepare(st, &[file], xmp) else {
        return false;
    };
    let files = items.iter().map(|i| i.raw.clone()).collect();
    let each: Vec<(usize, PathBuf, u64)> = items
        .iter()
        .map(|i| (i.file, i.raw.clone(), i.sidecar.saved))
        .collect();
    let key = writer_key(st, &st.files[file]);
    let placement = st.window.placement;
    let done = Arc::new(Mutex::new(None));
    let (finished, said) = mpsc::channel();
    let job = Job {
        items,
        placement,
        end: JobEnd {
            id,
            done: Arc::clone(&done),
            finished,
            each: each.clone(),
            dead: None,
        },
    };
    let saves = &mut st.work.saves;
    // A writer whose thread is gone is let go, and a new one started
    // once.
    let mut sent: Result<Arc<AtomicUsize>, Job> = Err(job);
    for _ in 0..2 {
        let Err(mut job) = sent else {
            break;
        };
        let Some(w) = writer(saves, &key) else {
            sent = Err(job);
            break;
        };
        let moved = Arc::clone(&w.moved);
        job.end.dead = Some(Arc::clone(&w.dead));
        sent = match w.send.send(job) {
            Ok(()) => Ok(moved),
            Err(mpsc::SendError(back)) => {
                tracing::warn!("sidecars: the writer for {} had ended", key.display());
                saves.writers.remove(&key);
                Err(back)
            }
        };
    }
    // A job sent is the writer's; one never sent is written here.
    let (running, moved) = match sent {
        Ok(moved) => (Some(Running::Writer(said)), moved),
        Err(job) => {
            tracing::warn!("sidecars: no writer thread, the save written on the window's");
            let moved = Arc::new(AtomicUsize::new(0));
            let Job { items, end, .. } = job;
            end.done(run(items, placement, id, &saves.claims, &moved));
            (None, moved)
        }
    };
    let inline = running.is_none();
    saves.out.insert(
        id,
        Out {
            running,
            done,
            moved,
            sent: Instant::now(),
            what: None,
            files,
            each,
            writer: (!inline).then_some(key),
        },
    );
    if inline {
        land(st, id);
        return true;
    }
    tracing::trace!(
        "sidecars: a save sent to the writer, {:.2} ms on the window's thread",
        started.elapsed().as_secs_f64() * 1e3
    );
    #[cfg(test)]
    if !tests::HOLD.get() {
        finish(st, None);
    }
    true
}

/// Which writer takes `raw`'s saves: its root's, by the root's path, or
/// for every frame under no root one of their own (the empty path).
/// Nothing is read to say.
fn writer_key(st: &State, raw: &Path) -> PathBuf {
    st.views
        .library
        .roots
        .root_of(raw)
        .map(Path::to_path_buf)
        .unwrap_or_default()
}

/// The writer of single saves for `key`, started when first wanted;
/// none when no thread is to be had. It ends when the window's state
/// goes, with the saves sent to it written.
fn writer<'a>(saves: &'a mut Saves, key: &Path) -> Option<&'a Writer> {
    if saves
        .writers
        .get(key)
        .is_some_and(|w| w.dead.load(Ordering::SeqCst))
    {
        tracing::warn!(
            "sidecars: the writer for {} was lost; a new one started",
            key.display()
        );
        saves.writers.remove(key);
    }
    if !saves.writers.contains_key(key) {
        let (send, jobs) = mpsc::channel::<Job>();
        let moved = Arc::new(AtomicUsize::new(0));
        let (claims, counter) = (Arc::clone(&saves.claims), Arc::clone(&moved));
        let spawned = std::thread::Builder::new()
            .name("greycard sidecar writer".into())
            .spawn(move || {
                for job in jobs {
                    let Job {
                        items,
                        placement,
                        end,
                    } = job;
                    #[cfg(test)]
                    tests::die_at(&items);
                    let id = end.id;
                    end.done(run(items, placement, id, &claims, &counter));
                }
            });
        match spawned {
            Ok(_) => {
                saves.writers.insert(
                    key.to_path_buf(),
                    Writer {
                        send,
                        moved,
                        dead: Arc::new(AtomicBool::new(false)),
                    },
                );
            }
            Err(e) => {
                tracing::warn!("sidecars: no writer thread: {e}");
                return None;
            }
        }
    }
    saves.writers.get(key)
}

/// [`save`] waited for while it moves, and given up once it has moved
/// no file for `wait`: left to finish alone, and never waited for
/// again, so a share that stopped answering holds nothing after it
/// (a folder change, the quit). What it had not renamed keeps its old
/// sidecar.
pub(crate) fn save_bounded(st: &mut State, files: &[usize], wait: Duration) {
    let Some(id) = send_batch(st, files, None) else {
        return;
    };
    finish_one(st, id, Some(wait));
    if let Some(out) = st.work.saves.out.remove(&id) {
        tracing::warn!(
            "sidecars: a batch of {} moved nothing for {wait:?}; left to finish alone",
            files.len()
        );
        // Dropped, the handle lets the thread go.
        drop(out);
    }
}

/// [`save_for`]'s work: the batch's id, none when there was nothing to
/// write.
fn send_batch(st: &mut State, files: &[usize], what: Option<&'static str>) -> Option<u64> {
    let started = Instant::now();
    let (id, items) = prepare(st, files, st.window.xmp_sidecars)?;
    let count = items.len();
    let paths = items.iter().map(|i| i.raw.clone()).collect();
    let each = items
        .iter()
        .map(|i| (i.file, i.raw.clone(), i.sidecar.saved))
        .collect();
    let saves = &mut st.work.saves;
    let done = Arc::new(Mutex::new(None));
    let moved = Arc::new(AtomicUsize::new(0));
    let (claims, slot, placement, counter) = (
        Arc::clone(&saves.claims),
        Arc::clone(&done),
        st.window.placement,
        Arc::clone(&moved),
    );
    // The items go to the thread once it is had, and stay here when
    // it is not.
    let (send, items_in) = std::sync::mpsc::channel::<Vec<Item>>();
    let job = move || {
        let Ok(items) = items_in.recv() else {
            return;
        };
        *slot.lock().unwrap_or_else(PoisonError::into_inner) =
            Some(run(items, placement, id, &claims, &counter));
        #[cfg(not(test))]
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(state) = crate::STATE.with(|s| s.borrow().clone()) {
                land(&mut state.borrow_mut(), id);
            }
        });
    };
    let spawned = std::thread::Builder::new()
        .name("greycard sidecars".into())
        .spawn(job);
    let thread = match spawned {
        Ok(thread) => {
            let _ = send.send(items);
            Some(thread)
        }
        Err(e) => {
            // No thread to be had: written here, as before batches.
            tracing::warn!("sidecars: no thread for {count}, written on the window's: {e}");
            let outcome = run(items, placement, id, &saves.claims, &moved);
            *done.lock().unwrap_or_else(PoisonError::into_inner) = Some(outcome);
            None
        }
    };
    let inline = thread.is_none();
    saves.out.insert(
        id,
        Out {
            running: thread.map(Running::Thread),
            done,
            moved,
            sent: Instant::now(),
            what,
            files: paths,
            each,
            writer: None,
        },
    );
    if inline {
        land(st, id);
        return Some(id);
    }
    tracing::debug!(
        "sidecars: {count} sent to be saved, {:.1} ms on the window's thread",
        started.elapsed().as_secs_f64() * 1e3
    );
    #[cfg(test)]
    if !tests::HOLD.get() {
        finish(st, None);
    }
    Some(id)
}

/// The batch's work, wherever it runs: every file written and synced,
/// then every one it still holds renamed. A panic in it fails the
/// batch's files that are left, which keep their old sidecars, and
/// gives up its claims, so the batch still lands.
fn run(
    items: Vec<Item>,
    placement: greycard_edit::Placement,
    id: u64,
    claims: &Claims,
    moved: &AtomicUsize,
) -> Vec<Done> {
    let each: Vec<(usize, PathBuf, u64)> = items
        .iter()
        .map(|i| (i.file, i.raw.clone(), i.sidecar.saved))
        .collect();
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let staged = stage_all(items, placement, id, claims, moved);
        commit_all(staged, placement, id, claims, moved)
    }));
    ran.unwrap_or_else(|_| {
        claims.release_batch(id);
        // The renames made before the panic are not known here: each
        // file is said failed, and one that did land is read as it is.
        failed_each(&each, "the batch's thread failed")
    })
}

/// Each file's save made in memory, as a single save makes it, and a
/// copy of it to be written, with its XMP's when `xmp` and XMPs are
/// written; the batch's id, holding them all. None when there is
/// nothing to write.
fn prepare(st: &mut State, files: &[usize], xmp: bool) -> Option<(u64, Vec<Item>)> {
    let stamp = greycard_edit::sync::Stamp::now();
    let id = st.work.saves.next;
    let mut items = Vec::with_capacity(files.len());
    for &file in files {
        if !crate::sidecars::file_writable(st, file) {
            if crate::panel::move_frames::held_file(st, file) {
                crate::panel::move_frames::mark_dirty(st, file);
            }
            continue;
        }
        if crate::sync::followed(st, file) {
            crate::sidecars::save_file_now(st, file);
            continue;
        }
        let raw = st.files[file].clone();
        // A save still out that was to write the XMP, which this one
        // may take the place of: this one writes it.
        let owed = st.work.saves.xmp_owed.contains_key(&raw);
        let xmp = ((xmp || owed) && st.window.xmp_sidecars).then(|| xmp_ask(st, file));
        if xmp.is_some() {
            st.work.saves.xmp_owed.insert(raw.clone(), id);
        }
        st.sidecars[file].advance(&stamp);
        let sidecar = st.sidecars[file].clone();
        items.push(Item {
            file,
            raw,
            from: sidecar.on_disk.clone(),
            xmp_from: sidecar.xmp.clone(),
            sidecar,
            xmp,
        });
    }
    if items.is_empty() {
        return None;
    }
    let saves = &mut st.work.saves;
    saves.next += 1;
    saves
        .claims
        .claim(id, items.iter().map(|i| i.raw.as_path()));
    Some((id, items))
}

/// The XMP's part of file `file`'s save, from what the window knows
/// with nothing read: the rest is read on the batch's thread.
fn xmp_ask(st: &State, file: usize) -> XmpAsk {
    let path = &st.files[file];
    XmpAsk {
        tag: st.develop.stances.get(path).map(|s| s.orientation),
        quarters: st.sidecars[file].xmp_turn(),
        meta: st.sidecars[file].meta.clone(),
        taken: crate::panel::time_shift::camera_time_kept(st, file),
    }
}

type Staged = Result<(Option<xmp::Staged>, greycard_edit::Staged), (String, Why)>;

/// The batch's first half: every file it still holds written and
/// synced, none renamed; none for a file a newer save took from it
/// before it was written, which costs nothing then.
fn stage_all(
    items: Vec<Item>,
    placement: greycard_edit::Placement,
    id: u64,
    claims: &Claims,
    moved: &AtomicUsize,
) -> Vec<(Item, Option<Staged>)> {
    items
        .into_iter()
        .map(|mut item| {
            let staged = claims.owns(id, &item.raw).then(|| {
                claims.carry_into(
                    &item.raw,
                    item.from.as_ref(),
                    item.xmp_from.as_ref(),
                    &mut item.sidecar,
                    true,
                );
                #[cfg(test)]
                tests::slow(&item.raw, tests::At::Stage);
                stage(&mut item, placement)
            });
            moved.fetch_add(1, Ordering::Relaxed);
            (item, staged)
        })
        .collect()
}

/// The batch's second half: every file renamed into place that the
/// batch still holds, each on its own, so one that fails keeps its old
/// sidecar and the others land.
fn commit_all(
    staged: Vec<(Item, Option<Staged>)>,
    placement: greycard_edit::Placement,
    id: u64,
    claims: &Claims,
    moved: &AtomicUsize,
) -> Vec<Done> {
    staged
        .into_iter()
        .map(|(mut item, staged)| {
            let saved = item.sidecar.saved;
            let committed = match staged {
                None => (Committed::of(Outcome::TakenBack), None),
                Some(Err((e, why))) => {
                    if claims.release_if_owner(id, &item.raw) {
                        (Committed::of(Outcome::Failed(e, why)), None)
                    } else {
                        (Committed::of(Outcome::TakenBack), None)
                    }
                }
                Some(Ok(staged)) => match claims.begin_commit(id, &item.raw) {
                    // Dropped, its temporary files go with it.
                    None => (Committed::of(Outcome::TakenBack), None),
                    Some(_guard) => {
                        #[cfg(test)]
                        tests::slow(&item.raw, tests::At::Rename);
                        // What a save written since this one was staged
                        // left, taken now, under the gate.
                        claims.carry_into(
                            &item.raw,
                            item.from.as_ref(),
                            item.xmp_from.as_ref(),
                            &mut item.sidecar,
                            false,
                        );
                        let committed = checked_commit(&mut item, staged, placement);
                        let known = match (&committed.outcome, committed.bytes) {
                            (Outcome::Saved(_) | Outcome::Remade(..), Some(bytes)) => {
                                Sidecar::drop_other(&item.raw, placement);
                                item.sidecar.remember_written(committed.stat.clone(), bytes);
                                item.sidecar.on_disk.clone()
                            }
                            _ => None,
                        };
                        // Only our own written as it was: a join or a
                        // file taken is met again by the next save,
                        // which joins what is there.
                        if matches!(committed.outcome, Outcome::Saved(_)) && known.is_some() {
                            claims.record(&item, known.clone());
                        } else if matches!(committed.outcome, Outcome::Remade(..)) {
                            claims.forget(&item.raw);
                        }
                        (committed, known)
                    }
                },
            };
            #[cfg(test)]
            tests::slow(&item.raw, tests::At::Committed);
            moved.fetch_add(1, Ordering::Relaxed);
            let (
                Committed {
                    outcome,
                    asides,
                    started,
                    ..
                },
                known,
            ) = committed;
            Done {
                file: item.file,
                saved,
                known,
                asides,
                started,
                xmp: item.xmp.is_some(),
                raw: item.raw,
                outcome,
            }
        })
        .collect()
}

/// What one file's commit did: the outcome, the length and hash of the
/// sidecar written, the files set aside for not parsing (whether the
/// save then landed or not), and for a join or a file taken the sidecar
/// the batch started from.
struct Committed {
    outcome: Outcome,
    bytes: Option<greycard_edit::Bytes>,
    /// The sidecar's staged file as a stat found it before the rename.
    stat: Option<greycard_edit::FileStat>,
    asides: greycard_edit::Asides,
    started: Option<Box<Sidecar>>,
}

impl Committed {
    fn of(outcome: Outcome) -> Self {
        Self {
            outcome,
            bytes: None,
            stat: None,
            asides: Default::default(),
            started: None,
        }
    }
}

/// One file's commit, the files on disk asked first whether they are
/// still the ones the window read or last wrote, as a single save asks
/// ([`Sidecar::save_checked`]), right before the rename. When they are,
/// or another writer's save is behind the batch's, `staged` goes into
/// place; when the batch's has nothing of its own, the file's is taken
/// and nothing written (but the XMP from it, when XMPs are written, and
/// the sidecar with its mark); otherwise what the check made (the meta
/// joined, or the batch's with the other's file kept beside the frame)
/// is written with an XMP from it. A file from a newer build is never
/// written over.
fn checked_commit(
    item: &mut Item,
    staged: (Option<xmp::Staged>, greycard_edit::Staged),
    placement: greycard_edit::Placement,
) -> Committed {
    use greycard_edit::Checked;
    let stamp = greycard_edit::sync::Stamp::now();
    let (reconciled, asides) = item.sidecar.reconciled(&item.raw, placement, &stamp);
    let mut done = Committed {
        asides,
        ..Committed::of(Outcome::TakenBack)
    };
    let (checked, kept) = match reconciled {
        Ok(r) => r,
        Err(e) => {
            done.outcome = Outcome::Failed(e.to_string(), Why::of(&e));
            return done;
        }
    };
    match (checked, kept) {
        (Checked::Took, Some(theirs)) if item.xmp.is_none() => {
            done.started = Some(Box::new(item.sidecar.clone()));
            done.outcome = Outcome::Took(Box::new(theirs));
        }
        // Taken, joined, or ours with the kept file's revision in its
        // lineage: staged again from what is to be written.
        (Checked::Took | Checked::Joined | Checked::Kept, Some(mut theirs)) => {
            drop(staged);
            if checked == Checked::Took {
                theirs.advance(&stamp);
            }
            if let Some(ask) = &mut item.xmp {
                ask.meta = theirs.meta.clone();
                ask.quarters = theirs.xmp_turn();
            }
            done.started = Some(Box::new(std::mem::replace(&mut item.sidecar, theirs)));
            // The XMP's mark is the sidecar's own, set as it is staged.
            done.outcome = match stage(item, placement) {
                Err((e, why)) => Outcome::Failed(e, why),
                Ok(staged) => {
                    let (bytes, stat) = (staged.1.bytes(), staged.1.stat().ok());
                    match commit(staged) {
                        Outcome::Saved(_) => {
                            (done.bytes, done.stat) = (bytes, stat);
                            Outcome::Remade(Box::new(item.sidecar.clone()), checked)
                        }
                        failed => failed,
                    }
                }
            };
        }
        // Ours written: the files were as known, held only what ours
        // knew, or were behind it.
        (_, kept) => {
            if let Some(kept) = kept {
                item.sidecar = kept;
            }
            (done.bytes, done.stat) = (staged.1.bytes(), staged.1.stat().ok());
            done.outcome = commit(staged);
        }
    }
    done
}

/// The XMP into place first, as a single save writes it, so the
/// sidecar never names one that is not there; the window's own save
/// waits for the pair at the claims. An XMP that will not go into place
/// keeps the sidecar from it too: the edit is not saved.
fn commit((xmp, sidecar): (Option<xmp::Staged>, greycard_edit::Staged)) -> Outcome {
    match xmp.map(xmp::Staged::commit).transpose() {
        Err(e) => Outcome::Failed(format!("xmp: {e}"), Why::of_io(e.kind())),
        Ok(mark) => match sidecar.commit() {
            Ok(()) => Outcome::Saved(mark),
            Err(e) => Outcome::Failed(e.to_string(), Why::of_io(e.kind())),
        },
    }
}

/// One file's XMP and sidecar written and synced, neither renamed. An
/// XMP that will not read or write costs the interop and nothing else,
/// as in a single save: the sidecar goes either way.
fn stage(item: &mut Item, placement: greycard_edit::Placement) -> Staged {
    let mut xmp_staged = None;
    if let Some(ask) = &item.xmp {
        let tag = ask.tag.or_else(|| {
            greycard_core::decode::stance_path(&item.raw)
                .map(|s| s.orientation)
                .inspect_err(|e| {
                    tracing::warn!(
                        "{}: how the frame stands: {e}",
                        crate::panel::browser::file_name(&item.raw)
                    )
                })
                .ok()
        });
        let turn = tag.map(|o| xmp::Turn::new(o, ask.quarters));
        // The camera's time only when the dates move, or a shift is
        // taken off: read then, as a single save reads it.
        let taken = || {
            ask.taken
                .clone()
                .or_else(|| greycard_library::export_record::camera_time_of(&item.raw))
        };
        match xmp::stage_dated(&item.raw, &ask.meta, turn, taken, item.sidecar.xmp.as_ref()) {
            Ok(Some(staged)) => {
                item.sidecar.xmp = Some(staged.mark().clone());
                xmp_staged = Some(staged);
            }
            Ok(None) => {}
            Err(e) => tracing::warn!(
                "{}: xmp not written: {e}",
                crate::panel::browser::file_name(&item.raw)
            ),
        }
    }
    let sidecar = item
        .sidecar
        .stage_in(&item.raw, placement)
        .map_err(|e| (e.to_string(), Why::of(&e)))?;
    Ok((xmp_staged, sidecar))
}

/// Batch `id`'s renames landed on the window's thread: each file saved
/// is marked so (its XMP's mark kept, the index told, its pictures
/// kept, an archive's copy queued), and each that failed said in the
/// log as a single save says it. Nothing when the batch has landed
/// already ([`finish`]) or is not done.
fn land(st: &mut State, id: u64) {
    let Some(out) = st.work.saves.out.get(&id) else {
        return;
    };
    let Some(done) = out
        .done
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
    else {
        return;
    };
    let Some(mut out) = st.work.saves.out.remove(&id) else {
        return;
    };
    if let Some(running) = out.running.take() {
        running.end();
    }
    let (mut saved, mut taken, mut failed) = (0, 0, 0);
    let mut not_written = Vec::new();
    // Told as one line once every file is seen.
    let mut failures = Vec::new();
    let (mut bad, mut kept) = (Vec::new(), Vec::new());
    for d in done {
        // The XMP owed by the newest save that asked for it, written.
        if d.xmp
            && matches!(d.outcome, Outcome::Saved(_) | Outcome::Remade(..))
            && st.work.saves.xmp_owed.get(&d.raw) == Some(&id)
        {
            st.work.saves.xmp_owed.remove(&d.raw);
        }
        if matches!(d.outcome, Outcome::Failed(..)) {
            crate::sidecars::log_asides(&d.raw, &d.asides);
        } else {
            bad.extend(d.asides.bad.iter().map(|to| (d.raw.clone(), to.clone())));
            kept.extend(d.asides.kept.iter().map(|to| (d.raw.clone(), to.clone())));
        }
        // The list may have been replaced or sorted under the batch:
        // the file found by its path.
        let file = Some(d.file)
            .filter(|&f| st.files.get(f) == Some(&d.raw))
            .or_else(|| st.file_by_path(&d.raw));
        // Whether this is still the frame's latest save: one made on
        // the window's thread since has said for itself whether the
        // edit is on disk, and this one says nothing over it.
        let latest = file.is_some_and(|f| st.sidecars[f].saved == d.saved);
        let remade = match &d.outcome {
            Outcome::Remade(_, checked) => Some(*checked),
            _ => None,
        };
        match d.outcome {
            Outcome::Saved(mark) => {
                saved += 1;
                if latest {
                    crate::sidecars::landed(st, &d.raw);
                }
                // One no longer in the list saved as a file the window
                // let go of is.
                let Some(file) = file else {
                    if let Some(indexer) = &st.views.index {
                        indexer.file(d.raw.clone());
                    }
                    crate::sync::after_disk_save(st, &d.raw);
                    crate::sidecars::landed_after_all(st, &d.raw);
                    continue;
                };
                // The mark, and the file as written, only while the
                // sidecar is the save written: a later save has its own.
                if latest {
                    if mark.is_some() {
                        st.sidecars[file].xmp = mark;
                    }
                    st.sidecars[file].on_disk = d.known;
                }
                crate::library::sidecar_written(st, file);
            }
            Outcome::Remade(sidecar, _) | Outcome::Took(sidecar) => {
                saved += 1;
                tracing::info!(
                    "{}: its sidecar was saved by another writer since it was read; {}",
                    crate::panel::browser::file_name(&d.raw),
                    match remade {
                        Some(greycard_edit::Checked::Joined) => "the meta joined with it",
                        Some(greycard_edit::Checked::Kept) => {
                            "that file kept beside the frame, and the edit here written"
                        }
                        _ => "behind it, and taken from it",
                    }
                );
                // A save made on the window's thread since, or a change
                // made there after the batch started, meets the file for
                // itself at the next save, and joins what is there.
                let exact = |f: usize| {
                    d.started.as_ref().is_some_and(|started| {
                        let mut started = started.clone();
                        // The XMP's mark, set as the batch staged.
                        started.xmp = st.sidecars[f].xmp.clone();
                        *started == st.sidecars[f]
                    })
                };
                let Some(file) = file.filter(|&f| latest && exact(f)) else {
                    if file.is_none() {
                        if let Some(indexer) = &st.views.index {
                            indexer.file(d.raw.clone());
                        }
                        crate::sync::after_disk_save(st, &d.raw);
                        crate::sidecars::landed_after_all(st, &d.raw);
                    }
                    continue;
                };
                crate::sidecars::landed(st, &d.raw);
                let mut sidecar = *sidecar;
                if d.known.is_some() {
                    sidecar.on_disk = d.known;
                }
                st.sidecars[file] = sidecar;
                crate::sidecars::taken_from_disk(st, file);
                crate::library::sidecar_written(st, file);
            }
            Outcome::TakenBack => taken += 1,
            Outcome::Failed(e, why) => {
                failed += 1;
                // A newer build's file refused it: the window's copy is
                // read-only from now, as the file is, its edit kept
                // beside the frame by the check (§724).
                if why == Why::Newer
                    && let Some(f) = st.file_by_path(&d.raw)
                    && let Ok(Some(disk)) = greycard_edit::Sidecar::load_as_file(&d.raw)
                    && disk.newer.is_some()
                {
                    st.sidecars[f].newer = disk.newer;
                }
                if file.is_none() {
                    crate::sidecars::lost_after_all(st, &d.raw);
                }
                let name = crate::panel::browser::file_name(&d.raw);
                tracing::warn!("{name}: sidecar not saved: {e}");
                not_written.push(name);
                if latest {
                    failures.push((d.raw, why));
                }
            }
        }
    }
    // Not over a failure's word: the log has them then.
    if failures.is_empty() {
        crate::sidecars::said_asides(st, &bad, &kept);
    } else {
        for (raw, to) in bad.iter().chain(&kept) {
            tracing::warn!(
                "{}: its sidecar was put aside as {}",
                crate::panel::browser::file_name(raw),
                to.display()
            );
        }
    }
    crate::sidecars::failed_all(st, &failures);
    tracing::debug!(
        "sidecars: {saved} saved off the window's thread in {:.1} ms, {taken} saved again \
         before them, {failed} failed",
        out.sent.elapsed().as_secs_f64() * 1e3
    );
    if let Some(what) = out.what {
        tracing::info!("{what}: {saved} file(s) written");
        if !not_written.is_empty() {
            tracing::warn!("{what}: not written: {}", not_written.join(", "));
        }
    }
}

/// Take file `file` back from the batch that holds it, before the
/// window saves it itself: the batch renames nothing over it after.
/// A rename of it under way is waited for, so the window's write is
/// always the later one.
pub(crate) fn take_back(st: &State, file: usize) {
    if let Some(path) = st.files.get(file) {
        st.work.saves.claims.take_back(path);
    }
}

/// Wait for the batches out and land them: before frames are moved or
/// deleted, or a folder's sidecars are read again, which a late rename
/// would leave stale or put back where the frames were, and at the
/// quit, which would end their threads. With `stall`, a batch is given
/// up only when it has moved no file for that long (a share that
/// stopped answering), however long it takes while it moves; true
/// when every batch landed.
pub(crate) fn finish(st: &mut State, stall: Option<Duration>) -> bool {
    // In the order sent, so each writer's saves are waited for as it
    // takes them; once one of them is given up, those behind it on the
    // same writer are not waited for again, and other writers' are.
    let mut ids: Vec<u64> = st.work.saves.out.keys().copied().collect();
    ids.sort_unstable();
    let mut stuck: std::collections::HashSet<PathBuf> = Default::default();
    for id in ids {
        let writer = st
            .work
            .saves
            .out
            .get(&id)
            .and_then(|o| o.running.as_ref().and(o.writer.clone()));
        let wait = match (stall, &writer) {
            (Some(_), Some(w)) if stuck.contains(w) => Some(Duration::ZERO),
            _ => stall,
        };
        finish_one(st, id, wait);
        if let Some(w) = writer
            && st.work.saves.out.contains_key(&id)
        {
            stuck.insert(w);
        }
    }
    let left = st.work.saves.out.len();
    if left > 0 {
        let mut files: Vec<String> = st
            .work
            .saves
            .out
            .values()
            .flat_map(|o| o.files.iter().map(|f| crate::panel::browser::file_name(f)))
            .collect();
        files.sort();
        files.dedup();
        tracing::warn!(
            "sidecars: {left} save(s) still writing, left to finish alone: {}",
            files.join(", ")
        );
    }
    left == 0
}

/// [`finish`] of batch `id`: left out when `stall` gives it up.
fn finish_one(st: &mut State, id: u64, stall: Option<Duration>) {
    let Some(out) = st.work.saves.out.get_mut(&id) else {
        return;
    };
    match (stall, out.running.take()) {
        (_, None) => {}
        (None, Some(running)) => {
            running.wait();
            running.end();
        }
        (Some(limit), Some(running)) => {
            let mut seen = out.moved.load(Ordering::Relaxed);
            let mut since = Instant::now();
            let ended = loop {
                if running.ended_within(Duration::from_millis(5)) {
                    break true;
                }
                let now = out.moved.load(Ordering::Relaxed);
                if now != seen {
                    (seen, since) = (now, Instant::now());
                }
                if since.elapsed() >= limit {
                    break false;
                }
            };
            if !ended {
                out.running = Some(running);
                return;
            }
            running.end();
        }
    }
    land(st, id);
    // Ended with nothing to land (its thread lost before it said what
    // it did): each of its files said failed, as not saved.
    if let Some(out) = st.work.saves.out.get(&id) {
        tracing::warn!(
            "sidecars: a save of {} ended with no word of it",
            out.files.len()
        );
        let failed = failed_each(&out.each, "its thread ended with no word of it");
        *out.done.lock().unwrap_or_else(PoisonError::into_inner) = Some(failed);
        land(st, id);
    }
}

/// [`finish`] as the list is left or the window closes, waited for on
/// a stall of `wait`: each frame whose newest save is still being
/// written then (a share that stopped answering) is held not saved
/// ([`crate::sidecars::Unsaved`]), its edit kept in memory over the
/// list read after, said, and let go with the list, as an edit whose
/// save failed is; it is marked saved if the write lands after all.
/// True when every save landed.
pub(crate) fn finish_leaving(st: &mut State, wait: Duration) -> bool {
    if finish(st, Some(wait)) {
        return true;
    }
    let failures: Vec<(PathBuf, Why)> = st
        .work
        .saves
        .out
        .values()
        .flat_map(|o| o.each.iter())
        .filter(|(_, raw, saved)| {
            st.file_by_path(raw)
                .is_some_and(|f| st.sidecars[f].saved == *saved)
        })
        .map(|(_, raw, _)| (raw.clone(), Why::Other))
        .collect();
    crate::sidecars::failed_all(st, &failures);
    false
}

/// File `file`'s sidecar, about to be saved on the window's thread,
/// told what a writer's last save of it left, when that save was made
/// from the same sidecar and has not landed yet ([`Carried`]).
pub(crate) fn carry_into(st: &mut State, file: usize) {
    let claims = Arc::clone(&st.work.saves.claims);
    if let (Some(raw), Some(sidecar)) = (st.files.get(file), st.sidecars.get_mut(file)) {
        let (from, xmp_from) = (sidecar.on_disk.clone(), sidecar.xmp.clone());
        claims.carry_into(raw, from.as_ref(), xmp_from.as_ref(), sidecar, true);
    }
}

/// Whether file `file`'s XMP is owed by a save taken back before it
/// wrote it ([`Saves::xmp_owed`]).
pub(crate) fn xmp_owed(st: &State, file: usize) -> bool {
    st.files
        .get(file)
        .is_some_and(|raw| st.work.saves.xmp_owed.contains_key(raw))
}

/// File `file`'s owed XMP written, by a save made here.
pub(crate) fn xmp_paid(st: &mut State, file: usize) {
    if let Some(raw) = st.files.get(file) {
        st.work.saves.xmp_owed.remove(raw);
    }
}

/// What the saves keep by a frame's path let go of: the frame moved
/// (its sidecar goes with it, under a new path) or forgotten.
pub(crate) fn forget_path(st: &mut State, raw: &Path) {
    st.work.saves.xmp_owed.remove(raw);
    st.work
        .saves
        .claims
        .carried
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(raw);
}

/// Whether a save of the file at `raw` is still out.
pub(crate) fn held(st: &State, raw: &Path) -> bool {
    st.work
        .saves
        .out
        .values()
        .any(|o| o.files.iter().any(|f| f == raw))
}

/// Whether a batch is out.
#[cfg(test)]
pub(crate) fn out(st: &State) -> bool {
    !st.work.saves.out.is_empty()
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::Path;
    use std::rc::Rc;

    use super::*;
    use crate::sidecars::write_sidecar;
    use crate::testing::{state_for, window};
    use crate::{App, Shared};
    use greycard_edit::{Edit, Placement};

    thread_local! {
        /// A batch sent is left out until the test lands it
        /// ([`super::finish`]); otherwise a test's batch lands as it
        /// is sent, there being no event loop to land it on.
        pub(crate) static HOLD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// Where a write is held: before its temporary file is written and
    /// synced (where a share spends its time), or at its rename, the
    /// file claimed and committing.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub(crate) enum At {
        Stage,
        Rename,
        /// After the commit, its gate let go.
        Committed,
    }

    /// A share slow to answer, for one frame's sidecar: each write of it
    /// is held at one point ([`At`]) until the test lets it go
    /// ([`Slow::release`]).
    #[derive(Default)]
    pub(crate) struct Slow {
        state: Mutex<SlowState>,
        moved: Condvar,
    }

    #[derive(Default)]
    struct SlowState {
        held: bool,
        entered: usize,
        passed: usize,
    }

    /// The frames whose writes are held, by path: tests run side by side
    /// in one process, each with frames of its own.
    static SLOW: Mutex<Vec<(PathBuf, At, Arc<Slow>)>> = Mutex::new(Vec::new());

    /// Hold every write of `raw`'s sidecar at its rename from now until
    /// released.
    pub(crate) fn slow_at(raw: &Path) -> Arc<Slow> {
        slow_where(raw, At::Rename)
    }

    /// Hold every write of `raw`'s sidecar at `at` until released.
    pub(crate) fn slow_where(raw: &Path, at: At) -> Arc<Slow> {
        let slow = Arc::new(Slow::default());
        slow.state.lock().unwrap().held = true;
        SLOW.lock()
            .unwrap()
            .push((raw.to_path_buf(), at, Arc::clone(&slow)));
        slow
    }

    /// The write of `raw`'s sidecar reaching `at`: held while its gate
    /// there is.
    pub(super) fn slow(raw: &Path, at: At) {
        let gate = SLOW
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            // The newest gate set for the frame there.
            .rev()
            .find(|(p, a, _)| p == raw && *a == at)
            .map(|(_, _, g)| Arc::clone(g));
        let Some(gate) = gate else {
            return;
        };
        let mut state = gate.state.lock().unwrap();
        state.entered += 1;
        gate.moved.notify_all();
        while state.held {
            state = gate.moved.wait(state).unwrap();
        }
        state.passed += 1;
        gate.moved.notify_all();
    }

    /// The frames whose writer's thread is to die, outside its guard,
    /// when it takes a save of theirs.
    static DIES: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

    /// The writer's thread that takes a save of `raw` dies on it.
    pub(crate) fn dies_on(raw: &Path) {
        DIES.lock().unwrap().push(raw.to_path_buf());
    }

    pub(super) fn die_at(items: &[Item]) {
        let dies = DIES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|p| items.iter().any(|i| i.raw == *p));
        if dies {
            panic!("the writer's thread dies, as a test asks");
        }
    }

    impl Slow {
        /// Wait until `n` writes have reached the gate.
        pub(crate) fn wait_entered(&self, n: usize) {
            let deadline = Instant::now() + Duration::from_secs(20);
            let mut state = self.state.lock().unwrap();
            while state.entered < n {
                assert!(Instant::now() < deadline, "no write reached the gate");
                state = self
                    .moved
                    .wait_timeout(state, Duration::from_millis(50))
                    .unwrap()
                    .0;
            }
        }

        /// Let every write held, and every one after, through.
        pub(crate) fn release(&self) {
            self.state.lock().unwrap().held = false;
            self.moved.notify_all();
        }

        /// How many writes went through the gate.
        pub(crate) fn passed(&self) -> usize {
            self.state.lock().unwrap().passed
        }
    }

    /// Wait for every batch out to have done its work on its thread,
    /// none of them landed.
    pub(crate) fn wait_moved(st: &State) {
        while st.work.saves.out.values().any(|o| match &o.running {
            Some(Running::Thread(t)) => !t.is_finished(),
            Some(Running::Writer(_)) => o
                .done
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_none(),
            None => false,
        }) {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Three frames in a folder of their own, their sidecars written
    /// beside them at an exposure of `before`, and each given `after`
    /// in memory.
    fn three(name: &str, before: f32, after: f32) -> (App, Rc<Shared>, Vec<PathBuf>, PathBuf) {
        let dir = std::env::temp_dir().join(format!("greycard-{name}-{}", std::process::id()));
        crate::testing::remove_dir_retry(&dir);
        std::fs::create_dir_all(&dir).expect("a temp dir");
        let files: Vec<PathBuf> = (0..3)
            .map(|i| dir.join(format!("IMG_{i:04}.CR3")))
            .collect();
        let app = window(3);
        let (state, _worker) = state_for(&app, files.clone());
        {
            let mut st = state.borrow_mut();
            st.window.write_sidecars = true;
            st.window.placement = Placement::Beside;
            for f in 0..3 {
                st.sidecars[f].record(exposed(before));
                write_sidecar(&mut st, f);
                st.sidecars[f].record(exposed(after));
            }
        }
        (app, state, files, dir)
    }

    fn exposed(ev: f32) -> Edit {
        let mut e = Edit::default();
        e.light.exposure = ev;
        e
    }

    fn on_disk(raw: &Path) -> f32 {
        Sidecar::load_as_file(raw)
            .expect("it reads")
            .expect("it is there")
            .current()
            .light
            .exposure
    }

    /// Every name under `dir` that is a temporary file.
    fn temps(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .expect("the folder reads")
            .map(|e| {
                e.expect("an entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .filter(|n| n.ends_with(".tmp"))
            .collect()
    }

    /// Every file is written and synced before any is renamed, and
    /// each rename is the file's own: one that fails keeps its old
    /// sidecar, and the others land.
    #[test]
    fn a_failed_rename_keeps_its_old_sidecar_and_the_others_land() {
        let (_app, state, files, dir) = three("batch-failed", 0.1, 0.9);
        let mut st = state.borrow_mut();
        let (id, items) = prepare(&mut st, &[0, 1, 2], false).expect("three to write");
        let staged = stage_all(
            items,
            Placement::Beside,
            id,
            &st.work.saves.claims,
            &AtomicUsize::new(0),
        );
        // All three written, none in place yet.
        assert_eq!(temps(&dir).len(), 3);
        for f in &files {
            assert_eq!(on_disk(f), 0.1);
        }
        // The second's temporary file gone before its rename.
        let (_, second) = staged[1]
            .1
            .as_ref()
            .expect("held")
            .as_ref()
            .expect("staged");
        std::fs::remove_file(second.temp()).expect("removed");
        let done = commit_all(
            staged,
            Placement::Beside,
            id,
            &st.work.saves.claims,
            &AtomicUsize::new(0),
        );
        assert!(matches!(done[0].outcome, Outcome::Saved(None)));
        assert!(matches!(done[1].outcome, Outcome::Failed(..)));
        assert!(matches!(done[2].outcome, Outcome::Saved(None)));
        assert_eq!(on_disk(&files[0]), 0.9);
        assert_eq!(on_disk(&files[1]), 0.1);
        assert_eq!(on_disk(&files[2]), 0.9);
        assert!(temps(&dir).is_empty(), "{:?}", temps(&dir));
        assert!(st.work.saves.claims.is_empty());
        drop(st);
        crate::testing::remove_dir_retry(&dir);
    }

    /// The files are marked saved on the window's thread only when the
    /// batch's renames have landed: until then the window holds what
    /// it held (here, no mark for the XMPs the batch writes).
    #[test]
    fn the_window_marks_a_batch_saved_only_when_its_renames_land() {
        let (_app, state, files, dir) = three("batch-lands", 0.0, 0.5);
        let mut st = state.borrow_mut();
        st.window.xmp_sidecars = true;
        for s in &mut st.sidecars[..3] {
            s.meta.rating = 3;
        }
        HOLD.set(true);
        save(&mut st, &[0, 1, 2]);
        HOLD.set(false);
        assert!(out(&st));
        for (f, s) in st.sidecars[..3].iter().enumerate() {
            assert_eq!(s.xmp, None, "{f}");
        }
        // The list sorted the other way under the batch: each file is
        // found where it is now.
        st.files.swap(0, 2);
        st.sidecars.swap(0, 2);
        assert!(finish(&mut st, None));
        assert!(!out(&st));
        for raw in &files {
            let f = st.file_by_path(raw).expect("in the list");
            let back = Sidecar::load_as_file(raw).unwrap().unwrap();
            assert_eq!(back.current().light.exposure, 0.5);
            assert_eq!(back.saved, st.sidecars[f].saved);
            let mark = st.sidecars[f].xmp.clone().expect("marked");
            assert_eq!(back.xmp, Some(mark.clone()));
            let xmp = std::fs::read(raw.with_extension("xmp")).expect("the XMP");
            assert_eq!(xmp::Adopted::of(&raw.with_extension("xmp"), &xmp), mark);
            // The mark comes after the revision, and is not in it: the
            // window's copy and the file are both as their revision left
            // them, as a join with an archive's copy asks (§724).
            assert!(st.sidecars[f].at_its_revision(), "the window's");
            assert!(back.at_its_revision(), "the file's");
        }
        // Landed once: a second word of it does nothing.
        land(&mut st, 0);
        drop(st);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A newer greycard saves a frame while a batch is out for it: the
    /// batch writes nothing over it and removes no copy of it, the
    /// window's edit is kept beside the frame, and the window's copy is
    /// read-only from then (§724).
    #[test]
    fn a_batch_over_a_newer_build_s_save_writes_nothing_and_goes_read_only() {
        let (_app, state, files, dir) = three("batch-newer", 0.0, 0.5);
        let mut st = state.borrow_mut();
        let newer = r#"{"floors": {"read": 10, "write": 35}, "current": {"version": 35, "light": {"exposure": -1.0}}, "saved": 50}"#;
        let path = Sidecar::path_for(&files[0]);
        std::fs::write(&path, newer).unwrap();
        HOLD.set(true);
        save(&mut st, &[0, 1, 2]);
        HOLD.set(false);
        assert!(finish(&mut st, None));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
        assert!(st.sidecars[0].read_only());
        assert_eq!(on_disk(&files[1]), 0.5, "the others land");
        let kept = path.with_extension("gcd.other");
        assert_eq!(
            Sidecar::read_as_file(&kept)
                .unwrap()
                .current()
                .light
                .exposure,
            0.5,
            "the window's edit, beside it"
        );
        drop(st);
        crate::testing::remove_dir_retry(&dir);
    }

    /// An undo saved while the batch is out takes its frame back: the
    /// batch renames nothing over it, and the undo is what is on disk
    /// (with the paste's step still in its history, to be redone). The
    /// other frames land as pasted.
    #[test]
    fn an_undo_while_a_batch_is_out_is_the_save_that_stays() {
        let (_app, state, files, dir) = three("batch-undo", 0.2, 0.8);
        let mut st = state.borrow_mut();
        let (id, items) = prepare(&mut st, &[0, 1, 2], false).expect("three to write");
        let staged = stage_all(
            items,
            Placement::Beside,
            id,
            &st.work.saves.claims,
            &AtomicUsize::new(0),
        );
        assert!(st.sidecars[1].undo());
        write_sidecar(&mut st, 1);
        assert_eq!(on_disk(&files[1]), 0.2);
        let done = commit_all(
            staged,
            Placement::Beside,
            id,
            &st.work.saves.claims,
            &AtomicUsize::new(0),
        );
        assert!(matches!(done[1].outcome, Outcome::TakenBack));
        assert_eq!(on_disk(&files[0]), 0.8);
        assert_eq!(on_disk(&files[1]), 0.2);
        assert_eq!(on_disk(&files[2]), 0.8);
        let back = Sidecar::load_as_file(&files[1]).unwrap().unwrap();
        assert_eq!(back.saved, st.sidecars[1].saved);
        assert!(temps(&dir).is_empty(), "{:?}", temps(&dir));
        drop(st);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A batch that failed, landing after a newer save of one of its
    /// frames on the window's thread landed: the newer save is what is
    /// on disk, and the batch's failure says nothing over it.
    #[test]
    fn a_stale_batch_failure_says_nothing_over_a_newer_save() {
        let (app, state, dir, missing) = crate::sidecars::tests::unwritable("batch-stale", 2);
        let mut st = state.borrow_mut();
        HOLD.set(true);
        save(&mut st, &[0, 1]);
        HOLD.set(false);
        // The batch's thread done, its failures not landed.
        wait_moved(&st);
        std::fs::create_dir_all(&missing).expect("the folder");
        write_sidecar(&mut st, 0);
        assert!(finish(&mut st, None));
        assert_eq!(app.get_sync_note(), "1 edit not saved");
        assert!(!st.work.unsaved.edits.contains(&st.files[0]));
        assert!(st.work.unsaved.edits.contains(&st.files[1]));
        drop(st);
        crate::testing::remove_scratch(state, &dir);
    }

    /// A shift taken off frames whose time the window never read, as
    /// after a relaunch: the batch reads the camera's time from the
    /// file, so the XMP's dates go back to it rather than staying
    /// shifted with no shift to say so.
    #[test]
    fn a_shift_taken_off_in_a_batch_puts_the_cameras_time_back() {
        use greycard_library::fixture::{R5, write_frame};
        let dir =
            std::env::temp_dir().join(format!("greycard-batch-unshift-{}", std::process::id()));
        crate::testing::remove_dir_retry(&dir);
        std::fs::create_dir_all(&dir).expect("a temp dir");
        let files: Vec<PathBuf> = (0..2)
            .map(|i| dir.join(format!("IMG_{i:04}.tif")))
            .collect();
        let shifted = Meta {
            rating: 2,
            time_shift: 3600,
            ..Meta::default()
        };
        for (i, f) in files.iter().enumerate() {
            write_frame(f, &R5, i as u16 + 1);
            xmp::save_dated(f, &shifted, None, || Some(R5.taken.into()), None).expect("written");
            let text = std::fs::read_to_string(f.with_extension("xmp")).unwrap();
            assert!(text.contains("16:32:39"), "{text}");
        }
        let app = window(2);
        let (state, _worker) = state_for(&app, files.clone());
        let mut st = state.borrow_mut();
        st.window.write_sidecars = true;
        st.window.xmp_sidecars = true;
        st.window.placement = Placement::Beside;
        for s in &mut st.sidecars[..2] {
            s.meta.rating = 2;
        }
        save(&mut st, &[0, 1]);
        assert!(!out(&st));
        for f in &files {
            let text = std::fs::read_to_string(f.with_extension("xmp")).unwrap();
            assert!(text.contains("15:32:39"), "{text}");
            assert!(!text.contains("16:32:39"), "{text}");
            assert!(!text.contains("TimeShift"), "{text}");
        }
        drop(st);
        crate::testing::remove_dir_retry(&dir);
    }

    /// An in-flight commit on one path (for instance a stalled network
    /// share) must never block `take_back`, `claim`, or another batch's
    /// commit on unrelated paths — nor `take_back` on another unstarted
    /// path in the same batch.
    #[test]
    fn committing_one_path_does_not_block_other_paths() {
        use std::sync::mpsc;

        let claims = Arc::new(Claims::default());
        let a = PathBuf::from("/share/IMG_0001.CR3");
        let b = PathBuf::from("/share/IMG_0002.CR3");
        let c = PathBuf::from("/local/IMG_0003.CR3");

        claims.claim(1, [a.as_path(), b.as_path()]);

        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let claims_bg = Arc::clone(&claims);
        let a_bg = a.clone();
        let worker = std::thread::spawn(move || {
            let _guard = claims_bg.begin_commit(1, &a_bg).expect("batch 1 owns A");
            entered_tx.send(()).unwrap();
            release_rx.recv().unwrap();
        });

        entered_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("worker entered commit on A");

        // Unrelated unclaimed local path returns without blocking.
        claims.take_back(&c);
        // Unstarted sibling in the same batch returns without blocking
        // and drops batch 1's claim on B.
        claims.take_back(&b);
        assert!(claims.begin_commit(1, &b).is_none());

        // Preparing a new batch (even touching A and C) does not block,
        // and committing C runs in parallel while A is still committing.
        claims.claim(2, [c.as_path(), a.as_path()]);
        {
            let _guard_c = claims.begin_commit(2, &c).expect("batch 2 owns C");
        }

        // Release batch 1's commit on A, then commit batch 2 on A.
        release_tx.send(()).unwrap();
        worker.join().unwrap();
        {
            let _guard_a = claims.begin_commit(2, &a).expect("batch 2 owns A");
        }
        assert!(claims.is_empty());
    }

    /// `take_back` and a second batch on the same path both wait until
    /// an in-flight commit of that path completes, preserving write order.
    #[test]
    fn same_path_waits_for_in_flight_commit() {
        use std::sync::mpsc;

        let claims = Arc::new(Claims::default());
        let a = PathBuf::from("/local/IMG_0001.CR3");

        // 1. `take_back` waits for the active commit on A.
        claims.claim(1, [a.as_path()]);
        let guard = claims.begin_commit(1, &a).expect("batch 1 owns A");
        let (done_tx, done_rx) = mpsc::channel();
        let claims_tb = Arc::clone(&claims);
        let a_tb = a.clone();
        let waiter = std::thread::spawn(move || {
            claims_tb.take_back(&a_tb);
            done_tx.send(()).unwrap();
        });
        assert!(
            done_rx.recv_timeout(Duration::from_millis(30)).is_err(),
            "take_back must wait while A is committing"
        );
        drop(guard);
        done_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("take_back resumes once A finishes");
        waiter.join().unwrap();
        assert!(claims.is_empty());

        // 2. A newer batch on A waits for an earlier batch's commit on A.
        claims.claim(2, [a.as_path()]);
        let guard = claims.begin_commit(2, &a).expect("batch 2 owns A");
        claims.claim(3, [a.as_path()]);
        let (got_tx, got_rx) = mpsc::channel();
        let claims_b3 = Arc::clone(&claims);
        let a_b3 = a.clone();
        let waiter = std::thread::spawn(move || {
            let g = claims_b3.begin_commit(3, &a_b3);
            got_tx.send(g.is_some()).unwrap();
        });
        assert!(
            got_rx.recv_timeout(Duration::from_millis(30)).is_err(),
            "batch 3 must wait while batch 2 is committing A"
        );
        drop(guard);
        assert!(
            got_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("batch 3 resumes once batch 2 finishes")
        );
        waiter.join().unwrap();
        assert!(claims.is_empty());
    }

    /// When batch 2 is waiting behind batch 1's in-flight commit on A and
    /// `take_back` supersedes batch 2, batch 2 wakes immediately with
    /// `None` (`TakenBack`) without blocking behind batch 1, while
    /// `take_back` still waits for batch 1 to finish.
    #[test]
    fn take_back_wakes_and_cancels_queued_batch_behind_in_flight_commit() {
        use std::sync::mpsc;

        let claims = Arc::new(Claims::default());
        let a = PathBuf::from("/share/IMG_0001.CR3");

        claims.claim(1, [a.as_path()]);
        let guard1 = claims.begin_commit(1, &a).expect("batch 1 owns A");
        claims.claim(2, [a.as_path()]);

        let (b2_tx, b2_rx) = mpsc::channel();
        let claims_b2 = Arc::clone(&claims);
        let a_b2 = a.clone();
        let b2 = std::thread::spawn(move || {
            let acquired = claims_b2.begin_commit(2, &a_b2).is_some();
            b2_tx.send(acquired).unwrap();
        });

        // Wait until batch 2 is parked on the condvar.
        let deadline = Instant::now() + Duration::from_secs(2);
        while claims
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .waiters
            == 0
        {
            assert!(Instant::now() < deadline, "batch 2 did not park");
            std::thread::sleep(Duration::from_millis(2));
        }

        let (tb_tx, tb_rx) = mpsc::channel();
        let claims_tb = Arc::clone(&claims);
        let a_tb = a.clone();
        let tb = std::thread::spawn(move || {
            claims_tb.take_back(&a_tb);
            tb_tx.send(()).unwrap();
        });

        // Batch 2 wakes and yields `None` even while batch 1 is still committing.
        assert!(
            !b2_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("batch 2 must wake immediately on superseding take_back")
        );
        b2.join().unwrap();

        // `take_back` still waits for batch 1's commit to finish.
        assert!(
            tb_rx.recv_timeout(Duration::from_millis(30)).is_err(),
            "take_back must wait for batch 1"
        );
        drop(guard1);
        tb_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("take_back finishes once batch 1 releases A");
        tb.join().unwrap();
        assert!(claims.is_empty());
    }

    /// A panic while holding a `CommitGuard` clears `committing`, wakes
    /// waiters, and leaves `release_batch` able to clean up remaining claims.
    #[test]
    fn panic_during_commit_releases_guard_and_wakes_waiters() {
        use std::sync::mpsc;

        let claims = Arc::new(Claims::default());
        let a = PathBuf::from("/local/IMG_0001.CR3");
        let b = PathBuf::from("/local/IMG_0002.CR3");
        claims.claim(1, [a.as_path(), b.as_path()]);

        let (entered_tx, entered_rx) = mpsc::channel();
        let (panic_tx, panic_rx) = mpsc::channel();
        let claims_bg = Arc::clone(&claims);
        let a_bg = a.clone();
        let worker = std::thread::spawn(move || {
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _guard = claims_bg.begin_commit(1, &a_bg).expect("batch 1 owns A");
                entered_tx.send(()).unwrap();
                panic_rx.recv().unwrap();
                panic!("simulated commit panic");
            }));
            assert!(res.is_err());
            claims_bg.release_batch(1);
        });

        entered_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("worker entered commit");

        let (tb_tx, tb_rx) = mpsc::channel();
        let claims_tb = Arc::clone(&claims);
        let a_tb = a.clone();
        let tb = std::thread::spawn(move || {
            claims_tb.take_back(&a_tb);
            tb_tx.send(()).unwrap();
        });

        let deadline = Instant::now() + Duration::from_secs(2);
        while claims
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .waiters
            == 0
        {
            assert!(Instant::now() < deadline, "take_back did not park");
            std::thread::sleep(Duration::from_millis(2));
        }

        panic_tx.send(()).unwrap();
        tb_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("take_back must wake after commit panic");
        tb.join().unwrap();
        worker.join().unwrap();
        assert!(claims.is_empty());
    }

    /// A batch stalled in one file's commit (a share that stopped
    /// answering; here a FIFO in the sidecar's place that nobody writes)
    /// holds nothing on the window's thread for the other files: a save
    /// of another frame takes it back, and a new batch is sent, at once.
    #[cfg(unix)]
    #[test]
    fn a_stalled_commit_holds_no_other_file_on_the_window() {
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::OpenOptionsExt;
        use std::sync::atomic::AtomicBool;
        let (_app, state, files, dir) = three("batch-stall", 0.1, 0.9);
        let mut st = state.borrow_mut();
        let (id, items) = prepare(&mut st, &[0, 1, 2], false).expect("three to write");
        let staged = stage_all(
            items,
            Placement::Beside,
            id,
            &st.work.saves.claims,
            &AtomicUsize::new(0),
        );
        let fifo = Sidecar::path_for(&files[0]);
        std::fs::remove_file(&fifo).expect("removed");
        let name = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
        // SAFETY: a valid C string, read and nothing else.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let claims = Arc::clone(&st.work.saves.claims);
        let batch = std::thread::spawn(move || {
            commit_all(staged, Placement::Beside, id, &claims, &AtomicUsize::new(0))
        });
        // The batch is in file 0's commit once it has the FIFO open.
        let writer = loop {
            match std::fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&fifo)
            {
                Ok(w) => break w,
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
        };
        // Should the window wait, the share answers after a while, so
        // the test fails rather than hangs.
        let rescued = Arc::new(AtomicBool::new(false));
        let (stop, stopped) = std::sync::mpsc::channel::<()>();
        let watchdog = {
            let rescued = Arc::clone(&rescued);
            std::thread::spawn(move || {
                if stopped.recv_timeout(Duration::from_secs(3)).is_err() {
                    rescued.store(true, Ordering::SeqCst);
                    drop(writer);
                    return None;
                }
                Some(writer)
            })
        };
        take_back(&st, 1);
        let second = prepare(&mut st, &[2], false);
        let _ = stop.send(());
        drop(watchdog.join().unwrap());
        assert!(
            !rescued.load(Ordering::SeqCst),
            "the window waited on the stalled file"
        );
        let done = batch.join().unwrap();
        assert!(matches!(done[1].outcome, Outcome::TakenBack));
        assert!(matches!(done[2].outcome, Outcome::TakenBack));
        assert!(second.is_some());
        drop(st);
        crate::testing::remove_dir_retry(&dir);
    }

    /// `f` run on the window's thread with a share that answers after a
    /// while should the window wait on it: true when it had to, so a
    /// test fails rather than hangs.
    fn waited(gate: &Arc<Slow>, f: impl FnOnce()) -> bool {
        use std::sync::atomic::AtomicBool;
        let rescued = Arc::new(AtomicBool::new(false));
        let (stop, stopped) = mpsc::channel::<()>();
        let watchdog = {
            let (gate, rescued) = (Arc::clone(gate), Arc::clone(&rescued));
            std::thread::spawn(move || {
                if stopped.recv_timeout(Duration::from_secs(5)).is_err() {
                    rescued.store(true, Ordering::SeqCst);
                    gate.release();
                }
            })
        };
        f();
        let _ = stop.send(());
        watchdog.join().unwrap();
        rescued.load(Ordering::SeqCst)
    }

    fn kept_aside(raw: &Path) -> bool {
        Sidecar::path_for(raw).with_extension("gcd.other").exists()
    }

    /// A slider's rest on a share slow to answer: the save returns at
    /// once while its write is held, two more saves behind it return at
    /// once too, and only the first (already in its rename) and the
    /// newest are written; the newest is what lands, taken for the
    /// window's own write and not another writer's (nothing kept aside,
    /// nothing said), and the window's copy knows the file as written.
    #[test]
    fn a_single_save_returns_at_once_and_saves_behind_it_coalesce() {
        let (app, state, files, dir) = three("single-slow", 0.1, 0.5);
        let mut st = state.borrow_mut();
        let gate = slow_at(&files[0]);
        HOLD.set(true);
        assert!(
            !waited(&gate, || assert!(crate::sidecars::save_file(&mut st, 0))),
            "the save waited on the share"
        );
        gate.wait_entered(1);
        assert_eq!(on_disk(&files[0]), 0.1);
        assert!(
            !waited(&gate, || {
                for ev in [0.6, 0.7] {
                    st.sidecars[0].record(exposed(ev));
                    assert!(crate::sidecars::save_file(&mut st, 0));
                }
            }),
            "a save behind the slow one waited on the share"
        );
        assert!(out(&st));
        assert_eq!(on_disk(&files[0]), 0.1, "nothing landed yet");
        HOLD.set(false);
        gate.release();
        assert!(finish(&mut st, None));
        assert!(!out(&st));
        assert_eq!(on_disk(&files[0]), 0.7);
        assert_eq!(gate.passed(), 2, "the save between was never written");
        let back = Sidecar::load_as_file(&files[0]).unwrap().unwrap();
        assert_eq!(back.saved, st.sidecars[0].saved);
        assert!(!kept_aside(&files[0]));
        assert!(temps(&dir).is_empty(), "{:?}", temps(&dir));
        assert_eq!(app.get_status(), "");
        assert!(st.work.unsaved.edits.is_empty());
        // The next save finds the file as the window knows it, and
        // writes over it with nothing kept.
        st.sidecars[0].record(exposed(0.8));
        crate::sidecars::save_file(&mut st, 0);
        assert_eq!(on_disk(&files[0]), 0.8);
        assert!(!kept_aside(&files[0]));
        drop(st);
        crate::testing::remove_dir_retry(&dir);
    }

    /// One writer takes every frame's single saves in order: a frame's
    /// save waiting behind another frame's slow write is taken from it
    /// by a save made on the window's thread, which does not wait for
    /// the slow one, and is what stays on disk.
    #[test]
    fn a_save_made_here_takes_its_file_from_the_writers_queue() {
        let (_app, state, files, dir) = three("single-now", 0.1, 0.5);
        let mut st = state.borrow_mut();
        let gate = slow_at(&files[0]);
        HOLD.set(true);
        crate::sidecars::save_file(&mut st, 0);
        gate.wait_entered(1);
        crate::sidecars::save_file(&mut st, 1);
        st.sidecars[1].record(exposed(0.8));
        assert!(
            !waited(&gate, || assert!(crate::sidecars::save_file_now(
                &mut st, 1
            ))),
            "the save here waited on another frame's write"
        );
        assert_eq!(on_disk(&files[1]), 0.8);
        HOLD.set(false);
        gate.release();
        assert!(finish(&mut st, None));
        assert_eq!(on_disk(&files[0]), 0.5);
        assert_eq!(on_disk(&files[1]), 0.8);
        assert!(!kept_aside(&files[1]));
        drop(st);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A single save that fails says so when it lands, as a save on the
    /// window's thread said it at once: the status line's word and the
    /// note; saved again once the folder takes it, both go.
    #[test]
    fn a_single_save_that_fails_is_said_when_it_lands() {
        let (app, state, dir, missing) = crate::sidecars::tests::unwritable("single-fails", 1);
        let mut st = state.borrow_mut();
        HOLD.set(true);
        write_sidecar(&mut st, 0);
        wait_moved(&st);
        assert_eq!(app.get_status(), "", "said before it landed");
        HOLD.set(false);
        assert!(finish(&mut st, None));
        assert_eq!(
            app.get_status(),
            "the edit of IMG_0000.CR3 is not saved; see the log"
        );
        assert_eq!(app.get_sync_note(), "1 edit not saved");
        std::fs::create_dir_all(&missing).expect("the folder");
        write_sidecar(&mut st, 0);
        assert_eq!(app.get_sync_note(), "");
        assert!(st.work.unsaved.edits.is_empty());
        assert_eq!(on_disk(&st.files[0]), 0.5);
        drop(st);
        crate::testing::remove_scratch(state, &dir);
    }

    /// The quit waits for a single save while its share answers, and
    /// gives up on one that does not, within its bound, the saves queued
    /// behind it on the writer not waited for again; the file keeps its
    /// old sidecar.
    #[test]
    fn the_quit_waits_for_a_slow_single_save_and_not_for_a_hung_one() {
        let (_app, state, files, dir) = three("single-quit", 0.1, 0.5);
        let mut st = state.borrow_mut();
        let gate = slow_at(&files[0]);
        HOLD.set(true);
        crate::sidecars::save_file(&mut st, 0);
        crate::sidecars::save_file(&mut st, 1);
        crate::sidecars::save_file(&mut st, 2);
        gate.wait_entered(1);
        let began = Instant::now();
        crate::panel::startup::save_at_quit(&mut st, Edit::default(), Duration::from_millis(200));
        assert!(
            began.elapsed() < Duration::from_secs(3),
            "{:?}",
            began.elapsed()
        );
        assert!(out(&st));
        assert_eq!(on_disk(&files[0]), 0.1);
        // The share answers while the quit waits.
        let answer = {
            let gate = Arc::clone(&gate);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(100));
                gate.release();
            })
        };
        assert!(finish(&mut st, Some(crate::sync::QUIT_WRITE_WAIT)));
        answer.join().unwrap();
        HOLD.set(false);
        for f in &files {
            assert_eq!(on_disk(f), 0.5);
        }
        drop(st);
        crate::testing::remove_dir_retry(&dir);
    }

    /// Leaving the folder waits for a single save still being written,
    /// so the list read after never takes the file it had not renamed.
    #[test]
    fn leaving_the_folder_waits_for_a_single_save() {
        let dir =
            std::env::temp_dir().join(format!("greycard-single-leave-{}", std::process::id()));
        crate::testing::remove_dir_retry(&dir);
        std::fs::create_dir_all(&dir).expect("a temp dir");
        let files = vec![dir.join("IMG_0000.CR3")];
        let app = window(1);
        let (state, worker) = state_for(&app, files.clone());
        let gate = slow_at(&files[0]);
        {
            let mut st = state.borrow_mut();
            st.window.write_sidecars = true;
            st.window.placement = Placement::Beside;
            st.sidecars[0].meta.rating = 4;
            HOLD.set(true);
            write_sidecar(&mut st, 0);
        }
        gate.wait_entered(1);
        let answer = {
            let gate = Arc::clone(&gate);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(100));
                gate.release();
            })
        };
        let elsewhere = vec![dir.join("other").join("IMG_0100.CR3")];
        crate::roots::open_listing(
            &state,
            &app,
            &worker,
            crate::roots::Listing::Files(elsewhere),
            crate::roots::Select::Row(0),
        );
        answer.join().unwrap();
        HOLD.set(false);
        assert!(!out(&state.borrow()));
        let back = Sidecar::load_as_file(&files[0]).unwrap().expect("written");
        assert_eq!(back.meta.rating, 4);
        crate::testing::remove_scratch(state, &dir);
    }

    /// The XMP beside `raw` and the mark of what it holds.
    fn xmp_beside(raw: &Path) -> (String, xmp::Adopted) {
        let path = raw.with_extension("xmp");
        let bytes = std::fs::read(&path).expect("the XMP");
        (
            String::from_utf8_lossy(&bytes).into_owned(),
            xmp::Adopted::of(&path, &bytes),
        )
    }

    /// A rating (with its XMP) in its rename on a slow share; a second
    /// rating and then a slider's rest (no XMP of its own) queued behind
    /// it. The second rating is never written, and the slider's save,
    /// which takes its place, writes the XMP it owed: the XMP says the
    /// second rating, and the sidecar names the XMP that is there, so
    /// the next read takes nothing from it over the sidecar.
    #[test]
    fn a_save_in_the_place_of_a_rating_writes_its_xmp() {
        let (_app, state, files, dir) = three("single-xmp", 0.1, 0.5);
        let mut st = state.borrow_mut();
        st.window.xmp_sidecars = true;
        st.sidecars[0].meta.rating = 2;
        crate::sidecars::write_file(&mut st, 0);
        assert!(
            xmp_beside(&files[0])
                .0
                .contains("<xmp:Rating>2</xmp:Rating>")
        );
        let gate = slow_at(&files[0]);
        HOLD.set(true);
        st.sidecars[0].meta.rating = 3;
        crate::sidecars::write_file(&mut st, 0);
        gate.wait_entered(1);
        st.sidecars[0].meta.rating = 4;
        crate::sidecars::write_file(&mut st, 0);
        st.sidecars[0].record(exposed(0.7));
        crate::sidecars::save_file(&mut st, 0);
        gate.release();
        HOLD.set(false);
        assert!(finish(&mut st, None));
        assert_eq!(gate.passed(), 2, "the second rating was never written");
        let back = Sidecar::load_as_file(&files[0]).unwrap().unwrap();
        assert_eq!(back.meta.rating, 4);
        assert_eq!(back.current().light.exposure, 0.7);
        let (text, mark) = xmp_beside(&files[0]);
        assert!(text.contains("<xmp:Rating>4</xmp:Rating>"), "{text}");
        assert_eq!(
            back.xmp,
            Some(mark.clone()),
            "the sidecar names the XMP there"
        );
        assert_eq!(st.sidecars[0].xmp, Some(mark));
        assert!(st.work.saves.xmp_owed.is_empty());
        // A slider's rest behind a rating whose XMP holds what it had:
        // its sidecar names the XMP the rating wrote, carried to it.
        let gate = slow_at(&files[0]);
        HOLD.set(true);
        st.sidecars[0].meta.rating = 5;
        crate::sidecars::write_file(&mut st, 0);
        gate.wait_entered(1);
        st.sidecars[0].record(exposed(0.9));
        crate::sidecars::save_file(&mut st, 0);
        gate.release();
        HOLD.set(false);
        assert!(finish(&mut st, None));
        let back = Sidecar::load_as_file(&files[0]).unwrap().unwrap();
        let (text, mark) = xmp_beside(&files[0]);
        assert!(text.contains("<xmp:Rating>5</xmp:Rating>"), "{text}");
        assert_eq!(back.xmp, Some(mark));
        assert!(!kept_aside(&files[0]));
        drop(st);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A share that stops answering holds its own root's saves and no
    /// other's: a save of a frame elsewhere lands while the first is
    /// held before its temporary file is written, and the wait gives up
    /// on the held one alone.
    #[test]
    fn a_held_write_on_one_root_does_not_delay_another() {
        let dir =
            std::env::temp_dir().join(format!("greycard-single-roots-{}", std::process::id()));
        crate::testing::remove_dir_retry(&dir);
        let files = vec![
            dir.join("share").join("IMG_0000.CR3"),
            dir.join("local").join("IMG_0001.CR3"),
        ];
        for f in &files {
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        }
        let app = window(2);
        let (state, _worker) = state_for(&app, files.clone());
        let mut st = state.borrow_mut();
        st.window.write_sidecars = true;
        st.window.placement = Placement::Beside;
        st.views.library.roots =
            greycard_library::Roots::from_list(vec![dir.join("share"), dir.join("local")]);
        let gate = slow_where(&files[0], At::Stage);
        HOLD.set(true);
        st.sidecars[0].record(exposed(0.3));
        crate::sidecars::save_file(&mut st, 0);
        gate.wait_entered(1);
        st.sidecars[1].record(exposed(0.6));
        crate::sidecars::save_file(&mut st, 1);
        let began = Instant::now();
        assert!(!finish(&mut st, Some(Duration::from_millis(300))));
        assert!(
            began.elapsed() < Duration::from_secs(3),
            "{:?}",
            began.elapsed()
        );
        assert_eq!(on_disk(&files[1]), 0.6, "the other root's save landed");
        assert!(!held(&st, &files[1]));
        assert!(held(&st, &files[0]));
        assert!(Sidecar::find(&files[0]).is_none(), "nothing written yet");
        gate.release();
        HOLD.set(false);
        assert!(finish(&mut st, None));
        assert_eq!(on_disk(&files[0]), 0.3);
        drop(st);
        crate::testing::remove_scratch(state, &dir);
    }

    /// A writer's thread that dies outside its guard: its save says
    /// for itself that it failed, with nothing waiting on it, so the
    /// event loop's landing (here called as it would be) holds the edit
    /// not saved; and the next save goes to a new writer, which writes
    /// it.
    #[test]
    fn a_save_whose_writer_died_is_held_not_saved_and_the_next_written() {
        let (app, state, files, dir) = three("single-dies", 0.1, 0.5);
        let mut st = state.borrow_mut();
        dies_on(&files[0]);
        HOLD.set(true);
        crate::sidecars::save_file(&mut st, 0);
        let (id, done) = {
            let (id, o) = st.work.saves.out.iter().next().expect("out");
            (*id, Arc::clone(&o.done))
        };
        let deadline = Instant::now() + Duration::from_secs(20);
        while done.lock().unwrap().is_none() {
            assert!(Instant::now() < deadline, "the lost save said nothing");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(matches!(
            done.lock().unwrap().as_deref(),
            Some([Done {
                outcome: Outcome::Failed(..),
                ..
            }])
        ));
        land(&mut st, id);
        assert!(!out(&st));
        assert!(st.work.unsaved.edits.contains(&files[0]));
        assert_eq!(app.get_sync_note(), "1 edit not saved");
        assert_eq!(on_disk(&files[0]), 0.1);
        st.sidecars[1].record(exposed(0.8));
        crate::sidecars::save_file(&mut st, 1);
        HOLD.set(false);
        assert!(finish(&mut st, None));
        assert_eq!(on_disk(&files[1]), 0.8, "written by a new writer");
        drop(st);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A rating's save taken back by a save made here before it wrote
    /// its XMP (a look renamed while it waited): the save here writes
    /// the XMP it owed, and the sidecar names it.
    #[test]
    fn a_save_made_here_writes_the_xmp_a_save_taken_back_owed() {
        let (_app, state, files, dir) = three("single-owed", 0.1, 0.5);
        let mut st = state.borrow_mut();
        st.window.xmp_sidecars = true;
        st.sidecars[0].meta.rating = 2;
        crate::sidecars::write_file(&mut st, 0);
        let gate = slow_where(&files[0], At::Stage);
        HOLD.set(true);
        st.sidecars[0].meta.rating = 3;
        crate::sidecars::write_file(&mut st, 0);
        gate.wait_entered(1);
        assert!(crate::sidecars::save_file_now(&mut st, 0));
        let (text, mark) = xmp_beside(&files[0]);
        assert!(text.contains("<xmp:Rating>3</xmp:Rating>"), "{text}");
        assert!(st.work.saves.xmp_owed.is_empty());
        let back = Sidecar::load_as_file(&files[0]).unwrap().unwrap();
        assert_eq!(back.xmp, Some(mark));
        gate.release();
        HOLD.set(false);
        assert!(finish(&mut st, None));
        assert!(
            xmp_beside(&files[0])
                .0
                .contains("<xmp:Rating>3</xmp:Rating>")
        );
        assert!(!kept_aside(&files[0]));
        drop(st);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A save made here (a look renamed) while a rest's save is in its
    /// rename waits for the rename, and then knows the file as the rest
    /// left it, though the writer has not gone on past its gate: it
    /// writes over it, reading nothing and keeping nothing aside.
    #[test]
    fn a_save_here_behind_a_rename_knows_the_file_it_left() {
        let (app, state, files, dir) = three("single-race", 0.1, 0.5);
        let mut st = state.borrow_mut();
        let rename = slow_where(&files[0], At::Rename);
        let after = slow_where(&files[0], At::Committed);
        HOLD.set(true);
        st.sidecars[0].record(exposed(0.6));
        crate::sidecars::save_file(&mut st, 0);
        rename.wait_entered(1);
        let answer = {
            let rename = Arc::clone(&rename);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(100));
                rename.release();
            })
        };
        st.sidecars[0].record(exposed(0.7));
        let reads = greycard_edit::changed_reads();
        assert!(crate::sidecars::save_file_now(&mut st, 0));
        answer.join().unwrap();
        after.wait_entered(1);
        assert_eq!(
            greycard_edit::changed_reads(),
            reads,
            "the rest's file read as another's"
        );
        assert_eq!(on_disk(&files[0]), 0.7);
        assert!(!kept_aside(&files[0]));
        assert_eq!(app.get_status(), "");
        after.release();
        HOLD.set(false);
        assert!(finish(&mut st, None));
        assert_eq!(on_disk(&files[0]), 0.7);
        drop(st);
        crate::testing::remove_dir_retry(&dir);
    }

    /// Leaving the folder while a save of it is held by a share that
    /// stopped answering: the change waits for so long only, and the
    /// edit is said not saved as it is let go with the list; the write
    /// still lands if the share answers after.
    #[test]
    fn leaving_the_folder_gives_up_on_a_hung_save() {
        let dir = std::env::temp_dir().join(format!("greycard-single-hung-{}", std::process::id()));
        crate::testing::remove_dir_retry(&dir);
        std::fs::create_dir_all(&dir).expect("a temp dir");
        let files = vec![dir.join("IMG_0000.CR3")];
        let app = window(1);
        let (state, worker) = state_for(&app, files.clone());
        let gate = slow_where(&files[0], At::Stage);
        {
            let mut st = state.borrow_mut();
            st.window.write_sidecars = true;
            st.window.placement = Placement::Beside;
            st.sidecars[0].meta.rating = 4;
            HOLD.set(true);
            write_sidecar(&mut st, 0);
        }
        gate.wait_entered(1);
        let began = Instant::now();
        let elsewhere = vec![dir.join("other").join("IMG_0100.CR3")];
        crate::roots::open_listing(
            &state,
            &app,
            &worker,
            crate::roots::Listing::Files(elsewhere),
            crate::roots::Select::Row(0),
        );
        let took = began.elapsed();
        assert!(
            took < crate::sidecars::LEAVE_WRITE_WAIT + Duration::from_secs(3),
            "{took:?}"
        );
        // Said not saved, though the open's word is the one on the line
        // after; put back, as it stood.
        let word = state
            .borrow()
            .work
            .unsaved
            .said_line()
            .expect("said")
            .to_string();
        assert_eq!(word, "the edit of IMG_0000.CR3 is not saved; see the log");
        assert!(state.borrow().work.unsaved.edits.contains(&files[0]));
        app.set_status(word.into());
        gate.release();
        HOLD.set(false);
        assert!(finish(&mut state.borrow_mut(), None));
        let back = Sidecar::load_as_file(&files[0]).unwrap().expect("written");
        assert_eq!(back.meta.rating, 4);
        // Landed after all: not saved no more, and the word comes off.
        assert!(state.borrow().work.unsaved.edits.is_empty());
        assert_eq!(app.get_sync_note(), "");
        assert_eq!(app.get_status(), "");
        crate::testing::remove_scratch(state, &dir);
    }

    /// A frame let go with the list while its save was held by a share
    /// that stopped answering is said lost; the save landing after all
    /// takes that word back.
    #[test]
    fn a_late_landing_of_a_frame_let_go_takes_back_the_lost_word() {
        let (app, state, files, dir) = three("single-let-go", 0.1, 0.5);
        let mut st = state.borrow_mut();
        let gate = slow_where(&files[0], At::Stage);
        HOLD.set(true);
        crate::sidecars::save_file(&mut st, 0);
        gate.wait_entered(1);
        assert!(!finish_leaving(&mut st, Duration::from_millis(200)));
        assert!(st.work.unsaved.edits.contains(&files[0]));
        // The list replaced by another folder's, as an open does.
        st.files.clear();
        st.sidecars.clear();
        st.from_row.clear();
        crate::sidecars::listed(&mut st);
        assert!(st.work.unsaved.edits.is_empty());
        assert!(st.work.unsaved.let_go.contains(&files[0]));
        let word = st.work.unsaved.said_line().expect("said").to_string();
        assert_eq!(app.get_status(), word.as_str());
        gate.release();
        HOLD.set(false);
        assert!(finish(&mut st, None));
        assert_eq!(on_disk(&files[0]), 0.5);
        assert!(st.work.unsaved.let_go.is_empty());
        assert_eq!(app.get_status(), "", "the word that it was lost stood");
        drop(st);
        crate::testing::remove_dir_retry(&dir);
    }

    /// The word that edits were let go names one whose save failed
    /// outright and one whose save hung: the hung one landing after all
    /// leaves the word, the other's edit being lost all the same.
    #[test]
    fn the_lost_word_stays_while_another_it_names_is_lost() {
        let (app, state, files, dir) = three("single-let-go-two", 0.1, 0.5);
        let mut st = state.borrow_mut();
        crate::sidecars::failed(&mut st, &files[1], Why::Other);
        let gate = slow_where(&files[0], At::Stage);
        HOLD.set(true);
        crate::sidecars::save_file(&mut st, 0);
        gate.wait_entered(1);
        assert!(!finish_leaving(&mut st, Duration::from_millis(200)));
        st.files.clear();
        st.sidecars.clear();
        st.from_row.clear();
        crate::sidecars::listed(&mut st);
        let word = st.work.unsaved.said_line().expect("said").to_string();
        assert!(word.contains("and 1 other"), "{word}");
        gate.release();
        HOLD.set(false);
        assert!(finish(&mut st, None));
        assert_eq!(on_disk(&files[0]), 0.5);
        assert!(st.work.unsaved.let_go.is_empty());
        assert_eq!(app.get_status(), word.as_str(), "the word came off");
        drop(st);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A save let go with the list that fails when it lands is lost as
    /// the word said: let go of, and the word stays.
    #[test]
    fn a_save_let_go_that_fails_when_it_lands_leaves_the_word() {
        let (app, state, files, dir) = three("single-let-go-fails", 0.1, 0.5);
        let mut st = state.borrow_mut();
        let gate = slow_where(&files[0], At::Stage);
        HOLD.set(true);
        crate::sidecars::save_file(&mut st, 0);
        gate.wait_entered(1);
        assert!(!finish_leaving(&mut st, Duration::from_millis(200)));
        st.files.clear();
        st.sidecars.clear();
        st.from_row.clear();
        crate::sidecars::listed(&mut st);
        let word = st.work.unsaved.said_line().expect("said").to_string();
        // The share gone before it answers: the write fails.
        crate::testing::remove_dir_retry(&dir);
        gate.release();
        HOLD.set(false);
        assert!(finish(&mut st, None));
        assert!(st.work.unsaved.let_go.is_empty());
        assert_eq!(app.get_status(), word.as_str());
        drop(st);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A save that joins another writer's save (its meta changed under
    /// it) leaves no record of what it wrote for the next save to take:
    /// the next save meets the file for itself.
    #[test]
    fn a_join_leaves_no_record_to_carry() {
        let (_app, state, files, dir) = three("single-join", 0.1, 0.5);
        let mut st = state.borrow_mut();
        let mut other = Sidecar::load_as_file(&files[0]).unwrap().unwrap();
        other.meta.rating = 5;
        let mut at = greycard_edit::sync::Stamp::now();
        at.at += 100;
        other
            .save_unchecked_stamped(&files[0], Placement::Beside, &at)
            .unwrap();
        assert!(
            st.work
                .saves
                .claims
                .carried
                .lock()
                .unwrap()
                .contains_key(&files[0])
        );
        crate::sidecars::save_file(&mut st, 0);
        let back = Sidecar::load_as_file(&files[0]).unwrap().unwrap();
        assert_eq!(back.meta.rating, 5, "joined");
        assert_eq!(back.current().light.exposure, 0.5);
        assert!(
            !st.work
                .saves
                .claims
                .carried
                .lock()
                .unwrap()
                .contains_key(&files[0])
        );
        drop(st);
        crate::testing::remove_dir_retry(&dir);
    }
}
