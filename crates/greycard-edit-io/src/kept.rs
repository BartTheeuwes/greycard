//! Files read whole and kept while they stand as they were: the look
//! tables ([`crate::looks`]) and the camera profiles
//! ([`crate::profiles`]), each within a room of its own.
//!
//! No lock is held while a file is looked at or read, so
//! [`Files::peek`], which the window's thread asks, never waits on a
//! disk; two threads after one file read it once.

use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::SystemTime;

use crate::disk::touched;

/// A file's clock and length, as it was read.
type Stamp = (Option<SystemTime>, u64);

/// A file as it stands: `None` for one that is not there.
fn stamp(path: &Path) -> Option<Stamp> {
    touched();
    // A pipe or a device an edit names is no file to read, and is never
    // opened: reading one may never end.
    std::fs::metadata(path)
        .ok()
        .filter(|m| m.is_file())
        .map(|m| (m.modified().ok(), m.len()))
}

struct Entry<T> {
    /// What it was read under: `None` for a file not there, which has
    /// been said once.
    stamp: Option<Stamp>,
    /// `None` for a file that would not read, said once too.
    value: Option<Arc<T>>,
    bytes: usize,
    used: u64,
}

struct Held<K, T> {
    read: HashMap<PathBuf, Entry<T>>,
    /// The files being read, each by one thread.
    reading: HashSet<PathBuf>,
    /// Which file a name last came to, `None` for none: what a name is
    /// answered by with nothing looked at.
    names: HashMap<K, Option<PathBuf>>,
    clock: u64,
}

/// The files of one kind, `K` what one is asked for by.
pub(crate) struct Files<K, T> {
    held: Mutex<Held<K, T>>,
    done: Condvar,
    /// What a log line calls one.
    what: &'static str,
    /// How many bytes are kept. The newest is, whatever its size.
    room: usize,
    size: fn(&T) -> usize,
}

/// How many files and names are kept at most, those not there included.
const COUNT: usize = 1024;

impl<K: Eq + Hash, T> Files<K, T> {
    pub(crate) fn new(what: &'static str, room: usize, size: fn(&T) -> usize) -> Self {
        Files {
            held: Mutex::new(Held {
                read: HashMap::new(),
                reading: HashSet::new(),
                names: HashMap::new(),
                clock: 0,
            }),
            done: Condvar::new(),
            what,
            room,
            size,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Held<K, T>> {
        self.held.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The file at `path`, read by `read` once and kept until it
    /// changes. One that is missing, or will not read, is remembered as
    /// such, so the warning is said once rather than on every develop.
    pub(crate) fn load<E: std::fmt::Display>(
        &self,
        path: &Path,
        read: impl FnOnce(&Path) -> Result<T, E>,
    ) -> Option<Arc<T>> {
        let now = loop {
            let now = stamp(path);
            let mut held = self.lock();
            held.clock += 1;
            let clock = held.clock;
            if let Some(e) = held.read.get_mut(path)
                && e.stamp == now
            {
                e.used = clock;
                return e.value.clone();
            }
            if held.reading.insert(path.to_path_buf()) {
                break now;
            }
            while held.reading.contains(path) {
                held = self.done.wait(held).unwrap_or_else(|e| e.into_inner());
            }
        };
        // Freed however the read ends, a panic included.
        let _reading = Reading { files: self, path };
        let value = match now {
            None => {
                log::warn!("{} {}: it is not there", self.what, path.display());
                None
            }
            Some(_) => {
                touched();
                #[cfg(any(test, feature = "testing"))]
                stall::wait(path);
                match read(path) {
                    Ok(value) => Some(Arc::new(value)),
                    Err(e) => {
                        log::warn!("{} {}: {e}", self.what, path.display());
                        None
                    }
                }
            }
        };
        let mut held = self.lock();
        held.clock += 1;
        let entry = Entry {
            stamp: now,
            bytes: value.as_deref().map_or(0, self.size),
            value: value.clone(),
            used: held.clock,
        };
        held.read.insert(path.to_path_buf(), entry);
        // The one read longest ago goes first, never the newest.
        while held.read.len() > 1
            && (held.read.len() > COUNT
                || held.read.values().map(|e| e.bytes).sum::<usize>() > self.room)
        {
            let Some(oldest) = held
                .read
                .iter()
                .min_by_key(|(_, e)| e.used)
                .map(|(p, _)| p.clone())
            else {
                break;
            };
            held.read.remove(&oldest);
        }
        value
    }

    /// `name` has come to the file at `path`, or to none.
    pub(crate) fn named(&self, name: K, path: Option<PathBuf>) {
        let mut held = self.lock();
        if held.names.len() >= COUNT {
            held.names.clear();
        }
        held.names.insert(name, path);
    }

    /// What `name` last came to, with nothing looked at on disk: `None`
    /// when that is not known, or its file is no longer kept. The file
    /// may have changed since.
    pub(crate) fn peek(&self, name: &K) -> Option<Option<Arc<T>>> {
        let mut held = self.lock();
        let Some(path) = held.names.get(name)?.clone() else {
            return Some(None);
        };
        held.clock += 1;
        let clock = held.clock;
        let e = held.read.get_mut(&path)?;
        e.used = clock;
        Some(e.value.clone())
    }

    /// Forget what has been read, so the next develop reads it again.
    pub(crate) fn forget(&self) {
        let mut held = self.lock();
        held.read.clear();
        held.names.clear();
    }

    /// Let go of each file whose clock or length moved since it was
    /// read, or that has gone or come. The files are looked at with the
    /// lock let go of; one read again meanwhile is kept.
    pub(crate) fn let_go_of_changed(&self) {
        let was: Vec<(PathBuf, Option<Stamp>)> = self
            .lock()
            .read
            .iter()
            .map(|(path, e)| (path.clone(), e.stamp))
            .collect();
        let changed: Vec<_> = was
            .into_iter()
            .filter(|(path, was)| stamp(path) != *was)
            .collect();
        let mut held = self.lock();
        for (path, was) in changed {
            if held.read.get(&path).is_some_and(|e| e.stamp == was) {
                held.read.remove(&path);
            }
        }
    }

    /// Whether the file at `path` is kept: with a value, or as one with
    /// none.
    #[cfg(test)]
    pub(crate) fn has(&self, path: &Path) -> Option<bool> {
        self.lock().read.get(path).map(|e| e.value.is_some())
    }
}

struct Reading<'a, K: Eq + Hash, T> {
    files: &'a Files<K, T>,
    path: &'a Path,
}

impl<K: Eq + Hash, T> Drop for Reading<'_, K, T> {
    fn drop(&mut self) {
        self.files.lock().reading.remove(self.path);
        self.files.done.notify_all();
    }
}

/// A read that does not return, for a test: a share that hangs.
#[cfg(any(test, feature = "testing"))]
pub mod stall {
    use super::*;

    static STALLED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
    static MOVED: Condvar = Condvar::new();

    /// While it is held, a read of the file waits after it has begun.
    pub struct Stall(PathBuf);

    pub fn reads_of(path: &Path) -> Stall {
        lock().push(path.to_path_buf());
        Stall(path.to_path_buf())
    }

    impl Drop for Stall {
        fn drop(&mut self) {
            lock().retain(|path| *path != self.0);
            MOVED.notify_all();
        }
    }

    fn lock() -> MutexGuard<'static, Vec<PathBuf>> {
        STALLED.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// How long a read is held at most: a test that waits on the read it
    /// holds fails, and does not hang the suite.
    const LONGEST: std::time::Duration = std::time::Duration::from_secs(30);

    pub(super) fn wait(path: &Path) {
        let since = std::time::Instant::now();
        let mut stalled = lock();
        while stalled.iter().any(|p| p == path) {
            let left = LONGEST.saturating_sub(since.elapsed());
            if left.is_zero() {
                drop(stalled);
                panic!("{}: held {LONGEST:?} and not let go", path.display());
            }
            stalled = MOVED
                .wait_timeout(stalled, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(room: usize) -> Files<String, Vec<u8>> {
        Files::new("file", room, Vec::len)
    }

    fn scratch(what: &str) -> greycard_core::testing::Scratch {
        greycard_core::testing::Scratch::new(&format!("kept-{what}"))
    }

    /// The least lately used goes first, and one larger than the room
    /// is kept while it is the newest.
    #[test]
    fn what_is_kept_stays_within_its_room() {
        let dir = scratch("room");
        let put = |name: &str, n: usize| {
            let path = dir.join(name);
            std::fs::write(&path, vec![1; n]).unwrap();
            path
        };
        let (a, b, c) = (put("a", 40), put("b", 40), put("c", 40));
        let files = files(100);
        let load = |path: &Path| files.load(path, |p| std::fs::read(p)).unwrap();
        let first = load(&a);
        load(&b);
        load(&a);
        load(&c);
        assert_eq!(
            [&a, &b, &c].map(|p| files.has(p)),
            [Some(true), None, Some(true)]
        );
        assert!(Arc::ptr_eq(&first, &load(&a)), "read once");
        let large = put("large", 500);
        load(&large);
        assert_eq!(files.has(&large), Some(true));
        assert_eq!(files.has(&a), None);
        load(&a);
        assert_eq!(files.has(&large), None);
    }

    /// Two threads after one file read it once; what is asked of memory
    /// meanwhile does not wait on the read, nor does another file.
    #[test]
    fn a_read_that_hangs_holds_only_who_asks_for_that_file() {
        let dir = scratch("hang");
        let (slow, other) = (dir.join("slow"), dir.join("other"));
        std::fs::write(&slow, b"slow").unwrap();
        std::fs::write(&other, b"other").unwrap();
        let files = Arc::new(files(1000));
        let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let hung = stall::reads_of(&slow);
        let threads: Vec<_> = (0..2)
            .map(|_| {
                let (files, reads, slow) = (files.clone(), reads.clone(), slow.clone());
                std::thread::spawn(move || {
                    files.load(&slow, |p| {
                        reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        std::fs::read(p)
                    })
                })
            })
            .collect();
        let since = std::time::Instant::now();
        while !files.lock().reading.contains(&slow) {
            assert!(since.elapsed().as_secs() < 30, "no thread read it");
            std::thread::yield_now();
        }
        assert!(files.peek(&"slow".into()).is_none());
        files.named("other".into(), Some(other.clone()));
        assert!(files.load(&other, |p| std::fs::read(p)).is_some());
        assert_eq!(**files.peek(&"other".into()).unwrap().unwrap(), *b"other");
        drop(hung);
        let read: Vec<_> = threads
            .into_iter()
            .map(|t| t.join().unwrap().unwrap())
            .collect();
        assert!(Arc::ptr_eq(&read[0], &read[1]));
        assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    /// A read that panics is not held against the file.
    #[test]
    fn a_read_that_panics_leaves_the_file_to_the_next() {
        let dir = scratch("panic");
        let path = dir.join("a");
        std::fs::write(&path, b"a").unwrap();
        let files = files(1000);
        let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            files.load(&path, |_| -> std::io::Result<Vec<u8>> {
                panic!("on purpose")
            })
        }));
        assert!(read.is_err());
        assert!(files.load(&path, |p| std::fs::read(p)).is_some());
    }
}
