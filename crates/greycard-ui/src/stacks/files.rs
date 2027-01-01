//! The stacks' files and their one writer, a thread of its own: each
//! write waits for the disk to have it, and an action over a few hundred
//! stacks would hold the window for seconds.
//!
//! The window changes its list at once and sends what to write and what
//! to delete; the thread does each change whole before the next, so the
//! files end as the list does. Of a change, the writes go first and the
//! deletions after, so a crash between them leaves a frame in two stacks
//! (which the older of the two has) and none in no stack; and the copies
//! carried beside the frames follow the files. A quit waits for it while
//! it moves, and gives it up when it has stood still for a while: each
//! file is then the old one or the new, whole, and the changes not made
//! are lost.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

use greycard_library::carry::{Gone, Item};
use greycard_library::collections::{Stamp, stamp_of};
use greycard_library::stacks::{Stack, VERSION, file_of, read_stack};

use crate::carried::Carrier;

/// Most stacks' files written at once when many are.
const WRITERS: usize = 32;

/// The longest a wait stands on a disk that does nothing, as the
/// sidecars' saves have at a quit.
pub(super) const STALL: Duration = crate::sync::QUIT_WRITE_WAIT;

/// A change to the files: the stacks to write as they are now, those to
/// delete as they last were, and the writer of the carried copies.
pub(super) struct Change {
    pub(super) write: Vec<Stack>,
    pub(super) gone: Vec<Stack>,
    pub(super) carrier: Option<Arc<Carrier>>,
}

enum Job {
    Change(Change),
    /// The stacks of these ids let go by the window, found gone.
    Forget(Vec<String>),
    /// Answered once every change before it is done.
    Done(mpsc::Sender<()>),
    /// A call on the disk that does not return until the other end is
    /// let go ([`Files::hang_by_test`]).
    #[cfg(test)]
    Hang(mpsc::Receiver<()>),
}

/// The stacks found gone from the disk, for the window to let go of.
type Lost = Arc<Mutex<Vec<String>>>;

/// The deletions asked for and not yet kept by the carrier, by id.
type Going = Arc<Mutex<HashMap<String, Gone>>>;

fn held<T>(shared: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What came of one stack's write.
enum Wrote {
    Written(Stamp),
    /// Gone from the disk since it was read or written here.
    Lost,
    /// Not written: a later build's.
    Later,
    /// Not written: the disk refused.
    Refused,
}

/// The folder of the files, and each one's content hash as it was read
/// or last written here.
struct Disk {
    dir: PathBuf,
    stamps: HashMap<String, Stamp>,
    lost: Lost,
    going: Going,
    /// One more for each file written or deleted: how a wait tells a
    /// slow disk from one that does not answer.
    moved: Arc<AtomicU64>,
}

impl Disk {
    fn run(&mut self, job: Job) {
        match job {
            Job::Change(change) => self.change(change),
            Job::Forget(ids) => {
                for id in &ids {
                    self.stamps.remove(id);
                }
            }
            Job::Done(tx) => {
                let _ = tx.send(());
            }
            #[cfg(test)]
            Job::Hang(until) => {
                let _ = until.recv();
            }
        }
    }

    fn change(&mut self, change: Change) {
        #[cfg(test)]
        RUN_HERE.with(|n| n.set(n.get() + 1));
        let Change {
            write,
            mut gone,
            carrier,
        } = change;
        let wrote = self.write_all(&write);
        let mut carry = Vec::new();
        let mut refused = false;
        for (s, wrote) in write.into_iter().zip(wrote) {
            match wrote {
                Wrote::Written(stamp) => {
                    self.stamps.insert(s.id.clone(), stamp);
                    carry.push(s);
                }
                Wrote::Lost => held(&self.lost).push(s.id),
                Wrote::Later => {}
                Wrote::Refused => refused = true,
            }
        }
        // The frames of a stack deleted may be in one not written: the
        // files stay as they were, for the next launch, rather than lose
        // both.
        if refused && !gone.is_empty() {
            tracing::warn!(
                "stacks: {} not deleted, the stacks written with them refused",
                gone.len()
            );
            let mut going = held(&self.going);
            for s in &gone {
                going.remove(&s.id);
            }
            gone.clear();
        }
        if let Some(c) = &carrier
            && !gone.is_empty()
        {
            c.bury_all(gone.iter().map(gone_of).collect());
            self.moved.fetch_add(1, Ordering::Relaxed);
            let mut going = held(&self.going);
            for s in &gone {
                going.remove(&s.id);
            }
        }
        for s in &gone {
            self.stamps.remove(&s.id);
            let file = file_of(&self.dir, &s.id);
            match std::fs::remove_file(&file) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => tracing::warn!("stack {}: not deleted: {e}", file.display()),
            }
            self.moved.fetch_add(1, Ordering::Relaxed);
        }
        if let Some(c) = &carrier {
            for s in carry {
                c.put(Item::Stack(s));
            }
        }
    }

    /// Each stack's file, several at a time when there are many.
    fn write_all(&self, stacks: &[Stack]) -> Vec<Wrote> {
        let one = |s: &Stack| {
            let wrote = write(&self.dir, s, self.stamps.get(&s.id));
            self.moved.fetch_add(1, Ordering::Relaxed);
            wrote
        };
        if stacks.len() < 2 {
            return stacks.iter().map(one).collect();
        }
        std::thread::scope(|scope| {
            let threads: Vec<_> = stacks
                .chunks(stacks.len().div_ceil(WRITERS))
                .map(|some| scope.spawn(move || some.iter().map(one).collect::<Vec<_>>()))
                .collect();
            threads
                .into_iter()
                .flat_map(|t| t.join().expect("a stack's writer"))
                .collect()
        })
    }
}

/// Stack `s` written to its file, last read or written here as `had`. A
/// file changed on disk since (another editor, a hand) is taken as a
/// collection's is, less the join, a stack being an order and a top,
/// whole: one gone was unstacked there, and the stack goes here too
/// rather than come back; one a later build wrote is never written over;
/// one that will not read is kept beside itself as `.json.bad` first;
/// one that reads is written over. Each is said in the log.
fn write(dir: &Path, s: &Stack, had: Option<&Stamp>) -> Wrote {
    let file = file_of(dir, &s.id);
    if had.is_some() && !file.exists() {
        tracing::warn!(
            "stack {}: gone from the disk since it was read (unstacked elsewhere); \
             dropped here too",
            file.display()
        );
        return Wrote::Lost;
    }
    if let Some(now) = stamp_of(&file)
        && had != Some(&now)
    {
        match read_stack(&file) {
            Ok(f) if f.version > VERSION => {
                tracing::warn!(
                    "stack {}: a later build wrote it since; left alone",
                    file.display()
                );
                return Wrote::Later;
            }
            Ok(_) => tracing::warn!(
                "stack {}: changed on disk since it was read; ours written over it",
                file.display()
            ),
            Err(e) => {
                let aside = file.with_extension("json.bad");
                let kept = match std::fs::copy(&file, &aside) {
                    Ok(_) => format!("kept as {}", aside.display()),
                    Err(c) => format!("could not keep a copy ({c})"),
                };
                tracing::warn!(
                    "stack {}: changed on disk and unreadable ({e}); {kept}; ours written over it",
                    file.display()
                );
            }
        }
    }
    match s.write(dir) {
        Ok(stamp) => Wrote::Written(stamp),
        Err(e) => {
            tracing::warn!("stack not saved to {}: {e}", file.display());
            Wrote::Refused
        }
    }
}

fn gone_of(s: &Stack) -> Gone {
    Gone::of(&Item::Stack(s.clone()))
}

/// Who does the writing.
enum By {
    /// The caller, before the call returns: the tests', and a session's
    /// whose thread would not start.
    Caller(Disk),
    Thread {
        tx: mpsc::Sender<Job>,
        handle: std::thread::JoinHandle<()>,
    },
}

/// The window's handle on the files.
pub(super) struct Files {
    by: Option<By>,
    lost: Lost,
    going: Going,
    moved: Arc<AtomicU64>,
    /// A wait gave the disk up: the next asks once and goes on.
    stuck: Cell<bool>,
}

impl Files {
    /// The files in `dir`, read as `stamps`, written by the caller.
    pub(super) fn in_place(dir: PathBuf, stamps: HashMap<String, Stamp>) -> Files {
        let (lost, going) = (Lost::default(), Going::default());
        let moved = Arc::new(AtomicU64::new(0));
        let disk = Disk {
            dir,
            stamps,
            lost: lost.clone(),
            going: going.clone(),
            moved: moved.clone(),
        };
        Files {
            by: Some(By::Caller(disk)),
            lost,
            going,
            moved,
            stuck: Cell::new(false),
        }
    }

    /// The same, written on a thread; `wake` is called there after each
    /// job while stacks found gone from the disk are not yet let go of
    /// ([`Files::lost`]), so it must not wait for the window.
    pub(super) fn on_a_thread(mut self, wake: impl Fn() + Send + 'static) -> Files {
        let Some(By::Caller(disk)) = self.by.take() else {
            return self;
        };
        // The disk goes to the thread once there is one.
        let (hand, given) = mpsc::channel::<Disk>();
        let (tx, rx) = mpsc::channel::<Job>();
        let spawned = std::thread::Builder::new()
            .name("greycard stacks".into())
            .spawn(move || {
                let Ok(mut disk) = given.recv() else {
                    return;
                };
                for job in rx {
                    disk.run(job);
                    if !held(&disk.lost).is_empty() {
                        wake();
                    }
                }
            });
        self.by = Some(match spawned {
            Ok(handle) => {
                let _ = hand.send(disk);
                By::Thread { tx, handle }
            }
            Err(e) => {
                tracing::warn!("stacks: no writer ({e}); written by the window");
                By::Caller(disk)
            }
        });
        self
    }

    /// Whether a thread does the writing, and calls for what it finds
    /// gone.
    pub(super) fn threaded(&self) -> bool {
        matches!(self.by, Some(By::Thread { .. }))
    }

    fn send(&mut self, job: Job) {
        match &mut self.by {
            Some(By::Caller(disk)) => disk.run(job),
            Some(By::Thread { tx, .. }) => {
                if tx.send(job).is_err() {
                    tracing::warn!("stacks: the writer has gone; a change is not on the disk");
                }
            }
            None => {}
        }
    }

    /// The writer stopped, once the changes so far are made, as on a disk
    /// that does not answer: until what this hands back is dropped.
    #[cfg(test)]
    pub(super) fn hang_by_test(&mut self) -> mpsc::Sender<()> {
        let (go, until) = mpsc::channel();
        self.send(Job::Hang(until));
        go
    }

    pub(super) fn change(&mut self, change: Change) {
        if change.write.is_empty() && change.gone.is_empty() {
            return;
        }
        if change.carrier.is_some() {
            let gone = change.gone.iter().map(|s| (s.id.clone(), gone_of(s)));
            held(&self.going).extend(gone);
        }
        self.send(Job::Change(change));
    }

    /// Whether a deletion still on its way to the carrier has seen
    /// `item`: a copy a pass brings meanwhile is no new stack.
    pub(super) fn going(&self, item: &Item) -> bool {
        held(&self.going)
            .get(item.id())
            .is_some_and(|g| g.covers(item.lineage()))
    }

    /// The stacks found gone from the disk since this was last asked,
    /// the window's to let go of.
    pub(super) fn lost(&mut self) -> HashSet<String> {
        let ids = std::mem::take(&mut *held(&self.lost));
        if !ids.is_empty() {
            self.send(Job::Forget(ids.clone()));
        }
        ids.into_iter().collect()
    }

    /// Back once every change so far is on the disk, however long it
    /// takes while it moves: true. A disk that has done nothing for
    /// `stall` (a home on a share that does not answer) is given up,
    /// and said; the thread goes on alone while the process lives.
    pub(super) fn wait(&self, stall: Duration) -> bool {
        let Some(By::Thread { tx, .. }) = &self.by else {
            return true;
        };
        let (done, back) = mpsc::channel();
        if tx.send(Job::Done(done)).is_err() {
            return false;
        }
        let stall = if self.stuck.get() {
            Duration::ZERO
        } else {
            stall
        };
        let mut seen = self.moved.load(Ordering::Relaxed);
        let mut since = Instant::now();
        loop {
            match back.recv_timeout(Duration::from_millis(20)) {
                Ok(()) => {
                    self.stuck.set(false);
                    return true;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return false,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            let now = self.moved.load(Ordering::Relaxed);
            if now != seen {
                (seen, since) = (now, Instant::now());
            }
            if since.elapsed() >= stall {
                if !self.stuck.replace(true) {
                    tracing::warn!(
                        "stacks: the disk has not answered for {stall:?}; the last changes \
                         may not be on it"
                    );
                }
                return false;
            }
        }
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        let written = self.wait(STALL);
        if let Some(By::Thread { tx, handle }) = self.by.take() {
            drop(tx);
            if written {
                let _ = handle.join();
            }
        }
    }
}

#[cfg(test)]
thread_local! {
    /// The changes to the files made on this thread.
    static RUN_HERE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many changes to the files this thread has made itself.
#[cfg(test)]
pub(super) fn run_here() -> usize {
    RUN_HERE.with(std::cell::Cell::get)
}
