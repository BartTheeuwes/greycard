//! The library index as the editor keeps it (notes §160): the open
//! folder indexed on a thread of its own, each sidecar write's row
//! brought up to date after it, and the filter bar's EXIF questions
//! answered from it.
//!
//! Two connections. The indexer's thread holds the one that writes:
//! `index_folder` when a folder opens and `index_file` after a save,
//! neither on the UI thread, so the first frame never waits for a
//! pass. A pass stops between batches when the window has moved to
//! another folder, or when a save's row is waiting, and takes up
//! again after. The UI thread holds one opened read-only once the
//! indexer has made the file, and asks it the filter's questions —
//! which frames pass the EXIF tests, and each facet's `GROUP BY`. Its
//! busy timeout is a few milliseconds: under write-ahead logging a
//! reader waits only while the log is recovered or checkpointed, and
//! the window keeps its last answer then rather than wait.
//!
//! The passes themselves run on a lane of their own, a thread with a
//! third connection, which the indexer's thread waits on. A root is
//! looked at before a pass over it begins, with the roots' 3 s look
//! and a second try on it up to 6 s (`roots::PASS_PATIENCE`), and one
//! that does not answer is skipped; a pass that goes quiet in
//! the middle (a share that answered the look and then stopped) is set
//! aside on its lane after [`PASS_WAIT`], the same 3 s (15 s on a local
//! disk, [`LOCAL_PASS_WAIT`]), and its root
//! is skipped until it is back, when its report lands as any other. So
//! a hung root holds the other roots' passes and their reports for that
//! once at most. The rows of the window's own saves (`index_file`) and
//! deletes (`forget`) are still written on the indexer's thread itself,
//! unguarded: one for a frame on a share that hangs holds it there.
//!
//! The keyword's chips are counted from the sidecars in hand, as the
//! meta rows are: the keyword is the sidecar's, the window has it
//! before any row does, and under `--no-sidecars` the rows say what
//! the disk says and the window does not.
//!
//! The database is the user's, `Library::user_path()`, unless
//! `--library` names another. A test never starts an indexer on it:
//! it opens a library of its own in its own directory, and the state
//! it builds has none.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use greycard_library::missing::Missing;
use greycard_library::{Change, FacetCount, GIVE_UP_AFTER, Library, Report};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::filter::{self, Facet};
use crate::{App, FacetChip, FacetRow, Shared, State, tr};

/// How often a long pass tells the window how far it has got, so a
/// facet fills in and a frame the filter does not want goes, while
/// the pass is still running.
const PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// How often a pass in the background says it has got further: less
/// often than a folder's, since each word has the list under the
/// roots read again.
const BACKGROUND_EVERY: Duration = Duration::from_secs(2);

/// How often a walk in the background says in the log how far it has got:
/// a walk over a large share that finds nothing new says nothing else for
/// many minutes.
const WALK_LOG_EVERY: Duration = Duration::from_secs(60);

/// Maximum number of values listed in a facet column (sorted by count when
/// capped; active values are always kept). Columns scroll, so this only
/// bounds folders with thousands of keywords; remaining values are still
/// searchable in the text field (`keyword:dusk`).
pub(crate) const CHIPS_A_FACET: usize = 200;

/// How long the window's reads wait on a lock before keeping the
/// last answer.
const READ_WAIT: Duration = Duration::from_millis(20);

/// A pass that failed — the library locked by another process past
/// its timeout, say — is asked again this long after, this many
/// times, before the window says the index is unavailable.
const RETRY_AFTER: Duration = Duration::from_secs(2);
const RETRIES: u32 = 5;

/// The generation that stops every pass: the editor is leaving.
const LEAVING: u64 = u64::MAX;

/// What the window asks of the indexer.
enum Ask {
    /// Index these folders, the generation saying which open asked.
    Folders { dirs: Vec<PathBuf>, generation: u64 },
    /// Bring this file's row up to date after its sidecar was saved.
    File(PathBuf),
    /// Forget these files' rows: the window deleted the files.
    Forget(Vec<PathBuf>),
    /// Forget these missing files' rows, those still missing: Settings'
    /// Forget missing frames, which looked at the disk first.
    ForgetMissing(Vec<Missing>),
    /// The lens database changed: every develop key in the index was
    /// made with the old one and is cleared, to be filled by the next
    /// pass over each folder.
    KeysStale,
    /// Drop the archive writes owed by frames under this root, or to
    /// it: the root was taken out of the library (§233).
    ForgetPendingUnder(PathBuf),
    /// Every root in the library, at a launch: those with rows marked
    /// walked, once a library ([`Library::seed_walked_whole`]).
    SeedWalked(Vec<PathBuf>),
    /// Take these files' rows from the first path to the second: the
    /// window moved the files itself (Move rejects, Move back).
    Moved(Vec<(PathBuf, PathBuf)>),
    /// The launch pass: each root's tree, one after another, in the
    /// background of everything else; with the network mounts below
    /// them that their walks leave out, as the same look found them, so
    /// the two never arrive apart. Roots just `added` to the library go
    /// ahead of the launch's walks instead, and the walk under way gives
    /// way to them.
    Roots {
        roots: Vec<PathBuf>,
        left_out: Vec<PathBuf>,
        added: bool,
    },
    /// What the watcher saw change under the roots, in the
    /// background too, but ahead of the launch pass.
    Changes(Vec<Change>),
    /// The timer's tick over the roots on a network mount: a tree pass
    /// over each, behind everything else ([`queue_poll`]).
    Poll(Vec<PathBuf>),
    /// Roots found answering again by the window, each with when: a walk
    /// of each for what changed while it was away, unless one is waiting
    /// or one read it whole since ([`Retries::walked`]). The timer's walk
    /// that brought it back lands before this is read, the indexer's
    /// thread waiting on it, so a check of what is waiting alone would
    /// walk a large share twice running.
    ///
    /// `asked`: folders the user added again under a root (a forced walk
    /// of the subtree), each with when; skipped the same way, but a walk
    /// landed since covers it on a local root too: its watch was up.
    Back {
        roots: Vec<(PathBuf, Instant)>,
        asked: bool,
    },
    /// The network mounts below the local roots, all of them as the
    /// last watcher's build found them: a local root's walk leaves them
    /// out, since each is passed over as its own root, so a share there
    /// that hangs holds its own pass and not the local root's.
    LeftOut(Vec<PathBuf>),
    /// The focus scorer wrote scores for rows in these folders: said
    /// to the window from the indexer's thread ([`Told::Scored`]).
    Scored(Vec<PathBuf>),
    /// The editor is leaving: wakes a thread waiting on the next
    /// ask, which the watcher's end of the channel would otherwise
    /// keep waiting.
    Leave,
}

/// A pass in the background: the launch pass over a root, a change the
/// watcher saw, or the timer's tree pass over a root on a network
/// mount.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Background {
    Root(PathBuf),
    Change(Change),
    Poll(PathBuf),
}

impl Background {
    fn path(&self) -> &Path {
        match self {
            Background::Root(p) | Background::Poll(p) => p,
            Background::Change(c) => c.path(),
        }
    }
}

/// What the indexer tells the window.
#[derive(Debug)]
pub(crate) enum Told {
    /// The library is open, at this path; the window may read it.
    Opened(PathBuf),
    /// It could not be opened, or the thread died, and nothing more
    /// will be indexed this session: what went wrong, for the log,
    /// and the window's words for it, which stay in the facets' row
    /// through every folder opened after.
    Failed { message: String, notice: String },
    /// A pass is `done` files of `total` into the folders asked for.
    Progress {
        generation: u64,
        done: usize,
        total: usize,
    },
    /// The folders asked for are indexed, or the pass over one of
    /// them failed with `error` — the library locked, most likely —
    /// and the rest were done.
    Indexed {
        generation: u64,
        report: Report,
        seconds: f64,
        error: Option<String>,
    },
    /// Rows after saves are up to date, with the files among them found
    /// rewritten in place since their last pass, for the collections,
    /// and the folders where a file's row was added, moved, or back (an
    /// Edit in's TIFF, a merge), whose root is counted and its tree
    /// built again.
    FilesIndexed(Vec<greycard_library::Rehash>, Vec<PathBuf>),
    /// The window's own moves are in the rows: the folders they left
    /// and went to, so a root's tree over them is built again. A move
    /// inside a root moves no root's count, and the folder passes
    /// after it find the rows already where they are.
    Moved(Vec<PathBuf>),
    /// Moves or deletes of the window's own that are not in the rows:
    /// the folders they are in. Kept out by the library's lock past
    /// [`Guard::writes_for`], they are still owed, and their `Moved` or
    /// `Forgotten` comes when they are in; refused for anything else,
    /// they are dropped, and the log says why.
    NotWritten(Vec<PathBuf>),
    /// The rows of files the window deleted are gone, this many, and
    /// the folders they were in, so a root's tree over them is built
    /// again: a rejects folder deleted whole leaves no row to be a
    /// node, and a delete inside a root need not move its count.
    Forgotten(usize, Vec<PathBuf>),
    /// The missing files Settings asked to forget whose rows are gone;
    /// `None` when the index could not be written, and none went.
    ForgotMissing(Option<Vec<Missing>>),
    /// A pass in the background is done: a root's tree for the
    /// launch pass (`launch`), or a folder or a tree the watcher saw
    /// change. `error` as for `Indexed`.
    Background {
        path: PathBuf,
        launch: bool,
        report: Report,
        seconds: f64,
        error: Option<String>,
    },
    /// A pass in the background has got further under `path`, and
    /// has written what it found so far: `placed` rows added, moved,
    /// back, or missing since the last word, which move a root's tree
    /// and counts, and `refreshed` rows written otherwise (a sidecar's
    /// rating, a file changed in place), which move only what the list
    /// shows of them.
    BackgroundProgress {
        path: PathBuf,
        placed: usize,
        refreshed: usize,
    },
    /// A root walked whole before is being walked again, `done` files of
    /// the `total` the index held under it when the walk began.
    RootProgress {
        root: PathBuf,
        done: usize,
        total: usize,
    },
    /// The focus scorer has written scores for rows in these folders
    /// (`greycard_library::score`): the rows are read again, so a list
    /// by focus or a `focus` term fills in.
    Scored(Vec<PathBuf>),
    /// A pass over `path` was not made, or was left partway: `root`
    /// did not answer the look before it, or stopped answering in the
    /// middle of it. Its rows are as they were, and the next pass over
    /// it (the next tick, the next change) tries again. `first` when
    /// this is the first word of it since the root last answered, so
    /// the window says it once. `generation` for the window's own
    /// folder pass, none for one in the background.
    Skipped {
        path: PathBuf,
        root: PathBuf,
        launch: bool,
        generation: Option<u64>,
        first: bool,
        /// `root` answers, slowly: a pass set aside on it is reading, and
        /// this one waits behind it. Nothing is said of it.
        slow: bool,
    },
    /// A local root that stopped answering in the session, or whose walk
    /// could not read folders for errors that may pass, has been read
    /// whole again: its watches went with its disk, and are asked for
    /// again.
    Back(PathBuf),
    /// A root said not to answer (`Skipped`, `first`) answers again: a
    /// pass over it landed, or one set aside on it speaks again. What the
    /// window said of it is taken back, if it is still said.
    Answers(PathBuf),
    /// A root's own pass (a launch's, a root added), set aside and its
    /// row dropped with the `Skipped` that said so, reads again
    /// (`reading`): its row is back, beside the passes in turn, until it
    /// lands. Or, read again, it went quiet for its wait or ended with
    /// its lane and no report (not `reading`): its row goes.
    AsideRow { root: PathBuf, reading: bool },
}

impl Told {
    /// A failure said as the log has it, after "No library index".
    pub(crate) fn failed(message: String) -> Told {
        let notice = tr!("No library index: {message}", message = message);
        Told::Failed { message, notice }
    }

    /// The library at `path` would not open. A later build's is said
    /// reason first and the path last, once, so a narrow window cuts
    /// the path and not why; any other names the path once too.
    fn not_opened(path: &Path, e: &greycard_library::Error) -> Told {
        let message = with_path(path, e);
        if !matches!(e, greycard_library::Error::NewerSchema { .. }) {
            return Told::failed(message);
        }
        Told::Failed {
            notice: tr!(
                "The library index is from a newer greycard and was left alone. \
                 Use that version, or close greycard and rename the file to start a new one: \
                 {path}",
                path = path.display()
            ),
            message,
        }
    }
}

/// The library's error at `path`, the path named once: before the
/// error's words, unless they name it themselves.
fn with_path(path: &Path, e: &greycard_library::Error) -> String {
    match e.path() {
        Some(_) => e.to_string(),
        None => format!("{}: {e}", path.display()),
    }
}

/// The indexer's thread, and the way to ask it things.
pub(crate) struct Indexer {
    asks: mpsc::Sender<Ask>,
    /// The folder pass the window wants. A pass for any other stops
    /// at its next batch.
    wanted: Arc<AtomicU64>,
    /// Saves whose rows are waiting: a pass stops at its next batch
    /// to let them through, and takes up again after.
    files_waiting: Arc<AtomicUsize>,
    /// A folder the window opened is waiting: a pass in the
    /// background stops at its next batch for it.
    folders_waiting: Arc<AtomicBool>,
    /// Roots added to the library and not yet taken up, as asked: a
    /// pass in the background stops at its next batch for them.
    added_waiting: Arc<AtomicUsize>,
    /// What the thread has in hand: see [`Busy`].
    busy: Arc<Busy>,
    /// The passes in the background are held: see [`Indexer::hold`].
    held: Arc<AtomicBool>,
    /// What the passes are told of the editor's sidecars: see
    /// [`Indexer::set_lightroom_takes`].
    lightroom: Arc<Mutex<Option<greycard_edit::Placement>>>,
    thread: std::thread::JoinHandle<()>,
    /// The focus scorer's thread ([`score_after`]).
    scorer: Option<std::thread::JoinHandle<()>>,
}

/// Whether the indexer has anything in hand, for the window: while it
/// has, the index may yet change its mind about a file it says is
/// missing (a pass marks a folder's absent rows missing as it finishes
/// the folder, and sees a move only when it reaches where the file went).
#[derive(Debug)]
pub(crate) struct Busy {
    /// Asks sent and not yet taken by the thread: counted up before the
    /// send and down as the thread takes each, so an ask in the channel
    /// is always counted.
    owed: AtomicUsize,
    /// The thread has a pass or an ask in hand. True from its start (the
    /// library opened, and rebuilt for a schema that moved, before any
    /// ask), and false only while it waits with nothing but passes set
    /// aside.
    working: AtomicBool,
    /// The roots of the passes set aside because they stopped answering.
    aside: std::sync::Mutex<Vec<PathBuf>>,
}

impl Default for Busy {
    fn default() -> Busy {
        Busy {
            owed: AtomicUsize::new(0),
            working: AtomicBool::new(true),
            aside: std::sync::Mutex::new(Vec::new()),
        }
    }
}

impl Busy {
    /// Whether anything is in hand or owed. A pass set aside on a root
    /// in `offline`, or under a network mount in `far`, is not counted:
    /// the frames there are kept by whoever asks, and a dead root left
    /// in the library (or a hung mount below a live one, never offline)
    /// would otherwise keep the indexer busy for the session.
    pub(crate) fn any(&self, offline: &HashSet<PathBuf>, far: &[PathBuf]) -> bool {
        let kept = |root: &PathBuf| {
            offline.iter().any(|o| root.starts_with(o)) || far.iter().any(|f| root.starts_with(f))
        };
        self.owed.load(Ordering::SeqCst) > 0
            || self.working.load(Ordering::SeqCst)
            || self
                .aside
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .any(|root| !kept(root))
    }
}

/// Send `ask`, counted owed while it is in the channel.
fn send(asks: &mpsc::Sender<Ask>, busy: &Busy, ask: Ask) -> bool {
    busy.owed.fetch_add(1, Ordering::SeqCst);
    let sent = asks.send(ask).is_ok();
    if !sent {
        busy.owed.fetch_sub(1, Ordering::SeqCst);
    }
    sent
}

/// The indexer's ear, for a thread that is not the window's: the
/// watcher hands its changes on through this.
#[derive(Clone)]
pub(crate) struct Asker(mpsc::Sender<Ask>, Arc<Busy>);

impl Asker {
    pub(crate) fn changes(&self, changes: Vec<Change>) {
        send(&self.0, &self.1, Ask::Changes(changes));
    }

    /// A tree pass over each of `roots`, for the timer: see
    /// [`queue_poll`].
    pub(crate) fn poll(&self, roots: Vec<PathBuf>) {
        send(&self.0, &self.1, Ask::Poll(roots));
    }

    /// Roots back, each with when it was found back: see [`Ask::Back`].
    pub(crate) fn back(&self, roots: Vec<(PathBuf, Instant)>) {
        send(
            &self.0,
            &self.1,
            Ask::Back {
                roots,
                asked: false,
            },
        );
    }

    /// A walk of each of `dirs`, folders under a root the user added
    /// again: the launch pass's walk of that subtree alone, unless one
    /// covering it is waiting or has landed since ([`Ask::Back`]).
    pub(crate) fn rescan(&self, dirs: Vec<PathBuf>) {
        let now = Instant::now();
        send(
            &self.0,
            &self.1,
            Ask::Back {
                roots: dirs.into_iter().map(|d| (d, now)).collect(),
                asked: true,
            },
        );
    }
}

/// How the indexer keeps a root that does not answer from holding the
/// rest: the look at a root before a pass over it, and how long a pass
/// may go without a word before it is set aside.
pub(crate) struct Guard {
    /// Whether a root answers, within whatever wait the look keeps.
    /// The editor's is the roots' 3 s look tried twice, up to 6 s in
    /// all (`roots::PASS_PATIENCE`), one thread a root at most.
    pub(crate) answers: Box<dyn Fn(&Path) -> bool + Send>,
    /// A pass that has said nothing (not a file begun, not a folder
    /// left) for this long is set aside on its lane, where it goes on
    /// alone and lands if it ever comes back, and the indexer takes up
    /// the next pass on a fresh lane. This for a root on a network
    /// mount, `local_wait` for any other.
    pub(crate) wait: Duration,
    /// [`Guard::wait`] for a root on a local disk ([`LOCAL_PASS_WAIT`]).
    pub(crate) local_wait: Duration,
    /// How long a pass skipped for a share that did not answer its look
    /// waits to be looked at again ([`LOOK_AGAIN`]).
    pub(crate) look_again: Duration,
    /// How long one write waits for the library's lock ([`LOCK_WAIT`]).
    pub(crate) lock_wait: Duration,
    /// How long the window's own moves and deletes may be kept out by
    /// that lock before they are answered as not written
    /// ([`WRITES_FOR`]).
    pub(crate) writes_for: Duration,
    /// How often they are tried after ([`WRITES_AGAIN`]).
    pub(crate) writes_again: Duration,
    /// For how long a moved file that will not be read is read again as
    /// often ([`UNREAD_FOR`]).
    pub(crate) unread_for: Duration,
    /// A test's hand in the pass: called before each file a pass in
    /// the background looks at, on the pass's thread.
    #[cfg(test)]
    pub(crate) each_file: Option<EachFile>,
}

/// A test's hand in each file a pass looks at.
#[cfg(test)]
pub(crate) type EachFile = Arc<dyn Fn(&Path) + Send + Sync>;

/// How long a pass over a share may go without a word before it is set
/// aside: the roots' own wait (3 s). A word is a file begun, a batch
/// written, a folder left, or a quarter megabyte of a whole read on the
/// pass's thread, each a few round trips. A share's disks waking from
/// sleep can take longer, which costs nothing here: the pass set aside
/// goes on, and its report lands when it is done; only the other roots'
/// passes no longer wait for it.
const PASS_WAIT: Duration = crate::roots::ROOT_WAIT;

/// [`PASS_WAIT`] for a root on a local disk, an external one included.
/// Its passes beat through every whole read, so what goes quiet is one
/// stat or one quarter megabyte: a USB disk spinning up from sleep, or
/// seeking under other programs' reads, takes seconds over that, and
/// at 3 s three roots on one spinning disk were each set aside in turn,
/// the fresh lane starting the next on the same disk at once (issue
/// 251). What the wait protects is the other roots' passes and the
/// window's own work on the indexer's thread, from a disk that truly
/// stops answering: while it runs, the window's folder pass, a save's
/// row, and a delete's forget wait on it, so the filter's facets and a
/// new rating's row lag that long. 15 s is twice a large disk's spin-up
/// and still a short stall for the window.
const LOCAL_PASS_WAIT: Duration = Duration::from_secs(15);

/// How long the indexer waits on the way out for a lane that is not set
/// aside to leave: the pass in hand was moving a moment ago, so this is
/// its last file and its last batch.
const LANE_LEAVE: Duration = Duration::from_secs(5);

/// How long a write on the indexer's own connection waits for the
/// library's lock: rusqlite's own timeout.
const LOCK_WAIT: Duration = Duration::from_secs(5);

/// How long the window's own moves and deletes may be kept out by the
/// library's lock before they are answered as not written: many times
/// what any write of ours holds it.
const WRITES_FOR: Duration = Duration::from_secs(60);

/// How often they are tried after that. Each try may hold the indexer's
/// thread for [`LOCK_WAIT`].
const WRITES_AGAIN: Duration = Duration::from_secs(30);

/// For how long a file moved with no row that will not be read is read
/// again as often, for the sidecar it left: a share's hiccup is over by
/// then, and a file that never reads does not keep the indexer in hand.
const UNREAD_FOR: Duration = Duration::from_secs(600);

/// The pause between two tries before they are answered, the asks heard
/// in it.
const WRITES_PAUSE: Duration = Duration::from_millis(200);

impl Guard {
    /// How long a pass under `root` may say nothing before it is set
    /// aside: a share's wait, or a local disk's.
    fn wait_for(&self, root: &Path) -> Duration {
        if local_disk(root) {
            self.local_wait
        } else {
            self.wait
        }
    }
}

impl Default for Guard {
    fn default() -> Self {
        Guard {
            answers: Box::new(|root: &Path| crate::roots::answers(root)),
            wait: PASS_WAIT,
            local_wait: LOCAL_PASS_WAIT,
            look_again: LOOK_AGAIN,
            lock_wait: LOCK_WAIT,
            writes_for: WRITES_FOR,
            writes_again: WRITES_AGAIN,
            unread_for: UNREAD_FOR,
            #[cfg(test)]
            each_file: None,
        }
    }
}

impl Indexer {
    /// Open the library at `path` on a thread of its own and wait
    /// there for folders and files. `told` is called on that thread.
    pub(crate) fn start(
        path: PathBuf,
        told: impl Fn(Told) + Send + 'static,
    ) -> std::io::Result<Indexer> {
        Self::start_with(path, told, Guard::default())
    }

    /// [`Indexer::start`] with the looks and the stall of `guard`.
    pub(crate) fn start_with(
        path: PathBuf,
        told: impl Fn(Told) + Send + 'static,
        guard: Guard,
    ) -> std::io::Result<Indexer> {
        let (asks, waiting) = mpsc::channel();
        let wanted = Arc::new(AtomicU64::new(0));
        let files_waiting = Arc::new(AtomicUsize::new(0));
        let folders_waiting = Arc::new(AtomicBool::new(false));
        let added_waiting = Arc::new(AtomicUsize::new(0));
        let busy = Arc::new(Busy::default());
        let held = Arc::new(AtomicBool::new(false));
        let lightroom = Arc::new(Mutex::new(None));
        let (score, nudged) = mpsc::channel();
        let waits = Waits {
            wanted: wanted.clone(),
            files: files_waiting.clone(),
            folders: folders_waiting.clone(),
            added: added_waiting.clone(),
            held: held.clone(),
            busy: busy.clone(),
            lightroom: lightroom.clone(),
            score,
        };
        let scorer = {
            let (path, asker, wanted) = (
                path.clone(),
                Asker(asks.clone(), busy.clone()),
                wanted.clone(),
            );
            std::thread::Builder::new()
                .name("greycard focus scores".into())
                .spawn(move || score_after(&path, &nudged, &asker, &wanted))
                .map_err(|e| tracing::warn!("index: no thread for the focus scores: {e}"))
                .ok()
        };
        let thread = std::thread::Builder::new()
            .name("greycard index".into())
            .spawn(move || run(path, waiting, told, waits, guard))?;
        Ok(Indexer {
            asks,
            wanted,
            files_waiting,
            folders_waiting,
            added_waiting,
            busy,
            held,
            lightroom,
            thread,
            scorer,
        })
    }

    /// Whether a pass is under way, or anything asked and not yet done:
    /// see [`Busy::any`].
    pub(crate) fn busy(&self, offline: &HashSet<PathBuf>, far: &[PathBuf]) -> bool {
        self.busy.any(offline, far)
    }

    fn ask(&self, ask: Ask) -> bool {
        send(&self.asks, &self.busy, ask)
    }

    /// Where the passes write the sidecar of a raw whose Lightroom
    /// develop they take, as the editor's setting says; none (sidecars
    /// off, and until it is set) takes nothing. From the next pass.
    pub(crate) fn set_lightroom_takes(&self, placement: Option<greycard_edit::Placement>) {
        *self.lightroom.lock().unwrap_or_else(|e| e.into_inner()) = placement;
    }

    pub(crate) fn folders(&self, dirs: Vec<PathBuf>, generation: u64) {
        self.wanted.store(generation, Ordering::SeqCst);
        self.folders_waiting.store(true, Ordering::SeqCst);
        self.ask(Ask::Folders { dirs, generation });
    }

    /// The launch pass over the roots, in this order, behind every
    /// folder the window asks for and every save.
    #[cfg(test)]
    pub(crate) fn roots(&self, roots: Vec<PathBuf>) {
        self.launch(roots, Vec::new());
    }

    /// [`Indexer::roots`], with the network mounts below them that their
    /// walks leave out, in the one ask.
    pub(crate) fn launch(&self, roots: Vec<PathBuf>, left_out: Vec<PathBuf>) {
        self.ask(Ask::Roots {
            roots,
            left_out,
            added: false,
        });
    }

    /// Roots just added to the library, walked ahead of the launch's
    /// walks still waiting, the one under way stopping for them at its
    /// next batch and taken up after. Behind them, on a library whose
    /// launch walks take minutes, a folder added was minutes without
    /// the folders under it (issue 398).
    pub(crate) fn added(&self, roots: Vec<PathBuf>) {
        // Counted, as the saves are: one add taken up while another is
        // on its way does not let the walk under way off for the other.
        self.added_waiting.fetch_add(1, Ordering::SeqCst);
        if !self.ask(Ask::Roots {
            roots,
            left_out: Vec::new(),
            added: true,
        }) {
            self.added_waiting.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// Hold the passes in the background, or let them go again: the
    /// launch's walks, the watcher's changes and the timer's passes over
    /// the shares. One under way stops at its next batch and is taken up
    /// from there after; none is begun meanwhile. For a catalog import,
    /// which reads the same folders: over a share the two wait on one
    /// disk, and a look of a few seconds a thousand frames took minutes
    /// beside a walk. The window's own folder and its saves' rows are
    /// not held.
    pub(crate) fn hold(&self, held: bool) {
        if self.held.swap(held, Ordering::SeqCst) != held {
            tracing::info!(
                "index: the passes in the background {}",
                if held { "held" } else { "let go again" }
            );
        }
    }

    /// The adds not yet taken up by the indexer's thread.
    #[cfg(test)]
    pub(crate) fn adds_waiting(&self) -> usize {
        self.added_waiting.load(Ordering::SeqCst)
    }

    /// The network mounts below the local roots, which their walks
    /// leave out ([`Ask::LeftOut`]).
    pub(crate) fn left_out(&self, points: Vec<PathBuf>) {
        self.ask(Ask::LeftOut(points));
    }

    pub(crate) fn asker(&self) -> Asker {
        Asker(self.asks.clone(), self.busy.clone())
    }

    pub(crate) fn file(&self, path: PathBuf) {
        self.files_waiting.fetch_add(1, Ordering::SeqCst);
        if !self.ask(Ask::File(path)) {
            self.files_waiting.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// The lens database was fetched or updated: the develop keys in
    /// the index are cleared (`Ask::KeysStale`).
    pub(crate) fn keys_stale(&self) {
        self.ask(Ask::KeysStale);
    }

    /// Forget the rows of files the window has deleted. A pass under
    /// way gives way to it as it does to a save, and it is done after
    /// any save asked before it, so a sidecar written just before the
    /// delete does not bring a row back.
    pub(crate) fn forget(&self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        self.files_waiting.fetch_add(1, Ordering::SeqCst);
        if !self.ask(Ask::Forget(paths)) {
            self.files_waiting.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// Forget the rows of `files`, those still missing. False when there
    /// is no thread to ask.
    pub(crate) fn forget_missing(&self, files: Vec<Missing>) -> bool {
        self.ask(Ask::ForgetMissing(files))
    }

    /// A root taken out of the library: the archive writes owed by the
    /// frames under it, or to it, are dropped (§233). The files' rows
    /// stay, as they always have.
    pub(crate) fn forget_pending_under(&self, root: PathBuf) {
        self.ask(Ask::ForgetPendingUnder(root));
    }

    /// Every root in the library, at a launch, ahead of its ask: see
    /// [`Ask::SeedWalked`].
    pub(crate) fn seed_walked(&self, roots: Vec<PathBuf>) {
        self.ask(Ask::SeedWalked(roots));
    }

    /// Take the rows of files the window has moved, each from the
    /// first path to the second, and read each again where it is now.
    /// Told rather than found: a pass over a folder the move emptied
    /// takes it for a drive that is away and sees no move. Done ahead
    /// of the saves waiting with it, so a sidecar written at the new
    /// path after the move finds the row there and does not add one.
    pub(crate) fn moved(&self, moves: Vec<(PathBuf, PathBuf)>) {
        if moves.is_empty() {
            return;
        }
        self.files_waiting.fetch_add(1, Ordering::SeqCst);
        if !self.ask(Ask::Moved(moves)) {
            self.files_waiting.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// Stop the pass at its next batch, and wait up to `within` for
    /// the thread to put the library down, so its connection closes
    /// and the write-ahead log and its index go with it: a test's
    /// directory cannot be removed while the file is open on
    /// Windows, and a session should not leave the two files behind.
    pub(crate) fn stop(self, within: Duration) {
        self.wanted.store(LEAVING, Ordering::SeqCst);
        // The watcher may still hold an `Asker`, so the channel does
        // not close with this end: the thread is woken to see
        // `LEAVING` instead.
        self.ask(Ask::Leave);
        drop(self.asks);
        let asked = Instant::now();
        while !self.thread.is_finished() && asked.elapsed() < within {
            std::thread::sleep(Duration::from_millis(5));
        }
        if self.thread.is_finished() {
            let _ = self.thread.join();
        } else {
            tracing::warn!("index: still busy on the way out; leaving it");
        }
        // The scorer's connection closed with it, for the same reason.
        if let Some(scorer) = self.scorer {
            while !scorer.is_finished() && asked.elapsed() < within {
                std::thread::sleep(Duration::from_millis(5));
            }
            if scorer.is_finished() {
                let _ = scorer.join();
            } else {
                tracing::warn!(
                    "index: the focus scores still reading on the way out; leaving them"
                );
            }
        }
    }
}

/// How often the scorer tells the window of the scores it wrote while
/// a sweep goes on, besides once at its end.
const SCORED_EVERY: Duration = Duration::from_secs(2);

/// The focus scorer's body: woken after each pass (`nudged`), it scores
/// the rows the passes left unscored (`greycard_library::score`), on a
/// connection of its own opened at the first word, so the passes write
/// their rows at their own speed and the scores land behind them. What
/// it wrote goes to the window through the indexer (`Ask::Scored`).
fn score_after(path: &Path, nudged: &mpsc::Receiver<()>, asker: &Asker, wanted: &AtomicU64) {
    let leaving = || wanted.load(Ordering::SeqCst) == LEAVING;
    let mut lib: Option<Library> = None;
    loop {
        match nudged.recv_timeout(Duration::from_millis(200)) {
            Ok(()) => {}
            Err(mpsc::RecvTimeoutError::Timeout) if !leaving() => continue,
            _ => return,
        }
        // Every word waiting is one sweep.
        while nudged.try_recv().is_ok() {}
        if leaving() {
            return;
        }
        if lib.is_none() {
            match Library::open(path) {
                Ok(mut l) => {
                    if let Err(e) = l.set_busy_handler(lane_busy) {
                        tracing::debug!("index: the focus scores' busy handler: {e}");
                    }
                    let mut l = l;
                    l.set_network(
                        |p| greycard_ui::mounts::remote(p).is_some(),
                        Default::default(),
                    );
                    lib = Some(l);
                }
                Err(e) => {
                    tracing::warn!("index: no connection for the focus scores: {e}");
                    continue;
                }
            }
        }
        let Some(lib) = lib.as_mut() else {
            continue;
        };
        let started = Instant::now();
        let mut said = Instant::now();
        let mut unsaid: Vec<PathBuf> = Vec::new();
        let mut landed = |folders: &[PathBuf]| {
            for f in folders {
                if !unsaid.contains(f) {
                    unsaid.push(f.clone());
                }
            }
            if said.elapsed() >= SCORED_EVERY {
                said = Instant::now();
                send(&asker.0, &asker.1, Ask::Scored(std::mem::take(&mut unsaid)));
            }
        };
        let swept = greycard_library::score::score(
            lib,
            greycard_library::score::THREADS,
            &leaving,
            &mut landed,
        );
        if !unsaid.is_empty() {
            send(&asker.0, &asker.1, Ask::Scored(unsaid));
        }
        match swept {
            Ok(r) if r.scored > 0 => tracing::info!(
                "index: {} focus score(s) in {:.2} s",
                r.scored,
                started.elapsed().as_secs_f64()
            ),
            Ok(_) => {}
            Err(e) => tracing::warn!("index: focus scores: {e}"),
        }
    }
}

/// What the window has asked for that a pass in hand gives way to.
#[derive(Clone)]
struct Waits {
    /// The folder pass the window wants.
    wanted: Arc<AtomicU64>,
    /// Saves whose rows are waiting.
    files: Arc<AtomicUsize>,
    /// A folder pass asked for and not yet taken up.
    folders: Arc<AtomicBool>,
    /// A root added and not yet taken up.
    added: Arc<AtomicUsize>,
    /// The passes in the background are held ([`Indexer::hold`]): one
    /// under way stops at its next batch, and none is begun.
    held: Arc<AtomicBool>,
    /// What the thread has in hand, for the window.
    busy: Arc<Busy>,
    /// Where a pass writes the sidecar of a raw whose Lightroom develop
    /// it takes, as the editor's setting says; none takes nothing.
    lightroom: Arc<Mutex<Option<greycard_edit::Placement>>>,
    /// Wakes the focus scorer: a pass wrote rows ([`score_after`]).
    score: mpsc::Sender<()>,
}

impl Waits {
    fn lightroom(&self) -> Option<greycard_edit::Placement> {
        *self.lightroom.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The thread's body, a panic in it said to the window rather than
/// leaving it waiting on a pass that will never end. The probe
/// catches a decoder's panic at the file already; this is for
/// everything else.
fn run(
    path: PathBuf,
    waiting: mpsc::Receiver<Ask>,
    told: impl Fn(Told),
    waits: Waits,
    guard: Guard,
) {
    // A pass done, or a save's rows in: the scorer is woken for the
    // rows they left unscored.
    let nudge = waits.score.clone();
    let told = &|t: Told| {
        let wrote = matches!(
            t,
            Told::Indexed { .. } | Told::Background { .. } | Told::FilesIndexed(..)
        );
        told(t);
        if wrote {
            let _ = nudge.send(());
        }
    };
    let held = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        serve(path, waiting, told, &waits, &guard)
    }));
    if let Err(payload) = held {
        told(Told::failed(tr!(
            "the indexer panicked: {}",
            crate::worker::panic_message(payload.as_ref())
        )));
    }
}

/// A folder pass under way, kept across the saves it stops for.
struct Pass {
    dirs: Vec<PathBuf>,
    generation: u64,
    started: Instant,
    /// Files its reads stopped at [`GIVE_UP_AFTER`] times running, not
    /// read by it ([`Stalls`]).
    given_up: Vec<PathBuf>,
}

/// Put a pass in the background's queue, once: a folder the watcher
/// names twice before it is reached is one pass. The watcher's go
/// ahead of the launch pass's roots and the timer's ticks, which are
/// long and can wait.
fn queue(background: &mut VecDeque<Background>, job: Background) {
    if background.contains(&job) {
        return;
    }
    match job {
        Background::Change(_) => background.insert(ahead_of_walks(background), job),
        Background::Root(_) | Background::Poll(_) => background.push_back(job),
    }
}

/// A root just added: its walk ahead of the launch's walks and the
/// timer's ticks, behind the watcher's passes, moved up if it was
/// already waiting.
fn queue_ahead(background: &mut VecDeque<Background>, job: Background) {
    background.retain(|b| *b != job);
    background.insert(ahead_of_walks(background), job);
}

/// Where the first walk of a whole root waits: a launch's or a tick's.
fn ahead_of_walks(background: &VecDeque<Background>) -> usize {
    background
        .iter()
        .position(|b| matches!(b, Background::Root(_) | Background::Poll(_)))
        .unwrap_or(background.len())
}

/// A root that no walk has reached: its walk ahead of the walks of the
/// roots walked before (the launch's and the timer's) and of a root
/// back, behind the roots like it asked for before it, so those are
/// walked in the order they were added. A launch's re-walk of a large
/// share took hours from the top, and a root added after it was never
/// reached (issue 389).
fn queue_fresh(background: &mut VecDeque<Background>, fresh: &mut Vec<PathBuf>, root: PathBuf) {
    if !fresh.contains(&root) {
        fresh.push(root.clone());
    }
    let job = Background::Root(root);
    if background.contains(&job) {
        return;
    }
    background.insert(ahead_of_rewalks(background, fresh), job);
}

/// A root back, walked for what changed while it was away: behind the
/// watcher's passes and the walks of the roots no walk has reached,
/// ahead of the rest. Behind those on purpose: a share back after a
/// night away is walked from its top, as long as a launch's re-walk of
/// it, and the roots never walked would wait that long empty again
/// (issue 389); what changed on it waits instead, its rows as they were.
fn queue_back(background: &mut VecDeque<Background>, fresh: &[PathBuf], root: PathBuf) {
    let job = Background::Change(Change::Tree(root));
    if background.contains(&job) {
        return;
    }
    background.insert(ahead_of_rewalks(background, fresh), job);
}

/// The roots whose own walk landed whole marked so in the library, for
/// the next launch to walk them behind the roots never walked; no longer
/// among those.
fn mark_walked(lib: &mut Library, walked: &mut Vec<PathBuf>, fresh: &mut Vec<PathBuf>) {
    for root in walked.drain(..) {
        fresh.retain(|r| *r != root);
        if let Err(e) = lib.mark_walked_whole(&root) {
            tracing::warn!("index: {}: not marked walked: {e}", root.display());
        }
    }
}

/// Where a walk goes that is ahead of the re-walks: past the first
/// walks waiting that are of roots no walk had reached.
fn ahead_of_rewalks(background: &VecDeque<Background>, fresh: &[PathBuf]) -> usize {
    let first = ahead_of_walks(background);
    first
        + background
            .iter()
            .skip(first)
            .take_while(|b| matches!(b, Background::Root(r) if fresh.contains(r)))
            .count()
}

/// The timer's tick over a root on a network mount: a tree pass over
/// it, at the back, behind the launch pass's roots, so a tick never
/// holds up a local root's launch pass. Nothing when a pass over the
/// whole root is already waiting: the launch pass's, one stopped
/// partway (a stopped pass goes back into the queue, and the queue is
/// only read between passes, so one under way is in it), or the last
/// tick's. So a slow walk of a large share is never doubled, and a
/// launch walk is never finished by a tick and then walked again. True
/// when it was queued.
fn queue_poll(background: &mut VecDeque<Background>, root: PathBuf) -> bool {
    // A pass over a tree above it covers it as well: a network mount
    // below a local root is walked by that root's launch pass.
    let whole = |b: &Background| match b {
        Background::Root(r) | Background::Poll(r) | Background::Change(Change::Tree(r)) => {
            root.starts_with(r)
        }
        Background::Change(Change::Folder(_)) => false,
    };
    if background.iter().any(whole) {
        return false;
    }
    background.push_back(Background::Poll(root));
    true
}

/// A word from a pass on the lane: that it is still moving, or one for
/// the window, handed on by the indexer's thread.
enum Word {
    Beat,
    /// A file read, past the last word: a beat that is real progress,
    /// which a walk racing through a dead disk's errors never sends.
    Read,
    Told(Box<Told>),
}

/// What the lane sends back while a pass runs.
enum Back<R> {
    Word(Word),
    Done(R),
    Panicked(Box<dyn std::any::Any + Send>),
}

type LaneJob = Box<dyn FnOnce(&mut Library) + Send>;

thread_local! {
    /// The pass in hand's word that it is still moving, for the lane's
    /// busy handler: a wait on the library's lock is the library's, not
    /// a share's that stopped answering.
    static LANE_BEAT: std::cell::RefCell<Option<Box<dyn Fn()>>> =
        const { std::cell::RefCell::new(None) };
}

thread_local! {
    /// How long the busy handler of this thread's connection waits on a
    /// held lock before the query answers busy.
    static LANE_LOCK_WAIT: std::cell::Cell<Duration> = const { std::cell::Cell::new(LOCK_WAIT) };
    /// When the wait it is in began.
    static LANE_WAITS_SINCE: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

/// The lane's connection's busy handler: says the pass is moving, and
/// waits a moment, up to [`LANE_LOCK_WAIT`] in all, by the clock: a sleep
/// may run to several times what it was asked for. `tries` is 0 at the
/// start of each wait.
fn lane_busy(tries: i32) -> bool {
    LANE_BEAT.with(|b| {
        if let Some(beat) = &*b.borrow() {
            beat();
        }
    });
    let since = LANE_WAITS_SINCE
        .get()
        .filter(|_| tries > 0)
        .unwrap_or_else(Instant::now);
    LANE_WAITS_SINCE.set(Some(since));
    if since.elapsed() >= LANE_LOCK_WAIT.get() {
        return false;
    }
    std::thread::sleep(Duration::from_millis(10));
    true
}

/// The thread the passes run on, with a connection of its own to the
/// library, so a pass gone quiet on a root that stopped answering can be
/// set aside there while the indexer goes on with the other roots on a
/// fresh lane. The pass's disk reads are made with no transaction open
/// (`index.rs`), so one set aside holds no lock the next pass wants,
/// unless it went quiet inside a batch's write, where a sidecar is read.
struct Lane {
    jobs: mpsc::Sender<LaneJob>,
    thread: std::thread::JoinHandle<()>,
}

impl Lane {
    fn start(path: &Path, lock_wait: Duration) -> Option<Lane> {
        let (jobs, taken) = mpsc::channel::<LaneJob>();
        let path = path.to_path_buf();
        let spawned = std::thread::Builder::new()
            .name("greycard index pass".into())
            .spawn(move || {
                LANE_LOCK_WAIT.set(lock_wait);
                let mut lib = match Library::open(&path) {
                    Ok(lib) => lib,
                    Err(e) => {
                        // Each job dropped untouched: the indexer hears
                        // its end of the reply go.
                        tracing::warn!("index: no connection for the passes: {e}");
                        return;
                    }
                };
                if let Err(e) = lib.set_busy_handler(lane_busy) {
                    tracing::debug!("index: the passes' busy handler: {e}");
                }
                #[cfg(not(test))]
                lib.set_network(
                    |p| greycard_ui::mounts::remote(p).is_some(),
                    Default::default(),
                );
                // A test's folders taken for a share, read under a limit
                // a test can wait out.
                #[cfg(test)]
                lib.set_network(
                    |p| greycard_ui::mounts::remote(p).is_some() || tests::on_network(p),
                    greycard_library::NetworkReads {
                        limit: tests::NETWORK_LIMIT,
                        ..Default::default()
                    },
                );
                // Ends when the lane is dropped: set aside, its pass done.
                for job in taken {
                    job(&mut lib);
                }
            });
        match spawned {
            Ok(thread) => Some(Lane { jobs, thread }),
            Err(e) => {
                tracing::warn!("index: no thread for the passes: {e}");
                None
            }
        }
    }

    /// The lane ended and waited for, up to `within`: its jobs' end
    /// dropped, its thread joined once it has left. Only for a lane
    /// still in the indexer's slot on the way out, which is idle or on
    /// a pass that is moving; one set aside is out of the slot and is
    /// never waited on. Without the wait the lane's connection outlives
    /// the indexer's `stop`, and a test on Windows that then removes its
    /// library finds the file still open.
    fn finish(self, within: Duration) {
        drop(self.jobs);
        let asked = Instant::now();
        while !self.thread.is_finished() && asked.elapsed() < within {
            std::thread::sleep(Duration::from_millis(5));
        }
        if self.thread.is_finished() {
            let _ = self.thread.join();
        } else {
            tracing::warn!("index: the passes' lane is still busy on the way out; leaving it");
        }
    }
}

/// A pass set aside on its lane: what it will say, and when it is done.
struct Aside<R> {
    answers: mpsc::Receiver<Back<R>>,
    /// Its end, once heard, kept for the indexer's loop to land: what it
    /// came back with, or `None` for a lane gone with it.
    end: Option<Option<Back<R>>>,
    /// Its lane's thread, whose jobs' end was dropped as it was set
    /// aside: a lane gone with the pass is its end only once this has
    /// left, so no pass over its root begins while it may still write.
    thread: Option<std::thread::JoinHandle<()>>,
}

/// The most words heard from one pass set aside at a time. A pass beats
/// a file and a quarter megabyte, and is heard each turn of the indexer's
/// loop and each tick of its wait on the pass in hand, so this is far
/// more than comes between two hearings; the cap only keeps a lane that
/// sends without end from holding the indexer.
const ASIDE_HEARD: usize = 4096;

impl<R> Aside<R> {
    fn new(
        answers: mpsc::Receiver<Back<R>>,
        thread: Option<std::thread::JoinHandle<()>>,
    ) -> Aside<R> {
        Aside {
            answers,
            end: None,
            thread,
        }
    }

    /// What it said since it was last heard, in order, up to
    /// [`ASIDE_HEARD`] words: each handed on as [`heard`] does, and its
    /// end kept, after which nothing more is read. Heard only between
    /// passes, one set aside ran up a backlog of beats without bound for
    /// as long as the pass in hand ran. Whether it got further: read a
    /// file ([`Word::Read`]), not a bare beat, which a pass beats at every
    /// check even while each read fails. Its rows' words do not count: a
    /// pass stopped by a read unanswered says its last batch as it stops.
    fn hear(&mut self, told: &dyn Fn(Told), working: &AtomicBool) -> bool {
        let mut said = false;
        for _ in 0..ASIDE_HEARD {
            if self.end.is_some() {
                break;
            }
            match self.answers.try_recv() {
                Ok(Back::Word(word)) => {
                    // In hand again before it leaves the set aside.
                    working.store(true, Ordering::SeqCst);
                    said |= matches!(word, Word::Read);
                    let _ = heard::<R>(Back::Word(word), told);
                }
                Ok(end) => {
                    working.store(true, Ordering::SeqCst);
                    self.end = Some(Some(end));
                }
                Err(mpsc::TryRecvError::Empty) => break,
                // The lane died with it (it panicked past its catch):
                // nothing more will come, and the root is free again once
                // its thread has left.
                Err(mpsc::TryRecvError::Disconnected) => {
                    if self.thread.as_ref().is_none_or(|t| t.is_finished()) {
                        if let Some(t) = self.thread.take() {
                            let _ = t.join();
                        }
                        self.end = Some(None);
                    }
                    break;
                }
            }
        }
        said
    }
}

/// How a pass on the lane went.
enum Ran<R> {
    Done(R),
    /// It said nothing for the guard's wait, and was set aside on its
    /// lane, which goes on with it alone.
    Aside(Aside<R>),
    /// The lane went (its connection would not open, or no thread).
    Lost,
}

/// One word or the end from a pass, handled on the indexer's thread:
/// a word for the window is handed on, a panic is the indexer's own.
/// The result when it is done.
fn heard<R>(back: Back<R>, told: &dyn Fn(Told)) -> Option<R> {
    match back {
        Back::Word(Word::Beat | Word::Read) => None,
        Back::Word(Word::Told(t)) => {
            told(*t);
            None
        }
        Back::Done(r) => Some(r),
        // Said to the window as the indexer's own, as it was when the
        // passes ran on its thread.
        Back::Panicked(p) => std::panic::resume_unwind(p),
    }
}

/// Run `job` on the lane, started if there is none, and wait for it
/// here, handing on its words to the window and taking each as a sign
/// it is moving. One that goes quiet for `wait` (or while the editor
/// leaves) is set aside with its lane, and the next pass gets a fresh
/// one: a share that answered its look and then stopped holds its own
/// pass and no other. The passes set aside are heard meanwhile
/// (`aside`), so what they say does not pile up while this one runs.
fn on_lane<R: Send + 'static>(
    lane: &mut Option<Lane>,
    (path, lock_wait): (&Path, Duration),
    wait: Duration,
    told: &dyn Fn(Told),
    leaving: &dyn Fn() -> bool,
    aside: &mut dyn FnMut(),
    job: impl FnOnce(&mut Library, &dyn Fn(Word)) -> R + Send + 'static,
) -> Ran<R> {
    if lane.is_none() {
        *lane = Lane::start(path, lock_wait);
    }
    let Some(running) = lane.as_ref() else {
        return Ran::Lost;
    };
    let (back, answers) = mpsc::channel::<Back<R>>();
    let boxed: LaneJob = Box::new(move |lib| {
        let word = |w: Word| {
            let _ = back.send(Back::Word(w));
        };
        let beat = back.clone();
        LANE_BEAT.with(|b| {
            *b.borrow_mut() = Some(Box::new(move || {
                let _ = beat.send(Back::Word(Word::Beat));
            }))
        });
        // A whole-file read on this thread beats each quarter megabyte
        // too: a raw of 200 MB read whole off a busy USB disk says
        // nothing between files for longer than any wait, though it is
        // moving. Over a share this holds too: a whole read in place on
        // this thread (one the reads ahead could not know) beats while it
        // streams, as a copy's index does (§754), and one that stops
        // dead says nothing and is set aside after the share's 3 s.
        // Reads handed to other threads (a share's reads ahead, its
        // takes) do not beat; the share's read limit covers those (§769).
        // Those bytes came off the disk: a read, not a bare beat, so a
        // pass set aside that streams a large raw keeps its root slow.
        let reading = back.clone();
        let reads: Arc<dyn Fn()> = Arc::new(move || {
            let _ = reading.send(Back::Word(Word::Read));
        });
        let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            greycard_core::decode::beating_reads(reads, || job(lib, &word))
        }));
        LANE_BEAT.with(|b| *b.borrow_mut() = None);
        let _ = back.send(match out {
            Ok(r) => Back::Done(r),
            Err(p) => Back::Panicked(p),
        });
    });
    if running.jobs.send(boxed).is_err() {
        *lane = None;
        return Ran::Lost;
    }
    let tick = wait.min(Duration::from_millis(200));
    let mut last = Instant::now();
    loop {
        aside();
        match answers.recv_timeout(tick) {
            Ok(back) => {
                last = Instant::now();
                if let Some(r) = heard(back, told) {
                    return Ran::Done(r);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if last.elapsed() >= wait || leaving() {
                    // Its jobs' end dropped: the thread leaves after this.
                    let thread = lane.take().map(|l| l.thread);
                    return Ran::Aside(Aside::new(answers, thread));
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                *lane = None;
                return Ran::Lost;
            }
        }
    }
}

/// The root a pass's path is under, of the roots the indexer has been
/// asked to pass over: what its look is at, and what a pass set aside
/// is kept against.
fn root_for(known: &[PathBuf], path: &Path) -> Option<PathBuf> {
    known
        .iter()
        .filter(|r| path.starts_with(r))
        .max_by_key(|r| r.as_os_str().len())
        .cloned()
}

/// What a pass in the background brings back: the pass's report, and
/// the walk to take up again when it stopped partway.
type Passed = (
    greycard_library::Result<Report>,
    Option<greycard_library::TreeWalk>,
);

/// A pass in the background set aside on its lane.
struct AsideJob {
    job: Background,
    tree: Option<PathBuf>,
    key: PathBuf,
    started: Instant,
    aside: Aside<Passed>,
    /// When it last read a file since it was set aside, while its root is
    /// taken for slow, not away ([`Hung::slow`]).
    last_read: Option<Instant>,
    /// Its root's wait ([`Guard::wait_for`]): read nothing for this
    /// again, its root is said not to answer again.
    wait: Duration,
    /// It is a root's own pass, which has a row on the jobs list while
    /// it reads ([`Told::AsideRow`]).
    row: bool,
}

/// A pass in the background put by until its root answers again, rather
/// than dropped: one stopped by a read over a network mount that went
/// unanswered (`Report::unanswered`), taken up where it stopped once the
/// read is back; one skipped because a pass set aside is in its way,
/// once that pass is back; and one skipped because its root did not
/// answer the look, looked at again after [`LOOK_AGAIN`]. The first cut
/// dropped all three, and where no timer passes over a share (Windows,
/// where shares are watched) the folders they had not read were read
/// again only at the next launch (issue 231).
struct Parked {
    job: Background,
    tree: Option<PathBuf>,
    key: PathBuf,
    /// Not taken up before: a root that did not answer its look.
    not_before: Option<Instant>,
}

/// How long a pass whose root on a network mount did not answer its look
/// waits before the root is looked at again: one look, 3 s at most on a
/// thread of its own, a minute, for a share that may stay away for the
/// session. A local root's first wait too, doubled at each look it does
/// not answer up to [`LOCAL_LOOK_MOST`] of these ([`Retries`]).
const LOOK_AGAIN: Duration = Duration::from_secs(60);

/// A local root's longest wait between looks, in [`LOOK_AGAIN`]s: ten
/// minutes, the network roots' timer. A disk that dropped across a sleep
/// is back within one or two; one unplugged for good costs one look in
/// ten minutes.
const LOCAL_LOOK_MOST: u32 = 10;

/// How many walks running of one local root may end on folders it could
/// not read for errors that may pass before it is left for the session:
/// a disk that comes and goes is walked again over about 25 minutes of
/// waits, wherever each walk fails; one that fails five times running is
/// not a disk waking. Only a walk of the root read whole counts again
/// from none.
const WALK_TRIES: u32 = 5;

/// The wait before the `n`th look again (from 0) at a local root, or
/// walk again of a local tree: [`LOOK_AGAIN`] doubled `n` times, at
/// most [`LOCAL_LOOK_MOST`] of it.
fn backoff(look_again: Duration, n: u32) -> Duration {
    look_again
        .saturating_mul(1 << n.min(LOCAL_LOOK_MOST.ilog2() + 1))
        .min(look_again.saturating_mul(LOCAL_LOOK_MOST))
}

/// What brings a local root back that stopped answering in the session
/// (issue 329). A local root has no timer, and its watches go with its
/// disk: a pass skipped for it, or a walk that ended on folders a dropped
/// disk could not read, was the last pass over it until the next launch.
/// Now the skipped pass is put by as a walk of the root and looked at
/// again, each wait twice the last; a walk that ended on errors that may
/// pass (`Report::may_pass`) has a walk of its root put by, up to
/// [`WALK_TRIES`] times running. Its unchanged files cost a stat each.
/// Back whole, the window asks for its watches again ([`Told::Back`]).
#[derive(Default)]
struct Retries {
    /// By local root: looks running it did not answer.
    looks: HashMap<PathBuf, u32>,
    /// By local root: walks running that ended on folders it could not
    /// read for errors that may pass.
    walks: HashMap<PathBuf, u32>,
    /// The local roots away: a look they did not answer, or a walk that
    /// found their disk gone. Said back ([`Told::Back`]) once a walk of the
    /// root itself runs to its end on a disk that stayed.
    away: HashSet<PathBuf>,
    /// The local roots whose walks reached [`WALK_TRIES`]: not walked
    /// again for it until a walk of the root reads whole.
    given_up: HashSet<PathBuf>,
    /// By root: when its own walk last read it whole, begun and landed,
    /// local or not, for a root back not to be walked again behind it
    /// ([`Ask::Back`]).
    walked: HashMap<PathBuf, (Instant, Instant)>,
    /// Folders under a root the user added again, whose walk is asked
    /// for: recorded in `walked` too when it lands, so a second add while
    /// it runs is not a second walk.
    asked: HashSet<PathBuf>,
    /// By root: whether it was on a local disk when it last answered. A
    /// disk unmounted leaves its path to the volume below it, or to none
    /// the mount list can name, so what it is on is not asked then.
    local: HashMap<PathBuf, bool>,
}

impl Retries {
    /// A root taken out: nothing of it is tried again.
    fn forget(&mut self, root: &Path) {
        self.looks.retain(|r, _| !r.starts_with(root));
        self.walks.retain(|r, _| !r.starts_with(root));
        self.given_up.retain(|r| !r.starts_with(root));
        self.away.retain(|r| !r.starts_with(root));
        self.local.retain(|r, _| !r.starts_with(root));
        self.walked.retain(|r, _| !r.starts_with(root));
        self.asked.retain(|r| !r.starts_with(root));
    }

    /// `root` answers: what it is on, from the mount list as it is now.
    fn answered(&mut self, root: &Path) {
        self.local.insert(root.to_path_buf(), local_disk(root));
    }

    /// Whether `root` is on a local disk, as it was when it last
    /// answered; the mount list now for a root never heard.
    fn local(&self, root: &Path) -> bool {
        self.local
            .get(root)
            .copied()
            .unwrap_or_else(|| local_disk(root))
    }

    /// The wait before the next look at local `root`, which did not
    /// answer this one.
    fn not_answered(&mut self, root: &Path, look_again: Duration) -> Duration {
        let n = self.looks.entry(root.to_path_buf()).or_insert(0);
        let wait = backoff(look_again, *n);
        *n = n.saturating_add(1);
        wait
    }
}

/// Whether `path` is known to be on a local disk, from the kernel's list
/// of mounts alone (`mounts::not_to_peek`): asked on the indexer's
/// thread before every pass, where `statfs` on a share gone away (macOS)
/// would hold it. A mount the list cannot name takes a share's wait, and
/// a share's flat look again when it does not answer.
fn local_disk(path: &Path) -> bool {
    #[cfg(test)]
    if tests::on_network(path) {
        return false;
    }
    greycard_ui::mounts::not_to_peek(path).is_none()
}

/// The stops of the folder passes that are not walks (a watcher's
/// folder, the window's own) at a file or folder whose read went
/// unanswered, as a walk keeps its own ([`greycard_library::TreeWalk`]):
/// stopped [`GIVE_UP_AFTER`] times running at a file, the file is given
/// up and the pass goes on past it; at a folder of its own, the pass is
/// given up. A pass that lands with no stop clears what it had, so two
/// spin-ups of a NAS hours apart are two first stops.
#[derive(Default)]
struct Stalls {
    counts: HashMap<PathBuf, u32>,
    given_up: Vec<PathBuf>,
}

impl Stalls {
    /// A pass over `folders` stopped at `at`: whether it goes on (taken
    /// up again once the share answers), `at` given up if this was its
    /// last chance.
    fn stopped(&mut self, folders: &[PathBuf], at: &Path) -> bool {
        let times = self.counts.entry(at.to_path_buf()).or_insert(0);
        *times += 1;
        if *times < GIVE_UP_AFTER {
            return true;
        }
        self.counts.remove(at);
        if folders.iter().any(|f| f == at) {
            tracing::warn!(
                "index: {}: no answer from the network mount {GIVE_UP_AFTER} times running; \
                 its pass given up",
                at.display()
            );
            return false;
        }
        tracing::warn!(
            "index: {}: no answer from the network mount {GIVE_UP_AFTER} times running; given \
             up on, left as it was",
            at.display()
        );
        self.given_up.push(at.to_path_buf());
        true
    }

    /// The files given up on in `folder`.
    fn given_up_in(&self, folder: &Path) -> Vec<PathBuf> {
        self.given_up
            .iter()
            .filter(|f| f.parent() == Some(folder))
            .cloned()
            .collect()
    }

    /// [`Stalls::clear`] for each of `folders`.
    fn clear_all_under(&mut self, folders: &[PathBuf]) {
        for f in folders {
            self.clear(f);
        }
    }

    /// A pass over `folder` landed with no stop, or its root went: what
    /// was counted in and under it, cleared.
    fn clear(&mut self, folder: &Path) {
        self.counts.retain(|d, _| !d.starts_with(folder));
        self.given_up.retain(|d| !d.starts_with(folder));
    }
}

/// The window's folder pass stopped unanswered at `at`: kept to take up
/// again, past the file it gives up, or given up itself ([`Stalls`]).
fn window_unanswered(stalls: &mut Stalls, mut pass: Pass, at: PathBuf) -> Option<Pass> {
    if !stalls.stopped(&pass.dirs, &at) {
        return None;
    }
    pass.given_up = pass
        .dirs
        .iter()
        .flat_map(|d| stalls.given_up_in(d))
        .collect();
    Some(pass)
}

/// `job` put by in `parked`, once.
fn park(parked: &mut Vec<Parked>, entry: Parked) {
    if !parked.iter().any(|p| p.job == entry.job) {
        parked.push(entry);
    }
}

/// A launch pass is counted done by the word that it was skipped: when
/// it is taken up again it is a pass over the root and no longer the
/// launch's, so the window does not count it a second time.
fn after_launch(job: Background) -> Background {
    match job {
        Background::Root(dir) => Background::Poll(dir),
        other => other,
    }
}

/// What is left of the window's folder pass.
enum Left {
    /// To take up again at once: it stopped for a save.
    Now(Pass),
    /// To take up again once the network mount it is on answers: a read
    /// there, of the file or folder named, went unanswered. Said to the
    /// window as a skip meanwhile.
    Unanswered(Pass, PathBuf),
}

/// The window's folder pass set aside on its lane.
struct AsideFolder {
    key: PathBuf,
    /// The folders its pass is over.
    dirs: Vec<PathBuf>,
    aside: Aside<Option<Left>>,
}

/// The passes set aside, and the roots said to the window as not
/// answering since they last did.
#[derive(Default)]
struct Hung {
    jobs: Vec<AsideJob>,
    folders: Vec<AsideFolder>,
    said: HashSet<PathBuf>,
    /// The roots whose words were taken back because a pass set aside on
    /// them got further: skipped behind it with nothing said, and said
    /// again if it comes back without its root answering.
    slow: HashSet<PathBuf>,
}

impl Hung {
    /// Whether a pass over `path` would meet a pass still set aside: it
    /// is in a tree set aside, or, for a pass over a whole tree (`tree`),
    /// one set aside is in it, unless that one is a mount the tree's walk
    /// leaves out (`left_out`). Such a pass is skipped, with no look,
    /// until the one set aside is back, so no two passes walk one tree.
    fn out(&self, path: &Path, tree: bool, left_out: &[PathBuf]) -> bool {
        let meets = |key: &PathBuf| {
            path.starts_with(key) || (tree && key.starts_with(path) && !left_out.contains(key))
        };
        self.jobs.iter().any(|a| meets(&a.key)) || self.folders.iter().any(|a| meets(&a.key))
    }

    /// `root` did not answer: true the first time since it last did. Not
    /// for a root whose pass set aside is moving ([`Hung::slow`]).
    fn first(&mut self, root: &Path) -> bool {
        !self.slow.contains(root) && self.said.insert(root.to_path_buf())
    }

    /// `root` answered: the next time it does not is said again, and the
    /// window, told it did not, is told it does.
    fn answered(&mut self, root: &Path, told: &dyn Fn(Told)) {
        if self.said.remove(root) {
            told(Told::Answers(root.to_path_buf()));
        }
    }

    /// What each pass set aside has said since ([`Aside::hear`]).
    fn hear(&mut self, told: &dyn Fn(Told), working: &AtomicBool) {
        self.hear_at(told, working, Instant::now());
    }

    /// [`Hung::hear`] at `now`. A pass in the background that gets further
    /// after it was set aside has a root that answers, slowly (a first
    /// walk of 125,000 frames on a busy disk): its words are taken back,
    /// and its root is still skipped until the pass is back, with nothing
    /// said of it. Quiet again for its wait (a flaky disk that read a few
    /// files and hung for good), they are said again; a later read takes
    /// them back again, so they change at most once a wait.
    fn hear_at(&mut self, told: &dyn Fn(Told), working: &AtomicBool, now: Instant) {
        for a in &mut self.jobs {
            if a.aside.hear(told, working) {
                a.last_read = Some(now);
                if self.slow.insert(a.key.clone()) {
                    tracing::info!(
                        "index: {}'s pass over {}, set aside, is moving again; {} skipped \
                         until it is back",
                        a.key.display(),
                        a.job.path().display(),
                        a.key.display()
                    );
                    if self.said.remove(&a.key) {
                        told(Told::Answers(a.key.clone()));
                    }
                    if a.row {
                        told(Told::AsideRow {
                            root: a.job.path().to_path_buf(),
                            reading: true,
                        });
                    }
                }
            } else if let Some(read) = a.last_read
                && now.saturating_duration_since(read) >= a.wait
                && self.slow.remove(&a.key)
            {
                a.last_read = None;
                tracing::warn!(
                    "index: {}'s pass over {}, set aside, has read nothing for {:.0} s again",
                    a.key.display(),
                    a.job.path().display(),
                    a.wait.as_secs_f64()
                );
                if a.row {
                    told(Told::AsideRow {
                        root: a.job.path().to_path_buf(),
                        reading: false,
                    });
                }
                if self.said.insert(a.key.clone()) {
                    told(Told::Skipped {
                        path: a.job.path().to_path_buf(),
                        root: a.key.clone(),
                        launch: false,
                        generation: None,
                        first: true,
                        slow: false,
                    });
                }
            }
        }
        for a in &mut self.folders {
            a.aside.hear(told, working);
        }
    }
}

/// What the indexer's thread holds for the passes it hands the lane.
struct Held<'a> {
    lane: &'a mut Option<Lane>,
    path: &'a Path,
    hung: &'a mut Hung,
    known: &'a [PathBuf],
    left_out: &'a [PathBuf],
    stalls: &'a mut Stalls,
}

fn serve(
    path: PathBuf,
    waiting: mpsc::Receiver<Ask>,
    told: &dyn Fn(Told),
    waits: &Waits,
    guard: &Guard,
) {
    let mut lib = match Library::open(&path) {
        Ok(lib) => lib,
        Err(e) => {
            told(Told::not_opened(&path, &e));
            return;
        }
    };
    if let Err(e) = lib.set_busy_timeout(guard.lock_wait) {
        tracing::warn!("index: the wait for the library's lock: {e}");
    }
    told(Told::Opened(path.clone()));
    // The develop keys in the rows were made under a recipe, a lens
    // database and the looks and profiles as they were then: any of
    // those moved since (a cache wiped, a refit while the editor was
    // away, a build that raised the recipe), they are cleared here for
    // the passes to make anew.
    match lib.settle_develop_keys() {
        Ok(Some(n)) => tracing::info!(
            "index: {n} develop key(s) cleared, made under what the develop is not any more"
        ),
        Ok(None) => {}
        Err(e) => tracing::warn!("index: the develop keys were not checked: {e}"),
    }
    let wanted = &*waits.wanted;
    let files_waiting = &*waits.files;
    let leaving = || wanted.load(Ordering::SeqCst) == LEAVING;
    let mut pending: Option<Pass> = None;
    // The window's folder pass stopped by a read that went unanswered.
    let mut pending_unanswered: Option<Pass> = None;
    let mut background: VecDeque<Background> = VecDeque::new();
    let mut parked: Vec<Parked> = Vec::new();
    // How many times running a pass that is not a walk (a folder's) has
    // stopped at a file or folder, by that file or folder.
    let mut stalls = Stalls::default();
    // Roots taken out of the library: a pass of theirs still out on a
    // lane is dropped when it comes back, not put by or taken up.
    let mut removed: Vec<PathBuf> = Vec::new();
    // The local roots and trees being tried again ([`Retries`]).
    let mut retries = Retries::default();
    // Passes put by that were taken up: the root is looked at before
    // their walk goes on, as a new pass's is. Hours may have passed, and
    // the share's mount point gone with it.
    let mut look_first: Vec<Background> = Vec::new();
    // The tree passes stopped partway, by their folder.
    let mut walks: HashMap<PathBuf, greycard_library::TreeWalk> = HashMap::new();
    // The passes run on a lane of their own, so one gone quiet on a root
    // that stopped answering is set aside there and the rest go on.
    let mut lane: Option<Lane> = None;
    let mut hung = Hung::default();
    // The roots asked to be passed over, for each pass's look.
    let mut known: Vec<PathBuf> = Vec::new();
    // The network mounts below local roots, left out of their walks.
    let mut left_out: Vec<PathBuf> = Vec::new();
    // By share: what is stuck on it, as [`leave_stuck`] keeps it.
    let mut stuck: HashMap<PathBuf, HeldShare> = HashMap::new();
    // The roots asked to be walked that no walk had reached: their
    // walks go ahead of the re-walks ([`ahead_of_rewalks`], issue 389).
    let mut fresh: Vec<PathBuf> = Vec::new();
    // The roots whose own walk landed whole since the last turn.
    let mut walked_whole: Vec<PathBuf> = Vec::new();
    // The window's own moves and deletes not in the rows yet, and the
    // files whose rows are to be read again behind them.
    let mut writes = writes::Writes::default();
    let mut files: Vec<PathBuf> = Vec::new();
    loop {
        mark_walked(&mut lib, &mut walked_whole, &mut fresh);
        if leaving() {
            writes.leave(&mut lib, &waiting, told);
            if let Some(lane) = lane.take() {
                lane.finish(LANE_LEAVE);
            }
            return;
        }
        // The passes set aside that have come back since, or said
        // something: landed as if they had never been set aside.
        hung.hear(told, &waits.busy.working);
        land_set_aside(
            &mut Put {
                walks: &mut walks,
                background: &mut background,
                parked: &mut parked,
                stalls: &mut stalls,
                hung: &mut hung,
                removed: &removed,
                retries: &mut retries,
                look_again: guard.look_again,
                walked_whole: &mut walked_whole,
            },
            told,
        );
        mark_walked(&mut lib, &mut walked_whole, &mut fresh);
        let mut index = 0;
        while index < hung.folders.len() {
            match hung.folders[index].aside.end.take() {
                None => index += 1,
                Some(None) => {
                    hung.folders.remove(index);
                }
                Some(Some(back)) => {
                    let a = hung.folders.remove(index);
                    if let Some(left) = heard(back, told) {
                        // Stopped for a save meanwhile: taken up again
                        // when it is still the folder the window wants.
                        if left.is_none() {
                            stalls.clear_all_under(&a.dirs);
                        }
                        match left {
                            Some(Left::Unanswered(pass, at)) => {
                                pending_unanswered = window_unanswered(&mut stalls, pass, at);
                            }
                            Some(Left::Now(pass))
                                if pending.is_none()
                                    && wanted.load(Ordering::SeqCst) == pass.generation =>
                            {
                                hung.answered(&a.key, told);
                                pending = Some(pass);
                            }
                            _ => hung.answered(&a.key, told),
                        }
                    }
                }
            }
        }
        leave_stuck(
            &mut Stuck {
                shares: &mut stuck,
                parked: &mut parked,
                walks: &mut walks,
                retries: &retries,
                now: clock_for(&path),
            },
            &mut hung,
            guard,
            told,
        );
        // The passes put by whose root answers again: taken up, a walk
        // where it stopped.
        let now = Instant::now();
        let mut index = 0;
        while index < parked.len() {
            let p = &parked[index];
            let ready = p.not_before.is_none_or(|t| now >= t)
                && !greycard_library::reads_out(p.job.path())
                && !hung.out(p.job.path(), p.tree.is_some(), &left_out);
            if !ready {
                index += 1;
                continue;
            }
            let p = parked.remove(index);
            if !look_first.contains(&p.job) {
                look_first.push(p.job.clone());
            }
            if p.not_before.is_none() {
                tracing::info!(
                    "index: {} answers again; the pass over {} taken up",
                    p.key.display(),
                    p.job.path().display()
                );
            }
            if !background.contains(&p.job) {
                background.push_front(p.job);
            }
        }
        if let Some(pass) = pending_unanswered.take() {
            if wanted.load(Ordering::SeqCst) != pass.generation {
                // The window has left the folder: nobody's question.
            } else if pass.dirs.iter().any(|d| greycard_library::reads_out(d)) {
                pending_unanswered = Some(pass);
            } else if pending.is_none() {
                // Looked at first, as a new pass is: hours may have
                // passed, and the share's mount point gone with it.
                let first_dir = pass.dirs.first().cloned().unwrap_or_default();
                let key = root_for(&known, &first_dir).unwrap_or(first_dir);
                if (guard.answers)(&key) {
                    tracing::info!("index: the window's folder answers again; its pass taken up");
                    pending = Some(pass);
                } else {
                    tracing::info!(
                        "index: {} does not answer; the window's folder pass dropped",
                        key.display()
                    );
                }
            }
        }
        // The roots of the passes set aside, said before the thread
        // may go idle on them. Those put by are not counted: a root
        // away for the session would keep the indexer busy for it.
        {
            let roots: Vec<PathBuf> = hung
                .jobs
                .iter()
                .map(|a| a.key.clone())
                .chain(hung.folders.iter().map(|a| a.key.clone()))
                .collect();
            let mut aside = waits.busy.aside.lock().unwrap_or_else(|e| e.into_inner());
            if *aside != roots {
                *aside = roots;
            }
        }
        // With a pass to take up again, only what is already waiting;
        // with passes set aside, the next ask or a moment, to look at
        // them again; with neither, wait for the next ask. Idle in both
        // waits: an ask sent meanwhile is counted owed until taken.
        let held = waits.held.load(Ordering::SeqCst) && pending.is_none();
        let idle = pending.is_none() && background.is_empty();
        let first = if writes.unanswered() || (!writes.is_empty() && idle) {
            // In hand all the while: the rows are yet to follow.
            match waiting.recv_timeout(WRITES_PAUSE) {
                Ok(ask) => Some(ask),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        } else if held && !background.is_empty() {
            // Passes waiting and held: the next ask, or a moment to see
            // whether they are let go. In hand all the while, as the
            // window is told: the index has yet to say what they find.
            match waiting.recv_timeout(Duration::from_millis(200)) {
                Ok(ask) => Some(ask),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        } else if pending.is_some() || !background.is_empty() {
            waiting.try_recv().ok()
        } else if !hung.jobs.is_empty()
            || !hung.folders.is_empty()
            || !parked.is_empty()
            || pending_unanswered.is_some()
        {
            waits.busy.working.store(false, Ordering::SeqCst);
            match waiting.recv_timeout(Duration::from_millis(200)) {
                Ok(ask) => {
                    waits.busy.working.store(true, Ordering::SeqCst);
                    Some(ask)
                }
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        } else {
            waits.busy.working.store(false, Ordering::SeqCst);
            match waiting.recv() {
                Ok(ask) => {
                    waits.busy.working.store(true, Ordering::SeqCst);
                    Some(ask)
                }
                Err(_) => return,
            }
        };
        // Everything waiting, at once: the files deduplicated, and
        // of the folders only the newest, since a folder the window
        // has already left is nobody's question.
        for ask in first.into_iter().chain(waiting.try_iter()) {
            // Taken: in hand now (working is set), owed no more.
            waits.busy.owed.fetch_sub(1, Ordering::SeqCst);
            match ask {
                Ask::Moved(_) | Ask::Forget(_) => {
                    files_waiting.fetch_sub(1, Ordering::SeqCst);
                    writes.take(ask);
                }
                Ask::File(p) => {
                    files_waiting.fetch_sub(1, Ordering::SeqCst);
                    if !files.contains(&p) {
                        files.push(p);
                    }
                }
                Ask::ForgetMissing(files) => match lib.forget_missing(&files) {
                    Ok(gone) => told(Told::ForgotMissing(Some(gone))),
                    Err(e) => {
                        tracing::warn!("index: missing files not forgotten: {e}");
                        told(Told::ForgotMissing(None));
                    }
                },
                Ask::KeysStale => {
                    match lib.clear_develop_keys() {
                        Ok(n) => tracing::info!(
                            "index: {n} develop key(s) cleared: what they are made under moved"
                        ),
                        Err(e) => tracing::warn!("index: the develop keys were not cleared: {e}"),
                    }
                    // What they will be made under from here, so the
                    // next launch does not clear them again.
                    if let Err(e) = lib.settle_develop_keys() {
                        tracing::warn!("index: what the develop keys are made under: {e}");
                    }
                }
                // A root asked for as never walked before the seed came
                // (added in the first session of a build with the marks)
                // is not marked from rows its folders' passes wrote.
                Ask::SeedWalked(mut roots) => {
                    roots.retain(|r| !fresh.contains(r));
                    match lib.seed_walked_whole(&roots) {
                        Ok(Some(n)) => {
                            tracing::info!("index: {n} root(s) with rows taken for walked whole");
                        }
                        Ok(None) => {}
                        Err(e) => tracing::warn!("index: the walked roots were not seeded: {e}"),
                    }
                }
                Ask::ForgetPendingUnder(root) => {
                    // The root is out of the library: none of its passes
                    // waits, and a walk kept for it is not taken up by the
                    // next pass over it, added again: that one looks and
                    // begins anew.
                    // Nor is one queued: a launch walk stopped partway for a
                    // root added would otherwise be walked again from its
                    // root, its kept walk gone, and dropped only after.
                    background.retain(|b| !b.path().starts_with(&root));
                    parked.retain(|p| !p.job.path().starts_with(&root));
                    walks.retain(|d, _| !d.starts_with(&root));
                    stalls.clear(&root);
                    lib.forget_given_up(&root);
                    // Added again, it is walked as one never walked.
                    fresh.retain(|r| !r.starts_with(&root));
                    if let Err(e) = lib.forget_walked_whole(&root) {
                        tracing::warn!("index: {}: its walked mark kept: {e}", root.display());
                    }
                    retries.forget(&root);
                    look_first.retain(|b| !b.path().starts_with(&root));
                    if !removed.contains(&root) {
                        removed.push(root.clone());
                    }
                    match lib.clear_pending_under(&root) {
                        Ok(n) if n > 0 => {
                            tracing::info!(
                                "index: {n} archive write(s) owed under {} dropped with the root",
                                root.display()
                            );
                        }
                        Ok(_) => {}
                        Err(e) => tracing::warn!("index: pending rows not dropped: {e}"),
                    }
                }
                Ask::Folders { dirs, generation } => {
                    waits.folders.store(false, Ordering::SeqCst);
                    pending = Some(Pass {
                        dirs,
                        generation,
                        started: Instant::now(),
                        given_up: Vec::new(),
                    });
                }
                Ask::Roots {
                    roots,
                    left_out: more,
                    added,
                } => {
                    if added {
                        waits.added.fetch_sub(1, Ordering::SeqCst);
                    }
                    // Added to what is left out, not put in its place: a
                    // launch's look from a build since overtaken knows
                    // less than the newer build's `LeftOut`, never more
                    // that is wrong to leave out.
                    for point in more {
                        if !known.contains(&point) {
                            known.push(point.clone());
                        }
                        if !left_out.contains(&point) {
                            left_out.push(point);
                        }
                    }
                    let mut ahead = Vec::new();
                    for root in roots {
                        if !known.contains(&root) {
                            known.push(root.clone());
                        }
                        // Asked for at launch or when added, it answered
                        // the window's look a moment ago.
                        retries.answered(&root);
                        // Added again, or a root above or below one taken out.
                        removed.retain(|r| !r.starts_with(&root) && !root.starts_with(r));
                        if added {
                            if !fresh.contains(&root) {
                                fresh.push(root.clone());
                            }
                            ahead.push(Background::Root(root));
                        } else {
                            // One look in `meta` a root: one no walk has
                            // read whole waits behind no re-walk of one
                            // that a walk has, however long (issue 389).
                            // Rows do not say it: the folders opened
                            // under a root write theirs long before its
                            // walk reaches the rest.
                            let walked = lib.walked_whole(&root).unwrap_or_else(|e| {
                                tracing::warn!("index: {}: not looked up: {e}", root.display());
                                true
                            });
                            if walked {
                                queue(&mut background, Background::Root(root));
                            } else {
                                tracing::info!(
                                    "index: {} never walked; walked ahead of the roots walked before",
                                    root.display()
                                );
                                queue_fresh(&mut background, &mut fresh, root);
                            }
                        }
                    }
                    // Each in turn ahead of the walks: the last first, so
                    // they are walked in the order added.
                    for job in ahead.into_iter().rev() {
                        queue_ahead(&mut background, job);
                    }
                }
                Ask::Changes(changes) => {
                    for change in changes {
                        queue(&mut background, Background::Change(change));
                    }
                }
                Ask::Poll(roots) => {
                    for root in roots {
                        // A tick for a root taken out is not a re-add.
                        if removed.iter().any(|r| root.starts_with(r)) {
                            continue;
                        }
                        if !known.contains(&root) {
                            known.push(root.clone());
                        }
                        // A tick looks at a root put by for its look now;
                        // one put by for a read out, or behind a pass set
                        // aside, is passed over when that is back.
                        let covers =
                            |p: &Parked| p.tree.is_some() && root.starts_with(p.job.path());
                        parked.retain(|p| !(covers(p) && p.not_before.is_some()));
                        let put_by = parked.iter().any(covers);
                        // Said at info, with why: a tick that finds the
                        // share's pass put by behind a read that never came
                        // back is all the log says of a share left so.
                        if put_by {
                            tracing::info!(
                                "index: {}: the timer's tick skipped; its pass is put by until {}",
                                root.display(),
                                if greycard_library::reads_out(&root) {
                                    "a read on the network mount that has had no answer comes back"
                                } else {
                                    "a pass set aside over it is back"
                                }
                            );
                        } else if !queue_poll(&mut background, root.clone()) {
                            tracing::info!(
                                "index: {}: the timer's tick skipped; a pass over it is waiting or \
                                 under way",
                                root.display()
                            );
                        }
                    }
                }
                Ask::Back { roots: back, asked } => {
                    for (root, since) in back {
                        if removed.iter().any(|r| root.starts_with(r)) {
                            continue;
                        }
                        let covers = |dir: &Path| root.starts_with(dir);
                        // For a folder added again, only a walk that will
                        // begin from its top: one kept partway (stopped for
                        // a save, put by) or set aside goes on past it.
                        let from_top = |dir: &Path| !asked || !walks.contains_key(dir);
                        let waiting = background.iter().any(|b| match b {
                            Background::Root(r)
                            | Background::Poll(r)
                            | Background::Change(Change::Tree(r)) => covers(r) && from_top(r),
                            Background::Change(Change::Folder(_)) => false,
                        }) || parked.iter().any(|p| {
                            p.tree.is_some() && covers(p.job.path()) && from_top(p.job.path())
                        }) || (!asked
                            && hung
                                .jobs
                                .iter()
                                .any(|a| a.tree.as_deref().is_some_and(covers)));
                        // A walk landed covers it only when begun after it
                        // was asked for, where nothing else would see what
                        // changed before: a watched root back (its watch
                        // was not up, issue 398), and a folder added again
                        // on a share (no watch at all). A watched root's
                        // folder added again, and a share back, take any
                        // walk landed since: the watch, or the next tick,
                        // has the rest.
                        let by_start = asked != retries.local(&root);
                        let walked = retries.walked.iter().any(|(r, (begun, landed))| {
                            covers(r)
                                && if by_start {
                                    *begun >= since
                                } else {
                                    *landed >= since
                                }
                        });
                        if waiting || walked {
                            tracing::info!(
                                "index: {} {}; not walked again, a walk of it {}",
                                root.display(),
                                if asked { "added again" } else { "back" },
                                if walked {
                                    "read it whole since"
                                } else {
                                    "is waiting"
                                }
                            );
                        } else {
                            if asked {
                                tracing::info!(
                                    "index: {} added again under its root; walked",
                                    root.display()
                                );
                                retries.asked.insert(root.clone());
                                queue(&mut background, Background::Change(Change::Tree(root)));
                            } else {
                                // A root back is walked behind the roots
                                // no walk has reached yet: hours over a
                                // large share would keep them empty.
                                queue_back(&mut background, &fresh, root);
                            }
                        }
                    }
                }
                Ask::LeftOut(points) => {
                    for point in &points {
                        if !known.contains(point) {
                            known.push(point.clone());
                        }
                    }
                    left_out = points;
                }
                Ask::Scored(folders) => told(Told::Scored(folders)),
                Ask::Leave => {
                    writes.leave(&mut lib, &waiting, told);
                    mark_walked(&mut lib, &mut walked_whole, &mut fresh);
                    return;
                }
            }
        }
        // The window's own moves and deletes first, in the order asked, so
        // the files read after them, as the disk has them, find each row
        // at its path now, and none a delete took away.
        let passes = !background.is_empty() && !waits.held.load(Ordering::SeqCst);
        if writes.due(!files.is_empty() || pending.is_some() || passes, guard) {
            writes.run(&mut lib, guard.writes_for, &mut files, told);
        }
        // The rest would find the rows as they were, and wait on the same
        // lock. Once these are answered it goes on, to be answered too.
        if writes.unanswered() {
            continue;
        }
        let files = std::mem::take(&mut files);
        if !files.is_empty() {
            lib.set_lightroom_takes(waits.lightroom());
            let mut rehashed = Vec::new();
            let mut placed_in: Vec<PathBuf> = Vec::new();
            for f in &files {
                let was = writes.came_from(f);
                match lib.index_moved(&was, f) {
                    Ok((r, again)) => {
                        if again {
                            tracing::warn!(
                                "index: {}: not read, and has a sidecar where it was: {:?}",
                                f.display(),
                                r.errors
                            );
                            writes.not_read(f, was, Some(guard.unread_for));
                        }
                        if r.added + r.moved + r.returned + r.missing > 0
                            && let Some(dir) = f.parent()
                            && !placed_in.iter().any(|d| d == dir)
                        {
                            placed_in.push(dir.to_path_buf());
                        }
                        rehashed.extend(r.rehashed);
                    }
                    Err(e) => {
                        tracing::warn!("index: {}: {e}", f.display());
                        let bound = (!e.is_locked()).then_some(guard.unread_for);
                        writes.not_read(f, was, bound);
                    }
                }
            }
            told(Told::FilesIndexed(rehashed, placed_in));
        }
        if let Some(pass) = pending.take() {
            let mut held = Held {
                lane: &mut lane,
                path: &path,
                hung: &mut hung,
                known: &known,
                left_out: &left_out,
                stalls: &mut stalls,
            };
            match window_pass_guarded(&mut held, pass, told, waits, guard) {
                None => {}
                Some(Left::Now(pass)) => pending = Some(pass),
                Some(Left::Unanswered(pass, at)) => {
                    pending_unanswered = window_unanswered(&mut stalls, pass, at);
                }
            }
            continue;
        }
        // Held ([`Indexer::hold`]): none begun, none taken up again.
        if waits.held.load(Ordering::SeqCst) {
            continue;
        }
        let Some(job) = background.pop_front() else {
            continue;
        };
        let tree = match &job {
            Background::Root(dir)
            | Background::Poll(dir)
            | Background::Change(Change::Tree(dir)) => Some(dir.clone()),
            Background::Change(Change::Folder(_)) => None,
        };
        // The root the pass is under, looked at before a pass is begun
        // (not when one stopped partway is taken up again): a root that
        // does not answer is skipped, its rows left as they are, and the
        // other roots' passes go on. One whose last pass was set aside
        // is skipped without a look until that pass is back.
        let root = root_for(&known, job.path());
        let key = root.clone().unwrap_or_else(|| job.path().to_path_buf());
        // A walk kept from a pass put by is not taken up without a look.
        let looks_first = match look_first.iter().position(|b| *b == job) {
            Some(i) => {
                look_first.swap_remove(i);
                true
            }
            None => false,
        };
        let resumed = !looks_first && tree.as_ref().is_some_and(|d| walks.contains_key(d));
        let skip = if hung.out(job.path(), tree.is_some(), &left_out) {
            true
        } else if let (Some(root), false) = (&root, resumed) {
            !(guard.answers)(root)
        } else {
            false
        };
        if skip {
            if let Some(dir) = &tree {
                walks.remove(dir);
            }
            // Put by, not dropped: until the pass in its way is back, or a
            // while for a share that did not answer its look. A local root
            // that did not answer has a walk of the whole root put by, which
            // covers whatever was skipped under it in one look, and waits
            // longer at each look it does not answer. Nothing for a root
            // taken out.
            let in_way = hung.out(job.path(), tree.is_some(), &left_out);
            if removed.iter().any(|r| job.path().starts_with(r)) {
                tracing::debug!(
                    "index: the pass over {} skipped after its root went; dropped",
                    job.path().display()
                );
            } else if in_way || !retries.local(&key) {
                park(
                    &mut parked,
                    Parked {
                        job: after_launch(job.clone()),
                        tree: tree.clone(),
                        key: key.clone(),
                        not_before: (!in_way).then(|| Instant::now() + guard.look_again),
                    },
                );
            } else {
                let walk = Background::Poll(key.clone());
                if !parked.iter().any(|p| p.job == walk) {
                    let wait = retries.not_answered(&key, guard.look_again);
                    retries.away.insert(key.clone());
                    tracing::debug!(
                        "index: {} looked at again in {:.0} s",
                        key.display(),
                        wait.as_secs_f64()
                    );
                    park(
                        &mut parked,
                        Parked {
                            job: walk,
                            tree: Some(key.clone()),
                            key: key.clone(),
                            not_before: Some(Instant::now() + wait),
                        },
                    );
                }
            }
            let first = hung.first(&key);
            if first {
                tracing::warn!(
                    "index: {} does not answer; its pass is skipped and its rows kept as they are",
                    key.display()
                );
            }
            let slow = hung.slow.contains(&key);
            told(Told::Skipped {
                path: job.path().to_path_buf(),
                root: key,
                launch: matches!(job, Background::Root(_)),
                generation: None,
                first,
                slow,
            });
            continue;
        }
        let started = Instant::now();
        let walk = tree.as_ref().and_then(|d| walks.remove(d));
        // A walk begun, said: the only word of one that finds nothing new
        // until it lands, which over a large share is many minutes.
        if let (Some(dir), None) = (&tree, &walk) {
            tracing::info!(
                "index: walking {} ({})",
                dir.display(),
                match &job {
                    Background::Root(_) => "launch or added",
                    Background::Poll(_) => "timer or retry",
                    Background::Change(_) => "a change seen, or a folder added again",
                }
            );
        }
        let given_up = match (&job, &tree) {
            (Background::Change(Change::Folder(dir)), None) => stalls.given_up_in(dir),
            _ => Vec::new(),
        };
        let job_on_lane = job.clone();
        let tree_on_lane = tree.clone();
        let waits_on_lane = waits.clone();
        let leave_out = left_out.clone();
        #[cfg(test)]
        let each_file = guard.each_file.clone();
        let wait = guard.wait_for(&key);
        let left_behind = left_behind_at(&key);
        // A walk begun with writes still owed gives way for a try of them
        // now and then, and goes on from where it stopped.
        let owing = (tree.is_some() && !writes.is_empty()).then_some(guard.writes_again);
        let ran = on_lane(
            &mut lane,
            (&path, guard.lock_wait),
            wait,
            told,
            &leaving,
            &mut || hung.hear(told, &waits.busy.working),
            move |lib, word| -> Passed {
                let job = job_on_lane;
                let waits = waits_on_lane;
                lib.set_lightroom_takes(waits.lightroom());
                // In the background: anything the window asks for comes
                // first, and this pass takes up again after it, from
                // where it stopped (a tree's walk is kept for that).
                let stop = || {
                    word(Word::Beat);
                    left_behind.is_now()
                        || waits.wanted.load(Ordering::SeqCst) == LEAVING
                        || waits.files.load(Ordering::SeqCst) > 0
                        || waits.folders.load(Ordering::SeqCst)
                        || waits.added.load(Ordering::SeqCst) > 0
                        || waits.held.load(Ordering::SeqCst)
                        || owing.is_some_and(|w| started.elapsed() >= w)
                };
                // A long pass says now and then that it has written rows,
                // so a view of the roots fills in while a large root is
                // walked for the first time rather than all at once at
                // the end; and says nothing while it finds nothing new.
                let mut last = Instant::now();
                // The folder's counts so far, written and placed, and
                // what is unsaid of each since the last word.
                let mut written: (PathBuf, usize, usize) = (PathBuf::new(), 0, 0);
                let mut unsaid = (0, 0);
                // What the words have said, refreshed and placed.
                let mut said = (0, 0);
                // The files read on the library's connection, which only
                // grows across folders: one more is a word that the pass
                // got further ([`Word::Read`]), not a bare beat.
                let mut read: Option<usize> = None;
                // How far a walk has got, said in the log now and then.
                let (mut first_read, mut logged) = (None::<usize>, Instant::now());
                let walking = tree_on_lane.is_some();
                // When the root's row last heard how far.
                let mut row_told = None::<Instant>;
                let mut progress = |p: greycard_library::Progress<'_>| {
                    let further = read.is_some_and(|r| p.read > r);
                    read = Some(p.read);
                    let first = *first_read.get_or_insert(p.read);
                    if walking && logged.elapsed() >= WALK_LOG_EVERY {
                        logged = Instant::now();
                        tracing::info!(
                            "index: still walking {}: {} file(s) looked at by this leg, \
                             now in {}",
                            job.path().display(),
                            p.read.saturating_sub(first),
                            p.path.parent().unwrap_or(Path::new("")).display()
                        );
                    }
                    word(if further { Word::Read } else { Word::Beat });
                    if let Some((done, total)) = p.of_root()
                        && row_told.is_none_or(|t| t.elapsed() >= BACKGROUND_EVERY)
                    {
                        row_told = Some(Instant::now());
                        word(Word::Told(Box::new(Told::RootProgress {
                            root: job.path().to_path_buf(),
                            done,
                            total,
                        })));
                    }
                    #[cfg(test)]
                    if let Some(hold) = &each_file {
                        hold(p.path);
                    }
                    let folder = p.path.parent().unwrap_or(Path::new(""));
                    if folder != written.0 {
                        written = (folder.to_path_buf(), 0, 0);
                    }
                    if p.written > written.1 {
                        unsaid.0 += p.written - written.1;
                        written.1 = p.written;
                    }
                    if p.placed > written.2 {
                        unsaid.1 += p.placed - written.2;
                        written.2 = p.placed;
                    }
                    if unsaid != (0, 0) && last.elapsed() >= BACKGROUND_EVERY {
                        last = Instant::now();
                        let (rows, placed) = std::mem::take(&mut unsaid);
                        let refreshed = rows.saturating_sub(placed);
                        said.0 += refreshed;
                        said.1 += placed;
                        word(Word::Told(Box::new(Told::BackgroundProgress {
                            path: job.path().to_path_buf(),
                            placed,
                            refreshed,
                        })));
                    }
                };
                // The pass, and what its report held before it began: a walk
                // taken up again reports all its legs together.
                // Left behind while stuck and woken after, it writes
                // nothing more: what it read is stale.
                let abandoned = {
                    let left_behind = left_behind.clone();
                    Box::new(move || left_behind.is_now())
                };
                let (passed, before) =
                    greycard_library::abandonable(abandoned, || match (&job, tree_on_lane) {
                        (_, Some(dir)) => {
                            // A walk taken up again leaves out what is left out
                            // now: a mount found since it began (the roots
                            // changed) is not walked into by it.
                            let walk = match walk {
                                Some(w) => Ok(w),
                                // A root's own walk goes on from where a
                                // quit cut the last one short.
                                None => lib.tree_walk(&dir).and_then(|w| match &job {
                                    Background::Change(_) => Ok(w),
                                    Background::Root(_) | Background::Poll(_) => {
                                        lib.keeping_place(w)
                                    }
                                }),
                            }
                            .map(|w| w.leaving_out(&leave_out));
                            match walk {
                                Ok(mut w) => {
                                    let before = rows_of(w.report());
                                    let r = lib.walk_until(&mut w, &mut progress, &stop);
                                    let keep = r.as_ref().is_ok_and(|r| r.stopped).then_some(w);
                                    ((r, keep), before)
                                }
                                Err(e) => ((Err(e), None), (0, 0)),
                            }
                        }
                        (Background::Change(Change::Folder(dir)), None) => (
                            (
                                lib.index_folder_giving_up(dir, &mut progress, &stop, &given_up),
                                None,
                            ),
                            (0, 0),
                        ),
                        _ => unreachable!("a tree job has its folder"),
                    });
                // Stopped (for a save, or a read that went unanswered), it is
                // taken up again, and what it wrote that no word has said is
                // said now: its last batch, which no progress saw. A folder's
                // pass taken up again starts over and finds those rows
                // unchanged, so its final report would not say them.
                if let Ok(r) = &passed.0
                    && r.stopped
                {
                    let (refreshed, placed) = rows_of(r);
                    let placed = placed.saturating_sub(before.1 + said.1);
                    let refreshed = refreshed.saturating_sub(before.0 + said.0);
                    if placed + refreshed > 0 {
                        word(Word::Told(Box::new(Told::BackgroundProgress {
                            path: job.path().to_path_buf(),
                            placed,
                            refreshed,
                        })));
                    }
                }
                passed
            },
        );
        // The buffers the pass's reads kept pooled go with it; a pass
        // after it fills the pool again.
        greycard_core::decode::release_pooled();
        let passed = match ran {
            Ran::Done(passed) => passed,
            Ran::Aside(aside) => {
                if leaving() {
                    return;
                }
                let first = hung.first(&key);
                tracing::warn!(
                    "index: the pass over {} has said nothing for {} s; set aside, and {} \
                     skipped until it is back",
                    job.path().display(),
                    wait.as_secs_f64(),
                    key.display()
                );
                told(Told::Skipped {
                    path: job.path().to_path_buf(),
                    root: key.clone(),
                    launch: matches!(job, Background::Root(_)),
                    generation: None,
                    first,
                    slow: false,
                });
                // A launch pass is counted done by the word above: when it
                // lands, or is taken up again after stopping for a save,
                // it is a pass over the root and no longer the launch's,
                // so the window does not count it a second time.
                let row = matches!(job, Background::Root(_));
                let job = after_launch(job);
                hung.jobs.push(AsideJob {
                    job,
                    tree,
                    key,
                    started,
                    aside,
                    last_read: None,
                    wait,
                    row,
                });
                continue;
            }
            Ran::Lost => (
                Err(greycard_library::Error::Io(std::io::Error::other(tr!(
                    "the passes' connection to the library could not be had"
                )))),
                None,
            ),
        };
        pass_back(
            Handed {
                job,
                tree,
                key,
                started,
            },
            passed,
            &mut Put {
                walks: &mut walks,
                background: &mut background,
                parked: &mut parked,
                stalls: &mut stalls,
                hung: &mut hung,
                removed: &removed,
                retries: &mut retries,
                look_again: guard.look_again,
                walked_whole: &mut walked_whole,
            },
            told,
        );
    }
}

/// By root: how many times what was stuck on it has been left behind
/// ([`leave_stuck`]). A pass captures it as it begins ([`left_behind_at`])
/// and is left behind once it moves on: it stops at its next check, and
/// writes nothing more ([`greycard_library::abandonable`]). Kept for the
/// process, as the passes' threads are.
static LEFT_BEHIND: Mutex<BTreeMap<PathBuf, u64>> = Mutex::new(BTreeMap::new());

/// A pass's mark of when it began, against [`LEFT_BEHIND`].
#[derive(Clone)]
struct LeftBehind {
    key: PathBuf,
    at: u64,
}

impl LeftBehind {
    /// Whether what was stuck on its root has been left behind since it
    /// began, this pass with it.
    fn is_now(&self) -> bool {
        left_count(&self.key) != self.at
    }
}

fn left_count(key: &Path) -> u64 {
    LEFT_BEHIND
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(key)
        .copied()
        .unwrap_or(0)
}

/// The mark of a pass over `key` beginning now.
fn left_behind_at(key: &Path) -> LeftBehind {
    LeftBehind {
        key: key.to_path_buf(),
        at: left_count(key),
    }
}

/// A lane's thread left behind: let go, or in a test kept for it to join
/// once it lets the stuck pass wake ([`tests::join_left`]).
fn left_thread(thread: Option<std::thread::JoinHandle<()>>) {
    #[cfg(test)]
    if let Some(thread) = thread {
        tests::LEFT_THREADS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(thread);
    }
    #[cfg(not(test))]
    drop(thread);
}

/// What [`leave_stuck`] keeps of a share whose passes are held.
#[derive(Default)]
struct HeldShare {
    /// Since when, by [`clock_for`], as it was last looked at.
    since: Option<Instant>,
    /// How many times this session what was stuck on it was left behind.
    left: u32,
    /// The log said it would be left as it was for the session.
    said: bool,
}

/// How many times a share's stuck reads and passes are left behind in a
/// session. Each time strands what was stuck: [`READS_AT_ONCE`] reads each
/// of the background's walk, the window's folder pass beside it, and the
/// focus scorer; a stat of a file given up on for each of the two passes;
/// and the two passes' lanes, each a thread and a connection to the
/// library. That is `3 * READS_AT_ONCE + 4` threads, 16, and 2 connections
/// a time, so a share costs at most `(MOST_LEFT + 1) * 16` threads, 64, and
/// `(MOST_LEFT + 1) * 2` connections, 8, for the session, the last lot the
/// one still held. After that the share's passes wait on what is stuck for
/// the rest of the session, said once in the log: the root is walked again
/// only once that comes back, or the editor starts over. The roots' looks
/// are bounded apart (`roots::Checks`).
///
/// [`READS_AT_ONCE`]: greycard_library::READS_AT_ONCE
const MOST_LEFT: u32 = 3;

/// What [`leave_stuck`] works on, of the indexer's thread's.
struct Stuck<'a> {
    shares: &'a mut HashMap<PathBuf, HeldShare>,
    parked: &'a mut Vec<Parked>,
    walks: &'a mut HashMap<PathBuf, greycard_library::TreeWalk>,
    retries: &'a Retries,
    now: Instant,
}

/// The time [`leave_stuck`] goes by for the library at `path`: a test's
/// own clock where it has set one ([`tests::set_clock`]).
fn clock_for(path: &Path) -> Instant {
    #[cfg(test)]
    if let Some(at) = tests::clock_of(path) {
        return at;
    }
    let _ = path;
    Instant::now()
}

/// Shares whose passes are held by something stuck on them: a read over
/// the share given up on and still out (every pass waits for it,
/// [`greycard_library::reads_out`]), or a pass set aside, the background's
/// or the window's folder pass, that has read nothing since. A read on a
/// share that went away may never come back (macOS's SMB), and the root
/// was then never walked again until the editor started over. Held for
/// [`Guard::look_again`], doubled each time it was left behind before, the
/// root is looked at, a look of its own; answering, what is stuck is left
/// behind (the reads' count put in a new one; the passes set aside dropped
/// and [`LEFT_BEHIND`] moved on, so a pass that wakes stops and writes
/// nothing, and what it says is not heard; the walk kept for it dropped)
/// and a fresh walk of the whole root put by, taken up at once. Not
/// answering, it is looked at again after as long. After [`MOST_LEFT`]
/// times it is left held for the session, said once. A root on a local
/// disk is never left behind: a disk with a bad sector would strand a
/// lane and a connection each time, where it holds one.
fn leave_stuck(s: &mut Stuck<'_>, hung: &mut Hung, guard: &Guard, told: &dyn Fn(Told)) {
    let now = s.now;
    let mut held: Vec<PathBuf> = s
        .parked
        .iter()
        .filter(|p| greycard_library::reads_out(p.job.path()))
        .map(|p| p.key.clone())
        .chain(
            hung.jobs
                .iter()
                .filter(|a| !hung.slow.contains(&a.key))
                .map(|a| a.key.clone()),
        )
        .chain(hung.folders.iter().map(|a| a.key.clone()))
        .filter(|key| !s.retries.local(key))
        .collect();
    held.sort();
    held.dedup();
    for (key, share) in s.shares.iter_mut() {
        if !held.contains(key) {
            share.since = None;
        }
    }
    for key in held {
        let share = s.shares.entry(key.clone()).or_default();
        if share.left >= MOST_LEFT {
            if !std::mem::replace(&mut share.said, true) {
                tracing::warn!(
                    "index: {}: what is stuck on it was left behind {MOST_LEFT} times; its \
                     passes wait for it for the rest of the session",
                    key.display()
                );
            }
            continue;
        }
        let since = *share.since.get_or_insert(now);
        let wait = guard.look_again.saturating_mul(1 << share.left.min(16));
        if now.saturating_duration_since(since) < wait {
            continue;
        }
        if !(guard.answers)(&key) {
            share.since = Some(now);
            continue;
        }
        share.since = None;
        share.left += 1;
        let reads = greycard_library::leave_stuck_reads(&key);
        let mut passes = 0;
        for mut a in hung.jobs.extract_if(.., |a| a.key == key) {
            passes += 1;
            left_thread(a.aside.thread.take());
            if a.row {
                told(Told::AsideRow {
                    root: a.job.path().to_path_buf(),
                    reading: false,
                });
            }
        }
        for mut a in hung.folders.extract_if(.., |a| a.key == key) {
            passes += 1;
            left_thread(a.aside.thread.take());
        }
        hung.slow.remove(&key);
        *LEFT_BEHIND
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(key.clone())
            .or_default() += 1;
        s.walks.retain(|d, _| !d.starts_with(&key));
        tracing::warn!(
            "index: {} answers again with {reads} read(s) and {passes} pass(es) stuck on it \
             for {:.0} s or more; those are left behind ({} of {MOST_LEFT}), and it is walked \
             afresh",
            key.display(),
            now.saturating_duration_since(since).as_secs_f64(),
            share.left
        );
        hung.answered(&key, told);
        park(
            s.parked,
            Parked {
                job: Background::Poll(key.clone()),
                tree: Some(key.clone()),
                key,
                not_before: None,
            },
        );
    }
}

/// A report's rows, refreshed (changed, a sidecar's meta, a maker's
/// style read) and placed (added, moved, back, or missing), as a pass's
/// words say them.
fn rows_of(r: &Report) -> (usize, usize) {
    (
        r.changed + r.meta_refreshed + r.styled,
        r.added + r.moved + r.returned + r.missing,
    )
}

/// A pass in the background as it was handed to the lane.
struct Handed {
    job: Background,
    tree: Option<PathBuf>,
    key: PathBuf,
    started: Instant,
}

/// What the indexer's thread keeps of the passes, for one that is back.
struct Put<'a> {
    walks: &'a mut HashMap<PathBuf, greycard_library::TreeWalk>,
    background: &'a mut VecDeque<Background>,
    parked: &'a mut Vec<Parked>,
    stalls: &'a mut Stalls,
    hung: &'a mut Hung,
    removed: &'a [PathBuf],
    retries: &'a mut Retries,
    /// [`Guard::look_again`].
    look_again: Duration,
    /// The roots whose own walk landed whole, to be marked so
    /// ([`mark_walked`]).
    walked_whole: &'a mut Vec<PathBuf>,
}

/// The passes in the background set aside that have come back since
/// they were last heard: landed as if they had never been set aside, the
/// window told their root answers ([`Hung::answered`]). One that got
/// further while set aside had its root's words taken back; back without
/// its root answering (its disk dropped, a read unanswered), they are
/// said again. One whose lane died with it, once that thread has left,
/// has a local root walked again ([`walk_again`]): it was dropped
/// without a word, and a first walk of a root lost so was not taken up
/// until the next launch. A share is not walked so (§787): its timer
/// stands.
fn land_set_aside(put: &mut Put<'_>, told: &dyn Fn(Told)) {
    let mut index = 0;
    while index < put.hung.jobs.len() {
        match put.hung.jobs[index].aside.end.take() {
            None => index += 1,
            Some(None) => {
                let a = put.hung.jobs.remove(index);
                put.hung.slow.remove(&a.key);
                // No report will end its row: it goes now.
                if a.row {
                    told(Told::AsideRow {
                        root: a.job.path().to_path_buf(),
                        reading: false,
                    });
                }
                if put.removed.iter().any(|r| a.job.path().starts_with(r)) {
                    continue;
                }
                if put.retries.local(&a.key) {
                    walk_again(put, a.key, true, false, Some(a.job.path()));
                } else {
                    tracing::warn!(
                        "index: {}'s pass over {}, set aside, ended with its lane and no \
                         report; left to the share's timer",
                        a.key.display(),
                        a.job.path().display()
                    );
                }
            }
            Some(Some(back)) => {
                let a = put.hung.jobs.remove(index);
                put.hung.slow.remove(&a.key);
                if let Some(passed) = heard(back, told) {
                    tracing::info!(
                        "index: {}'s pass over {}, set aside, came back after {:.0} s",
                        a.key.display(),
                        a.job.path().display(),
                        a.started.elapsed().as_secs_f64()
                    );
                    let (path, key) = (a.job.path().to_path_buf(), a.key.clone());
                    let answered = pass_back(
                        Handed {
                            job: a.job,
                            tree: a.tree,
                            key: a.key,
                            started: a.started,
                        },
                        passed,
                        put,
                        told,
                    );
                    // Said once more only if its words were taken back.
                    if !answered && put.hung.first(&key) {
                        told(Told::Skipped {
                            path,
                            root: key,
                            launch: false,
                            generation: None,
                            first: true,
                            slow: false,
                        });
                    }
                }
            }
        }
    }
}

/// A pass in the background back, on the lane or after being set aside:
/// landed, taken up again, or put by. Its root counts as answering only
/// when it was not stopped by a read that went unanswered, so a share
/// that stalls and comes back again and again is said once. A tree
/// walked to its end covers the passes put by over it (a tick behind a
/// watcher's pass that took up the same walk). Whether its root answered:
/// no read unanswered, and its disk did not drop under it.
fn pass_back(back: Handed, passed: Passed, put: &mut Put<'_>, told: &dyn Fn(Told)) -> bool {
    let Handed {
        job,
        tree,
        key,
        started,
    } = back;
    // Its root taken out of the library while it was out: dropped, its
    // walk with it.
    if put.removed.iter().any(|r| job.path().starts_with(r)) {
        if let Some(dir) = &tree {
            put.walks.remove(dir);
        }
        tracing::debug!(
            "index: the pass over {} back after its root went; dropped",
            job.path().display()
        );
        return true;
    }
    let at = passed.0.as_ref().ok().and_then(|r| r.unanswered.clone());
    let finished = passed.0.as_ref().is_ok_and(|r| !r.stopped);
    let own = tree.as_deref() == Some(key.as_path());
    let dropped = match &passed.0 {
        Ok(r) => r.disk_dropped,
        Err(e) => own && e.may_pass(),
    };
    // A disk that dropped under the pass is not a root that answers, nor
    // is one whose pass, its own or a folder's below it, failed or could
    // not read folders for an error that may pass (a disk gone, a stale
    // handle).
    let answered = at.is_none()
        && match &passed.0 {
            Ok(r) => !r.disk_dropped && r.may_pass.is_empty(),
            Err(e) => !e.may_pass(),
        };
    if answered {
        put.hung.answered(&key, told);
    }
    if at.is_none() {
        put.stalls.clear(job.path());
    }
    if finished {
        // A tick's pass over the same tree carries nothing a walk to its
        // end did not read; a watcher's change may, and is kept, and so is
        // a launch pass (counted when it lands) and a mount below the tree
        // (left out of its walk).
        if let Some(dir) = &tree {
            let covered = |b: &Background| matches!(b, Background::Poll(r) if r == dir);
            put.parked.retain(|p| !covered(&p.job));
            put.background.retain(|b| !covered(b));
        }
        put.parked.retain(|p| p.job != job);
    }
    // A pass over a local root that ran: its look answered. What it could
    // not read for errors that may pass has its root walked again
    // ([`Retries`]). An error from a pass below the root (a folder made
    // and removed before its pass) is not tried again.
    let local = put.retries.local(&key);
    let failed = dropped || passed.0.as_ref().is_ok_and(|r| !r.may_pass.is_empty());
    let whole = finished && !failed;
    // A folder added again: its walk done, whole or not, is no longer
    // waited for (kept only while it stops partway, to be taken up).
    let asked = (finished || passed.0.is_err())
        && tree.as_ref().is_some_and(|d| put.retries.asked.remove(d));
    if whole && own && !put.walked_whole.contains(&key) {
        put.walked_whole.push(key.clone());
    }
    if whole {
        put.retries.answered(&key);
        if let Some(dir) = tree.as_ref().filter(|_| own || asked) {
            // One entry a tree, those under it covered by it.
            put.retries.walked.retain(|r, _| !r.starts_with(dir));
            put.retries
                .walked
                .insert(dir.clone(), (started, Instant::now()));
        }
    }
    // Back once a walk of the root itself has run to its end on a disk
    // that stayed, whatever folders it could not read: its watches went
    // with the disk.
    let back = local && own && finished && !dropped && put.retries.away.remove(&key);
    if local {
        put.retries.looks.remove(&key);
        if dropped {
            put.retries.away.insert(key.clone());
        }
    }
    // A root's own walk that failed is said here, unless it is a local
    // root's that may pass, said by `walk_again` once a run.
    if own
        && let Err(e) = &passed.0
        && !(local && e.may_pass())
    {
        tracing::warn!("index: the walk of {} failed: {e}", key.display());
    }
    let walked = local && tree.is_some() && (finished || passed.0.is_err());
    let Some(job) = background_done(job, tree.clone(), started, passed, put.walks, told) else {
        if walked {
            walk_again(put, key.clone(), failed, whole && own, None);
        }
        if back {
            tracing::info!("index: {} answers again", key.display());
            told(Told::Back(key));
        }
        return answered;
    };
    let Some(at) = at else {
        put.background.push_front(job);
        return answered;
    };
    // A walk gives up a file itself; a folder's pass gives one up here.
    if tree.is_none() && !put.stalls.stopped(&[job.path().to_path_buf()], &at) {
        return false;
    }
    let first = put.hung.first(&key);
    let launch = matches!(job, Background::Root(_));
    if first {
        tracing::warn!(
            "index: the pass over {} stopped at {}: a read on the network mount has had no \
             answer; taken up where it stopped when it answers",
            job.path().display(),
            at.display()
        );
    }
    // Said once until the root answers, and a launch pass counted done.
    if first || launch {
        told(Told::Skipped {
            path: job.path().to_path_buf(),
            root: key.clone(),
            launch,
            generation: None,
            first,
            slow: false,
        });
    }
    park(
        put.parked,
        Parked {
            job: after_launch(job),
            tree,
            key,
            not_before: None,
        },
    );
    false
}

/// A walk under local root `key` landed, whole or on an error; `failed`
/// when it could not read folders for errors that may pass: a walk of
/// the root put by after a wait, twice the last each time, up to
/// [`WALK_TRIES`] walks running. `clean` for a walk of the root itself
/// read whole, which counts again from none. `lost`, the path of a pass
/// set aside whose lane died with it: its root walked again the same
/// way, and said for what it is. Lane deaths and folders that could not
/// be read share the root's count, so a root failing both ways is still
/// given up after [`WALK_TRIES`] walks running.
fn walk_again(put: &mut Put<'_>, key: PathBuf, failed: bool, clean: bool, lost: Option<&Path>) {
    if !failed {
        if clean {
            put.retries.given_up.remove(&key);
            put.retries.walks.remove(&key);
        }
        return;
    }
    if put.retries.given_up.contains(&key) {
        match lost {
            Some(path) => tracing::warn!(
                "index: {}'s pass over {}, set aside, ended with its lane and no report; its \
                 walks were given up for the session",
                key.display(),
                path.display()
            ),
            None => tracing::debug!(
                "index: the walk of {} could not read folders again; left for the session",
                key.display()
            ),
        }
        return;
    }
    let tries = put.retries.walks.entry(key.clone()).or_insert(0);
    *tries += 1;
    let tries = *tries;
    if tries > WALK_TRIES {
        tracing::warn!(
            "index: {} not read whole after {WALK_TRIES} walks running; left as it is for the \
             session",
            key.display()
        );
        put.retries.walks.remove(&key);
        put.retries.given_up.insert(key);
        return;
    }
    let wait = backoff(put.look_again, tries - 1);
    if let Some(path) = lost {
        tracing::warn!(
            "index: {}'s pass over {}, set aside, ended with its lane and no report; walked \
             again in {:.0} s",
            key.display(),
            path.display(),
            wait.as_secs_f64()
        );
    } else if tries == 1 {
        tracing::warn!(
            "index: the walk of {} could not read folders, for errors that may pass; walked \
             again in {:.0} s",
            key.display(),
            wait.as_secs_f64()
        );
    } else {
        tracing::debug!(
            "index: the walk of {} walked again in {:.0} s, try {tries}",
            key.display(),
            wait.as_secs_f64()
        );
    }
    park(
        put.parked,
        Parked {
            job: Background::Poll(key.clone()),
            tree: Some(key.clone()),
            key,
            not_before: Some(Instant::now() + wait),
        },
    );
}

/// A pass in the background done, on the lane or after being set aside:
/// a walk stopped partway kept, and the job handed back to be taken up
/// again; else its report told to the window.
fn background_done(
    job: Background,
    tree: Option<PathBuf>,
    started: Instant,
    (passed, keep): Passed,
    walks: &mut HashMap<PathBuf, greycard_library::TreeWalk>,
    told: &dyn Fn(Told),
) -> Option<Background> {
    if let (Some(dir), Some(w)) = (&tree, keep) {
        walks.insert(dir.clone(), w);
    }
    let (report, error) = match passed {
        // Its unsaid rows were said on the lane (`rows_of`).
        Ok(r) if r.stopped => return Some(job),
        Ok(r) => (r, None),
        Err(e) => {
            // A folder the watcher named that went again before it was
            // reached, most likely: the pass over its parent, which the
            // same event brings, says it.
            tracing::debug!("index: {}: {e}", job.path().display());
            (Report::default(), Some(e.to_string()))
        }
    };
    told(Told::Background {
        path: job.path().to_path_buf(),
        launch: matches!(job, Background::Root(_)),
        report,
        seconds: started.elapsed().as_secs_f64(),
        error,
    });
    None
}

/// The window's folder pass on the lane, under the same guard as the
/// passes in the background: a folder on a share that stops answering
/// in the middle of it is set aside, said, and the indexer goes on; it
/// says its report if it comes back. What is left of the pass to take
/// up again, if anything.
fn window_pass_guarded(
    held: &mut Held<'_>,
    pass: Pass,
    told: &dyn Fn(Told),
    waits: &Waits,
    guard: &Guard,
) -> Option<Left> {
    if waits.wanted.load(Ordering::SeqCst) != pass.generation {
        return None;
    }
    let generation = pass.generation;
    let first_dir = pass.dirs.first().cloned().unwrap_or_default();
    let dirs = pass.dirs.clone();
    let key = root_for(held.known, &first_dir).unwrap_or_else(|| first_dir.clone());
    let skipped = |hung: &mut Hung, key: PathBuf| {
        let first = hung.first(&key);
        let slow = hung.slow.contains(&key);
        told(Told::Skipped {
            path: first_dir.clone(),
            root: key,
            launch: false,
            generation: Some(generation),
            first,
            slow,
        });
    };
    // A folder's pass reads its folders alone, not the trees under them.
    if pass
        .dirs
        .iter()
        .any(|d| held.hung.out(d, false, held.left_out))
    {
        skipped(held.hung, key);
        return None;
    }
    let waits_on_lane = waits.clone();
    let root = key.clone();
    let leaving = || waits.wanted.load(Ordering::SeqCst) == LEAVING;
    #[cfg(test)]
    let each_file = guard.each_file.clone();
    let wait = guard.wait_for(&key);
    let left_behind = left_behind_at(&key);
    let hung = &mut *held.hung;
    let ran = on_lane(
        held.lane,
        (held.path, guard.lock_wait),
        wait,
        told,
        &leaving,
        &mut || hung.hear(told, &waits.busy.working),
        move |lib, word| {
            lib.set_lightroom_takes(waits_on_lane.lightroom());
            let beat = |_file: Option<&Path>| {
                word(Word::Beat);
                #[cfg(test)]
                if let (Some(hold), Some(file)) = (&each_file, _file) {
                    hold(file);
                }
            };
            // Left behind while stuck and woken after, it writes
            // nothing more ([`leave_stuck`]).
            greycard_library::abandonable(Box::new(move || left_behind.is_now()), || {
                window_pass(
                    lib,
                    pass,
                    &root,
                    &|t| word(Word::Told(Box::new(t))),
                    &beat,
                    &waits_on_lane,
                )
            })
        },
    );
    match ran {
        Ran::Done(left) => {
            if !matches!(left, Some(Left::Unanswered(..))) {
                held.hung.answered(&key, told);
            }
            // Landed: what its stops counted is cleared.
            if left.is_none() {
                held.stalls.clear_all_under(&dirs);
            }
            left
        }
        Ran::Aside(aside) => {
            tracing::warn!(
                "index: the pass over {} has said nothing for {} s; set aside",
                first_dir.display(),
                wait.as_secs_f64()
            );
            skipped(held.hung, key.clone());
            held.hung.folders.push(AsideFolder { key, dirs, aside });
            None
        }
        Ran::Lost => {
            told(Told::Indexed {
                generation,
                report: Report::default(),
                seconds: 0.0,
                error: Some(tr!(
                    "the passes' connection to the library could not be had"
                )),
            });
            None
        }
    }
}

/// The window's folder pass, stopped for a save or for a folder
/// since opened: what is left of it to take up again, if anything.
fn window_pass(
    lib: &mut Library,
    pass: Pass,
    root: &Path,
    told: &dyn Fn(Told),
    beat: &dyn Fn(Option<&Path>),
    waits: &Waits,
) -> Option<Left> {
    let wanted = &*waits.wanted;
    let files_waiting = &*waits.files;
    let generation = pass.generation;
    if wanted.load(Ordering::SeqCst) != generation {
        return None;
    }
    let stop = || {
        beat(None);
        wanted.load(Ordering::SeqCst) != generation || files_waiting.load(Ordering::SeqCst) > 0
    };
    let mut report = Report::default();
    let mut error = None;
    let mut unanswered: Option<PathBuf> = None;
    let mut stalled_at: Option<PathBuf> = None;
    let mut last = Instant::now();
    let mut before = 0;
    for dir in &pass.dirs {
        let passed = lib.index_folder_giving_up(
            dir,
            &mut |p| {
                beat(Some(p.path));
                if last.elapsed() >= PROGRESS_EVERY {
                    last = Instant::now();
                    told(Told::Progress {
                        generation,
                        done: before + p.done,
                        total: before + p.total,
                    });
                }
            },
            &stop,
            &pass.given_up,
        );
        match passed {
            Ok(r) => {
                before += r.seen();
                // Every field, the moves and the renames among them: a
                // pass here may be the second half of a rename the
                // library pairs once.
                let stopped = r.stopped;
                let stalled = r.unanswered.clone();
                report.add(r);
                if let Some(at) = stalled {
                    stalled_at.get_or_insert(at);
                    unanswered.get_or_insert(dir.clone());
                }
                if stopped {
                    break;
                }
            }
            // A read over a network mount that did not answer in its
            // limit: the folder is skipped as one whose root did not
            // answer, in the same words, and not asked again at once.
            // Taken for a busy library, it was retried five times, a
            // thread stranded on the share each time. A share unmounted,
            // its mount point left bare, is away the same way.
            Err(greycard_library::Error::Io(e))
                if e.kind() == std::io::ErrorKind::TimedOut
                    || greycard_library::nothing_mounted(&e) =>
            {
                tracing::warn!("index: {}: {e}; skipped", dir.display());
                unanswered.get_or_insert(dir.clone());
            }
            Err(e) => {
                tracing::warn!("index: {}: {e}", dir.display());
                error = Some(e.to_string());
            }
        }
    }
    report.unanswered = None;
    if report.stopped && stalled_at.is_none() {
        // For a save: taken up again once its row is written, the
        // files already done passing as unchanged. For a folder
        // since left: dropped.
        return (wanted.load(Ordering::SeqCst) == generation).then_some(Left::Now(pass));
    }
    // Stopped by a read on a share that went unanswered: what it wrote
    // is said, and the rest is read when the share answers.
    report.stopped = false;
    let skipped = error.is_none().then_some(unanswered).flatten();
    told(Told::Indexed {
        generation,
        report,
        seconds: pass.started.elapsed().as_secs_f64(),
        error,
    });
    if let Some(dir) = skipped {
        told(Told::Skipped {
            path: dir,
            root: root.to_path_buf(),
            launch: false,
            generation: Some(generation),
            first: false,
            slow: false,
        });
    }
    stalled_at.map(|at| Left::Unanswered(pass, at))
}

/// The folders a list of files is in, each once, in the order first
/// met.
pub(crate) fn folders_of(files: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for f in files {
        let dir = match f.parent() {
            Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
            _ => PathBuf::from("."),
        };
        if !out.contains(&dir) {
            out.push(dir);
        }
    }
    out
}

/// Ask the indexer, if there is one, for the folders of the files
/// now open. The files' rows as the index already holds them are
/// read at once: a folder indexed last week has its facets before
/// this pass has looked at a file. When the read that brought the
/// list asked the index already, `ids` are its answers, and the rows
/// are not read again here.
pub(crate) fn index_open_folder(st: &mut State, ids: Option<Vec<Option<i64>>>) {
    match ids {
        Some(ids) if ids.len() == st.files.len() => st.views.index_ids = ids,
        // Each folder's canonical form as the read that brought the
        // list made it, off the window's thread: a folder opened by
        // hand is made canonical again by every read of it, so a link
        // pointed elsewhere since is followed there and not here.
        _ => {
            refresh_ids(st);
        }
    }
    if st.views.index.is_none() {
        return;
    }
    // The all-roots view's list came from the index: the launch pass
    // and the watcher keep its rows, and a pass over every folder
    // under every root for it would be the launch pass again. A folder
    // pass still running for the list before is dropped, by the
    // generation, so it does not report over the view.
    if st.views.view.lists_rows() {
        drop_folder_pass(st);
        return;
    }
    crate::jobs::index_folder_dropped(st);
    st.views.index_generation += 1;
    st.views.index_progress = Some((0, st.files.len()));
    let folders = folders_of(&st.files);
    st.views.index_of = crate::jobs::folders_named(&folders);
    if let Some(indexer) = &st.views.index {
        indexer.folders(folders, st.views.index_generation);
    }
}

/// A folder pass still running for the list before dropped, by the
/// generation, so it does not report over a list of the index's rows.
pub(crate) fn drop_folder_pass(st: &mut State) {
    if st.views.index.is_none() {
        return;
    }
    crate::jobs::index_folder_dropped(st);
    st.views.index_generation += 1;
    st.views.index_progress = None;
    if let Some(indexer) = &st.views.index {
        indexer.folders(Vec::new(), st.views.index_generation);
    }
}

/// A file's sidecar was written: its row is brought up to date on
/// the indexer's thread, and the window hears when it is; and its
/// write to the archive's copy is queued (§233, [`crate::sync`]).
pub(crate) fn sidecar_written(st: &mut State, file: usize) {
    if let (Some(indexer), Some(path)) = (&st.views.index, st.files.get(file)) {
        indexer.file(path.clone());
    }
    // The pictures made from the edits, a cell at a time: the open
    // frame's kept from its develop, any other cell's (a version pasted
    // onto, a frame rated) shown as its line now is, made by the reduced
    // develop when none is kept.
    for c in st.cells_of_file(file) {
        crate::edited::saved(st, c);
    }
    crate::sync::after_save(st, file);
}

/// The window's read-only connection, opened once the indexer has
/// made the file, and tried again at each word from the indexer
/// while it will not open.
pub(crate) fn open_reader(st: &mut State, app: &App) {
    let Some(path) = st.views.index_path.clone() else {
        return;
    };
    if st.views.index_reader.is_some() {
        return;
    }
    let opened = Library::open_read_only(&path).and_then(|lib| {
        lib.set_busy_timeout(READ_WAIT)?;
        Ok(lib)
    });
    match opened {
        Ok(mut lib) => {
            lib.set_jpegs_apart(st.views.jpegs_apart);
            st.views.index_reader = Some(lib);
            // Counted now: a reader that did not open when the index did
            // left the roots uncounted, and a pass that places nothing
            // (every root skipped at launch) counts nothing after.
            crate::roots::recount(st, app);
            if st.views.index_error.as_deref() == Some(READER_UNAVAILABLE) {
                st.views.index_error = None;
            }
            // The saves made before the reader was open are queued
            // now, and what waits for the archives is read from the
            // list the index kept across the quit (§233).
            crate::sync::reader_opened(st);
            crate::sync::refresh_note(st, app);
        }
        Err(e) => {
            tracing::warn!("library index {}", with_path(&path, &e));
            st.views.index_error = Some(READER_UNAVAILABLE.to_string());
        }
    }
}

/// In English, marked for the catalog: kept and compared as it is,
/// translated where it is shown.
pub(crate) const READER_UNAVAILABLE: &str =
    crate::marked::tr!("The library index could not be read");

/// Each file's row id, as the index holds it now; `None` for a file
/// it has no row for yet, and for every file while there is no index.
/// A read that fails — busy past its few milliseconds — keeps the
/// last answer. In a folder's list, each frame still standing in from
/// its row takes the row as it is now (`rows::apply_row`), so a pass
/// that read a changed sidecar shows at the next word from the
/// indexer; true when some frame's badges, turns or filter answer
/// changed that way, and the browser's rows want rebuilding.
///
/// Only the ids are read for the whole list, one column a row, since
/// this runs on the window's thread at every word from the indexer.
/// The rows themselves, meta and keywords parsed, are read for the
/// frames standing in, and only in a folder's list: a view of the
/// roots has its rows brought by the merge its pass starts, off the
/// window's thread (`roots::background_done`).
pub(crate) fn refresh_ids(st: &mut State) -> bool {
    let started = Instant::now();
    if st.views.index_reader.is_none() {
        st.views.index_ids = vec![None; st.files.len()];
        return false;
    }
    let standing: Vec<usize> = if st.views.view.lists_rows() {
        Vec::new()
    } else {
        (0..st.files.len())
            .filter(|&i| !crate::rows::file_is_loaded(st, i))
            .collect()
    };
    let paths: Vec<PathBuf> = standing.iter().map(|&i| st.files[i].clone()).collect();
    let (ids, rows) = {
        let lib = st
            .views
            .index_reader
            .as_ref()
            .expect("a reader, looked at above");
        // Each folder's canonical form as the window has kept it: a
        // read off the window's thread hands them over with the list,
        // so the disk is asked here only for a folder no read has seen
        // yet.
        let known = &mut st.views.library.canonical;
        let mut canonical = |dir: &std::path::Path| {
            known
                .entry(dir.to_path_buf())
                .or_insert_with(|| greycard_library::key_folder(dir))
                .clone()
        };
        let ids = lib.ids_of_with(&st.files, &mut canonical);
        let rows = if paths.is_empty() || ids.is_err() {
            None
        } else {
            Some(lib.rows_of_with(&paths, &mut canonical))
        };
        (ids, rows)
    };
    match ids {
        Ok(ids) => st.views.index_ids = ids,
        Err(e) => {
            tracing::debug!("index: {e}; keeping the last answer");
            if st.views.index_ids.len() != st.files.len() {
                st.views.index_ids = vec![None; st.files.len()];
            }
            return false;
        }
    }
    let mut moved = false;
    match rows {
        Some(Ok(rows)) => {
            for (i, row) in standing.into_iter().zip(rows) {
                if let Some(row) = row {
                    moved |= crate::rows::apply_row(st, i, &row);
                }
            }
        }
        Some(Err(e)) => tracing::debug!("index: {e}; the rows standing in kept"),
        None => {}
    }
    tracing::debug!(
        "index: {} of {} frames have rows, read in {:.1} ms{}",
        st.views.index_ids.iter().flatten().count(),
        st.files.len(),
        started.elapsed().as_secs_f64() * 1e3,
        if moved { "; some meta moved" } else { "" }
    );
    moved
}

/// Which frames the index's tests pass, as [`filter::Frame::index`]
/// reads them: every frame when nothing is asked of the index, or
/// there is none; else a frame with a row passes when the row does,
/// and a frame with none passes until it has one. A failed read
/// keeps the last answer.
pub(crate) fn index_pass(st: &State) -> Vec<bool> {
    let typed = st.views.filter.typed();
    let everyone = vec![true; st.files.len()];
    let Some(lib) = &st.views.index_reader else {
        return everyone;
    };
    if !st.views.filter.asks_index(&typed) || st.views.index_ids.len() != st.files.len() {
        return everyone;
    }
    let started = Instant::now();
    let ids: Vec<i64> = st.views.index_ids.iter().flatten().copied().collect();
    match lib.ids_passing(&ids, &st.views.filter.index_filter(&typed, None)) {
        Ok(passing) => {
            tracing::debug!(
                "index: {} of {} rows pass in {:.1} ms",
                passing.len(),
                ids.len(),
                started.elapsed().as_secs_f64() * 1e3
            );
            st.views
                .index_ids
                .iter()
                .map(|id| id.is_none_or(|id| passing.contains(&id)))
                .collect()
        }
        Err(e) => {
            tracing::debug!("index: {e}; keeping the last answer");
            if st.views.index_passed.len() == st.files.len() {
                st.views.index_passed.clone()
            } else {
                everyone
            }
        }
    }
}

/// A facet's chips counted from the frames in hand
/// ([`filter::in_hand`]): each value and how many frames hold it
/// among those the other groups leave — the meta tests, and the
/// index's as the list was last made. The keyword's are from the
/// sidecars, case folded, the chip showing the first spelling met in
/// file order; the kind's are from the paths.
fn counts_in_hand(
    st: &State,
    typed: &filter::Typed,
    facet: Facet,
    behind: Option<&[bool]>,
) -> Vec<FacetCount> {
    let mut by: BTreeMap<String, (String, usize)> = BTreeMap::new();
    for (i, (path, s)) in st.files.iter().zip(&st.sidecars).enumerate() {
        if behind.is_some_and(|b| b.get(i).copied().unwrap_or(false)) {
            continue;
        }
        let frame = filter::Frame {
            path,
            meta: &s.meta,
            index: st.views.index_passed.get(i).copied().unwrap_or(true),
        };
        if !frame.index || !st.views.filter.shows_meta(typed, frame, Some(facet)) {
            continue;
        }
        if facet == Facet::Kind {
            if let Some(kind) = greycard_library::filter::kind_of(path) {
                by.entry(kind.to_string())
                    .or_insert_with(|| (kind.to_string(), 0))
                    .1 += 1;
            }
            continue;
        }
        let mut seen = HashSet::new();
        for word in &s.meta.keywords {
            let folded = word.to_lowercase();
            if seen.insert(folded.clone()) {
                by.entry(folded).or_insert_with(|| (word.clone(), 0)).1 += 1;
            }
        }
    }
    let mut counts: Vec<FacetCount> = by
        .into_iter()
        .map(|(value, (label, count))| FacetCount {
            value,
            label,
            count,
        })
        .collect();
    counts.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.value.cmp(&b.value)));
    counts
}

/// The facets the index counts, as the rest of the filter leaves the
/// folder, read off the window's thread by [`want_narrowed`]: Date, as
/// a tree, the two ranged ones, and the camera, the lens, the style,
/// and the GPS data, whose chips [`facet_rows`] makes from what is
/// held. The keyword and the kind are counted in hand
/// ([`filter::in_hand`]).
pub(crate) const NARROWED: [Facet; 7] = [
    Facet::Date,
    Facet::Iso,
    Facet::Focal,
    Facet::Camera,
    Facet::Lens,
    Facet::Style,
    Facet::Gps,
];

/// How soon after a read lands another may go out when only the index
/// has moved under the counts: every word of a pass moves it, and a
/// pass speaks every few seconds, so without a pause the reads would
/// run back to back for the whole pass, each a thread, a connection,
/// and three queries. A second keeps the columns at most that far
/// behind the index while it fills in, and a change of the filter or
/// the folder is never held for it.
pub(crate) const NARROWED_COOL: Duration = Duration::from_secs(1);

/// What the narrowed counts are of: the list open (`scope`, moved at
/// each list the browser opens), the filter on it, the index rows the
/// filter's tests in hand leave, the index's own tests for each facet
/// less its own, and the index's word count when they were asked for,
/// since a pass that fills in a row's EXIF moves the counts and none
/// of the others.
#[derive(Clone, PartialEq)]
pub(crate) struct NarrowedKey {
    scope: u64,
    epoch: u64,
    filter: filter::Filter,
    within: Vec<i64>,
    asked: Vec<(Facet, greycard_library::Filter)>,
}

impl NarrowedKey {
    /// The same list and filter: only the data under them moved (the
    /// index's rows, a frame's id or its stars), which a read waits out
    /// the pause for, where a filter changed is read at once.
    fn only_data_moved(&self, other: &NarrowedKey) -> bool {
        (self.scope, &self.filter) == (other.scope, &other.filter)
    }
}

/// The narrowed counts held, and the read out for newer ones. Over a
/// library of 100,000 frames the Date, ISO, and Focal length queries
/// took 126 ms, and the refresh that made them on the window's thread
/// 225 ms, so they are read off it (the test
/// `narrowed_counts_over_a_hundred_thousand_frames_cost_the_refresh`);
/// the camera's, the lens's, and the style's, 210 to 311 ms of a
/// filter change with the Metadata section open, followed (the note
/// `the-filter-columns-counted-off-the-windows-thread`).
/// Until the first read for a folder lands the columns have no counts
/// to show, and are empty; after it they show the counts held while a
/// newer read is out, but never another folder's.
#[derive(Default)]
pub(crate) struct Narrowed {
    /// Moved at every word of the indexer's ([`told`]).
    epoch: u64,
    held: Option<NarrowedKey>,
    counts: Vec<(Facet, Vec<FacetCount>)>,
    /// The read out, and its number: one landing after the window let
    /// it go (another folder, or no rows to count) is dropped.
    asked: Option<NarrowedKey>,
    token: u64,
    /// Running for [`NARROWED_COOL`] after a landing; on its end the
    /// counts are asked for again if the index moved meanwhile.
    cool: slint::Timer,
    /// The last read failed: one more is asked for when `cool` ends,
    /// and after a second failure only by the next refresh, whose read
    /// starts the count again.
    failed: bool,
    /// The read about to be asked for is that one more.
    retrying: bool,
    /// Moved at every list the browser opens: counts of another list
    /// are never shown over this one.
    scope: u64,
    /// Whether the keyword's or the kind's column has a row to offer,
    /// as the columns were last shown for this list and filter: the
    /// note a landing shows again weighs it rather than count the two
    /// again on the window's thread. None once either may have moved.
    in_hand_rows: Option<bool>,
}

impl Narrowed {
    /// The index may have changed under the counts held.
    pub(crate) fn stale(&mut self) {
        self.epoch += 1;
    }

    /// The browser opened another list (`browser::open_loaded`). Its
    /// rows moving afterwards, as a pass indexes it, is not this.
    pub(crate) fn opened(&mut self) {
        self.scope += 1;
        self.in_hand_rows = None;
    }

    /// The keyword's and the kind's rows as just shown (`rows`), or
    /// none when they were not counted.
    pub(crate) fn in_hand_shown(&mut self, rows: Option<&[FacetRow]>) {
        self.in_hand_rows = rows.map(|rows| {
            rows.iter().any(|r| {
                !r.inert
                    && Facet::ALL
                        .iter()
                        .any(|f| filter::in_hand(*f) && filter::facet_slot(*f) as i32 == r.code)
            })
        });
    }

    /// [`Narrowed::in_hand_shown`]'s answer, if it still stands.
    pub(crate) fn in_hand_rows(&self) -> Option<bool> {
        self.in_hand_rows
    }
}

/// Which list the narrowed counts are of now.
fn narrowed_scope(st: &State) -> u64 {
    st.views.narrowed.borrow().scope
}

/// A facet's narrowed counts as held, and none held for another folder
/// or view. A window with a reader and no path (the tests') reads them
/// here, as [`want_narrowed`] would.
pub(crate) fn narrowed_values(st: &State, facet: Facet) -> Vec<FacetCount> {
    if st.views.index_path.is_none() {
        want_narrowed(st, None);
    }
    let held = st.views.narrowed.borrow();
    if held.held.as_ref().is_none_or(|k| k.scope != held.scope) {
        return Vec::new();
    }
    (held.counts.iter().find(|(f, _)| *f == facet))
        .map(|(_, c)| c.clone())
        .unwrap_or_default()
}

/// The key the narrowed counts are read for now; none with no index
/// rows for the folder yet.
fn narrowed_key(st: &State) -> Option<NarrowedKey> {
    st.views.index_reader.as_ref()?;
    if st.views.index_ids.len() != st.files.len() {
        return None;
    }
    let typed = st.views.filter.typed();
    let behind = crate::stacks::behind(st);
    let within: Vec<i64> = st
        .files
        .iter()
        .zip(&st.sidecars)
        .zip(&st.views.index_ids)
        .enumerate()
        .filter(|(i, _)| !behind.as_ref().is_some_and(|b| b[*i]))
        .filter_map(|(_, ((path, s), id))| {
            let frame = filter::Frame {
                path,
                meta: &s.meta,
                index: true,
            };
            id.filter(|_| st.views.filter.shows_meta(&typed, frame, None))
        })
        .collect();
    let asked = NARROWED
        .iter()
        .map(|&f| (f, st.views.filter.index_filter(&typed, Some(f))))
        .collect();
    Some(NarrowedKey {
        scope: narrowed_scope(st),
        epoch: st.views.narrowed.borrow().epoch,
        filter: st.views.filter.clone(),
        within,
        asked,
    })
}

/// The narrowed counts read where the ones held are not of the filter
/// and the index as they stand: off the window's thread, on a
/// connection of its own, when the index's path is known and there is
/// a window to land them on; else here, on the window's reader. A read
/// that fails keeps the counts held. Counts held, or a read out, for
/// another folder or view are let go first: their rows are clickable,
/// and a click on another folder's value would set a filter that
/// passes nothing here.
pub(crate) fn want_narrowed(st: &State, app: Option<&App>) {
    let Some(key) = narrowed_key(st) else {
        // No rows to count (another folder, the index gone): a read
        // out is let go, and lands on nothing.
        let mut held = st.views.narrowed.borrow_mut();
        held.held = None;
        held.counts.clear();
        if held.asked.take().is_some() {
            held.token += 1;
        }
        return;
    };
    let mut held = st.views.narrowed.borrow_mut();
    if held.held.as_ref().is_some_and(|k| k.scope != key.scope) {
        held.held = None;
        held.counts.clear();
    }
    if held.asked.as_ref().is_some_and(|k| k.scope != key.scope) {
        held.asked = None;
        held.token += 1;
    }
    if held.held.as_ref() == Some(&key) {
        return;
    }
    if let (Some(path), Some(app)) = (&st.views.index_path, app) {
        // One read out at a time: its landing asks again if the filter
        // or the index has moved since, so a pass's words never pile
        // reads up behind each other. The index alone moved, the read
        // waits out the pause after the last landing (`cool` asks).
        if held.asked.is_some() {
            return;
        }
        let only_moved = held.held.as_ref().is_some_and(|k| k.only_data_moved(&key));
        if only_moved && held.cool.running() {
            return;
        }
        // A read a refresh asks for is a fresh start: a failure of it is
        // tried once more, whatever failed before.
        if !std::mem::take(&mut held.retrying) {
            held.failed = false;
        }
        held.token += 1;
        held.asked = Some(key.clone());
        let read = NarrowedRead {
            token: held.token,
            path: path.clone(),
            key,
        };
        if !send_narrowed(app, read) {
            held.asked = None;
        }
        return;
    }
    let Some(lib) = &st.views.index_reader else {
        return;
    };
    match read_narrowed(lib, &key) {
        Ok(counts) => {
            held.counts = counts;
            held.held = Some(key);
        }
        Err(e) => tracing::debug!("index: narrowed counts: {e}; keeping the last answer"),
    }
}

/// The pause after a landing started: at its end the counts are asked
/// for again where the index moved meanwhile, or the read failed.
fn cool_down(held: &Narrowed, app: &App) {
    let weak = app.as_weak();
    held.cool
        .start(slint::TimerMode::SingleShot, NARROWED_COOL, move || {
            pause_ended(weak.clone());
        });
}

/// The pause's end: the counts asked for as it says. With the state
/// borrowed (a dialog's event loop inside a callback that holds it) it
/// is tried again shortly, so a pass's last word still gets its read.
fn pause_ended(weak: slint::Weak<App>) {
    let (Some(app), Some(state)) = (weak.upgrade(), crate::STATE.with(|s| s.borrow().clone()))
    else {
        return;
    };
    let Ok(st) = state.try_borrow() else {
        slint::Timer::single_shot(Duration::from_millis(100), move || pause_ended(weak));
        return;
    };
    if crate::panel::filter_columns::shown(&app) {
        {
            let mut held = st.views.narrowed.borrow_mut();
            held.retrying = held.failed;
        }
        want_narrowed(&st, Some(&app));
        st.views.narrowed.borrow_mut().retrying = false;
    }
}

fn read_narrowed(
    lib: &Library,
    key: &NarrowedKey,
) -> greycard_library::Result<Vec<(Facet, Vec<FacetCount>)>> {
    (key.asked.iter())
        .map(|(f, asked)| Ok((*f, lib.facet_counts(*f, Some(&key.within), asked)?)))
        .collect()
}

/// A read of the narrowed counts off the window's thread.
pub(crate) struct NarrowedRead {
    token: u64,
    path: PathBuf,
    key: NarrowedKey,
}

/// A read done: the counts, or why not.
pub(crate) struct NarrowedLanded {
    token: u64,
    key: NarrowedKey,
    counts: Result<Vec<(Facet, Vec<FacetCount>)>, String>,
    seconds: f64,
}

impl NarrowedRead {
    fn run(self) -> NarrowedLanded {
        let started = Instant::now();
        let counts = Library::open_read_only(&self.path)
            .and_then(|lib| read_narrowed(&lib, &self.key))
            .map_err(|e| e.to_string());
        NarrowedLanded {
            token: self.token,
            key: self.key,
            counts,
            seconds: started.elapsed().as_secs_f64(),
        }
    }
}

/// A read sent off the window's thread, landed on it when done. False
/// when no thread could be had.
#[cfg(not(test))]
fn send_narrowed(app: &App, read: NarrowedRead) -> bool {
    let app_weak = app.as_weak();
    let spawned = std::thread::Builder::new()
        .name("greycard narrowed counts".into())
        .spawn(move || {
            let landed = read.run();
            let _ = slint::invoke_from_event_loop(move || {
                let (Some(app), Some(state)) = (
                    app_weak.upgrade(),
                    crate::STATE.with(|s| s.borrow().clone()),
                ) else {
                    return;
                };
                land_narrowed(&state.borrow(), &app, landed);
            });
        });
    match spawned {
        Ok(_) => true,
        Err(e) => {
            tracing::warn!("index: no thread to read the narrowed counts on: {e}");
            false
        }
    }
}

#[cfg(test)]
thread_local! {
    static NARROWED_SENT: std::cell::RefCell<Vec<NarrowedRead>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// In a test a read is queued, and the test runs and lands it: there
/// is no event loop to land it on.
#[cfg(test)]
fn send_narrowed(_app: &App, read: NarrowedRead) -> bool {
    NARROWED_SENT.with(|s| s.borrow_mut().push(read));
    true
}

/// A read landed on the window's thread: kept, and the columns it
/// counts shown again; asked again if the filter has moved on while it
/// was out, or, once [`NARROWED_COOL`] has passed, the index. A read
/// for another folder or view than the one listed now is dropped, and
/// one that failed leaves the counts held and is tried once more.
fn land_narrowed(st: &State, app: &App, landed: NarrowedLanded) {
    {
        let mut held = st.views.narrowed.borrow_mut();
        if landed.token != held.token {
            return;
        }
        held.asked = None;
        if landed.key.scope == held.scope {
            match landed.counts {
                Ok(counts) => {
                    tracing::debug!(
                        "index: narrowed counts over {} rows in {:.1} ms off the window's thread",
                        landed.key.within.len(),
                        landed.seconds * 1e3
                    );
                    held.counts = counts;
                    held.held = Some(landed.key);
                    held.failed = false;
                    cool_down(&held, app);
                }
                Err(e) => {
                    // Said once a run of failures: a refresh at every key
                    // typed would say it again each time.
                    if !std::mem::replace(&mut held.failed, true) {
                        tracing::warn!("index: narrowed counts: {e}; keeping the last answer");
                        cool_down(&held, app);
                    } else {
                        tracing::debug!("index: narrowed counts: {e}; keeping the last answer");
                    }
                    return;
                }
            }
        }
    }
    crate::panel::filter_columns::show_narrowed(st, app);
    if crate::panel::filter_columns::shown(app) {
        want_narrowed(st, Some(app));
    }
}

/// A test's turn at the reads sent off the window's thread: each run
/// and landed, in the order sent; how many.
#[cfg(test)]
pub(crate) fn land_narrowed_sent(state: &Rc<Shared>, app: &App) -> usize {
    let reads: Vec<NarrowedRead> = NARROWED_SENT.with(|s| s.borrow_mut().drain(..).collect());
    let n = reads.len();
    for read in reads {
        land_narrowed(&state.borrow(), app, read.run());
    }
    n
}

/// A test's narrowed counts brought up to the filter and the index as
/// they stand: the pause after the last landing let go, as its end
/// would, and the reads asked for landed until none is asked again.
#[cfg(test)]
pub(crate) fn land_narrowed_now(state: &Rc<Shared>, app: &App) {
    state.borrow().views.narrowed.borrow().cool.stop();
    want_narrowed(&state.borrow(), Some(app));
    while land_narrowed_sent(state, app) > 0 {}
}

/// How many reads a test has waiting off the window's thread.
#[cfg(test)]
pub(crate) fn narrowed_sent() -> usize {
    NARROWED_SENT.with(|s| s.borrow().len())
}

/// Every facet's chips, in [`Facet::ALL`]'s order: each value among
/// the frames the filter's other tests leave, with its count — the
/// rule the meta rows keep (`filter::Counts`). ISO and the focal
/// length have no chips: their Metadata columns list the narrowed
/// values ([`narrowed_values`]), and they are not counted here. The
/// other EXIF facets are the narrowed counts as held, read off the
/// window's thread ([`want_narrowed`]), so a folder's are none until
/// its first read lands and are the last filter's while a newer read
/// is out. The keyword and the kind are counted in hand, with or
/// without an index.
pub(crate) fn facet_counts(st: &State) -> Vec<(Facet, Vec<FacetCount>)> {
    let typed = st.views.filter.typed();
    // A closed stack is its top: the frames behind it are not counted.
    let behind = crate::stacks::behind(st);
    let mut rows: Vec<(Facet, Vec<FacetCount>)> = Facet::ALL
        .into_iter()
        .filter(|f| filter::in_hand(*f))
        .map(|f| (f, counts_in_hand(st, &typed, f, behind.as_deref())))
        .collect();
    rows.extend(index_counts(st));
    // Back in the bar's order.
    rows.sort_by_key(|(f, _)| filter::facet_slot(*f));
    rows
}

/// The chips' counts of the facets the index counts, from the narrowed
/// counts held; none with no index rows for the folder.
fn index_counts(st: &State) -> Vec<(Facet, Vec<FacetCount>)> {
    if st.views.index_reader.is_none() || st.views.index_ids.len() != st.files.len() {
        return Vec::new();
    }
    (NARROWED.into_iter())
        .filter(|f| filter::ranged(*f).is_none())
        .map(|f| (f, spelled_as_picked(st, f, narrowed_values(st, f))))
        .collect()
}

/// A camera's or a lens's counts, a value the filter holds under another
/// spelling (picked over other frames, or saved by an earlier build)
/// given by that one, so its chip is on and a press takes it off.
fn spelled_as_picked(st: &State, facet: Facet, mut counts: Vec<FacetCount>) -> Vec<FacetCount> {
    if !matches!(facet, Facet::Camera | Facet::Lens) {
        return counts;
    }
    let (on, out) = (
        st.views.filter.chosen(facet),
        st.views.filter.held_out(facet),
    );
    for picked in on.iter().chain(out) {
        if let Some(c) = counts.iter_mut().find(|c| facet.same(&c.value, picked))
            && !on.contains(&c.value)
            && !out.contains(&c.value)
        {
            c.value = picked.clone();
        }
    }
    counts
}

/// A facet's chips as the bar shows them: at most [`CHIPS_A_FACET`]
/// of the values neither on nor held out (`out`) — every value held
/// more often than the twelfth most held, then as many of those tied
/// with it as there is room for, in the facet's order — and every
/// value on or held out, whatever its count, a value no frame holds
/// any more among them at zero, since pressing the chip is how the
/// filter is undone. `label_of` names such a value. The chips stand
/// in the facet's own order.
pub(crate) fn chips_of(
    facet: Facet,
    counts: &[FacetCount],
    on: &[String],
    out: &[String],
    label_of: &dyn Fn(&str) -> String,
) -> Vec<FacetChip> {
    let held = |v: &String| on.contains(v) || out.contains(v);
    let off: Vec<&FacetCount> = counts.iter().filter(|c| !held(&c.value)).collect();
    let keep: HashSet<&str> = if off.len() > CHIPS_A_FACET {
        let mut by_count: Vec<usize> = off.iter().map(|c| c.count).collect();
        by_count.sort_unstable_by(|a, b| b.cmp(a));
        let cut = by_count[CHIPS_A_FACET - 1];
        let mut keep: HashSet<&str> = off
            .iter()
            .filter(|c| c.count > cut)
            .map(|c| c.value.as_str())
            .collect();
        for c in off.iter().filter(|c| c.count == cut) {
            if keep.len() >= CHIPS_A_FACET {
                break;
            }
            keep.insert(&c.value);
        }
        keep
    } else {
        off.iter().map(|c| c.value.as_str()).collect()
    };
    let mut chips: Vec<FacetChip> = counts
        .iter()
        .filter(|c| held(&c.value) || keep.contains(c.value.as_str()))
        .map(|c| FacetChip {
            text: filter::facet_chip_text(facet, &c.label).into(),
            key: c.value.clone().into(),
            count: c.count as i32,
            on: on.contains(&c.value),
            out: out.contains(&c.value),
            ..Default::default()
        })
        .collect();
    for value in on.iter().chain(out) {
        // A second spelling of a camera or a lens is on the first's chip.
        if !counts.iter().any(|c| facet.same(&c.value, value))
            && !chips.iter().any(|c| facet.same(&c.key, value))
        {
            chips.push(FacetChip {
                text: filter::facet_chip_text(facet, &label_of(value)).into(),
                key: value.clone().into(),
                count: 0,
                on: on.contains(value),
                out: out.contains(value),
                ..Default::default()
            });
        }
    }
    chips
}

/// The rows the bar shows: a facet with nothing to offer and nothing
/// on is left out, and a kind with one chip and it off is shown
/// disabled: every frame in an all-raw folder is a raw, and a row that
/// says so asks nothing a press could narrow, but says what the folder
/// holds.
pub(crate) fn facet_rows(st: &State) -> Vec<FacetRow> {
    let started = Instant::now();
    let counts = facet_counts(st);
    if st.views.index_reader.is_some() {
        tracing::debug!(
            "index: {} facets counted over {} frames in {:.1} ms",
            Facet::ALL.len(),
            st.files.len(),
            started.elapsed().as_secs_f64() * 1e3
        );
    }
    chip_rows(st, counts)
}

/// The rows of the facets the index counts, as [`facet_rows`] makes
/// them, from the narrowed counts held: for the columns shown again
/// when a read lands, without counting the keyword and the kind again.
pub(crate) fn narrowed_rows(st: &State) -> Vec<FacetRow> {
    chip_rows(st, index_counts(st))
}

/// Whether the Metadata columns are waiting on the folder's first
/// narrowed counts: a read is out and none are held for this list. The
/// note under the tabs says nothing of the EXIF while they are.
pub(crate) fn narrowed_waiting(st: &State) -> bool {
    let held = st.views.narrowed.borrow();
    held.asked.is_some() && held.held.as_ref().is_none_or(|k| k.scope != held.scope)
}

/// Whether the narrowed counts held were read for the list open: until
/// they are, nothing is known of its EXIF, and the note does not say
/// there is none. With no column of theirs shown they are not asked for.
pub(crate) fn narrowed_known(st: &State) -> bool {
    let held = st.views.narrowed.borrow();
    held.held.as_ref().is_some_and(|k| k.scope == held.scope)
}

/// [`facet_rows`] from the counts in hand.
fn chip_rows(st: &State, counts: Vec<(Facet, Vec<FacetCount>)>) -> Vec<FacetRow> {
    // A keyword on that no frame the others leave holds is named as
    // some sidecar in the folder spells it, not folded.
    let label_of = |value: &str| -> String {
        st.sidecars
            .iter()
            .flat_map(|s| s.meta.keywords.iter())
            .find(|k| k.to_lowercase() == value)
            .cloned()
            .unwrap_or_else(|| value.to_string())
    };
    counts
        .into_iter()
        .filter_map(|(facet, counts)| {
            let on = st.views.filter.chosen(facet);
            let out = st.views.filter.held_out(facet);
            let chips = if facet == Facet::Keyword {
                chips_of(facet, &counts, on, out, &label_of)
            } else {
                chips_of(facet, &counts, on, out, &|v| v.to_string())
            };
            let inert = matches!(facet, Facet::Kind | Facet::Gps)
                && chips.len() == 1
                && !chips[0].on
                && !chips[0].out;
            (!chips.is_empty()).then(|| FacetRow {
                name: crate::i18n::text(filter::facet_caption(facet)).into(),
                code: filter::facet_slot(facet) as i32,
                chips: ModelRc::new(VecModel::from(chips)),
                tree: false,
                inert,
            })
        })
        .collect()
}

/// What the facets' row says before its chips: the index's error, its
/// progress or its opening, whatever rows there are — a mixed folder
/// has its kind's row before the index has a row of its own — and,
/// with no rows at all and the EXIF's counts read ([`narrowed_known`]),
/// that the files have no EXIF to count.
pub(crate) fn facet_note(st: &State, rows: bool) -> String {
    if let Some(e) = st
        .views
        .index_error
        .as_ref()
        .or(st.views.index_failed.as_ref())
    {
        // READER_UNAVAILABLE is kept in English, to be compared; any
        // other error is in the window's words already.
        return if e == READER_UNAVAILABLE {
            crate::i18n::text(e)
        } else {
            e.clone()
        };
    }
    match (&st.views.index_reader, st.views.index_progress) {
        (_, Some((done, total))) => {
            tr!(
                "Indexing the folder: {done} of {total}",
                done = done,
                total = total
            )
        }
        (Some(_), None) if rows || !narrowed_known(st) => String::new(),
        (Some(_), None) => tr!("No camera, lens, or date in these files' EXIF"),
        (None, None) if st.views.index.is_some() => tr!("Opening the library index"),
        (None, None) => String::new(),
    }
}

/// What the index is asked for the values a `--filter` facet names: for a
/// camera or a lens the term itself, which any of its spellings answers;
/// for another facet nothing, its values matched by their text.
fn spelled_like(want: &filter::Wanted) -> greycard_library::Filter {
    use greycard_library::filter::{Term, TextField, TextOp};
    let field = match want.facet {
        Facet::Camera => TextField::Camera,
        Facet::Lens => TextField::Lens,
        _ => return greycard_library::Filter::default(),
    };
    greycard_library::Filter {
        terms: vec![Term::Text {
            field,
            op: if want.exact {
                TextOp::Equals
            } else {
                TextOp::Contains
            },
            value: want.value.to_lowercase(),
        }],
    }
}

/// The facets `--filter` named, chosen once the index has rows to
/// choose them from, among the values the open frames hold: with
/// `:` a text facet's value by what it contains, with `=` by what it
/// is, case aside; a number's by what it equals either way. True
/// when something was chosen.
pub(crate) fn choose_wanted(st: &mut State) -> bool {
    let wanted = std::mem::take(&mut st.launch.facets_wanted);
    let ids: Vec<i64> = st.views.index_ids.iter().flatten().copied().collect();
    let mut chose = false;
    for want in wanted {
        let counts = if filter::in_hand(want.facet) {
            counts_in_hand(st, &filter::Typed::default(), want.facet, None)
        } else {
            let Some(lib) = &st.views.index_reader else {
                continue;
            };
            match lib.facet_counts(want.facet, Some(&ids), &spelled_like(&want)) {
                Ok(c) => c,
                Err(e) => {
                    tracing::warn!("index: {e}");
                    continue;
                }
            }
        };
        // ISO and the focal length never come here: `filter::from_cli`
        // leaves their terms for the text.
        let needle = want.value.to_lowercase();
        let hits: Vec<String> = counts
            .into_iter()
            .filter(|c| {
                if matches!(want.facet, Facet::Camera | Facet::Lens) {
                    true
                } else if want.exact {
                    c.value.to_lowercase() == needle
                } else {
                    c.value.to_lowercase().contains(&needle)
                }
            })
            .map(|c| c.value)
            .collect();
        if hits.is_empty() {
            tracing::warn!(
                "--filter {}{}{}: no frame here holds it",
                want.facet.field(),
                if want.exact { "=" } else { ":" },
                want.value
            );
        }
        for value in hits {
            if !st.views.filter.chosen(want.facet).contains(&value) {
                st.views.filter.toggle_facet(want.facet, &value);
                chose = true;
            }
        }
    }
    chose
}

/// What the indexer said, on the UI thread.
pub(crate) fn told(app: &App, told: Told) {
    let Some(state) = crate::STATE.with(|s| s.borrow().clone()) else {
        return;
    };
    // How far a walk has got writes no row, so nothing below is stale.
    if let Told::RootProgress { root, done, total } = told {
        crate::jobs::index_root_progress(&mut state.borrow_mut(), app, &root, done, total);
        return;
    }
    // A reader that would not open is tried again at every word.
    open_reader(&mut state.borrow_mut(), app);
    // Any word may have changed the rows the narrowed counts are of.
    state.borrow().views.narrowed.borrow_mut().stale();
    // A pass may have brought words in from files the window never
    // wrote (an XMP, a catalog, another copy): the Keywords field's
    // words are read again the next time it is used. A save's row is
    // not such a pass; the words the window puts on it are its own.
    if matches!(
        told,
        Told::Opened(_) | Told::Indexed { .. } | Told::Background { .. }
    ) {
        crate::panel::words::forget_vocabulary(&mut state.borrow_mut());
    }
    match told {
        Told::Opened(path) => {
            tracing::info!("library index {}", path.display());
            let mut st = state.borrow_mut();
            st.views.index_path = Some(path);
            open_reader(&mut st, app);
            crate::roots::recount(&mut st, app);
            crate::panel::collections::members_changed(&mut st, app);
            // The launch's folder, when it lies under a root, has its
            // root's tree once the index can be read.
            crate::tree::want(&mut st, app);
            crate::roots::show(&st, app);
            let wanted = st.views.library.wanted.take();
            // The index is open: the last folder kept for its failing is
            // not wanted any more, unless the folder restored has nothing
            // in it (`roots::land`).
            if st.launch.restored.is_none() {
                st.launch.last_folder = None;
            }
            drop(st);
            reread(&state, app, false);
            if let (Some(view), Some(worker)) = (wanted, crate::WORKER.with(|w| w.borrow().clone()))
            {
                crate::roots::open_view(&state, app, &worker, view);
                // The window's own reader would not open, and the view
                // waits on it: the folder restored gives way to the last
                // one, as with no index.
                let last = {
                    let mut st = state.borrow_mut();
                    let waits = st.launch.restored.is_some() && st.views.library.wanted.is_some();
                    waits
                        .then(|| {
                            st.launch.restored = None;
                            st.launch.last_folder.take()
                        })
                        .flatten()
                };
                if let Some(dir) = last {
                    tracing::info!("opening the last folder {} instead", dir.display());
                    crate::panel::browser::open_folder(&state, app, &worker, &dir);
                }
            }
        }
        Told::Background {
            path,
            launch,
            report,
            seconds,
            error,
        } => {
            let what = if launch { "root" } else { "change" };
            crate::jobs::index_root_done(&mut state.borrow_mut(), app, &path, error.as_deref());
            // A root's own walk failing is said by the indexer; a folder gone
            // before its change's pass is the usual case.
            match &error {
                Some(e) => tracing::debug!("index: {what} {}: {e}", path.display()),
                None => tracing::info!(
                    "indexed {what} {} in {seconds:.3} s: {} added, {} moved, {} changed, \
                     {} meta refreshed, {} unchanged ({} styles read), {} missing",
                    path.display(),
                    report.added,
                    report.moved,
                    report.changed,
                    report.meta_refreshed,
                    report.unchanged,
                    report.styled,
                    report.missing,
                ),
            }
            // A file another tool rewrote in place heals the collections
            // that hold it, in the same pass that found it; the marks
            // follow the rows the pass wrote.
            crate::panel::collections::healed(&state, app, &report.rehashed);
            crate::panel::collections::report_landed(&mut state.borrow_mut(), app, &report);
            crate::panel::stacks::healed(&state, app, crate::stacks::Found::of(&report));
            crate::panel::carried::landed(&state, app, &report.sets);
            crate::panel::carried::leftovers(&state, &report.sets_stale);
            // What the window knew of the folders under the pass is
            // looked at again by the next read.
            crate::roots::folders_passed(&mut state.borrow_mut(), &path);
            // A root the pass has just read answers, whether or not the
            // pass found anything new to read the list again for.
            // One whose every folder came back unreadable has not.
            if error.is_none() && report.unreadable.is_empty() {
                back_online(&state, app, &path);
            }
            // A pass's last word counts the roots whatever its report says,
            // off this thread: a pass that failed partway, or one taken up
            // again that found its earlier batches' rows unchanged, wrote
            // rows its report does not name. One that names some is counted
            // by `background_done`.
            if !crate::roots::placed(&report) {
                crate::roots::recount(&mut state.borrow_mut(), app);
            }
            // A merge reads the rows and the facets again with the
            // list; only without one are they read here.
            if !crate::roots::background_done(&state, app, &path, &report, launch, error.is_some())
            {
                reread(&state, app, false);
            }
            // A pass over an archive is its answer: its queued moves run.
            if error.is_none() {
                let mut st = state.borrow_mut();
                if let Some(archive) = st
                    .views
                    .library
                    .roots
                    .archive_of(&path)
                    .map(Path::to_path_buf)
                {
                    crate::panel::archive::rejects::heard_from(&mut st, app, &archive, true);
                    crate::sync::heard_from(&mut st, app, &archive, true);
                }
            }
        }
        // Taken above.
        Told::RootProgress { .. } => {}
        Told::Scored(folders) => {
            // Read as a pass that refreshed rows there: a list under one
            // of them read again (a sort by focus), else the rows.
            let some = Report {
                meta_refreshed: 1,
                ..Report::default()
            };
            let merged = folders
                .iter()
                .any(|f| crate::roots::background_done(&state, app, f, &some, false, false));
            if !merged {
                reread(&state, app, false);
            }
        }
        Told::BackgroundProgress {
            path,
            placed,
            refreshed,
        } => {
            // Rows written since the last word, read as a pass that
            // wrote them: placed ones as added, which build the root's
            // tree again and count it; the rest as refreshed, which only
            // read the list again. The first cut read every word as an
            // add, and a pass refreshing sidecars over a large root built
            // its tree every 2 s for minutes.
            let some = Report {
                added: placed,
                meta_refreshed: refreshed,
                ..Report::default()
            };
            if !crate::roots::background_done(&state, app, &path, &some, false, false) {
                reread(&state, app, false);
            }
        }
        Told::Skipped {
            path,
            root,
            launch,
            generation,
            first,
            slow,
        } => {
            // Behind a pass that is reading: the root answers, and the
            // filter's line says nothing of it, as the status line does not.
            if !slow {
                crate::panel::archive::rejects::heard_from(
                    &mut state.borrow_mut(),
                    app,
                    &root,
                    false,
                );
                crate::sync::heard_from(&mut state.borrow_mut(), app, &root, false);
            }
            let words = skipped_words(&state.borrow().views.library.roots, &root);
            if first {
                app.set_status(words.clone().into());
            }
            match generation {
                // The window's own folder: its pass is over, said in the
                // filter's line, and the rows the window has are kept.
                Some(generation) => {
                    let mut st = state.borrow_mut();
                    if generation != st.views.index_generation {
                        return;
                    }
                    crate::jobs::index_folder_dropped(&mut st);
                    st.views.index_progress = None;
                    st.launch.awaiting_index = false;
                    st.views.index_error = (!slow).then_some(words);
                    crate::panel::cull::show_filter(&st, app);
                }
                // A pass in the background: as one that found nothing,
                // so a launch pass skipped still counts as done and a
                // capture waiting on the roots is let go. Nothing in the
                // index moved, so its rows and facets are not read again
                // (a dead share is skipped at every tick). A pass skipped
                // behind one set aside that is reading (`slow`) leaves
                // that one's row up ([`Told::AsideRow`]), but not its own:
                // the pass reading may have no row to end it by.
                None => {
                    crate::jobs::index_root_dropped(&mut state.borrow_mut(), app, &path, slow);
                    crate::roots::background_done(
                        &state,
                        app,
                        &path,
                        &Report::default(),
                        launch,
                        false,
                    );
                }
            }
        }
        Told::Back(root) => {
            let mut st = state.borrow_mut();
            if !st.window.batch && st.views.library.roots.list().contains(&root) {
                crate::roots::watch_again(&mut st, app);
            }
        }
        Told::AsideRow { root, reading } => {
            let mut st = state.borrow_mut();
            if !reading {
                crate::jobs::index_root_dropped(&mut st, app, &root, false);
            } else if st.views.library.roots.list().contains(&root) {
                crate::jobs::index_root_beside(&mut st, app, &root);
            }
        }
        Told::Answers(root) => {
            let words = skipped_words(&state.borrow().views.library.roots, &root);
            if app.get_status() == words.as_str() {
                app.set_status("".into());
            }
            // The filter's line too, so the two agree.
            let mut st = state.borrow_mut();
            if st.views.index_error.as_ref() == Some(&words) {
                st.views.index_error = None;
                crate::panel::cull::show_filter(&st, app);
            }
        }
        Told::Failed { message, notice } => {
            tracing::warn!("no library index: {message}");
            let mut st = state.borrow_mut();
            st.views.index = None;
            crate::jobs::index_all_dropped(&mut st, app);
            // The view of the roots asked for will not come, and a
            // folder opened meanwhile is recorded as any other. A
            // capture waiting on it ends.
            let wanted = st.views.library.wanted.take();
            st.views.library.awaiting = false;
            // A launch that was to open its start folder's view opens
            // the last folder instead, as it would with no root.
            let last = st.launch.last_folder.take();
            st.launch.restored = None;
            let last = last.filter(|_| wanted.is_some() && st.files.is_empty());
            st.views.index_progress = None;
            // Said for the session: a folder opened clears the row's
            // error, and no pass will come to say this again.
            st.views.index_error = None;
            st.views.index_failed = Some(notice);
            st.launch.awaiting_index = false;
            crate::panel::cull::show_filter(&st, app);
            app.window().request_redraw();
            drop(st);
            if let (Some(dir), Some(worker)) = (last, crate::WORKER.with(|w| w.borrow().clone())) {
                tracing::info!("opening the last folder {} instead", dir.display());
                crate::panel::browser::open_folder(&state, app, &worker, &dir);
            }
        }
        Told::Progress {
            generation,
            done,
            total,
        } => {
            if generation != state.borrow().views.index_generation {
                return;
            }
            crate::jobs::index_folder_progress(&mut state.borrow_mut(), app, done, total);
            state.borrow_mut().views.index_progress = Some((done, total));
            reread(&state, app, false);
        }
        Told::Indexed {
            generation,
            report,
            seconds,
            error,
        } => {
            // Healed whichever folder the pass was over: the file it
            // found rewritten is rewritten whether or not the window
            // is still there.
            crate::panel::collections::healed(&state, app, &report.rehashed);
            crate::panel::time_shift::forget_changed(
                &mut state.borrow_mut(),
                app,
                &report.changed_files,
            );
            crate::panel::collections::report_landed(&mut state.borrow_mut(), app, &report);
            crate::panel::stacks::healed(&state, app, crate::stacks::Found::of(&report));
            crate::panel::carried::landed(&state, app, &report.sets);
            crate::panel::carried::leftovers(&state, &report.sets_stale);
            if generation != state.borrow().views.index_generation {
                return;
            }
            crate::jobs::index_folder_done(&mut state.borrow_mut(), app, error.as_deref());
            tracing::info!(
                "indexed the folder in {seconds:.2} s: {} added, {} moved, {} changed, \
                 {} meta refreshed, {} unchanged ({} styles read), {} missing{}",
                report.added,
                report.moved,
                report.changed,
                report.meta_refreshed,
                report.unchanged,
                report.styled,
                report.missing,
                if report.errors.is_empty() {
                    String::new()
                } else {
                    format!(", {} unreadable", report.errors.len())
                }
            );
            for (path, e) in &report.errors {
                tracing::debug!("index: {}: {e}", path.display());
            }
            let mut st = state.borrow_mut();
            if let Some(e) = error {
                st.views.index_tries += 1;
                if st.views.index_tries <= RETRIES {
                    // Busy, most likely: said, and asked again in a
                    // moment. A capture waiting on the chips waits on.
                    st.views.index_error =
                        Some(tr!("Library index busy; trying again ({e})", e = e));
                    st.views.index_progress = None;
                    let app_weak = app.as_weak();
                    slint::Timer::single_shot(RETRY_AFTER, move || {
                        let Some(app) = app_weak.upgrade() else {
                            return;
                        };
                        let Some(state) = crate::STATE.with(|s| s.borrow().clone()) else {
                            return;
                        };
                        let mut st = state.borrow_mut();
                        if st.views.index_generation == generation {
                            index_open_folder(&mut st, None);
                            crate::panel::cull::show_filter(&st, &app);
                        }
                    });
                    crate::panel::cull::show_filter(&st, app);
                    return;
                }
                tracing::warn!("index: giving up on the folder after {RETRIES} tries: {e}");
                st.views.index_error = Some(tr!("Library index unavailable: {e}", e = e));
            } else {
                st.views.index_tries = 0;
                st.views.index_error = None;
            }
            st.views.index_progress = None;
            let moved = refresh_ids(&mut st);
            let chose = !st.launch.facets_wanted.is_empty() && choose_wanted(&mut st);
            st.launch.awaiting_index = false;
            // A folder sorted by what only its rows say (its capture
            // times, its ratings) and read before the index had them is
            // read again in that order once the pass has written them.
            let resort = st.views.view == crate::roots::View::Folder
                && st.views.sort.choice(&st.views.view).order().map(|o| o.by)
                    != Some(greycard_library::SortBy::Name)
                && report.added + report.changed + report.meta_refreshed > 0;
            drop(st);
            reread(&state, app, chose || moved);
            if resort && let Some(worker) = crate::WORKER.with(|w| w.borrow().clone()) {
                crate::roots::refresh_view(&state, app, &worker);
            }
            app.window().request_redraw();
        }
        Told::FilesIndexed(rehashed, placed_in) => {
            // A file new to the index (an Edit in's TIFF, a merge) moves
            // its root's count and may add a folder to its tree.
            if !placed_in.is_empty() {
                let mut st = state.borrow_mut();
                crate::roots::recount(&mut st, app);
                for folder in &placed_in {
                    crate::tree::passed(&mut st, folder);
                }
                crate::tree::want(&mut st, app);
                crate::roots::show(&st, app);
            }
            // A save's row moves no member unless the file under it was
            // rewritten: only then are the marks asked again.
            if !rehashed.is_empty() {
                let changed: Vec<PathBuf> = rehashed.iter().map(|r| r.path.clone()).collect();
                crate::panel::time_shift::forget_changed(&mut state.borrow_mut(), app, &changed);
                crate::panel::collections::healed(&state, app, &rehashed);
                crate::panel::collections::members_changed(&mut state.borrow_mut(), app);
                crate::panel::stacks::healed(
                    &state,
                    app,
                    crate::stacks::Found {
                        moved: &[],
                        folders: &[],
                        rehashed: &rehashed,
                    },
                );
            }
            reread(&state, app, false);
            // A file another editor wrote for Edit in, listed now its
            // row is in.
            crate::panel::edit_in::indexed(&state, app);
            crate::panel::merge::indexed(&state, app);
            // A shift's rows written: a list by capture time is read
            // again in the new order.
            if let Some(worker) = crate::WORKER.with(|w| w.borrow().clone()) {
                crate::panel::time_shift::indexed(&state, app, &worker);
            }
        }
        Told::Moved(folders) | Told::NotWritten(folders) => {
            let mut st = state.borrow_mut();
            // A move from one root to another moves both counts.
            crate::roots::recount(&mut st, app);
            for folder in &folders {
                crate::tree::passed(&mut st, folder);
            }
            crate::tree::want(&mut st, app);
            crate::roots::show(&st, app);
        }
        Told::Forgotten(n, folders) => {
            tracing::debug!("index: {n} rows of deleted files forgotten");
            {
                let mut st = state.borrow_mut();
                // Counted here: a pass that moves nothing no longer
                // counts the roots again after.
                crate::roots::recount(&mut st, app);
                for folder in &folders {
                    crate::tree::passed(&mut st, folder);
                }
                crate::tree::want(&mut st, app);
                crate::roots::show(&st, app);
                // Rows gone outside any pass's report.
                crate::panel::collections::members_changed(&mut st, app);
            }
            reread(&state, app, false);
        }
        Told::ForgotMissing(gone) => {
            // No root's count or tree moves: a missing row is in neither.
            // A list that asks for the missing (`missing:yes`) does.
            let any = gone.as_ref().is_some_and(|g| !g.is_empty());
            crate::panel::missing::forgotten(&state, app, gone);
            if any {
                crate::panel::collections::members_changed(&mut state.borrow_mut(), app);
                reread(&state, app, false);
            }
        }
    }
}

/// The roots a pass over `path` read, taken out of those offline: the
/// tiles undimmed and their pictures asked for again, as a read that
/// finds them answering does. The first cut cleared them only through a
/// read of the list, which a pass that found nothing new never asks for.
fn back_online(state: &Rc<Shared>, app: &App, path: &Path) {
    let mut st = state.borrow_mut();
    let back: Vec<PathBuf> = st
        .views
        .library
        .offline
        .iter()
        .filter(|r| path.starts_with(r))
        .cloned()
        .collect();
    if back.is_empty() {
        return;
    }
    roots_online(&mut st, app, &back);
    // Walked just now: watched or on the timer as what it is on now.
    crate::roots::came_back(&mut st, app, &back, false);
}

/// The roots `back` taken out of those offline, the window following:
/// tiles, pictures, the frame on screen, and the roots' rows. Watching and
/// walking them is the caller's.
pub(crate) fn roots_online(st: &mut State, app: &App, back: &[PathBuf]) {
    let was = st.views.library.offline.clone();
    for root in back {
        st.views.library.offline.remove(root);
        tracing::info!("library: {} answered; online", root.display());
    }
    crate::roots::look_while_offline(st);
    let now = st.views.library.offline.clone();
    if let Some(worker) = crate::WORKER.with(|w| w.borrow().clone()) {
        crate::rows::roots_changed(st, &worker, &was, &now);
    }
    crate::sync::follow_offline(st, app);
    crate::panel::browser::rebuild_browser(st, app);
    crate::roots::show(st, app);
}

/// What the window says of a root whose pass was skipped, or left
/// partway, because it did not answer.
pub(crate) fn skipped_words(roots: &greycard_library::Roots, root: &Path) -> String {
    let name = if roots.list().iter().any(|r| r == root) {
        roots.label(root)
    } else {
        root.display().to_string()
    };
    tr!(
        "{name} is offline; showing its last indexed frames",
        name = name
    )
}

/// The index moved under the window: the rows read again, and the
/// browser's list rebuilt when the filter asks the index something
/// and the answer changed; otherwise only the chips.
pub(crate) fn reread(state: &Rc<Shared>, app: &App, changed: bool) {
    let mut st = state.borrow_mut();
    let moved = refresh_ids(&mut st);
    // A row read again may say a camera's position the kept one did
    // not: an export written over an earlier one.
    crate::panel::position::reindexed(&st);
    let pass = index_pass(&st);
    if changed || moved || pass != st.views.index_passed {
        // The list is made from this answer, not asked again.
        st.views.index_passed = pass;
        st.views.index_pass_ready = true;
        drop(st);
        crate::panel::cull::refilter(state, app, changed);
    } else {
        crate::panel::cull::show_filter(&st, app);
        drop(st);
    }
    // The frame under the loupe may be one this answer reached.
    crate::panel::cull::show_shot(&state.borrow(), app);
    crate::panel::cull::show_style(&state.borrow(), app);
    crate::panel::time_shift::show_shot_time(&mut state.borrow_mut(), app);
    crate::panel::position::show(&state.borrow(), app);
}

#[cfg(test)]
mod busy_tests {
    use super::*;

    /// An ask in the channel is busy before the thread takes it, and a
    /// pass set aside on a root counts until that root is offline.
    #[test]
    fn busy_counts_an_ask_owed_and_a_pass_aside_on_a_root_not_offline() {
        let (tx, rx) = mpsc::channel();
        let busy = Busy::default();
        busy.working.store(false, Ordering::SeqCst);
        let none = HashSet::new();
        assert!(!busy.any(&none, &[]));
        assert!(send(&tx, &busy, Ask::KeysStale));
        assert!(busy.any(&none, &[]), "owed while in the channel");
        let _ = rx.recv().unwrap();
        busy.owed.fetch_sub(1, Ordering::SeqCst);
        assert!(!busy.any(&none, &[]));
        let root = PathBuf::from("/photos/nas");
        busy.aside.lock().unwrap().push(root.clone());
        assert!(
            busy.any(&none, &[]),
            "a pass set aside on a root not known offline"
        );
        assert!(!busy.any(&HashSet::from([root]), &[]));
        // A network mount below a live root: never offline, kept by far.
        assert!(!busy.any(&none, &[PathBuf::from("/photos")]));
    }
}

mod writes;

#[cfg(test)]
mod tests;
