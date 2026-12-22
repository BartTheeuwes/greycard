//! Where model files live and how they arrive: a cache directory, a
//! download with a progress callback, resumed from where a dropped
//! connection left it, and a hash check before the file is trusted.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::registry::{File, Model, RETIRED, Retired, Runtime};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no cache directory: XDG_CACHE_HOME is not set and the platform names none")]
    NoCacheDir,
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("fetching {url}: {message}")]
    Http { url: String, message: String },
    #[error("{file} does not match its published hash: expected {expected}, got {got}")]
    Hash {
        file: String,
        expected: String,
        got: String,
    },
    /// The host's file is another length than the registry lists:
    /// another revision, not to be fetched again until they agree.
    #[error("{file} at {url} is {got}, not the {expected} bytes the registry lists")]
    Size {
        file: String,
        url: String,
        expected: u64,
        got: String,
    },
    #[error("{archive} {message}")]
    Archive { archive: String, message: String },
    /// The file's URL names no commit of its host yet
    /// ([`crate::registry::published`]); nothing was asked of it.
    #[error("{0} is not published yet")]
    Unpublished(String),
    /// The folder chosen for the store is not there (a drive
    /// unplugged): nothing is fetched into it, and nothing is made in
    /// its place.
    #[error("models folder {}: not found", .0.display())]
    NotFound(PathBuf),
    /// The fetch was stopped by its caller ([`crate::whole::fetch`]).
    #[error("stopped")]
    Stopped,
}

pub type Result<T> = std::result::Result<T, Error>;

/// Download progress for one file of a model.
#[derive(Debug, Clone, Copy)]
pub struct Progress {
    pub file: &'static str,
    pub done: u64,
    /// Zero when the server did not say.
    pub total: u64,
}

/// The model cache.
#[derive(Debug, Clone)]
pub struct Store {
    root: PathBuf,
    /// The folder is the user's choice ([`choose_user_folder`]): it
    /// must be there to be fetched into, never made.
    chosen: bool,
}

/// The folder the user chose for the store, over the cache's: none
/// for the cache's. Set by the editor and the command line from their
/// settings as they start, and by the editor again as it changes.
static CHOSEN: std::sync::RwLock<Option<PathBuf>> = std::sync::RwLock::new(None);

/// Counts the choices made, so a holder of the user's store knows to
/// look again ([`user_folder_generation`]).
static CHOSEN_TIMES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Make `folder` the user's store ([`Store::user`]), or the cache's
/// again with None. Nothing on disk is touched. On a thread that holds
/// a test's choice ([`choose_user_folder_for_test`]), that thread's
/// alone: a test never makes the choice every other thread reads.
pub fn choose_user_folder(folder: Option<PathBuf>) {
    #[cfg(any(test, feature = "testing"))]
    if TEST_CHOICE.with(|c| {
        let mut c = c.borrow_mut();
        let held = c.is_some();
        if held && *c != Some(folder.clone()) {
            *c = Some(folder.clone());
            CHOSEN_TIMES.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        held
    }) {
        return;
    }
    let mut chosen = CHOSEN.write().unwrap_or_else(|e| e.into_inner());
    if *chosen != folder {
        match &folder {
            Some(f) => log::info!("model store: the chosen folder {}", f.display()),
            None => log::info!("model store: the cache's folder"),
        }
        *chosen = folder;
        CHOSEN_TIMES.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// The folder the user chose, none for the cache's: on a thread that
/// holds a test's choice, that one.
pub fn chosen_user_folder() -> Option<PathBuf> {
    #[cfg(any(test, feature = "testing"))]
    if let Some(chosen) = TEST_CHOICE.with(|c| c.borrow().clone()) {
        return chosen;
    }
    CHOSEN.read().unwrap_or_else(|e| e.into_inner()).clone()
}

#[cfg(any(test, feature = "testing"))]
thread_local! {
    /// This thread's test's choice of folder, while it holds one
    /// ([`choose_user_folder_for_test`]).
    static TEST_CHOICE: std::cell::RefCell<Option<Option<PathBuf>>> =
        const { std::cell::RefCell::new(None) };
}

/// A store's root held past its first use (an off-card entry, a load
/// recording its outcome): the user's store as it is when the user's
/// folder was chosen again since, where the root was the user's store
/// when taken; any other root, a test's, stays its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HeldRoot {
    root: PathBuf,
    /// The choice it was the user's store under, if it was.
    user_at: Option<u64>,
}

impl HeldRoot {
    pub(crate) fn new(root: &Path) -> Self {
        let at = user_folder_generation();
        let user = Store::user().is_ok_and(|s| s.root == root);
        Self {
            root: root.to_path_buf(),
            user_at: user.then_some(at),
        }
    }

    /// The root to write to now.
    pub(crate) fn now(&self) -> PathBuf {
        match self.user_at {
            Some(at) if at != user_folder_generation() => {
                Store::user().map_or_else(|_| self.root.clone(), |s| s.root)
            }
            _ => self.root.clone(),
        }
    }
}

/// Changes at each choice of another folder: a holder of the user's
/// store asks again when it moves.
pub fn user_folder_generation() -> u64 {
    CHOSEN_TIMES.load(std::sync::atomic::Ordering::SeqCst)
}

/// Whether a record may make `root` to be written in: not when it is
/// the folder the user chose and that folder is not found, which would
/// make it on whatever drive is there in its place.
pub(crate) fn may_make(root: &Path) -> bool {
    chosen_user_folder()
        .is_none_or(|c| c != root || Store::user_in(Some(c)).is_ok_and(|s| s.found()))
}

/// The file that marks a folder chosen for the models
/// ([`Store::mark`]): a mount point left empty by its drive has none.
pub const MARK: &str = ".greycard-models";

/// A test's choice of the user's folder ([`choose_user_folder`]),
/// seen on its own thread only ([`chosen_user_folder`]); the tests that
/// make one wait for each other, and the choice goes when it drops, a
/// panic included.
#[cfg(any(test, feature = "testing"))]
#[doc(hidden)]
pub struct ChoiceForTest(#[allow(dead_code)] std::sync::MutexGuard<'static, ()>);

#[cfg(any(test, feature = "testing"))]
impl Drop for ChoiceForTest {
    fn drop(&mut self) {
        TEST_CHOICE.with(|c| *c.borrow_mut() = None);
        CHOSEN_TIMES.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Choose `folder` for a test, on this thread, until the guard drops.
#[cfg(any(test, feature = "testing"))]
#[doc(hidden)]
pub fn choose_user_folder_for_test(folder: Option<PathBuf>) -> ChoiceForTest {
    static TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let held = TESTS.lock().unwrap_or_else(|e| e.into_inner());
    TEST_CHOICE.with(|c| *c.borrow_mut() = Some(folder));
    CHOSEN_TIMES.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    ChoiceForTest(held)
}

impl Store {
    /// The user's store: the folder chosen ([`choose_user_folder`]),
    /// else the cache's ([`Store::default_user`]). A chosen folder that
    /// is not there is still the store, with nothing in it
    /// ([`Store::found`]): never the cache's in its place.
    pub fn user() -> Result<Self> {
        Self::user_in(chosen_user_folder())
    }

    /// The store in `folder`, chosen by the user, or the cache's for
    /// None.
    pub fn user_in(folder: Option<PathBuf>) -> Result<Self> {
        match folder {
            Some(root) => Ok(Self { root, chosen: true }),
            None => Self::default_user(),
        }
    }

    /// The cache's store: `$XDG_CACHE_HOME/greycard/models` when that
    /// is set, else `greycard/models` under the platform's cache
    /// directory: `~/.cache` on Linux, `~/Library/Caches` on macOS,
    /// `%LOCALAPPDATA%` on Windows.
    pub fn default_user() -> Result<Self> {
        let base = cache_home().ok_or(Error::NoCacheDir)?;
        Ok(Self::at(base.join("greycard").join("models")))
    }

    /// Whether the folder is the user's choice.
    pub fn chosen(&self) -> bool {
        self.chosen
    }

    /// Whether the store can be fetched into: a chosen folder must be
    /// there (an absolute path to a directory) and be the one chosen,
    /// carrying its mark ([`Store::mark`]) or something of the models',
    /// so an empty mount point whose drive is gone is not taken for it;
    /// the cache's is made as it is wanted.
    pub fn found(&self) -> bool {
        !self.chosen
            || (self.root.is_absolute()
                && self.root.is_dir()
                && (self.root.join(MARK).is_file() || self.holds_any()))
    }

    /// Mark the folder as the one chosen for the models, for
    /// [`Store::found`] to know it again: written when it is chosen and
    /// when a move into it lands. A mark that is not a plain file (a link
    /// carried in with a folder shared, synced, or unpacked) is refused,
    /// never followed: what it points at is left alone.
    pub fn mark(&self) -> std::io::Result<()> {
        let path = self.root.join(MARK);
        let mut open = std::fs::OpenOptions::new();
        open.write(true);
        match std::fs::symlink_metadata(&path) {
            Ok(m) if m.is_file() => open.truncate(true),
            Ok(_) => {
                return Err(std::io::Error::other(format!(
                    "{} is not a plain file",
                    path.display()
                )));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => open.create_new(true),
            Err(e) => return Err(e),
        };
        open.open(&path)?
            .write_all(b"greycard keeps its models in this folder.\n")
    }

    /// Every fetch lock of the store's registry files held, waiting on
    /// none: for a move, so no fetch in this process or another writes
    /// here meanwhile. The name of one being fetched is the error. Where
    /// files cannot be locked, it goes on without, as a fetch does.
    pub fn hold_every_fetch(&self) -> std::result::Result<Vec<std::fs::File>, String> {
        let mut parts: Vec<PathBuf> = Vec::new();
        for m in crate::registry::MODELS {
            let dir = self.dir(m);
            for f in m.files.iter().chain(crate::registry::core_ml_file(m)) {
                parts.push(part_path(&dir, f));
            }
        }
        for r in crate::registry::kept_runtimes() {
            parts.push(part_path(&self.runtime_dir(r), &r.archive));
        }
        parts.sort();
        parts.dedup();
        let mut held = Vec::new();
        for part in parts {
            let lock = match self.lock_file(&part) {
                Ok(lock) => lock,
                Err(e) => {
                    log::warn!("model store: moving without a lock: {e}");
                    continue;
                }
            };
            match lock.try_lock() {
                Ok(()) => held.push(lock),
                Err(std::fs::TryLockError::WouldBlock) => {
                    return Err(format!("{} is being downloaded", part.display()));
                }
                Err(std::fs::TryLockError::Error(e)) => {
                    log::warn!("model store: moving without a lock: {e}");
                }
            }
        }
        Ok(held)
    }

    /// [`Store::found`], as the error a fetch fails with.
    fn ready(&self) -> Result<()> {
        if self.found() {
            Ok(())
        } else {
            Err(Error::NotFound(self.root.clone()))
        }
    }

    /// The [`RETIRED`] files removed from the user's store on a thread
    /// of its own, since hashing one takes a while, and its old parts
    /// ([`Store::sweep_parts`], only where the folder is greycard's):
    /// for the editor and the CLI to call once as they start, and never
    /// a test.
    pub fn sweep_user_in_background() {
        let spawned = std::thread::Builder::new()
            .name("model store sweep".into())
            .spawn(|| {
                if let Ok(store) = Self::user() {
                    store.sweep(RETIRED);
                    store.sweep_parts(PART_KEPT_FOR);
                }
            });
        if let Err(e) = spawned {
            log::warn!("model store: no thread to sweep it on: {e}");
        }
    }

    /// Remove the `retired` files that are here at their size and
    /// hash, each logged with its size, and a retired model's
    /// directory with them when nothing but its license note is left.
    /// A file of the same name that is not the one listed is kept.
    /// What was removed, and its size.
    pub fn sweep(&self, retired: &[Retired]) -> Vec<(PathBuf, u64)> {
        let mut removed = Vec::new();
        for r in retired {
            let plain = |p: &str| {
                let mut c = Path::new(p).components();
                matches!(c.next(), Some(std::path::Component::Normal(_))) && c.next().is_none()
            };
            debug_assert!(plain(r.dir) && plain(r.file.name), "{r:?}");
            let dir = self.root.join(r.dir);
            let path = dir.join(r.file.name);
            if !std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() == r.file.bytes) {
                continue;
            }
            let hashed = std::fs::File::open(&path).and_then(|mut f| {
                let mut hasher = Sha256::new();
                std::io::copy(&mut f, &mut hasher)?;
                Ok(hex(&hasher.finalize()))
            });
            if !hashed.is_ok_and(|h| h == r.file.sha256) {
                continue;
            }
            match std::fs::remove_file(&path) {
                Ok(()) => {
                    log::info!(
                        "model store: removed {}, a retired model's file ({:.0} MB)",
                        path.display(),
                        r.file.bytes as f64 / 1e6
                    );
                    removed.push((path, r.file.bytes));
                }
                Err(e) => log::warn!(
                    "model store: {} is retired, not removed: {e}",
                    path.display()
                ),
            }
            let others = std::fs::read_dir(&dir).map(|entries| {
                entries
                    .flatten()
                    .filter(|e| e.file_name() != "LICENSE.txt")
                    .count()
            });
            if others.is_ok_and(|n| n == 0) {
                let _ = std::fs::remove_file(dir.join("LICENSE.txt"));
                let _ = std::fs::remove_dir(&dir);
            }
        }
        removed
    }

    /// Remove the parts in a model's or runtime's directory that no
    /// fetch has written to for `older_than`: one begun for a file the
    /// registry no longer lists, or for a model never asked for again,
    /// would otherwise sit in the cache for good. A part whose fetch is
    /// under way ([`Store::hold`]) is left, its lock held while it is
    /// removed. The lock files themselves stay: they are empty, and
    /// removing one could let two fetchers each lock a file of its name.
    /// Only greycard's folders are looked in: a chosen folder must carry
    /// the mark ([`Store::mark`]), the cache's is greycard's by its path,
    /// and in either only the folders greycard makes are swept (each
    /// model's, each runtime's and plugin's, and each [`RETIRED`]
    /// model's), never another program's beside them. What was removed.
    pub fn sweep_parts(&self, older_than: std::time::Duration) -> Vec<PathBuf> {
        let mut removed = Vec::new();
        if self.chosen && !(self.root.is_absolute() && self.root.join(MARK).is_file()) {
            log::warn!(
                "model store: {} not swept: it has no {MARK}, so it may not be greycard's",
                self.root.display()
            );
            return removed;
        }
        let mut dirs: Vec<PathBuf> = crate::registry::MODELS
            .iter()
            .map(|m| self.dir(m))
            .chain(
                crate::registry::RUNTIMES
                    .iter()
                    .chain(crate::registry::PLUGINS)
                    .map(|r| self.runtime_dir(r)),
            )
            .chain(RETIRED.iter().map(|r| self.root.join(r.dir)))
            .collect();
        dirs.sort();
        dirs.dedup();
        let now = std::time::SystemTime::now();
        for dir in dirs {
            // Only a directory of the store's own: a link to one
            // elsewhere is not followed out of it.
            if !std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
                continue;
            }
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let name = entry.file_name();
                let name = name.to_string_lossy();
                let part = name.ends_with(".part");
                // A move's copy or aside a crash left behind.
                let moving = name.ends_with(".moving") || name.contains(".moving-old");
                if !(part || moving) || !entry.file_type().is_ok_and(|t| t.is_file()) {
                    continue;
                }
                let old = || {
                    std::fs::symlink_metadata(&path)
                        .ok()
                        .and_then(|m| m.modified().ok())
                        .and_then(|t| now.duration_since(t).ok())
                        .is_some_and(|age| age > older_than)
                };
                if !old() {
                    continue;
                }
                let lock = if part {
                    self.lock_file(&path)
                } else {
                    Err(std::io::ErrorKind::Unsupported.into())
                };
                if lock
                    .as_ref()
                    .is_ok_and(|f| matches!(f.try_lock(), Err(std::fs::TryLockError::WouldBlock)))
                {
                    continue;
                }
                // Looked at again under the lock: a fetch may have
                // written to it since.
                if old() && std::fs::remove_file(&path).is_ok() {
                    log::info!(
                        "model store: removed {}, a part left untouched",
                        path.display()
                    );
                    removed.push(path);
                }
                drop(lock);
            }
        }
        removed
    }

    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            chosen: false,
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// A model's directory: `<root>/<id>`, or the directory of the
    /// model it sits beside ([`Model::dir`]).
    pub fn dir(&self, model: &Model) -> PathBuf {
        self.root.join(model.dir())
    }

    /// One of a model's files.
    pub fn path(&self, model: &Model, file: &File) -> PathBuf {
        self.dir(model).join(file.name)
    }

    /// Whether anything of a model's or a runtime's
    /// ([`crate::registry::kept_runtimes`]) is here, whole or begun:
    /// what a move of the store would carry.
    pub fn holds_any(&self) -> bool {
        crate::registry::MODELS
            .iter()
            .map(|m| self.dir(m))
            .chain(crate::registry::kept_runtimes().map(|r| self.runtime_dir(r)))
            .any(|d| std::fs::read_dir(d).is_ok_and(|mut e| e.next().is_some()))
    }

    /// Whether every file of the model is here at its published size.
    /// (The hash was checked when it arrived.)
    pub fn have(&self, model: &Model) -> bool {
        model.files.iter().all(|f| {
            std::fs::metadata(self.path(model, f)).is_ok_and(|m| m.is_file() && m.len() == f.bytes)
        })
    }

    /// Fetch the model's files that are missing, checking each hash,
    /// and write the license note beside them. `progress` hears about
    /// every chunk. A download that fails partway is resumed from where
    /// it stopped, in this fetch or the next ([`fetch_to`]).
    pub fn fetch(&self, model: &Model, mut progress: impl FnMut(Progress)) -> Result<()> {
        self.ready()?;
        let dir = self.dir(model);
        std::fs::create_dir_all(&dir)?;
        for file in model.files {
            let path = self.path(model, file);
            if std::fs::metadata(&path).is_ok_and(|m| m.len() == file.bytes) {
                continue;
            }
            let part = part_path(&dir, file);
            let hold = self.hold(&part, file, &mut progress);
            // Another fetch may have brought it while this one waited.
            if std::fs::metadata(&path).is_ok_and(|m| m.len() == file.bytes) {
                continue;
            }
            fetch_to(file, &part, &mut progress)?;
            hold.verify(&part, file)?;
            std::fs::rename(&part, &path)?;
        }
        std::fs::write(dir.join(model.license_file()), model.license_note())?;
        Ok(())
    }

    /// The file Core ML opens for `model` ([`registry::core_ml_file`]),
    /// where it has one and it is here at its published size.
    ///
    /// [`registry::core_ml_file`]: crate::registry::core_ml_file
    pub fn core_ml_path(&self, model: &Model) -> Option<PathBuf> {
        let file = crate::registry::core_ml_file(model)?;
        self.extra_path(model, file)
    }

    /// Fetch the file Core ML opens for `model`, where it has one and it
    /// is missing, checking its hash, and write the license note again
    /// so it names the file. Nothing else of the model's is fetched. A
    /// file another thread is already fetching is left to it: this
    /// returns at once, and the caller looks for the file
    /// ([`Store::core_ml_path`]) to know whether it is here. Its
    /// callers fetch it after the model, on a Mac ([`Store::fetch`]
    /// does not).
    pub fn fetch_core_ml(&self, model: &Model, progress: impl FnMut(Progress)) -> Result<()> {
        match crate::registry::core_ml_file(model) {
            Some(file) => self.fetch_extra(model, file, progress),
            None => Ok(()),
        }
    }

    fn extra_path(&self, model: &Model, file: &File) -> Option<PathBuf> {
        let path = self.path(model, file);
        std::fs::metadata(&path)
            .is_ok_and(|m| m.is_file() && m.len() == file.bytes)
            .then_some(path)
    }

    fn fetch_extra(
        &self,
        model: &Model,
        file: &File,
        mut progress: impl FnMut(Progress),
    ) -> Result<()> {
        let path = self.path(model, file);
        // The paths being fetched, so two threads never write one part
        // file, and one stalled download holds up no other file's.
        static UNDER_WAY: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());
        let under_way = || UNDER_WAY.lock().unwrap_or_else(|e| e.into_inner());
        /// Takes the path off the list however the fetch ends, a panic
        /// in `progress` included.
        struct Done<'a>(&'a Path);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                UNDER_WAY
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .retain(|p| p != self.0);
            }
        }
        {
            let mut list = under_way();
            if list.contains(&path) || self.extra_path(model, file).is_some() {
                return Ok(());
            }
            list.push(path.clone());
        }
        let _done = Done(&path);
        self.ready()?;
        std::fs::create_dir_all(self.dir(model))?;
        let part = part_path(&self.dir(model), file);
        let hold = self.hold(&part, file, &mut progress);
        // Another process may have brought it while this one waited.
        if self.extra_path(model, file).is_some() {
            return Ok(());
        }
        fetch_to(file, &part, &mut progress)?;
        hold.verify(&part, file)?;
        std::fs::rename(&part, &path)?;
        // The file is here whatever becomes of the note.
        let note = self.dir(model).join(model.license_file());
        if let Err(e) = std::fs::write(&note, model.license_note()) {
            log::warn!("{}: {e}", note.display());
        }
        Ok(())
    }

    /// A runtime's directory, the CPU-only runtime's or Intel's
    /// provider's: `<root>/<id>`, beside the models.
    pub fn runtime_dir(&self, runtime: &Runtime) -> PathBuf {
        self.root.join(runtime.id)
    }

    /// Where the runtime's library is kept.
    pub fn runtime_library(&self, runtime: &Runtime) -> PathBuf {
        self.runtime_dir(runtime).join(runtime.library.name)
    }

    /// Whether the runtime's library is here as its publisher published
    /// it: at its size and its hash, the hash checked again each time
    /// this is asked, since it is code to be run and not a model's
    /// weights. Asked once a process, by the decision, and only on a
    /// machine that wants it.
    pub fn have_runtime(&self, runtime: &Runtime) -> bool {
        as_published(&self.runtime_library(runtime), &runtime.library)
    }

    /// Whether the runtime is here whole: every file kept beside the
    /// library at its size and hash, as the library is
    /// ([`Store::have_runtime`]), since a plugin's are code its library
    /// loads. What a fetch looks at before it downloads anything, and
    /// what the NPU's provider is offered on ([`crate::npu::offered`]),
    /// once a process.
    pub fn have_runtime_whole(&self, runtime: &Runtime) -> bool {
        let dir = self.runtime_dir(runtime);
        runtime
            .kept
            .iter()
            .all(|m| as_published(&dir.join(m.name), m))
            && self.have_runtime(runtime)
    }

    /// Whether every file of the runtime is here at its size, as
    /// [`Store::have`] asks of a model's: for a list to say, each time it
    /// is shown, what is still to fetch, without reading the files.
    /// [`Store::have_runtime_whole`] checks their hashes.
    pub fn have_runtime_sized(&self, runtime: &Runtime) -> bool {
        let dir = self.runtime_dir(runtime);
        runtime.members().all(|m| {
            std::fs::metadata(dir.join(m.name)).is_ok_and(|f| f.is_file() && f.len() == m.bytes)
        })
    }

    /// Fetch the runtime's archive, checking its hash, take the
    /// library and the files that go with it out of it, each checked
    /// against its own hash, and write the license note beside them;
    /// the library's path comes back. Nothing is downloaded when every
    /// file is here already, at its size and (the library) its hash.
    /// The archive is removed once it is unpacked or its unpacking
    /// fails; one whose download failed partway is kept as a part for
    /// the next fetch to resume, and the runtime's directory is removed
    /// when a failure leaves it empty, so a failed fetch leaves nothing
    /// that reads as a runtime half had. `progress` hears
    /// about every chunk of the download.
    pub fn fetch_runtime(
        &self,
        runtime: &Runtime,
        mut progress: impl FnMut(Progress),
    ) -> Result<PathBuf> {
        self.ready()?;
        let dir = self.runtime_dir(runtime);
        std::fs::create_dir_all(&dir)?;
        let fetched = (|| {
            let had = || self.have_runtime_whole(runtime);
            let archive = part_path(&dir, &runtime.archive);
            // Held only when it is to be fetched, and looked at again
            // once held, as another may have brought it meanwhile.
            let hold = (!had()).then(|| self.hold(&archive, &runtime.archive, &mut progress));
            if let Some(hold) = hold
                && !had()
            {
                fetch_to(&runtime.archive, &archive, &mut progress)?;
                hold.verify(&archive, &runtime.archive)?;
                let unpacked =
                    crate::unpack::unpack(&archive, runtime.archive.name, runtime.members(), &dir);
                let _ = std::fs::remove_file(&archive);
                unpacked?;
            }
            std::fs::write(dir.join("LICENSE.txt"), runtime.license_note())?;
            Ok(self.runtime_library(runtime))
        })();
        if fetched.is_err() {
            // Only when empty: a good library kept from before stays.
            let _ = std::fs::remove_dir(&dir);
        }
        fetched
    }

    /// Remove the runtime from the store: for a library that arrived
    /// whole and would not load here, so the next launch decides as
    /// before it was fetched rather than trusting it by its hash.
    pub fn remove_runtime(&self, runtime: &Runtime) -> Result<()> {
        match std::fs::remove_dir_all(self.runtime_dir(runtime)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }
}

/// The user's cache directory: `$XDG_CACHE_HOME` when that is set and
/// absolute, else the platform's (`~/.cache`, `~/Library/Caches`,
/// `%LOCALAPPDATA%`). greycard's own things go under `greycard/` in it.
pub(crate) fn cache_home() -> Option<PathBuf> {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(dirs::cache_dir)
}

/// How long a part no fetch has written to is kept for one to resume
/// it ([`Store::sweep_parts`]).
const PART_KEPT_FOR: std::time::Duration = std::time::Duration::from_secs(30 * 24 * 3600);

/// Whether the file at `path` is the runtime's `member` as its
/// publisher published it: at its size, then its hash.
fn as_published(path: &Path, member: &crate::registry::Member) -> bool {
    if !std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() == member.bytes) {
        return false;
    }
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher).is_ok() && hex(&hasher.finalize()) == member.sha256
}

/// Where `file` is written in `dir` until it arrives whole:
/// `<name>.<first twelve of its hash>.part`. The hash in the name means
/// a part is only ever resumed into the file it was begun for; one left
/// by an older revision of a file of the same name is never appended
/// to, and [`fetch_to`] removes it.
fn part_path(dir: &Path, file: &File) -> PathBuf {
    let tag = file.sha256.get(..12).unwrap_or(file.sha256);
    dir.join(format!("{}.{tag}.part", file.name))
}

/// The files 0.13.1 and before kept a part for (those over 256 MiB),
/// by hash. Each has had this one revision since parts were first kept
/// (§405), so a `<name>.part` beside one of them can only be of it and
/// is taken over under the new name. Frozen: no part is written under
/// a name without its hash any more.
const LEGACY_PARTS: &[&str] = &[
    "dd4733a6882264d0ab00599acd6ece3dd700f9b61b7976369b956ce41d88c23d",
    "485e34396e86e6ae8d3e655695234bb83c0e393694638a1ae2295add44ca4ba7",
    "3c883667b7e45d131d0d45d1339e28d38dfa3c210a3258f2afb637e58cfe50a5",
    "2beaa20d700c59e191e51fd1d9a0698110a9354c6ec16b7c570ba96e7bff6d33",
    "4fd4ca1ddc9f28f553dfc9787845e98d7b4b60e4029c0bbe8d76bf561b43bb4b",
];

/// Remove the parts in `part`'s directory begun for another revision
/// of `file`'s name (another hash), which will never be resumed. A part
/// from before parts carried a hash (`<name>.part`) is renamed to
/// `part` when it can only be of this revision ([`LEGACY_PARTS`]) and
/// removed otherwise.
fn remove_stale_parts(file: &File, part: &Path) {
    let Some(dir) = part.parent() else { return };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path == part {
            continue;
        }
        let name = entry.file_name();
        let Some(rest) = name
            .to_str()
            .and_then(|n| n.strip_prefix(file.name))
            .and_then(|n| n.strip_suffix(".part"))
        else {
            continue;
        };
        if rest.is_empty()
            && LEGACY_PARTS.contains(&file.sha256)
            && !part.exists()
            && std::fs::rename(&path, part).is_ok()
        {
            log::info!(
                "model store: {} carried over as {}",
                path.display(),
                part.display()
            );
            continue;
        }
        let stale = rest.is_empty()
            || rest
                .strip_prefix('.')
                .is_some_and(|t| t.len() == 12 && t.bytes().all(|b| b.is_ascii_hexdigit()));
        if stale && std::fs::remove_file(&path).is_ok() {
            log::info!("model store: removed {}, a stale part", path.display());
        }
    }
}

/// The directory under the store's root that holds the fetch locks.
pub(crate) const LOCKS: &str = ".locks";

/// An exclusive hold on fetching one file, across the threads of this
/// process and across processes: an OS lock on a file under
/// [`LOCKS`], so it goes with the process that held it, a crash
/// included. Released when dropped. The lock files are never removed,
/// so no fetcher can lock a file another has just unlinked.
struct Hold {
    lock: Option<std::fs::File>,
}

impl Hold {
    /// On a fetch that went on without the lock, where another writer
    /// may have touched the part, its hash read again from disk; the
    /// running hash is trusted only under the lock. A part that does
    /// not match is removed.
    fn verify(&self, part: &Path, file: &File) -> Result<()> {
        if self.lock.is_some() {
            return Ok(());
        }
        let mut hasher = Sha256::new();
        std::io::copy(&mut std::fs::File::open(part)?, &mut hasher)?;
        let got = hex(&hasher.finalize());
        if got != file.sha256 {
            let _ = std::fs::remove_file(part);
            return Err(Error::Hash {
                file: file.name.to_string(),
                expected: file.sha256.to_string(),
                got,
            });
        }
        Ok(())
    }
}

/// How often a fetch waiting on another's lock looks at it again, and
/// reports how far the other has got.
const HOLD_POLL: std::time::Duration = std::time::Duration::from_millis(250);

impl Store {
    /// The file whose lock holds `part`'s fetch:
    /// `<root>/.locks/<part's directory>.<part's name less .part>.lock`.
    fn lock_file(&self, part: &Path) -> std::io::Result<std::fs::File> {
        let dir = self.root.join(LOCKS);
        std::fs::create_dir_all(&dir)?;
        let owner = part
            .parent()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let stem = part
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let stem = stem.strip_suffix(".part").unwrap_or(&stem);
        std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join(format!("{owner}.{stem}.lock")))
    }

    /// Hold `part`'s fetch, waiting while another thread or process
    /// holds it (its fetch ends by itself: a stall times out and the
    /// retries are bounded), and meanwhile reporting the other's part
    /// as `progress`. The caller looks again for the file once this
    /// returns, since the other may have brought it. Where files cannot
    /// be locked (a share whose lock service is down, say) the fetch
    /// goes on unheld, which is said in the log once.
    fn hold(&self, part: &Path, file: &File, progress: &mut impl FnMut(Progress)) -> Hold {
        static SAID: std::sync::Once = std::sync::Once::new();
        let unheld = |e: &dyn std::fmt::Display| {
            SAID.call_once(|| log::warn!("model store: fetching without a lock: {e}"));
            Hold { lock: None }
        };
        let lock = match self.lock_file(part) {
            Ok(lock) => lock,
            Err(e) => return unheld(&e),
        };
        let mut said = false;
        loop {
            match lock.try_lock() {
                Ok(()) => return Hold { lock: Some(lock) },
                Err(std::fs::TryLockError::WouldBlock) => {}
                Err(std::fs::TryLockError::Error(e)) => return unheld(&e),
            }
            if !said {
                log::info!("{}: waiting for another fetch of it", file.name);
                said = true;
            }
            if let Ok(m) = std::fs::metadata(part) {
                progress(Progress {
                    file: file.name,
                    done: m.len().min(file.bytes),
                    total: file.bytes,
                });
            }
            std::thread::sleep(HOLD_POLL);
        }
    }
}

/// How many attempts in a row may leave the part less than [`STEP`]
/// longer, together, before a fetch gives up. Growth of a step starts
/// the count again, so a slow download that keeps advancing, however
/// often its connection drops, is never given up on.
const TRIES: u32 = 5;

/// The growth of the part, over at most [`TRIES`] attempts, that counts
/// as the download moving on.
const STEP: u64 = 64 << 10;

/// How many times one fetch may start a file over from nothing after
/// having had some of it, whatever the reason, before it gives up.
const MAX_FROM_ZERO: u32 = 3;

/// The wait before the first retry, doubled for each attempt in a row
/// that brought too little, up to eight times this.
const BACKOFF: std::time::Duration = if cfg!(test) {
    std::time::Duration::ZERO
} else {
    std::time::Duration::from_secs(1)
};

/// The agent every fetch here goes through. ureq sets no timeout of its
/// own, so a connection that went silent would hang the fetch forever;
/// a stall is bounded per read instead, never as a whole, since a large
/// file over a slow line takes hours and is fine as long as it moves.
/// No content encoding is asked for: a range counts the file's bytes.
/// Redirects are not followed here but by [`get`], since ureq reads a
/// redirect's body to its end, uncounted and unbounded.
fn agent() -> &'static ureq::Agent {
    static AGENT: std::sync::LazyLock<ureq::Agent> =
        std::sync::LazyLock::new(|| build_agent(std::time::Duration::from_secs(60)));
    &AGENT
}

/// [`agent`] for a fetch its caller may stop ([`fetch_stoppable`]):
/// a read waits ten seconds at most, not a minute, so a stop is heard
/// within that even while the host is silent. A read that times out is
/// a stall like any other, retried from where the part ends. The models'
/// fetches keep [`agent`].
fn stoppable_agent() -> &'static ureq::Agent {
    static AGENT: std::sync::LazyLock<ureq::Agent> =
        std::sync::LazyLock::new(|| build_agent(std::time::Duration::from_secs(10)));
    &AGENT
}

/// How long a stoppable fetch goes without looking at its stop, while
/// it waits to try again.
const STOP_SLICE: std::time::Duration = std::time::Duration::from_millis(200);

fn build_agent(per_read: std::time::Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(std::time::Duration::from_secs(30)))
        .timeout_per_read(Some(per_read))
        .accept_encoding(ureq::config::AutoHeaderValue::None)
        .max_redirects(0)
        .max_redirects_will_error(false)
        .build()
        .into()
}

/// What one fetch of one file may spend, across all its attempts,
/// start-overs, and the restart after a hash that did not match,
/// counted where each request is sent and each read of a body returns,
/// so no path around the retry rules can spend more.
///
/// Bytes: twice the file and a MiB, so at most about two whole
/// downloads a fetch.
///
/// Requests: the retry rules give up after [`TRIES`] attempts in a row
/// that grow the part by less than [`STEP`] together, so between two
/// resets of the count there are at most `TRIES` attempts. Each reset
/// takes `STEP` bytes of growth, and growth comes only from bytes
/// received, so there are at most `bytes / STEP` resets. An attempt
/// asks at most twice (once more after a 416 or a range answered
/// elsewhere, which ask again without a range), each ask following at
/// most [`HOPS`] redirects, so `2 * (HOPS + 1)` requests; and the
/// restart after a hash adds one attempt: at most
/// `2 * (HOPS + 1) * (TRIES * (bytes / STEP + 1) + 1)`. The rules stay
/// well inside this; it is there so that a fault in them still ends the
/// fetch. Redirects' bodies are never read.
///
/// It also counts, for the tests, the bytes of the part read back to
/// hash them, which a fetch does once at most when it finds a part.
#[derive(Debug)]
struct Budget {
    requests: u64,
    bytes: u64,
    max_requests: u64,
    max_bytes: u64,
    reread: u64,
    /// Set by the caller to stop the fetch: looked at before each
    /// request and after each read of a body, so a stop takes effect
    /// within a read.
    stop: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
}

impl Budget {
    fn new(file: &File) -> Self {
        let max_bytes = 2 * file.bytes + (1 << 20);
        Self {
            requests: 0,
            bytes: 0,
            max_requests: 2
                * (u64::from(HOPS) + 1)
                * (u64::from(TRIES) * (max_bytes / STEP + 1) + 1),
            max_bytes,
            reread: 0,
            stop: None,
        }
    }

    /// The fetch stopped by its caller.
    fn stopped(&self) -> std::result::Result<(), Failed> {
        match &self.stop {
            Some(stop) if stop.load(std::sync::atomic::Ordering::Relaxed) => {
                Err(Error::Stopped.into())
            }
            _ => Ok(()),
        }
    }

    /// Count a request about to be sent.
    fn request(&mut self, file: &File) -> std::result::Result<(), Failed> {
        self.stopped()?;
        self.requests += 1;
        if self.requests > self.max_requests {
            return Err(http(
                file.url,
                format!("gave up after {} requests", self.max_requests),
            )
            .into());
        }
        Ok(())
    }

    /// Count `n` bytes of body received.
    fn body(&mut self, file: &File, n: u64) -> std::result::Result<(), Failed> {
        self.stopped()?;
        self.bytes += n;
        if self.bytes > self.max_bytes {
            return Err(http(
                file.url,
                format!(
                    "gave up after {} bytes for a file of {}",
                    self.bytes, file.bytes
                ),
            )
            .into());
        }
        Ok(())
    }
}

/// Download `file` to `part`, checking its hash. A dropped connection,
/// a stall, or a server error is tried again from where the part ends
/// (`Range: bytes=N-`), after a short wait, until [`TRIES`] attempts in
/// a row grow it by less than [`STEP`] together, or it has been started
/// over from nothing [`MAX_FROM_ZERO`] times; the part is then kept for
/// the next fetch to resume. A hash that does not match removes the
/// part, as what it holds is not the file, and when that part was
/// resumed the file is fetched once more from nothing. A host whose
/// file is not the registry's size fails at once and keeps nothing.
/// Whatever happens, one fetch receives at most about two whole files
/// ([`Budget`]). `progress` only goes back when the download starts
/// over, to what is on disk then. The caller holds the file's fetch
/// ([`Store::hold`]).
fn fetch_to(file: &File, part: &Path, progress: &mut impl FnMut(Progress)) -> Result<()> {
    fetch_counted(file, part, progress).0
}

/// [`fetch_to`], stopped when `stop` is set: before its next request
/// or after its next read, with [`Error::Stopped`] and the part kept.
pub(crate) fn fetch_stoppable(
    file: &File,
    part: &Path,
    progress: &mut impl FnMut(Progress),
    stop: &std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Result<()> {
    let mut budget = Budget::new(file);
    budget.stop = Some(stop.clone());
    fetch_within(file, part, progress, &mut budget)
}

/// [`fetch_to`], answering what it spent as well.
fn fetch_counted(
    file: &File,
    part: &Path,
    progress: &mut impl FnMut(Progress),
) -> (Result<()>, Budget) {
    let mut budget = Budget::new(file);
    let result = fetch_within(file, part, progress, &mut budget);
    (result, budget)
}

fn fetch_within(
    file: &File,
    part: &Path,
    progress: &mut impl FnMut(Progress),
    budget: &mut Budget,
) -> Result<()> {
    remove_stale_parts(file, part);
    let len = || std::fs::metadata(part).map(|m| m.len()).unwrap_or(0);
    let mut got_bytes = false;
    let mut stalled = 0u32;
    let mut grown = 0u64;
    let mut best = len();
    let mut restarted = false;
    let mut from_zero = 0u32;
    let mut short_end: Option<u64> = None;
    let mut running = Running::default();
    loop {
        let before = len();
        let failed = match download(file, part, progress, budget, &mut running) {
            Ok(()) => return Ok(()),
            Err(failed) => failed,
        };
        let after = len();
        got_bytes |= failed.received > 0;
        // A body with no length to check it by that ended cleanly short
        // of the file, twice at one length: the host's file is that long.
        let failed = match failed.short_end {
            Some(end) if short_end == Some(end) => Failed {
                error: size(file, format!("{end} bytes")),
                ..failed
            },
            Some(end) => {
                short_end = Some(end);
                failed
            }
            None => failed,
        };
        match failed.error {
            Error::Hash { .. } => {
                let _ = std::fs::remove_file(part);
                if !failed.resumed || restarted {
                    return Err(failed.error);
                }
                log::info!(
                    "{}: the resumed part did not hash; starting over",
                    file.name
                );
                restarted = true;
                best = 0;
                continue;
            }
            Error::Size { .. } => {
                let _ = std::fs::remove_file(part);
                return Err(failed.error);
            }
            Error::Http { .. } => {}
            _ => return Err(failed.error),
        }
        let retry = match failed.retry {
            Retry::No => false,
            Retry::Transient => true,
            // A name that did not resolve is only worth another try
            // when the server has answered this fetch before.
            Retry::NotFound => got_bytes,
        };
        let give_up = |error: Error| {
            let kept = len();
            if kept > 0 {
                log::warn!(
                    "{}: {error}; giving up for now with {kept} of {} bytes kept, which the next fetch resumes",
                    file.name,
                    file.bytes
                );
            }
            Err(error)
        };
        if !retry {
            return give_up(failed.error);
        }
        // A part that came out shorter than it went in was started over,
        // whatever happened after.
        if after < before {
            from_zero += 1;
            if from_zero >= MAX_FROM_ZERO {
                log::info!("{}: started over {from_zero} times; giving up", file.name);
                return give_up(failed.error);
            }
        }
        // Only growth past the longest the part has been counts: bytes
        // brought back after a start-over are no progress.
        grown += after.saturating_sub(best);
        best = best.max(after);
        if grown >= STEP {
            grown = 0;
            stalled = 0;
        } else {
            stalled += 1;
            if stalled >= TRIES {
                return give_up(failed.error);
            }
        }
        let wait = BACKOFF * (1 << stalled.min(3));
        log::info!(
            "{}: {}; trying again at {after} of {} bytes in {wait:?}",
            file.name,
            failed.error,
            file.bytes
        );
        // In slices, so a stop is heard within one.
        let until = std::time::Instant::now() + wait;
        loop {
            if let Err(stopped) = budget.stopped() {
                return Err(stopped.error);
            }
            let left = until.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                break;
            }
            std::thread::sleep(left.min(STOP_SLICE));
        }
    }
}

/// Whether a failed attempt is worth another.
#[derive(Debug, Clone, Copy)]
enum Retry {
    No,
    /// A dropped connection, a stall, or a server error.
    Transient,
    /// The host's name did not resolve.
    NotFound,
}

/// One attempt's failure: the error, whether to try again, whether the
/// attempt appended to a part it found, the bytes of body it received,
/// and where a body with no length to check it by ended cleanly short
/// of the file.
#[derive(Debug)]
struct Failed {
    error: Error,
    retry: Retry,
    resumed: bool,
    received: u64,
    short_end: Option<u64>,
}

impl From<Error> for Failed {
    fn from(error: Error) -> Self {
        Self {
            error,
            retry: Retry::No,
            resumed: false,
            received: 0,
            short_end: None,
        }
    }
}

impl From<std::io::Error> for Failed {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e).into()
    }
}

fn http(url: &str, e: impl std::fmt::Display) -> Error {
    Error::Http {
        url: url.to_string(),
        message: e.to_string(),
    }
}

/// A failure worth another attempt.
fn transient(url: &str, e: impl std::fmt::Display) -> Failed {
    Failed {
        retry: Retry::Transient,
        ..http(url, e).into()
    }
}

/// The error for a host whose file is `got` long, not `file.bytes`.
fn size(file: &File, got: impl std::fmt::Display) -> Error {
    Error::Size {
        file: file.name.to_string(),
        url: file.url.to_string(),
        expected: file.bytes,
        got: got.to_string(),
    }
}

/// How a request that got no body is to be retried.
fn retry_of(e: &ureq::Error) -> Retry {
    match e {
        ureq::Error::StatusCode(code) if *code >= 500 || *code == 408 || *code == 429 => {
            Retry::Transient
        }
        ureq::Error::Io(_)
        | ureq::Error::Timeout(_)
        | ureq::Error::ConnectionFailed
        | ureq::Error::BodyStalled
        | ureq::Error::Protocol(_) => Retry::Transient,
        ureq::Error::HostNotFound => Retry::NotFound,
        _ => Retry::No,
    }
}

/// A 206 answer's `Content-Range`: where it starts, and the whole
/// file's length when the server gives it.
fn content_range(response: &ureq::http::Response<ureq::Body>) -> Option<(u64, Option<u64>)> {
    let v = response
        .headers()
        .get("content-range")?
        .to_str()
        .ok()?
        .strip_prefix("bytes ")?;
    let (span, whole) = v.split_once('/')?;
    let start = span.split('-').next()?.trim().parse().ok()?;
    Some((start, whole.trim().parse().ok()))
}

/// The hash of a part's first `upto` bytes, carried from one attempt of
/// a fetch to the next so a resume feeds it only the new bytes.
#[derive(Default)]
struct Running {
    hasher: Sha256,
    upto: u64,
}

impl Running {
    /// Make this the hash of the first `kept` bytes of `part`, which is
    /// that long. It is trusted only when it already covers exactly that
    /// many; otherwise (a fetch's first look at a part it finds, or a
    /// part of another length than the running hash has seen) the part
    /// is read back and hashed again.
    fn cover(&mut self, part: &Path, kept: u64, budget: &mut Budget) -> std::io::Result<()> {
        if self.upto == kept {
            return Ok(());
        }
        let mut hasher = Sha256::new();
        let read = std::io::copy(&mut std::fs::File::open(part)?, &mut hasher)?;
        budget.reread += read;
        if read != kept {
            return Err(std::io::Error::other(format!(
                "{} changed as it was read: {read} bytes, not {kept}",
                part.display()
            )));
        }
        *self = Self { hasher, upto: kept };
        Ok(())
    }
}

/// The most redirects one request follows.
const HOPS: u32 = 5;

/// `location`, resolved against the URL `base` it was given by, as
/// RFC 3986 says (section 5): absolute only when it has a scheme of its
/// own; otherwise taking the base's scheme (`//host/path`), its
/// authority too (`/path`), its path's directory too (`path`, with `.`
/// and `..` worked out), or its whole path (`?query`). A query is
/// passed on byte for byte and a fragment dropped. None for an empty
/// or unparsable one.
fn resolve(base: &str, location: &str) -> Option<String> {
    use ureq::http::Uri;
    let location = location.trim();
    let location = location.split_once('#').map_or(location, |(l, _)| l);
    if location.is_empty() {
        return None;
    }
    let checked = |url: String| url.parse::<Uri>().ok().map(|_| url);
    if location.parse::<Uri>().is_ok_and(|u| u.scheme().is_some()) {
        return Some(location.to_string());
    }
    let base: Uri = base.parse().ok()?;
    let scheme = base.scheme_str()?;
    if location.starts_with("//") {
        return checked(format!("{scheme}:{location}"));
    }
    let authority = base.authority()?;
    let (path, query) = match location.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (location, None),
    };
    let path = if path.is_empty() {
        base.path().to_string()
    } else if path.starts_with('/') {
        without_dots(path)
    } else {
        let dir = base.path().rsplit_once('/').map_or("", |(dir, _)| dir);
        without_dots(&format!("{dir}/{path}"))
    };
    let query = query.map_or(String::new(), |q| format!("?{q}"));
    checked(format!("{scheme}://{authority}{path}{query}"))
}

/// An absolute path with its `.` and `..` segments worked out (RFC 3986
/// section 5.2.4).
fn without_dots(path: &str) -> String {
    let mut kept: Vec<&str> = Vec::new();
    let mut segments = path.split('/').skip(1).peekable();
    let mut trailing = false;
    while let Some(segment) = segments.next() {
        let last = segments.peek().is_none();
        match segment {
            "." => trailing = last,
            ".." => {
                kept.pop();
                trailing = last;
            }
            _ => {
                kept.push(segment);
                trailing = false;
            }
        }
    }
    let mut out = format!("/{}", kept.join("/"));
    if trailing && !out.ends_with('/') {
        out.push('/');
    }
    out
}

/// Whether a redirect from a file at `original` may go to `next`: never
/// from https to anything else. Schemes are compared without case.
fn may_follow(original: &str, next: &str) -> bool {
    let https = |url: &str| {
        url.get(..8)
            .is_some_and(|p| p.eq_ignore_ascii_case("https://"))
    };
    !https(original) || https(next)
}

/// Ask for `file`, from `kept` when a part is there, following up to
/// [`HOPS`] redirects (301, 302, 303, 307, and 308, each asked again as
/// a GET with the same range) without reading their bodies, each
/// request counted in `budget`. An https URL is never followed to
/// plain http. The outer error is a failure of the redirects, not
/// tried again; the inner result is the last request's.
fn get(
    file: &File,
    kept: u64,
    budget: &mut Budget,
) -> std::result::Result<std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>, Failed>
{
    let mut url = file.url.to_string();
    for hop in 0..=HOPS {
        budget.request(file)?;
        let agent = if budget.stop.is_some() {
            stoppable_agent()
        } else {
            agent()
        };
        let mut request = agent.get(&url);
        if kept > 0 {
            request = request.header("Range", format!("bytes={kept}-"));
        }
        let response = match request.call() {
            Ok(r) => r,
            Err(e) => return Ok(Err(e)),
        };
        let status = response.status().as_u16();
        if !response.status().is_redirection() {
            return Ok(Ok(response));
        }
        if !matches!(status, 301 | 302 | 303 | 307 | 308) {
            return Err(http(&url, format!("answered {status}")).into());
        }
        if hop == HOPS {
            return Err(http(file.url, format!("more than {HOPS} redirects")).into());
        }
        let next = response
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| resolve(&url, v))
            .ok_or_else(|| http(&url, format!("a {status} with no place to go")))?;
        if !may_follow(file.url, &next) {
            return Err(http(&url, format!("a redirect off https, to {next}")).into());
        }
        // Its body is never read.
        drop(response);
        url = next;
    }
    unreachable!("the last hop returns")
}

/// One attempt to fetch `file` into `part`, spending from `budget`.
/// When a part is there from before, shorter than the file, the
/// request asks for the rest (`Range: bytes=N-`) and a 206 from where
/// the part ends is appended to it, the part read into the hash first
/// so the whole file is checked; a 200 from a server that ignores the
/// range, or a 206 from elsewhere or a 416, starts over from nothing.
/// An answer that says the host's file is not `file.bytes` long is an
/// [`Error::Size`], decided from the headers before the body is read.
/// The body is read up to `file.bytes` and no further. Progress starts
/// at what is kept and counts to the whole file.
fn download(
    file: &File,
    part: &Path,
    progress: &mut impl FnMut(Progress),
    budget: &mut Budget,
    running: &mut Running,
) -> std::result::Result<(), Failed> {
    if !crate::registry::published(file) {
        return Err(Error::Unpublished(file.name.to_string()).into());
    }
    let kept = std::fs::metadata(part).map(|m| m.len()).unwrap_or(0);
    let kept = if kept > file.bytes { 0 } else { kept };
    let mut done = 0u64;
    let mut received = 0u64;
    let mut unmeasured = false;
    let resumed: bool;
    if kept == file.bytes && kept > 0 {
        // All there: a fetch that stopped before its rename.
        running.cover(part, kept, budget)?;
        done = kept;
        resumed = true;
    } else {
        let mut response = match get(file, kept, budget)? {
            Err(ureq::Error::StatusCode(416)) if kept > 0 => {
                log::info!(
                    "{}: the server would not resume at {kept} bytes; starting over",
                    file.name
                );
                std::fs::remove_file(part)?;
                return download(file, part, progress, budget, running);
            }
            Err(e) => {
                return Err(Failed {
                    retry: retry_of(&e),
                    ..http(file.url, e).into()
                });
            }
            Ok(r) => r,
        };
        let status = response.status();
        let length = response.body().content_length();
        let range = (status == 206).then(|| content_range(&response)).flatten();
        let start = if status == 206 {
            range.map(|(start, _)| start)
        } else {
            Some(0)
        };
        if let Some((_, Some(whole))) = range
            && whole != file.bytes
        {
            return Err(size(file, format!("{whole} bytes")).into());
        }
        if let (Some(start), Some(length)) = (start, length)
            && (status == 200 && length != file.bytes
                || status == 206 && start.saturating_add(length) > file.bytes)
        {
            return Err(size(file, format!("{} bytes", start.saturating_add(length))).into());
        }
        if status == 206 && start != Some(kept) {
            drop(response);
            if kept == 0 {
                return Err(transient(file.url, "a range answered that was not asked"));
            }
            log::info!(
                "{}: the server resumed somewhere other than {kept} bytes; starting over",
                file.name
            );
            std::fs::remove_file(part)?;
            return download(file, part, progress, budget, running);
        }
        resumed = kept > 0 && status == 206;
        // Nothing tells where the body should end: no length, and no
        // range that names the whole.
        unmeasured = length.is_none() && !matches!(range, Some((_, Some(_))));
        let mut out = if resumed {
            log::info!("{}: resuming at {kept} of {} bytes", file.name, file.bytes);
            running.cover(part, kept, budget)?;
            done = kept;
            std::fs::OpenOptions::new().append(true).open(part)?
        } else {
            if kept > 0 {
                log::info!(
                    "{}: the server answered {status} to a range; starting over",
                    file.name
                );
            }
            *running = Running::default();
            std::fs::File::create(part)?
        };
        let mut reader = response.body_mut().as_reader();
        let mut buf = vec![0u8; 1 << 20];
        progress(Progress {
            file: file.name,
            done,
            total: file.bytes,
        });
        // Up to the file's end and no further: a body with no length
        // that goes quiet after its last byte is not waited on.
        while done < file.bytes {
            let want = buf.len().min((file.bytes - done) as usize);
            let n = match reader.read(&mut buf[..want]) {
                Ok(n) => n,
                Err(e) => {
                    out.flush()?;
                    return Err(Failed {
                        resumed,
                        received,
                        ..transient(file.url, e)
                    });
                }
            };
            if n == 0 {
                break;
            }
            if let Err(over) = budget.body(file, n as u64) {
                out.flush()?;
                return Err(over);
            }
            out.write_all(&buf[..n])?;
            running.hasher.update(&buf[..n]);
            running.upto += n as u64;
            done += n as u64;
            received += n as u64;
            progress(Progress {
                file: file.name,
                done,
                total: file.bytes,
            });
        }
        out.flush()?;
    }
    if done != file.bytes {
        return Err(Failed {
            resumed,
            received,
            short_end: unmeasured.then_some(done),
            ..transient(
                file.url,
                format!("the download ended at {done} of {} bytes", file.bytes),
            )
        });
    }
    debug_assert_eq!(running.upto, done);
    let got = hex(&running.hasher.clone().finalize());
    if got != file.sha256 {
        return Err(Failed {
            resumed,
            received,
            ..Error::Hash {
                file: file.name.to_string(),
                expected: file.sha256.to_string(),
                got,
            }
            .into()
        });
    }
    Ok(())
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::MODELS;

    #[test]
    fn paths_sit_under_the_model_id() {
        let store = Store::at("/tmp/x");
        let m = &MODELS[0];
        assert_eq!(store.dir(m), Path::new("/tmp/x").join(m.id));
        assert_eq!(
            store.path(m, &m.files[0]),
            Path::new("/tmp/x").join(m.id).join(m.files[0].name)
        );
        assert!(!store.have(m));
    }

    /// A model beside another has its files in that one's directory,
    /// where its graphs look for the other's data.
    #[test]
    fn a_model_beside_another_sits_in_its_directory() {
        use crate::registry::{REMOVE, REMOVE_FAST};
        let store = Store::at("/tmp/x");
        let dir = Path::new("/tmp/x").join(REMOVE.id);
        assert_eq!(store.dir(&REMOVE_FAST), dir);
        assert_eq!(
            store.path(&REMOVE_FAST, &REMOVE_FAST.files[0]),
            dir.join(REMOVE_FAST.files[0].name)
        );
    }

    #[test]
    fn the_user_store_follows_xdg() {
        // Only the shape: the variable may or may not be set here.
        let s = Store::default_user().expect("a cache directory in the test environment");
        assert!(s.root().ends_with("greycard/models"));
        assert!(!s.chosen() && s.found());
    }

    /// No folder chosen is the cache's store, as before there was a
    /// choice; a chosen one is the store, and `Store::user` follows
    /// the choice as it is made and unmade.
    #[test]
    fn the_user_store_is_the_chosen_folder_or_the_caches() {
        let default = Store::default_user().unwrap();
        let none = Store::user_in(None).unwrap();
        assert_eq!(none.root(), default.root());
        assert!(!none.chosen());
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/chosen-store");
        let chosen = Store::user_in(Some(dir.clone())).unwrap();
        assert_eq!(chosen.root(), dir);
        assert!(chosen.chosen());

        let before = user_folder_generation();
        let choice = choose_user_folder_for_test(Some(dir.clone()));
        assert_eq!(Store::user().unwrap().root(), dir);
        assert_eq!(chosen_user_folder(), Some(dir.clone()));
        assert!(user_folder_generation() > before);
        drop(choice);
        assert_eq!(Store::user().unwrap().root(), default.root());
        assert_eq!(chosen_user_folder(), None);
    }

    /// A test's choice is seen on its own thread only: another test,
    /// reading the user's store at the same time, has the cache's, as
    /// does a root it holds past the choice.
    #[test]
    fn a_tests_choice_is_not_seen_by_another() {
        let default = Store::default_user().unwrap();
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/chosen-alone");
        let held = HeldRoot::new(default.root());
        let choice = choose_user_folder_for_test(Some(dir.clone()));
        assert_eq!(Store::user().unwrap().root(), dir);
        let other = std::thread::spawn(|| {
            (
                Store::user().unwrap().root().to_path_buf(),
                chosen_user_folder(),
            )
        })
        .join()
        .unwrap();
        assert_eq!(other, (default.root().to_path_buf(), None));
        // This thread's root held from before follows the choice.
        assert_eq!(held.now(), dir);
        assert_eq!(
            HeldRoot::new(Path::new("a-test-store")).now(),
            Path::new("a-test-store")
        );
        drop(choice);
        assert_eq!(held.now(), default.root());
    }

    /// A chosen folder that is not there (a drive unplugged) is not
    /// found and holds nothing; a fetch into it fails at once, and
    /// neither it nor its parents are made. Never the cache's store
    /// in its place.
    #[test]
    fn a_chosen_folder_not_there_is_never_made_nor_the_cache_used() {
        let scratch = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../../target/tmp/unplugged-{}", std::process::id()));
        greycard_core::testing::remove_dir_retry(&scratch);
        let gone = scratch.join("drive/models");
        let store = Store::user_in(Some(gone.clone())).unwrap();
        assert_eq!(store.root(), gone);
        assert!(!store.found());
        let model = &MODELS[0];
        assert!(!store.have(model));
        let file: &'static [File] = Box::leak(Box::new([File {
            url: closed_url(),
            ..model.files[0]
        }]));
        let model = Model {
            files: file,
            ..*model
        };
        let err = store
            .fetch(&model, |_| panic!("nothing to download"))
            .unwrap_err();
        assert!(matches!(err, Error::NotFound(ref p) if *p == gone), "{err}");
        assert!(matches!(
            store.fetch_runtime(&crate::registry::ONNXRUNTIME_CPU_LINUX_X64, |_| ()),
            Err(Error::NotFound(_))
        ));
        assert!(!scratch.exists(), "nothing made");
        // A relative path is not a folder chosen: not found either.
        assert!(!Store::user_in(Some("models".into())).unwrap().found());
    }

    /// A chosen folder that is there but empty and unmarked (a mount
    /// point whose drive is gone) is not found; marked, or holding
    /// something of the models', it is. No record makes a chosen folder
    /// that is not found.
    #[test]
    fn an_empty_unmarked_folder_is_not_taken_for_the_one_chosen() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
            "../../target/tmp/mount-point-{}",
            std::process::id()
        ));
        greycard_core::testing::remove_dir_retry(&dir);
        let mount = dir.join("mnt");
        std::fs::create_dir_all(&mount).unwrap();
        let store = Store::user_in(Some(mount.clone())).unwrap();
        assert!(!store.found());
        assert!(matches!(
            store.fetch_runtime(&crate::registry::ONNXRUNTIME_CPU_LINUX_X64, |_| ()),
            Err(Error::NotFound(_))
        ));
        store.mark().unwrap();
        assert!(store.found());
        std::fs::remove_file(mount.join(MARK)).unwrap();
        std::fs::create_dir_all(store.dir(&MODELS[0])).unwrap();
        std::fs::write(store.dir(&MODELS[0]).join("LICENSE.txt"), "x").unwrap();
        assert!(store.found());

        let gone = dir.join("drive/models");
        let _choice = choose_user_folder_for_test(Some(gone.clone()));
        assert!(!may_make(&gone));
        assert!(may_make(&dir.join("elsewhere")));
        crate::runtime::record::write(&gone, &[]);
        assert!(!dir.join("drive").exists(), "no record made it");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A mark that is a link (a folder shared, synced, or unpacked from
    /// an archive) is refused, and the file it points at is left as it
    /// was; a plain mark is written again.
    #[cfg(unix)]
    #[test]
    fn a_mark_that_is_a_link_is_refused_and_its_target_left_alone() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../../target/tmp/mark-link-{}", std::process::id()));
        greycard_core::testing::remove_dir_retry(&dir);
        let (models, plain) = (dir.join("models"), dir.join("plain"));
        std::fs::create_dir_all(&models).unwrap();
        std::fs::create_dir_all(&plain).unwrap();
        let target = dir.join("target.txt");
        std::fs::write(&target, "someone else's file\n").unwrap();
        std::os::unix::fs::symlink(&target, models.join(MARK)).unwrap();

        let err = Store::at(&models).mark().unwrap_err();
        assert!(err.to_string().contains(MARK), "{err}");
        assert_eq!(
            std::fs::read_to_string(&target).unwrap(),
            "someone else's file\n"
        );
        // A link to nothing is refused too, and nothing is made.
        let (dangling, nothing) = (dir.join("dangling"), dir.join("nothing.txt"));
        std::fs::create_dir_all(&dangling).unwrap();
        std::os::unix::fs::symlink(&nothing, dangling.join(MARK)).unwrap();
        assert!(Store::at(&dangling).mark().is_err());
        assert!(!nothing.exists());

        let store = Store::at(&plain);
        store.mark().unwrap();
        std::fs::write(plain.join(MARK), "a longer line, left from before\n").unwrap();
        store.mark().unwrap();
        assert!(
            std::fs::symlink_metadata(plain.join(MARK))
                .unwrap()
                .is_file()
        );
        assert_eq!(
            std::fs::read_to_string(plain.join(MARK)).unwrap(),
            "greycard keeps its models in this folder.\n"
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A runtime laid out in the store as a fetch leaves it is had,
    /// and a second fetch finds it there and downloads nothing (its
    /// URL goes nowhere); a library changed on disk is not had, as
    /// its hash is checked again, not only its size. A list's look
    /// (`have_runtime_sized`) asks only the sizes, of every file.
    #[test]
    fn a_runtime_in_the_store_is_had_by_its_hash_and_not_fetched_again() {
        use crate::registry::Member;
        let root = std::env::temp_dir().join(format!(
            "greycard-store-runtime-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        greycard_core::testing::remove_dir_retry(&root);
        let lib: &[u8] = b"a library's bytes";
        let license: &[u8] = b"MIT License\n\nCopyright (c) Microsoft Corporation\n";
        let sha =
            |b: &[u8]| -> &'static str { Box::leak(hex(&Sha256::digest(b)).into_boxed_str()) };
        let runtime: &'static Runtime = Box::leak(Box::new(Runtime {
            id: "test-runtime",
            notice: "MIT License",
            archive: File {
                name: "rt.nupkg",
                url: closed_url(),
                bytes: 1,
                sha256: "0000000000000000000000000000000000000000000000000000000000000000",
            },
            library: Member {
                path: "rt/lib/libx.so",
                name: crate::runtime::LIBRARY,
                bytes: lib.len() as u64,
                sha256: sha(lib),
            },
            kept: Box::leak(Box::new([Member {
                path: "rt/LICENSE",
                name: "LICENSE",
                bytes: license.len() as u64,
                sha256: sha(license),
            }])),
            ..crate::registry::ONNXRUNTIME_CPU_LINUX_X64
        }));
        let store = Store::at(&root);
        assert_eq!(store.runtime_dir(runtime), root.join("test-runtime"));
        assert_eq!(
            store.runtime_library(runtime),
            root.join("test-runtime").join(crate::runtime::LIBRARY)
        );
        assert!(!store.have_runtime(runtime));
        assert!(!store.have_runtime_sized(runtime));

        std::fs::create_dir_all(store.runtime_dir(runtime)).unwrap();
        std::fs::write(store.runtime_library(runtime), lib).unwrap();
        assert!(!store.have_runtime_sized(runtime), "the license not yet");
        std::fs::write(store.runtime_dir(runtime).join("LICENSE"), license).unwrap();
        assert!(store.have_runtime(runtime));
        assert!(store.have_runtime_sized(runtime));
        let path = store
            .fetch_runtime(runtime, |_| panic!("nothing to download"))
            .unwrap();
        assert_eq!(path, store.runtime_library(runtime));
        let note = std::fs::read_to_string(store.runtime_dir(runtime).join("LICENSE.txt")).unwrap();
        assert!(note.contains(runtime.library.sha256), "{note}");

        // The same size, other bytes: not had, and a fetch tries the
        // download (which goes nowhere here) rather than keep it.
        let mut changed = lib.to_vec();
        changed[0] ^= 1;
        std::fs::write(store.runtime_library(runtime), &changed).unwrap();
        assert!(!store.have_runtime(runtime));
        assert!(store.have_runtime_sized(runtime), "by its sizes alone");
        assert!(matches!(
            store.fetch_runtime(runtime, |_| {}),
            Err(Error::Http { .. })
        ));
        // The library whole again but the license gone: fetched again
        // too, so what goes with the library is put back.
        std::fs::write(store.runtime_library(runtime), lib).unwrap();
        std::fs::remove_file(store.runtime_dir(runtime).join("LICENSE")).unwrap();
        assert!(store.have_runtime(runtime));
        assert!(!store.have_runtime_sized(runtime));
        assert!(matches!(
            store.fetch_runtime(runtime, |_| {}),
            Err(Error::Http { .. })
        ));
        // A failed fetch leaves no archive behind, and what was there
        // stays.
        let names: Vec<String> = std::fs::read_dir(store.runtime_dir(runtime))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(!names.iter().any(|n| n.ends_with(".part")), "{names:?}");
        assert!(store.have_runtime(runtime));

        // Removed, it is gone, and removing it again is no error.
        store.remove_runtime(runtime).unwrap();
        assert!(!store.runtime_dir(runtime).exists());
        store.remove_runtime(runtime).unwrap();
        // A fetch that fails with nothing there leaves no directory
        // that would read as a runtime half had.
        assert!(store.fetch_runtime(runtime, |_| {}).is_err());
        assert!(!store.runtime_dir(runtime).exists());
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// A URL on the loopback where nothing listens: refused at once,
    /// with nothing asked of the network.
    fn closed_url() -> &'static str {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        Box::leak(format!("http://{addr}/x").into_boxed_str())
    }

    /// A download that fails for its connection keeps its part, small
    /// or large, for the next fetch to resume.
    #[test]
    fn a_failed_connection_keeps_the_part() {
        let dir = scratch("part");
        let file = File {
            name: "x",
            url: closed_url(),
            bytes: 4,
            sha256: "0000000000000000000000000000000000000000000000000000000000000000",
        };
        let part = part_path(&dir, &file);
        assert_eq!(part, dir.join("x.000000000000.part"));
        std::fs::write(&part, b"ha").unwrap();
        assert!(matches!(
            fetch_to(&file, &part, &mut |_| {}),
            Err(Error::Http { .. })
        ));
        assert_eq!(std::fs::read(&part).unwrap(), b"ha");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// What one request of the test server is answered with.
    struct Answer {
        /// Whether a `Range: bytes=N-` is honored with a 206 from N.
        range: bool,
        /// How many bytes of the body to send before dropping the
        /// connection, at most.
        send: usize,
        /// A status to answer with instead, with no body.
        status: Option<u16>,
        /// A range answered with a 206 from the start of the file.
        wrong_offset: bool,
        /// A wait before answering.
        pause: std::time::Duration,
        /// A 200 with no length, its end told only by the close.
        unmeasured: bool,
        /// Any range answered with a 416.
        refuse_ranges: bool,
    }

    impl Default for Answer {
        fn default() -> Self {
            Self {
                range: true,
                send: usize::MAX,
                status: None,
                wrong_offset: false,
                pause: std::time::Duration::ZERO,
                unmeasured: false,
                refuse_ranges: false,
            }
        }
    }

    /// A server on the loopback for one file's `body`: request `n` (from
    /// zero) is answered as `answer(n)` says, with a 206 from N when it
    /// honors the range (a 416 when N is past the body) and the whole
    /// body in a 200 otherwise, the connection dropped after `send`
    /// bytes of it. Answers the file and the Range headers it saw.
    fn serve_with(
        body: &'static [u8],
        answer: impl Fn(usize) -> Answer + Send + 'static,
    ) -> (File, std::sync::Arc<std::sync::Mutex<Vec<Option<String>>>>) {
        use std::io::BufRead;
        use std::sync::{Arc, Mutex};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url: &'static str = Box::leak(
            format!("http://{}/model.bin", listener.local_addr().unwrap()).into_boxed_str(),
        );
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            for (n, stream) in listener.incoming().enumerate() {
                let Ok(mut stream) = stream else { return };
                let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                let mut range = None;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    let lower = line.to_ascii_lowercase();
                    if let Some(v) = lower.strip_prefix("range:") {
                        range = Some(v.trim().to_string());
                    }
                }
                log.lock().unwrap().push(range.clone());
                let answer = answer(n);
                std::thread::sleep(answer.pause);
                let from = range
                    .as_deref()
                    .filter(|_| answer.range)
                    .and_then(|r| r.strip_prefix("bytes="))
                    .and_then(|r| r.strip_suffix('-'))
                    .and_then(|r| r.parse::<usize>().ok());
                let len = body.len();
                let from = from.map(|f| if answer.wrong_offset { 0 } else { f });
                let refused = match (answer.status, from) {
                    (Some(code), _) => Some(format!("HTTP/1.1 {code} No\r\n")),
                    (None, _) if answer.refuse_ranges && range.is_some() => Some(format!(
                        "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{len}\r\n"
                    )),
                    (None, Some(f)) if f >= len => Some(format!(
                        "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{len}\r\n"
                    )),
                    _ => None,
                };
                if let Some(head) = refused {
                    let head = format!("{head}Content-Length: 0\r\nConnection: close\r\n\r\n");
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.shutdown(std::net::Shutdown::Both);
                    continue;
                }
                let head = match from {
                    Some(f) => format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {f}-{}/{len}\r\nConnection: close\r\n\r\n",
                        len - f,
                        len - 1
                    ),
                    None if answer.unmeasured => {
                        "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".to_string()
                    }
                    None => format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
                    ),
                };
                let _ = stream.write_all(head.as_bytes());
                let rest = &body[from.unwrap_or(0)..];
                let _ = stream.write_all(&rest[..rest.len().min(answer.send)]);
                let _ = stream.flush();
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
        });
        let sha: &'static str = Box::leak(hex(&Sha256::digest(body)).into_boxed_str());
        let file = File {
            name: "model.bin",
            url,
            bytes: body.len() as u64,
            sha256: sha,
        };
        (file, seen)
    }

    /// [`serve_with`] dropping its first answer halfway through the
    /// body and sending every later one whole, honoring a range when
    /// `range`.
    fn serve(
        body: &'static [u8],
        range: bool,
    ) -> (File, std::sync::Arc<std::sync::Mutex<Vec<Option<String>>>>) {
        let half = body.len() / 2;
        serve_with(body, move |n| Answer {
            range,
            send: if n == 0 { half } else { usize::MAX },
            ..Answer::default()
        })
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "greycard-store-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        greycard_core::testing::remove_dir_retry(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn body() -> &'static [u8] {
        Box::leak(
            (0..200_000u32)
                .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
                .collect::<Vec<u8>>()
                .into_boxed_slice(),
        )
    }

    /// A model whose files are not on their host yet is not fetched:
    /// nothing is asked of the network and nothing written, its own
    /// file and a Core ML one alike; one put in the store by hand is
    /// had as any other.
    #[test]
    fn an_unpublished_model_is_not_fetched_but_is_had() {
        use crate::registry::{DEPTH, UNPUBLISHED, core_ml_file};
        const FILES: &[File] = &[File {
            url: "https://huggingface.co/jessolmstead/greycard-depth/resolve/0000000000000000000000000000000000000000/da3-metric-large.onnx",
            ..DEPTH.files[0]
        }];
        // The Core ML file as the depth model's was before it was
        // published. `fetch_core_ml` finds a model's by its id, so the
        // held model's is fetched as it would fetch it.
        let fp16 = File {
            url: "https://huggingface.co/jessolmstead/greycard-depth/resolve/0000000000000000000000000000000000000000/da3-metric-large-fp16.onnx",
            ..*core_ml_file(&DEPTH).unwrap()
        };
        assert!(fp16.url.contains(UNPUBLISHED));
        let held = Model {
            id: "held-1",
            files: FILES,
            ..DEPTH
        };
        assert!(FILES[0].url.contains(UNPUBLISHED));
        let root = scratch("unpublished");
        let store = Store::at(&root);
        let progress = |_: Progress| panic!("nothing is downloaded");
        assert!(matches!(
            store.fetch(&held, progress),
            Err(Error::Unpublished(name)) if name == FILES[0].name
        ));
        assert!(matches!(
            store.fetch_extra(&held, &fp16, progress),
            Err(Error::Unpublished(name)) if name == fp16.name
        ));
        let own = store.path(&held, &FILES[0]);
        assert!(!own.exists() && !part_path(&store.dir(&held), &FILES[0]).exists());
        let extra = store.path(&held, &fp16);
        assert!(!extra.exists() && !part_path(&store.dir(&held), &fp16).exists());
        std::fs::File::create(&own)
            .unwrap()
            .set_len(FILES[0].bytes)
            .unwrap();
        assert!(store.have(&held));
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// The file Core ML opens sits in the model's directory, is had by
    /// its size, and is not one the model needs to be had; fetched
    /// alone, it comes once and nothing else of the model is touched.
    #[test]
    fn the_core_ml_file_is_fetched_beside_the_model_and_not_needed() {
        use crate::registry::{DENOISE_BEST, core_ml_file};
        let root = scratch("core-ml");
        let store = Store::at(&root);
        let own = DENOISE_BEST.files[0];
        let fp16 = core_ml_file(&DENOISE_BEST).unwrap();
        let size = |path: PathBuf, bytes: u64| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::File::create(path).unwrap().set_len(bytes).unwrap();
        };
        size(store.path(&DENOISE_BEST, &own), own.bytes);
        assert!(store.have(&DENOISE_BEST), "had without the fp16 file");
        assert_eq!(store.core_ml_path(&DENOISE_BEST), None);
        size(store.path(&DENOISE_BEST, fp16), fp16.bytes - 1);
        assert_eq!(store.core_ml_path(&DENOISE_BEST), None, "short: not had");
        size(store.path(&DENOISE_BEST, fp16), fp16.bytes);
        assert_eq!(
            store.core_ml_path(&DENOISE_BEST),
            Some(root.join(DENOISE_BEST.id).join(fp16.name))
        );
        // Had already: nothing fetched (its URL is not reached).
        store
            .fetch_core_ml(&DENOISE_BEST, |_| panic!("nothing to download"))
            .unwrap();
        // A model without one: nothing to fetch, and none had.
        assert!(store.core_ml_path(&MODELS[0]).is_none());
        store.fetch_core_ml(&MODELS[0], |_| panic!()).unwrap();

        // Fetched from a server: the first answer is dropped halfway
        // and the fetch asks for the rest, which arrives beside the
        // model's own file, left as it was.
        let body = body();
        let (file, seen) = serve(body, true);
        let model = Model {
            files: &[],
            ..DENOISE_BEST
        };
        store.fetch_extra(&model, &file, |_| {}).unwrap();
        assert_eq!(seen.lock().unwrap().len(), 2);
        let path = root.join(DENOISE_BEST.id).join(file.name);
        assert_eq!(store.extra_path(&model, &file), Some(path.clone()));
        assert_eq!(std::fs::read(&path).unwrap(), body);
        assert!(!part_path(&store.dir(&model), &file).exists());
        let note = std::fs::read_to_string(root.join(DENOISE_BEST.id).join("LICENSE.txt")).unwrap();
        assert!(
            note.contains(fp16.sha256),
            "the note names the fp16 file: {note}"
        );
        assert_eq!(
            std::fs::metadata(store.path(&DENOISE_BEST, &own))
                .unwrap()
                .len(),
            own.bytes
        );
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// The values `reports` fell back to, each time it went down.
    fn falls(reports: &[u64]) -> Vec<u64> {
        reports
            .windows(2)
            .filter(|w| w[1] < w[0])
            .map(|w| w[1])
            .collect()
    }

    /// A server that drops every connection after a few bytes: one
    /// fetch asks for the rest each time, from where the part ends,
    /// and finishes the file, the progress never going back.
    #[test]
    fn a_connection_dropped_again_and_again_finishes_in_one_fetch() {
        let body = body();
        let step = 30_000;
        let (file, seen) = serve_with(body, move |_| Answer {
            send: step,
            ..Answer::default()
        });
        let dir = scratch("drops");
        let part = part_path(&dir, &file);
        let mut reports = Vec::new();
        fetch_to(&file, &part, &mut |p| reports.push(p.done)).unwrap();
        assert_eq!(std::fs::read(&part).unwrap(), body);
        assert!(falls(&reports).is_empty(), "{reports:?}");
        assert_eq!(reports.last(), Some(&(body.len() as u64)));
        let want: Vec<Option<String>> = (0..body.len().div_ceil(step))
            .map(|i| (i > 0).then(|| format!("bytes={}-", i * step)))
            .collect();
        assert_eq!(*seen.lock().unwrap(), want);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A server that stops sending: the fetch gives up after [`TRIES`]
    /// attempts that brought nothing and keeps its part, which the next
    /// fetch resumes, its progress starting at what was kept.
    #[test]
    fn a_stalled_download_gives_up_and_the_next_fetch_resumes() {
        let body = body();
        let kept = 50_000;
        let (file, seen) = serve_with(body, move |n| Answer {
            send: if n == 0 { kept } else { 0 },
            ..Answer::default()
        });
        let dir = scratch("stalled");
        let part = part_path(&dir, &file);
        let first = fetch_to(&file, &part, &mut |_| {});
        assert!(matches!(first, Err(Error::Http { .. })), "{first:?}");
        // The first answer's 50 000 bytes are less than a step: it and
        // the empty ones after make up the tries.
        assert_eq!(seen.lock().unwrap().len(), TRIES as usize);
        assert_eq!(std::fs::metadata(&part).unwrap().len(), kept as u64);

        let (file, seen) = serve(body, true);
        let mut reports = Vec::new();
        fetch_to(&file, &part, &mut |p| reports.push((p.done, p.total))).unwrap();
        assert_eq!(std::fs::read(&part).unwrap(), body);
        assert_eq!(reports.first(), Some(&(kept as u64, body.len() as u64)));
        assert_eq!(seen.lock().unwrap()[0], Some(format!("bytes={kept}-")));
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A peer that sends a byte a connection does not count as moving
    /// the download on: the fetch gives up after [`TRIES`] of them.
    #[test]
    fn a_byte_a_connection_gives_up() {
        let body = body();
        let (file, seen) = serve_with(body, |_| Answer {
            send: 1,
            ..Answer::default()
        });
        let dir = scratch("trickle");
        let part = part_path(&dir, &file);
        assert!(fetch_to(&file, &part, &mut |_| {}).is_err());
        assert_eq!(seen.lock().unwrap().len(), TRIES as usize);
        assert_eq!(std::fs::metadata(&part).unwrap().len(), TRIES as u64);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A part left by a process killed mid-download from before parts
    /// carried a hash, or for another revision of the file, is removed
    /// rather than appended to, and the file arrives whole.
    #[test]
    fn a_fetch_removes_parts_of_other_revisions() {
        use crate::registry::DENOISE_BEST;
        let body = body();
        let (file, _) = serve(body, true);
        let root = scratch("killed");
        let model = Model {
            files: Box::leak(Box::new([file])),
            ..DENOISE_BEST
        };
        let store = Store::at(&root);
        let path = store.path(&model, &file);
        let dir = path.parent().unwrap().to_path_buf();
        std::fs::create_dir_all(&dir).unwrap();
        let legacy = dir.join("model.bin.part");
        let other = dir.join("model.bin.0123456789ab.part");
        let unrelated = dir.join("model.bin.data.0123456789ab.part");
        for p in [&legacy, &other, &unrelated] {
            std::fs::write(p, vec![7u8; 1000]).unwrap();
        }
        store.fetch(&model, |_| {}).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), body);
        assert!(!legacy.exists() && !other.exists());
        assert!(unrelated.exists(), "another file's part is not this one's");
        assert!(!part_path(&dir, &file).exists());
        assert!(store.have(&model));
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// A part 0.13.1 kept for a file that has had one revision since
    /// is carried over under the new name, not thrown away.
    #[test]
    fn a_legacy_part_of_the_one_revision_is_carried_over() {
        let dir = scratch("legacy");
        let file = File {
            name: "unet.onnx_data",
            url: closed_url(),
            bytes: 5_134_931_840,
            sha256: LEGACY_PARTS[2],
        };
        let legacy = dir.join("unet.onnx_data.part");
        std::fs::write(&legacy, b"kept bytes").unwrap();
        let part = part_path(&dir, &file);
        remove_stale_parts(&file, &part);
        assert!(!legacy.exists());
        assert_eq!(std::fs::read(&part).unwrap(), b"kept bytes");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A server that answers a range with the whole file in a 200: the
    /// part is started over, not appended to, the file still arrives
    /// whole, and the progress goes back to zero once, with it.
    #[test]
    fn a_server_that_ignores_the_range_starts_the_file_over() {
        let body = body();
        let (file, seen) = serve(body, false);
        let dir = scratch("norange");
        let part = part_path(&dir, &file);
        let mut reports = Vec::new();
        fetch_to(&file, &part, &mut |p| reports.push(p.done)).unwrap();
        assert_eq!(std::fs::read(&part).unwrap(), body);
        assert_eq!(falls(&reports), vec![0], "{reports:?}");
        assert_eq!(reports.last(), Some(&(body.len() as u64)));
        assert_eq!(
            *seen.lock().unwrap(),
            vec![None, Some(format!("bytes={}-", body.len() / 2))]
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A 206 from somewhere other than where the part ends starts the
    /// file over in the same attempt.
    #[test]
    fn a_range_answered_at_another_offset_starts_over() {
        let body = body();
        let (file, seen) = serve_with(body, |_| Answer {
            wrong_offset: true,
            ..Answer::default()
        });
        let dir = scratch("offset");
        let part = part_path(&dir, &file);
        std::fs::write(&part, &body[..50_000]).unwrap();
        fetch_to(&file, &part, &mut |_| {}).unwrap();
        assert_eq!(std::fs::read(&part).unwrap(), body);
        assert_eq!(
            *seen.lock().unwrap(),
            vec![Some("bytes=50000-".to_string()), None]
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A kept part whose whole does not hash to the file's is removed
    /// and the file fetched once more from nothing, the progress going
    /// back to zero with it; a fresh download that does not hash is not
    /// tried again, and leaves no part.
    #[test]
    fn a_resumed_part_that_does_not_hash_starts_over() {
        let body = body();
        let (file, seen) = serve(body, true);
        let dir = scratch("badpart");
        let part = part_path(&dir, &file);
        // Half the file, changed on disk.
        let mut half = body[..body.len() / 2].to_vec();
        half[10] ^= 1;
        std::fs::write(&part, &half).unwrap();
        let mut reports = Vec::new();
        fetch_to(&file, &part, &mut |p| reports.push(p.done)).unwrap();
        assert_eq!(std::fs::read(&part).unwrap(), body);
        assert_eq!(falls(&reports), vec![0], "{reports:?}");
        let seen = seen.lock().unwrap().clone();
        assert_eq!(seen.first(), Some(&Some(format!("bytes={}-", half.len()))));
        assert_eq!(seen.get(1), Some(&None), "started over: {seen:?}");

        let wrong = File {
            sha256: "1111111111111111111111111111111111111111111111111111111111111111",
            ..serve(body, true).0
        };
        let part = part_path(&dir, &wrong);
        let fetched = fetch_to(&wrong, &part, &mut |_| {});
        assert!(matches!(fetched, Err(Error::Hash { .. })), "{fetched:?}");
        assert!(!part.exists());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A host whose file is longer than the registry says fails on the
    /// first answer's headers, with no body read and nothing kept.
    #[test]
    fn a_host_file_longer_than_listed_fails_at_once() {
        let body = body();
        let (served, seen) = serve_with(body, |_| Answer::default());
        let file = File {
            bytes: body.len() as u64 - 1000,
            ..served
        };
        let dir = scratch("longer");
        let part = part_path(&dir, &file);
        let fetched = fetch_to(&file, &part, &mut |_| {});
        assert!(matches!(fetched, Err(Error::Size { .. })), "{fetched:?}");
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert!(!part.exists());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A host whose file is shorter than the registry says: a 206 that
    /// gives the whole length fails at once, and a 416 for a part past
    /// its end costs one more request's headers, not the file.
    #[test]
    fn a_host_file_shorter_than_listed_fails_at_once() {
        let body = body();
        let dir = scratch("shorter");
        let longer = body.len() as u64 + 1000;

        let (served, seen) = serve_with(body, |_| Answer::default());
        let file = File {
            bytes: longer,
            ..served
        };
        let part = part_path(&dir, &file);
        std::fs::write(&part, &body[..1000]).unwrap();
        let fetched = fetch_to(&file, &part, &mut |_| {});
        assert!(matches!(fetched, Err(Error::Size { .. })), "{fetched:?}");
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert!(!part.exists());

        let (served, seen) = serve_with(body, |_| Answer::default());
        let file = File {
            bytes: longer,
            ..served
        };
        std::fs::write(&part, vec![0u8; body.len() + 500]).unwrap();
        let fetched = fetch_to(&file, &part, &mut |_| {});
        assert!(matches!(fetched, Err(Error::Size { .. })), "{fetched:?}");
        assert_eq!(
            *seen.lock().unwrap(),
            vec![Some(format!("bytes={}-", body.len() + 500)), None]
        );
        assert!(!part.exists());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A 404 is asked once and not again.
    #[test]
    fn a_missing_file_is_asked_for_once() {
        let body = body();
        let (file, seen) = serve_with(body, |_| Answer {
            status: Some(404),
            ..Answer::default()
        });
        let dir = scratch("404");
        let part = part_path(&dir, &file);
        let fetched = fetch_to(&file, &part, &mut |_| {});
        assert!(matches!(fetched, Err(Error::Http { .. })), "{fetched:?}");
        assert_eq!(seen.lock().unwrap().len(), 1);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A part that cannot be read or written is a fault of the disk, not
    /// of the network: said as one, and not tried again.
    #[test]
    fn a_write_side_error_is_not_retried() {
        let body = body();
        let (file, seen) = serve_with(body, |_| Answer::default());
        let dir = scratch("write");
        let part = part_path(&dir, &file);
        // A directory where the part would be.
        std::fs::create_dir_all(&part).unwrap();
        let fetched = fetch_to(&file, &part, &mut |_| {});
        assert!(matches!(fetched, Err(Error::Io(_))), "{fetched:?}");
        assert_eq!(seen.lock().unwrap().len(), 1);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A host whose file is shorter than listed and that gives no length
    /// for it, refusing every range: the short end comes twice and is
    /// taken as the file's size, after a bounded few requests.
    #[test]
    fn a_short_body_with_no_length_and_ranges_refused_ends() {
        let body = body();
        let (served, seen) = serve_with(body, |_| Answer {
            send: 100_000,
            unmeasured: true,
            refuse_ranges: true,
            ..Answer::default()
        });
        let dir = scratch("shortprobe");
        let part = part_path(&dir, &served);
        let fetched = fetch_to(&served, &part, &mut |_| {});
        assert!(matches!(fetched, Err(Error::Size { .. })), "{fetched:?}");
        assert_eq!(
            *seen.lock().unwrap(),
            vec![None, Some("bytes=100000-".to_string()), None]
        );
        assert!(!part.exists());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The same short body from a server that ignores the range.
    #[test]
    fn a_short_body_with_no_length_and_ranges_ignored_ends() {
        let body = body();
        let (served, seen) = serve_with(body, |_| Answer {
            send: 100_000,
            unmeasured: true,
            range: false,
            ..Answer::default()
        });
        let dir = scratch("shortignored");
        let part = part_path(&dir, &served);
        let fetched = fetch_to(&served, &part, &mut |_| {});
        assert!(matches!(fetched, Err(Error::Size { .. })), "{fetched:?}");
        assert_eq!(seen.lock().unwrap().len(), 2);
        assert!(!part.exists());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A server that ignores the range and drops each answer a little
    /// sooner: each attempt starts the file over, and the fetch gives
    /// up after [`MAX_FROM_ZERO`] of them.
    #[test]
    fn starting_over_is_bounded() {
        let body = body();
        let (file, seen) = serve_with(body, |n| Answer {
            send: 150_000 - 20_000 * n,
            range: false,
            ..Answer::default()
        });
        let dir = scratch("overs");
        let part = part_path(&dir, &file);
        let fetched = fetch_to(&file, &part, &mut |_| {});
        assert!(matches!(fetched, Err(Error::Http { .. })), "{fetched:?}");
        assert_eq!(seen.lock().unwrap().len(), 1 + MAX_FROM_ZERO as usize);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A server for one file that answers each request on a thread of
    /// its own, says on `asked` when a request comes, and holds its
    /// first answer halfway through the body, saying so on `mid`, until
    /// `go`. It counts the most requests it answered at once and the
    /// whole bodies it sent, and says on `served` once it has counted
    /// an answer: the client may have the last byte before then.
    struct Gated {
        file: File,
        asked: std::sync::mpsc::Receiver<()>,
        mid: std::sync::mpsc::Receiver<()>,
        served: std::sync::mpsc::Receiver<()>,
        go: std::sync::mpsc::Sender<()>,
        most_at_once: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        whole: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    fn serve_gated(body: &'static [u8]) -> Gated {
        use std::io::BufRead;
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        use std::sync::{Arc, Mutex, mpsc};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url: &'static str = Box::leak(
            format!("http://{}/model.bin", listener.local_addr().unwrap()).into_boxed_str(),
        );
        let (asked_tx, asked) = mpsc::channel();
        let (mid_tx, mid) = mpsc::channel();
        let (served_tx, served) = mpsc::channel();
        let (go, go_rx) = mpsc::channel::<()>();
        let go_rx = Arc::new(Mutex::new(go_rx));
        let now = Arc::new(AtomicUsize::new(0));
        let most_at_once = Arc::new(AtomicUsize::new(0));
        let whole = Arc::new(AtomicUsize::new(0));
        let (most, sent) = (most_at_once.clone(), whole.clone());
        std::thread::spawn(move || {
            for (n, stream) in listener.incoming().enumerate() {
                let Ok(mut stream) = stream else { return };
                let (asked_tx, mid_tx, served_tx) =
                    (asked_tx.clone(), mid_tx.clone(), served_tx.clone());
                let go_rx = go_rx.clone();
                let (now, most, sent) = (now.clone(), most.clone(), sent.clone());
                std::thread::spawn(move || {
                    let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                            break;
                        }
                    }
                    let at_once = now.fetch_add(1, SeqCst) + 1;
                    most.fetch_max(at_once, SeqCst);
                    let _ = asked_tx.send(());
                    let len = body.len();
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
                    );
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.write_all(&body[..len / 2]);
                    let _ = stream.flush();
                    if n == 0 {
                        let _ = mid_tx.send(());
                        let _ = go_rx.lock().unwrap().recv();
                    }
                    let _ = stream.write_all(&body[len / 2..]);
                    let _ = stream.flush();
                    sent.fetch_add(1, SeqCst);
                    now.fetch_sub(1, SeqCst);
                    let _ = served_tx.send(());
                    let _ = stream.shutdown(std::net::Shutdown::Both);
                });
            }
        });
        let sha: &'static str = Box::leak(hex(&Sha256::digest(body)).into_boxed_str());
        Gated {
            file: File {
                name: "model.bin",
                url,
                bytes: body.len() as u64,
                sha256: sha,
            },
            asked,
            mid,
            served,
            go,
            most_at_once,
            whole,
        }
    }

    /// Two fetches of one model in one process, the second started
    /// while the first is halfway through the body: the second asks
    /// nothing while the first is under way, and the file comes once.
    #[test]
    fn two_fetches_at_once_download_once() {
        use crate::registry::DENOISE_BEST;
        use std::sync::atomic::Ordering::SeqCst;
        let body = body();
        let gated = serve_gated(body);
        let file = gated.file;
        let root = scratch("twice");
        let model: &'static Model = Box::leak(Box::new(Model {
            files: Box::leak(Box::new([file])),
            ..DENOISE_BEST
        }));
        let store = Store::at(&root);
        let first = {
            let store = store.clone();
            std::thread::spawn(move || store.fetch(model, |_| {}))
        };
        gated.asked.recv().unwrap();
        gated.mid.recv().unwrap();
        // The second says when it starts and reports as it waits, all
        // while the first is held halfway through its body.
        let (about_tx, about) = std::sync::mpsc::channel();
        let (report_tx, reports) = std::sync::mpsc::channel();
        let second = {
            let store = store.clone();
            std::thread::spawn(move || {
                about_tx.send(()).unwrap();
                store.fetch(model, |p| {
                    let _ = report_tx.send(p.done);
                })
            })
        };
        about.recv().unwrap();
        // A report from the second. Had it not waited on the lock, it
        // would have reported only after its request was answered, and
        // the server says a request has come before it answers.
        let waiting = reports.recv_timeout(std::time::Duration::from_secs(5));
        assert!(waiting.is_ok(), "the second reports as it waits");
        assert!(
            gated.asked.try_recv().is_err(),
            "the second asked while the first was under way"
        );
        let asked = gated
            .asked
            .recv_timeout(std::time::Duration::from_millis(300));
        assert!(
            asked.is_err(),
            "the second asked while the first was under way"
        );
        gated.go.send(()).unwrap();
        first.join().unwrap().unwrap();
        second.join().unwrap().unwrap();
        let served = gated.served.recv_timeout(std::time::Duration::from_secs(5));
        assert!(served.is_ok(), "the server counts its answer");
        assert_eq!(std::fs::read(store.path(model, &file)).unwrap(), body);
        assert_eq!(gated.most_at_once.load(SeqCst), 1);
        assert_eq!(gated.whole.load(SeqCst), 1);
        assert!(gated.asked.try_recv().is_err(), "asked once in all");
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// A fetch waits while another holds the file's lock, as another
    /// process would, reporting how far the other's part has got; it
    /// asks nothing until the lock is let go, then goes on. The lock
    /// file left behind holds nothing up.
    #[test]
    fn a_fetch_waits_for_the_lock() {
        use crate::registry::DENOISE_BEST;
        use std::sync::atomic::Ordering::SeqCst;
        let body = body();
        let gated = serve_gated(body);
        let file = gated.file;
        // Nothing to hold back here.
        gated.go.send(()).unwrap();
        let root = scratch("lock");
        let model: &'static Model = Box::leak(Box::new(Model {
            files: Box::leak(Box::new([file])),
            ..DENOISE_BEST
        }));
        let store = Store::at(&root);
        let part = part_path(&store.dir(model), &file);
        std::fs::create_dir_all(store.dir(model)).unwrap();
        let hold = store.hold(&part, &file, &mut |_| {});
        std::fs::write(&part, &body[..1234]).unwrap();
        let (tx, reports) = std::sync::mpsc::channel();
        let fetcher = {
            let store = store.clone();
            std::thread::spawn(move || {
                store.fetch(model, |p| {
                    let _ = tx.send(p.done);
                })
            })
        };
        assert_eq!(
            reports.recv_timeout(std::time::Duration::from_secs(5)),
            Ok(1234),
            "the waiter reports the other's part"
        );
        let asked = gated
            .asked
            .recv_timeout(std::time::Duration::from_millis(500));
        assert!(asked.is_err(), "asked while the lock was held");
        drop(hold);
        fetcher.join().unwrap().unwrap();
        assert!(gated.asked.try_recv().is_ok());
        let served = gated.served.recv_timeout(std::time::Duration::from_secs(5));
        assert!(served.is_ok(), "the server counts its answer");
        assert_eq!(gated.whole.load(SeqCst), 1);
        assert!(store.have(model));
        let locks = std::fs::read_dir(root.join(LOCKS)).unwrap().count();
        assert_eq!(locks, 1);
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// A part no fetch has touched for the time given goes; a fresh
    /// part, one whose fetch holds its lock, a whole file, the lock
    /// files, and anything behind a link out of the store stay.
    #[test]
    fn the_part_sweep_removes_only_old_parts() {
        let root = scratch("partsweep");
        let dir = root.join(crate::registry::SAM.dir());
        std::fs::create_dir_all(&dir).unwrap();
        let old = dir.join("a.onnx.0123456789ab.part");
        let fresh = dir.join("b.onnx.0123456789ab.part");
        let busy = dir.join("e.onnx.0123456789ab.part");
        let whole = dir.join("c.onnx");
        let outside = scratch("partsweep-outside");
        let away = outside.join("d.onnx.0123456789ab.part");
        for p in [&old, &fresh, &busy, &whole, &away] {
            std::fs::write(p, b"bytes").unwrap();
        }
        let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        for p in [&old, &busy, &whole, &away] {
            std::fs::File::options()
                .write(true)
                .open(p)
                .unwrap()
                .set_modified(long_ago)
                .unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, root.join(crate::registry::DEPTH.dir())).unwrap();
        let store = Store::at(&root);
        let holding = store.lock_file(&busy).unwrap();
        holding.lock().unwrap();
        let removed = store.sweep_parts(std::time::Duration::from_secs(60));
        assert_eq!(removed, vec![old.clone()]);
        assert!(fresh.exists() && busy.exists() && whole.exists() && away.exists());
        let locks = std::fs::read_dir(root.join(LOCKS)).unwrap().count();
        assert_eq!(locks, 2, "lock files are left");
        drop(holding);
        greycard_core::testing::remove_dir_retry(&root);
        greycard_core::testing::remove_dir_retry(&outside);
    }

    /// A move's copies and asides a crash left are swept as parts are,
    /// once old; fresh ones and the files they stood for stay.
    #[test]
    fn the_part_sweep_takes_a_moves_leftovers() {
        let root = scratch("movesweep");
        let dir = root.join(crate::registry::SAM.dir());
        std::fs::create_dir_all(&dir).unwrap();
        let copy = dir.join("a.onnx.moving");
        let aside = dir.join("b.onnx.moving-old");
        let aside_1 = dir.join("b.onnx.moving-old.1");
        let fresh = dir.join("c.onnx.moving");
        let whole = dir.join("a.onnx");
        for p in [&copy, &aside, &aside_1, &fresh, &whole] {
            std::fs::write(p, b"bytes").unwrap();
        }
        let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        for p in [&copy, &aside, &aside_1, &whole] {
            std::fs::File::options()
                .write(true)
                .open(p)
                .unwrap()
                .set_modified(long_ago)
                .unwrap();
        }
        let mut removed = Store::at(&root).sweep_parts(std::time::Duration::from_secs(60));
        removed.sort();
        assert_eq!(removed, vec![copy, aside, aside_1]);
        assert!(fresh.exists() && whole.exists());
        assert!(!root.join(LOCKS).exists(), "no lock taken for them");
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// An old part in a runtime's folder or a plugin's goes as a model's
    /// does: a download of Intel's provider broken off and not asked for
    /// again would otherwise stay. Every runtime the store keeps on this
    /// platform has its folder swept.
    #[test]
    fn the_part_sweep_takes_a_runtimes_and_a_plugins_parts() {
        let root = scratch("runtimesweep");
        let store = Store::at(&root);
        let every = || {
            crate::registry::RUNTIMES
                .iter()
                .chain(crate::registry::PLUGINS)
        };
        let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        let mut parts: Vec<PathBuf> = every()
            .map(|r| {
                let dir = store.runtime_dir(r);
                std::fs::create_dir_all(&dir).unwrap();
                let part = part_path(&dir, &r.archive);
                std::fs::write(&part, b"bytes").unwrap();
                std::fs::File::options()
                    .write(true)
                    .open(&part)
                    .unwrap()
                    .set_modified(long_ago)
                    .unwrap();
                part
            })
            .collect();
        parts.sort();
        let mut removed = store.sweep_parts(std::time::Duration::from_secs(60));
        removed.sort();
        assert_eq!(removed, parts);
        assert!(
            crate::registry::kept_runtimes().all(|k| every().any(|r| r.id == k.id)),
            "a runtime kept here is one the sweep knows"
        );
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// A chosen folder without the mark is not swept at all, since the
    /// user may keep anything there; marked, only the model folders are,
    /// and a part in a folder of someone else's stays.
    #[test]
    fn the_part_sweep_leaves_a_folder_not_greycards() {
        let root = scratch("unmarkedsweep");
        let theirs = root.join("sub").join("x.part");
        let ours = root
            .join(crate::registry::SAM.dir())
            .join("a.onnx.0123456789ab.part");
        let long_ago = std::time::SystemTime::now() - PART_KEPT_FOR * 2;
        for p in [&theirs, &ours] {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"bytes").unwrap();
            std::fs::File::options()
                .write(true)
                .open(p)
                .unwrap()
                .set_modified(long_ago)
                .unwrap();
        }
        let store = Store::user_in(Some(root.clone())).unwrap();
        assert!(store.sweep_parts(PART_KEPT_FOR).is_empty());
        assert!(theirs.exists() && ours.exists());
        assert!(!root.join(LOCKS).exists(), "nothing written to it");
        store.mark().unwrap();
        assert_eq!(store.sweep_parts(PART_KEPT_FOR), vec![ours.clone()]);
        assert!(theirs.exists());
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// What a [`serve_script`] server saw and sent.
    #[derive(Default)]
    struct Served {
        requests: std::sync::atomic::AtomicUsize,
        /// Bytes written to the sockets, as far as they took them.
        written: std::sync::atomic::AtomicU64,
        ranges: std::sync::Mutex<Vec<Option<u64>>>,
    }

    impl Served {
        fn load(&self, order: std::sync::atomic::Ordering) -> usize {
            self.requests.load(order)
        }
    }

    /// The start of a scripted answer whose server, after the rest of
    /// it, sends chunks of a chunked body until the client goes.
    const ENDLESS: &[u8] = b"ENDLESS";

    /// A server on the loopback for `body` that answers request `n`,
    /// asked with `Range: bytes=R-` or none, with the raw bytes
    /// `script(n, R)` gives and then closes, each on a thread of its
    /// own. Answers the file and what it saw; the server ends once the
    /// caller drops what it saw, so a caller keeps it until the fetch
    /// is done.
    fn serve_script(
        body: &'static [u8],
        script: impl Fn(usize, Option<u64>) -> Vec<u8> + Send + Sync + 'static,
    ) -> (File, std::sync::Arc<Served>) {
        use std::io::BufRead;
        use std::sync::Arc;
        use std::sync::atomic::Ordering::SeqCst;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url: &'static str = Box::leak(
            format!("http://{}/model.bin", listener.local_addr().unwrap()).into_boxed_str(),
        );
        let served = Arc::new(Served::default());
        // A test that makes a server a case, over a thousand cases, must
        // not keep a socket for each until the process ends.
        let watched = Arc::downgrade(&served);
        listener.set_nonblocking(true).unwrap();
        let script = Arc::new(script);
        std::thread::spawn(move || {
            loop {
                let mut stream = match listener.accept() {
                    Ok((stream, _)) => stream,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        if watched.strong_count() == 0 {
                            return;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(1));
                        continue;
                    }
                    Err(_) => return,
                };
                let Some(counted) = watched.upgrade() else {
                    return;
                };
                // Some systems hand an accepted socket the listener's mode.
                stream.set_nonblocking(false).unwrap();
                let n = counted.requests.fetch_add(1, SeqCst);
                let script = script.clone();
                std::thread::spawn(move || {
                    let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                    let mut range = None;
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                            break;
                        }
                        let lower = line.to_ascii_lowercase();
                        if let Some(v) = lower.strip_prefix("range:") {
                            range = v
                                .trim()
                                .strip_prefix("bytes=")
                                .and_then(|r| r.strip_suffix('-'))
                                .and_then(|r| r.parse::<u64>().ok());
                        }
                    }
                    counted.ranges.lock().unwrap().push(range);
                    let reply = script(n, range);
                    let (endless, reply) = match reply.strip_prefix(ENDLESS) {
                        Some(rest) => (true, rest),
                        None => (false, &reply[..]),
                    };
                    let mut send = |bytes: &[u8]| {
                        for chunk in bytes.chunks(64 << 10) {
                            if stream.write_all(chunk).is_err() {
                                return false;
                            }
                            counted.written.fetch_add(chunk.len() as u64, SeqCst);
                        }
                        true
                    };
                    if send(reply) && endless {
                        let chunk = [b"10000\r\n".as_slice(), &[0u8; 1 << 16], b"\r\n"].concat();
                        while send(&chunk) {}
                    }
                    let _ = stream.flush();
                    let _ = stream.shutdown(std::net::Shutdown::Both);
                });
            }
        });
        let sha: &'static str = Box::leak(hex(&Sha256::digest(body)).into_boxed_str());
        let file = File {
            name: "model.bin",
            url,
            bytes: body.len() as u64,
            sha256: sha,
        };
        (file, served)
    }

    /// A raw answer: a status line, headers, and a body.
    fn raw(status: &str, headers: &[String], body: &[u8]) -> Vec<u8> {
        let mut out = format!("HTTP/1.1 {status}\r\n").into_bytes();
        for h in headers {
            out.extend_from_slice(h.as_bytes());
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(b"Connection: close\r\n\r\n");
        out.extend_from_slice(body);
        out
    }

    /// The kinds of answer the hostile-server table goes through.
    #[derive(Debug, Clone, Copy)]
    enum Kind {
        Whole,
        Right,
        WrongOffset,
        WrongTotal,
        NoContentRange,
        Refused,
        S500,
        S503,
        S429,
        RedirectLoop,
        RedirectWithBody,
        EndlessRedirect,
        CloseBeforeHeaders,
        CloseMidHeaders,
    }

    /// How an answer's Content-Length stands to its body.
    #[derive(Debug, Clone, Copy)]
    enum Length {
        Right,
        Absent,
        Larger,
        Smaller,
    }

    /// One answer of the table to a request ranged at `range`.
    fn hostile(
        body: &[u8],
        kind: Kind,
        length: Length,
        honored: bool,
        cut: Option<usize>,
        range: Option<u64>,
    ) -> Vec<u8> {
        let len = body.len();
        let start = range.filter(|_| honored).unwrap_or(0) as usize;
        let empty = |status: &str, extra: &[String]| {
            let mut h = extra.to_vec();
            h.push("Content-Length: 0".into());
            raw(status, &h, b"")
        };
        let refused = || {
            empty(
                "416 Range Not Satisfiable",
                &[format!("Content-Range: bytes */{len}")],
            )
        };
        let (status, from, range_header) = match kind {
            Kind::Whole => ("200 OK", 0, None),
            Kind::Right if start >= len => return refused(),
            Kind::Right => (
                "206 Partial Content",
                start,
                Some(format!("bytes {start}-{}/{len}", len - 1)),
            ),
            Kind::WrongOffset => {
                let at = (start + 7) % len;
                (
                    "206 Partial Content",
                    at,
                    Some(format!("bytes {at}-{}/{len}", len - 1)),
                )
            }
            Kind::WrongTotal if start >= len => return refused(),
            Kind::WrongTotal => (
                "206 Partial Content",
                start,
                Some(format!("bytes {start}-{}/{}", len - 1, len + 10)),
            ),
            Kind::NoContentRange if start >= len => return refused(),
            Kind::NoContentRange => ("206 Partial Content", start, None),
            Kind::Refused => return refused(),
            Kind::S500 => return empty("500 Internal Server Error", &[]),
            Kind::S503 => return empty("503 Service Unavailable", &[]),
            Kind::S429 => return empty("429 Too Many Requests", &[]),
            Kind::RedirectLoop => return empty("302 Found", &["Location: /model.bin".into()]),
            Kind::RedirectWithBody => {
                return raw(
                    "302 Found",
                    &[
                        "Location: /model.bin".into(),
                        format!("Content-Length: {len}"),
                    ],
                    body,
                );
            }
            Kind::EndlessRedirect => {
                let head = raw(
                    "302 Found",
                    &[
                        "Location: /model.bin".into(),
                        "Transfer-Encoding: chunked".into(),
                    ],
                    b"",
                );
                return [ENDLESS, &head].concat();
            }
            Kind::CloseBeforeHeaders => return Vec::new(),
            Kind::CloseMidHeaders => return b"HTTP/1.1 200 OK\r\nContent-Le".to_vec(),
        };
        let slice = &body[from..];
        let mut headers = Vec::new();
        if let Some(r) = range_header {
            headers.push(format!("Content-Range: {r}"));
        }
        match length {
            Length::Right => headers.push(format!("Content-Length: {}", slice.len())),
            Length::Absent => {}
            Length::Larger => headers.push(format!("Content-Length: {}", slice.len() + 100)),
            Length::Smaller => headers.push(format!(
                "Content-Length: {}",
                slice.len().saturating_sub(100)
            )),
        }
        let sent = &slice[..slice.len().min(cut.unwrap_or(usize::MAX))];
        raw(status, &headers, sent)
    }

    /// Every hostile server of the table, with and without a part from
    /// before: the fetch returns, within its budget, and a fetch that
    /// succeeds has the file whole. Answers that are the file plainly
    /// sent are fetched.
    #[test]
    fn every_hostile_server_ends_within_the_budget() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let body: &'static [u8] = &body()[..70_000];
        let len = body.len();
        let kinds = [
            Kind::Whole,
            Kind::Right,
            Kind::WrongOffset,
            Kind::WrongTotal,
            Kind::NoContentRange,
            Kind::Refused,
            Kind::S500,
            Kind::S503,
            Kind::S429,
            Kind::RedirectLoop,
            Kind::RedirectWithBody,
            Kind::EndlessRedirect,
            Kind::CloseBeforeHeaders,
            Kind::CloseMidHeaders,
        ];
        let lengths = [
            Length::Right,
            Length::Absent,
            Length::Larger,
            Length::Smaller,
        ];
        let cuts = [
            None,
            Some(0),
            Some(1),
            Some(STEP as usize - 1),
            Some(STEP as usize),
            Some(len - 1),
        ];
        let mut cases = Vec::new();
        for kind in kinds {
            for length in lengths {
                for honored in [true, false] {
                    for cut in cuts {
                        for with_part in [true, false] {
                            cases.push((kind, length, honored, cut, with_part));
                        }
                    }
                }
            }
        }
        assert_eq!(cases.len(), 1344);
        let root = scratch("hostile");
        let next = AtomicUsize::new(0);
        let fetched = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    loop {
                        let i = next.fetch_add(1, SeqCst);
                        let Some(&(kind, length, honored, cut, with_part)) = cases.get(i) else {
                            return;
                        };
                        let case = format!(
                            "{kind:?} {length:?} honored {honored} cut {cut:?} part {with_part}"
                        );
                        let (file, requests) = serve_script(body, move |_, range| {
                            hostile(body, kind, length, honored, cut, range)
                        });
                        let dir = root.join(i.to_string());
                        std::fs::create_dir_all(&dir).unwrap();
                        let part = part_path(&dir, &file);
                        if with_part {
                            std::fs::write(&part, &body[..30_000]).unwrap();
                        }
                        let (result, spent) = fetch_counted(&file, &part, &mut |_| {});
                        assert!(spent.requests <= spent.max_requests, "{case}: {spent:?}");
                        assert!(spent.bytes <= spent.max_bytes, "{case}: {spent:?}");
                        let asked = requests.load(SeqCst) as u64;
                        assert!(asked <= spent.max_requests, "{case}: {asked} requests");
                        if result.is_ok() {
                            assert_eq!(std::fs::read(&part).unwrap(), body, "{case}");
                            fetched.fetch_add(1, SeqCst);
                        }
                        let plain = matches!(kind, Kind::Whole | Kind::Right)
                            && matches!(length, Length::Right | Length::Absent)
                            && cut.is_none();
                        if plain {
                            assert!(result.is_ok(), "{case}: {result:?}");
                        }
                    }
                });
            }
        });
        // At least the plain answers, both kinds, both lengths, ranges
        // honored or not, with a part or without.
        assert!(fetched.load(SeqCst) >= 16, "{}", fetched.load(SeqCst));
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// The scripts that once fetched the file without end: a 200 cut
    /// short, then for the range a 416 (or a 206 from the start), then
    /// a 503 (or a close before the headers), over and over. Each ends
    /// after a few requests, having taken the file no more than once a start-over.
    #[test]
    fn alternating_cut_and_refused_answers_end() {
        let body = body();
        let len = body.len();
        for (cut, from_start, closed) in [
            (len - 1, false, false),
            (len / 2, false, false),
            (len - 1, true, false),
            (len - 1, false, true),
            (len / 2, true, true),
        ] {
            let (file, requests) = serve_script(body, move |n, range| match n % 3 {
                0 => raw("200 OK", &[format!("Content-Length: {len}")], &body[..cut]),
                1 if from_start || range.is_none() => raw(
                    "206 Partial Content",
                    &[
                        format!("Content-Range: bytes 0-{}/{len}", len - 1),
                        format!("Content-Length: {len}"),
                    ],
                    &body[..cut],
                ),
                1 => raw(
                    "416 Range Not Satisfiable",
                    &[
                        format!("Content-Range: bytes */{len}"),
                        "Content-Length: 0".into(),
                    ],
                    b"",
                ),
                _ if closed => Vec::new(),
                _ => raw(
                    "503 Service Unavailable",
                    &["Content-Length: 0".into()],
                    b"",
                ),
            });
            let dir = scratch("alternating");
            let part = part_path(&dir, &file);
            let (result, spent) = fetch_counted(&file, &part, &mut |_| {});
            let case = format!("cut {cut} from start {from_start} closed {closed}");
            assert!(result.is_err(), "{case}");
            let asked = requests.load(std::sync::atomic::Ordering::SeqCst);
            assert!(
                asked <= 3 * MAX_FROM_ZERO as usize + 3,
                "{case}: {asked} requests"
            );
            assert!(
                spent.bytes <= u64::from(MAX_FROM_ZERO + 1) * len as u64,
                "{case}: {spent:?}"
            );
            greycard_core::testing::remove_dir_retry(&dir);
        }
    }

    /// A 206 whose range names the registry's size is never taken for a
    /// short file, however it ends: empty answers to a part give up as a
    /// dropped connection with the part kept, and a 200 with no length
    /// cut short, then an empty 206, then a good one, arrives whole.
    #[test]
    fn a_short_206_that_names_the_size_is_not_a_size_error() {
        let file_len = 1_048_576usize;
        let body: &'static [u8] = Box::leak(
            (0..file_len as u32)
                .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
                .collect::<Vec<u8>>()
                .into_boxed_slice(),
        );
        let empty_206 = move |from: u64| {
            raw(
                "206 Partial Content",
                &[format!(
                    "Content-Range: bytes {from}-{}/{file_len}",
                    file_len - 1
                )],
                b"",
            )
        };
        let (file, requests) = serve_script(body, move |_, range| empty_206(range.unwrap_or(0)));
        let dir = scratch("short206");
        let part = part_path(&dir, &file);
        std::fs::write(&part, &body[..300_000]).unwrap();
        let fetched = fetch_to(&file, &part, &mut |_| {});
        assert!(matches!(fetched, Err(Error::Http { .. })), "{fetched:?}");
        assert_eq!(
            requests.load(std::sync::atomic::Ordering::SeqCst),
            TRIES as usize
        );
        assert_eq!(std::fs::read(&part).unwrap(), &body[..300_000]);
        std::fs::remove_file(&part).unwrap();

        let (file, _served) = serve_script(body, move |n, range| match n {
            0 => raw("200 OK", &[], &body[..50_000]),
            1 => empty_206(range.unwrap_or(0)),
            _ => {
                let from = range.unwrap_or(0) as usize;
                raw(
                    "206 Partial Content",
                    &[
                        format!("Content-Range: bytes {from}-{}/{file_len}", file_len - 1),
                        format!("Content-Length: {}", file_len - from),
                    ],
                    &body[from..],
                )
            }
        });
        fetch_to(&file, &part, &mut |_| {}).unwrap();
        assert_eq!(std::fs::read(&part).unwrap(), body);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A body with no length that goes quiet after its last byte is not
    /// waited on: the read stops at the file's size.
    #[test]
    fn a_body_with_no_length_is_read_to_the_size_and_no_further() {
        use std::io::BufRead;
        let body = body();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url: &'static str = Box::leak(
            format!("http://{}/model.bin", listener.local_addr().unwrap()).into_boxed_str(),
        );
        std::thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
            }
            let _ = stream.write_all(&raw("200 OK", &[], body));
            let _ = stream.flush();
            // Quiet, the connection left open.
            std::thread::sleep(std::time::Duration::from_secs(5));
        });
        let file = File {
            name: "model.bin",
            url,
            bytes: body.len() as u64,
            sha256: Box::leak(hex(&Sha256::digest(body)).into_boxed_str()),
        };
        let dir = scratch("quiet");
        let part = part_path(&dir, &file);
        let started = std::time::Instant::now();
        fetch_to(&file, &part, &mut |_| {}).unwrap();
        assert!(started.elapsed() < std::time::Duration::from_secs(3));
        assert_eq!(std::fs::read(&part).unwrap(), body);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A redirect with a large body: its body is never read, the file
    /// arrives from where it points, and the server could hand over only
    /// what the socket took before the client went.
    #[test]
    fn a_redirect_body_is_not_read() {
        use std::sync::atomic::Ordering::SeqCst;
        let body: &'static [u8] = &body()[..70_000];
        let zeros: &'static [u8] = Box::leak(vec![0u8; 50_000_000].into_boxed_slice());
        let (file, served) = serve_script(body, move |n, _| match n {
            0 => raw(
                "302 Found",
                &[
                    "Location: /model.bin".into(),
                    format!("Content-Length: {}", zeros.len()),
                ],
                zeros,
            ),
            _ => raw("200 OK", &[format!("Content-Length: {}", body.len())], body),
        });
        let dir = scratch("redirectbody");
        let part = part_path(&dir, &file);
        let (result, spent) = fetch_counted(&file, &part, &mut |_| {});
        result.unwrap();
        assert_eq!(std::fs::read(&part).unwrap(), body);
        assert_eq!((spent.requests, spent.bytes), (2, body.len() as u64));
        let written = served.written.load(SeqCst);
        assert!(written < 25_000_000, "{written} bytes taken");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A chain of [`HOPS`] redirects is followed; one more is an error,
    /// not tried again.
    #[test]
    fn redirects_are_followed_up_to_the_hops() {
        use std::sync::atomic::Ordering::SeqCst;
        let body = body();
        for (chain, ok) in [(HOPS as usize, true), (HOPS as usize + 1, false)] {
            let (file, served) = serve_script(body, move |n, _| {
                if n < chain {
                    raw(
                        "307 Temporary Redirect",
                        &["Location: /model.bin".into(), "Content-Length: 0".into()],
                        b"",
                    )
                } else {
                    raw("200 OK", &[format!("Content-Length: {}", body.len())], body)
                }
            });
            let dir = scratch("hops");
            let part = part_path(&dir, &file);
            let fetched = fetch_to(&file, &part, &mut |_| {});
            assert_eq!(fetched.is_ok(), ok, "{chain}: {fetched:?}");
            assert_eq!(served.requests.load(SeqCst), HOPS as usize + 1, "{chain}");
            greycard_core::testing::remove_dir_retry(&dir);
        }
    }

    /// A relative Location is resolved against the URL that gave it,
    /// and the range goes with each hop, so a part resumes through a
    /// redirect.
    #[test]
    fn a_relative_redirect_keeps_the_range() {
        let body = body();
        let (file, served) = serve_script(body, move |n, range| {
            if n == 0 {
                raw(
                    "302 Found",
                    &["Location: model.bin".into(), "Content-Length: 0".into()],
                    b"",
                )
            } else {
                let from = range.unwrap_or(0) as usize;
                raw(
                    "206 Partial Content",
                    &[
                        format!(
                            "Content-Range: bytes {from}-{}/{}",
                            body.len() - 1,
                            body.len()
                        ),
                        format!("Content-Length: {}", body.len() - from),
                    ],
                    &body[from..],
                )
            }
        });
        let dir = scratch("relative");
        let part = part_path(&dir, &file);
        std::fs::write(&part, &body[..50_000]).unwrap();
        fetch_to(&file, &part, &mut |_| {}).unwrap();
        assert_eq!(std::fs::read(&part).unwrap(), body);
        assert_eq!(
            *served.ranges.lock().unwrap(),
            vec![Some(50_000), Some(50_000)]
        );
        assert_eq!(
            resolve("https://h.example/a/b/c?x=1", "d").as_deref(),
            Some("https://h.example/a/b/d")
        );
        assert_eq!(
            resolve("https://h.example/a/b", "/e").as_deref(),
            Some("https://h.example/e")
        );
        assert_eq!(
            resolve("https://h.example/a", "//cdn.example/f").as_deref(),
            Some("https://cdn.example/f")
        );
        assert_eq!(
            resolve("https://h.example/a", "http://other.example/g").as_deref(),
            Some("http://other.example/g")
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Locations resolved as RFC 3986 says, each against one base.
    #[test]
    fn a_location_is_resolved_as_the_rfc_says() {
        let base = "https://h.example/a/b?old=1";
        for (location, want) in [
            ("https://x.example/y", Some("https://x.example/y")),
            ("HTTPS://h.example/x", Some("HTTPS://h.example/x")),
            ("//cdn.example/f", Some("https://cdn.example/f")),
            ("/e", Some("https://h.example/e")),
            (
                "/p?r=https://x.example/y",
                Some("https://h.example/p?r=https://x.example/y"),
            ),
            ("d", Some("https://h.example/a/d")),
            ("../c", Some("https://h.example/c")),
            ("./d/../e", Some("https://h.example/a/e")),
            ("../../../c", Some("https://h.example/c")),
            ("..", Some("https://h.example/")),
            ("?sig=1", Some("https://h.example/a/b?sig=1")),
            ("d#frag", Some("https://h.example/a/d")),
            (
                "/f?X-Amz-Signature=ab%2Fcd%3D&Expires=1&a=b%20c",
                Some("https://h.example/f?X-Amz-Signature=ab%2Fcd%3D&Expires=1&a=b%20c"),
            ),
            ("", None),
            ("   ", None),
        ] {
            assert_eq!(resolve(base, location).as_deref(), want, "{location:?}");
        }
        // Each comes out where a redirect may go.
        for location in ["/p?r=https://x.example/y", "../c", "HTTPS://h.example/x"] {
            let next = resolve(base, location).unwrap();
            assert!(may_follow(base, &next), "{location}: {next}");
        }
    }

    /// A fetch that went on without the lock has its part hashed again
    /// from disk before it is taken; one under the lock trusts the
    /// running hash.
    #[test]
    fn an_unlocked_fetch_hashes_its_part_again() {
        let dir = scratch("unlocked");
        let bytes = b"the file's bytes";
        let file = File {
            name: "x",
            url: closed_url(),
            bytes: bytes.len() as u64,
            sha256: Box::leak(hex(&Sha256::digest(bytes)).into_boxed_str()),
        };
        let part = part_path(&dir, &file);
        std::fs::write(&part, bytes).unwrap();
        Hold { lock: None }.verify(&part, &file).unwrap();
        std::fs::write(&part, b"another writer's").unwrap();
        let locked = Hold {
            lock: Some(std::fs::File::open(&part).unwrap()),
        };
        locked.verify(&part, &file).unwrap();
        drop(locked);
        let unlocked = Hold { lock: None }.verify(&part, &file);
        assert!(matches!(unlocked, Err(Error::Hash { .. })), "{unlocked:?}");
        assert!(!part.exists());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// An https file is never followed to plain http; an http one, as in
    /// these tests, may go either way.
    #[test]
    fn a_redirect_off_https_is_refused() {
        assert!(!may_follow("https://a.example/f", "http://b.example/f"));
        assert!(!may_follow("HTTPS://a.example/f", "http://b.example/f"));
        assert!(may_follow("https://a.example/f", "HTTPS://b.example/f"));
        assert!(may_follow("https://a.example/f", "https://b.example/f"));
        assert!(may_follow("http://a.example/f", "http://b.example/f"));
        assert!(may_follow("http://a.example/f", "https://b.example/f"));
    }

    /// Hashing stays linear in the file however often the connection
    /// drops: a part found at the start is read back once, and nothing
    /// after.
    #[test]
    fn a_part_is_read_back_once_a_fetch() {
        let body: &'static [u8] = Box::leak(
            (0..1_000_000u32)
                .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
                .collect::<Vec<u8>>()
                .into_boxed_slice(),
        );
        let (file, _) = serve_with(body, |_| Answer {
            send: 30_000,
            ..Answer::default()
        });
        let dir = scratch("reread");
        let part = part_path(&dir, &file);
        std::fs::write(&part, &body[..100_000]).unwrap();
        let (result, spent) = fetch_counted(&file, &part, &mut |_| {});
        result.unwrap();
        assert_eq!(std::fs::read(&part).unwrap(), body);
        assert_eq!(spent.reread, 100_000);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A retired file at its size and hash goes, with its directory
    /// and the license note beside it; one of the same name and size
    /// but other bytes stays, as does the directory of a model in use.
    #[test]
    fn the_sweep_removes_a_retired_file_and_only_that() {
        let root = std::env::temp_dir().join(format!(
            "greycard-store-sweep-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        greycard_core::testing::remove_dir_retry(&root);
        let bytes: &[u8] = b"an old model's weights";
        let sha =
            |b: &[u8]| -> &'static str { Box::leak(hex(&Sha256::digest(b)).into_boxed_str()) };
        let file = |name: &'static str| File {
            name,
            url: "http://greycard-store-test.invalid/old.onnx",
            bytes: bytes.len() as u64,
            sha256: sha(bytes),
        };
        let retired = [
            Retired {
                dir: "old-model",
                file: file("old.onnx"),
            },
            Retired {
                dir: "other-model",
                file: file("other.onnx"),
            },
        ];
        let old = root.join("old-model");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("old.onnx"), bytes).unwrap();
        std::fs::write(old.join("LICENSE.txt"), "a note").unwrap();
        // The same name and size, other bytes: not the file listed.
        let other = root.join("other-model");
        std::fs::create_dir_all(&other).unwrap();
        let changed: Vec<u8> = bytes.iter().map(|b| b ^ 1).collect();
        std::fs::write(other.join("other.onnx"), &changed).unwrap();
        let store = Store::at(&root);
        let removed = store.sweep(&retired);
        assert_eq!(removed, vec![(old.join("old.onnx"), bytes.len() as u64)]);
        assert!(!old.exists());
        assert_eq!(std::fs::read(other.join("other.onnx")).unwrap(), changed);
        // A second sweep finds nothing to do.
        assert!(store.sweep(&retired).is_empty());
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// The Carve file is retired and is no model's in use.
    #[test]
    fn the_carve_fill_is_retired() {
        assert!(RETIRED.iter().any(|r| r.file.name == "lama_fp32.onnx"));
        for r in RETIRED {
            assert!(
                MODELS
                    .iter()
                    .chain(crate::registry::UNLISTED)
                    .all(|m| m.id != r.dir),
                "{} is in use",
                r.dir
            );
        }
    }

    #[test]
    fn hex_is_lowercase_and_padded() {
        assert_eq!(hex(&[0, 15, 255]), "000fff");
    }
}
