//! The worker's side of a merge short of the machine's memory: what the
//! editor holds and can make again let go for it, in the order a fill
//! short of shared memory lets it go ([`super::unified`]): the open
//! frame's learned pair, the shelf's oldest, and the models' sessions.
//!
//! A merge runs on a thread of its own and asks through the queue. The
//! worker answers between two jobs, so nothing goes from under a develop
//! in hand. The open frame's base stays: it draws as before.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::Duration;

use super::base::FrameKept;
use super::shelf::Shelf;
use super::{Ai, Queue, Worker};
use crate::merge::give::{Editor, Holder};

/// How long a merge waits for the job in hand to end before it is held
/// to the memory as it is.
const PATIENCE: Duration = Duration::from_secs(30);

/// Let go of past what a merge is short of, so a reading that falls a
/// little before the merge reads again does not refuse it.
const OVER: u64 = 64 << 20;

/// The least let go that must show in what the system says is free
/// before we take it for kept by the allocator: a block the allocator's
/// own trial goes by, or two hundredths of the memory, since a Mac says
/// what is free in hundredths.
fn grain() -> u64 {
    let hundredths = greycard_ai::ram::physical().unwrap_or(0) / 50;
    hundredths.max(greycard_ai::ram::PROBE as u64)
}

/// The bytes the system could give, by the bytes let go so far, which
/// only a test's reading goes by.
type Read = dyn Fn(u64) -> Option<u64> + Send + Sync;

/// What one ask let go of.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Went {
    /// The bytes of the open frame's learned pair.
    pub pair: u64,
    /// The shelf's bases, and the bytes of all that went from it.
    pub bases: usize,
    pub shelf: u64,
    /// Whether the models' sessions went.
    pub sessions: bool,
}

/// One merge's hold on the editor's memory. While it lives, once it has
/// asked, the worker prefetches nothing and the shelf holds no more than
/// it was left.
pub struct MergeMemory {
    queue: Weak<(Mutex<Queue>, Condvar)>,
    read: Arc<Read>,
    /// The bytes let go so far.
    went: AtomicU64,
    /// Whether it asked, and is counted in [`Queue::merges_hold`].
    holds: std::sync::atomic::AtomicBool,
    /// [`OVER`] and [`grain`], or a test's.
    over: u64,
    grain: u64,
    #[cfg(test)]
    pub(super) each: Mutex<Vec<Went>>,
}

/// A merge's ask, waiting for the worker.
pub(super) struct Ask {
    id: u64,
    /// The bytes that are to be available.
    needs: u64,
    read: Arc<Read>,
    /// The bytes let go by the merge's asks before.
    before: u64,
    /// [`grain`].
    grain: u64,
    done: Sender<Went>,
}

impl MergeMemory {
    fn new(queue: Weak<(Mutex<Queue>, Condvar)>, read: Arc<Read>) -> Self {
        Self {
            queue,
            read,
            went: AtomicU64::new(0),
            holds: false.into(),
            over: OVER,
            grain: grain(),
            #[cfg(test)]
            each: Mutex::default(),
        }
    }

    #[cfg(test)]
    pub(super) fn ask_by_test(&self, needs: u64, patience: Duration) -> Option<Went> {
        self.ask(needs, patience)
    }

    /// [`Holder::let_go`], waiting up to `patience` for the worker.
    fn ask(&self, needs: u64, patience: Duration) -> Option<Went> {
        static IDS: AtomicU64 = AtomicU64::new(0);
        let id = IDS.fetch_add(1, Ordering::Relaxed);
        let (done, said) = channel();
        {
            let queue = self.queue.upgrade()?;
            let (lock, cv) = &*queue;
            let mut q = lock.lock().expect("worker queue");
            if q.stopping {
                return None;
            }
            q.merge_asks.push_back(Ask {
                id,
                needs,
                read: self.read.clone(),
                before: self.went.load(Ordering::SeqCst),
                grain: self.grain,
                done,
            });
            if !self.holds.swap(true, Ordering::SeqCst) {
                q.merges_hold += 1;
            }
            cv.notify_one();
        }
        match said.recv_timeout(patience) {
            Ok(went) => Some(went),
            Err(RecvTimeoutError::Disconnected) => None,
            Err(RecvTimeoutError::Timeout) => {
                // Taken back, so nothing goes for it later; one the
                // worker has begun on is waited for.
                let queue = self.queue.upgrade()?;
                let mut q = queue.0.lock().expect("worker queue");
                let waiting = q.merge_asks.len();
                q.merge_asks.retain(|a| a.id != id);
                if q.merge_asks.len() < waiting {
                    tracing::info!(
                        "a merge short of memory: the worker busy for {:.0} s, nothing let go",
                        patience.as_secs_f64()
                    );
                    return None;
                }
                drop(q);
                drop(queue);
                said.recv().ok()
            }
        }
    }
}

impl Holder for MergeMemory {
    fn available(&self) -> Option<u64> {
        (self.read)(self.went.load(Ordering::SeqCst))
    }

    fn let_go(&self, needs: u64) {
        let Some(went) = self.ask(needs.saturating_add(self.over), PATIENCE) else {
            return;
        };
        self.went
            .fetch_add(went.pair.saturating_add(went.shelf), Ordering::SeqCst);
        #[cfg(test)]
        self.each.lock().unwrap().push(went);
    }
}

impl Drop for MergeMemory {
    fn drop(&mut self) {
        if !self.holds.load(Ordering::SeqCst) {
            return;
        }
        if let Some(queue) = self.queue.upgrade() {
            let (lock, cv) = &*queue;
            // Poisoned or not, as a worker's close.
            let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
            q.merges_hold = q.merges_hold.saturating_sub(1);
            cv.notify_one();
        }
    }
}

impl Worker {
    /// What hands each of the window's merges its hold on the editor's
    /// memory ([`crate::merge::Options::editor`]), for the merges' own
    /// thread: one a merge, dropped with it.
    pub fn merge_lender(&self) -> impl Fn() -> Editor + Send + 'static {
        let queue = Arc::downgrade(&self.queue);
        move || {
            Editor(Arc::new(MergeMemory::new(
                queue.clone(),
                Arc::new(|_| greycard_ai::ram::measured_available()),
            )))
        }
    }

    /// A merge's hold whose system answers `read`, by the bytes let go
    /// so far.
    #[cfg(test)]
    pub(super) fn merge_memory_by_test(
        &self,
        read: impl Fn(u64) -> Option<u64> + Send + Sync + 'static,
    ) -> Arc<MergeMemory> {
        self.merge_memory_over_by_test(read, 0)
    }

    /// [`Worker::merge_memory_by_test`], letting go of `over` more than
    /// is asked.
    #[cfg(test)]
    pub(super) fn merge_memory_over_by_test(
        &self,
        read: impl Fn(u64) -> Option<u64> + Send + Sync + 'static,
        over: u64,
    ) -> Arc<MergeMemory> {
        let mut memory = MergeMemory::new(Arc::downgrade(&self.queue), Arc::new(read));
        (memory.over, memory.grain) = (over, 1);
        Arc::new(memory)
    }
}

#[cfg(test)]
impl Ask {
    /// An ask for `needs` bytes with no merge behind it, what is let go
    /// to show by `grain`, and what hears its answer.
    pub(super) fn by_test(
        needs: u64,
        grain: u64,
        read: impl Fn(u64) -> Option<u64> + Send + Sync + 'static,
    ) -> (Self, std::sync::mpsc::Receiver<Went>) {
        let (done, said) = channel();
        let ask = Self {
            id: 0,
            needs,
            read: Arc::new(read),
            before: 0,
            grain,
            done,
        };
        (ask, said)
    }
}

/// What the worker holds for a merge's ask to let go of.
pub(super) struct Held<'a> {
    pub base: Option<&'a mut FrameKept>,
    pub shelf: Option<&'a mut Shelf>,
    /// The open file, whose own base on the shelf stays.
    pub open: Option<&'a Path>,
    /// The worker's models, none while one of them is wanted between
    /// jobs (a round of fills under way).
    pub models: Option<(&'a mut Ai, [&'a mut Option<Ai>; 3])>,
    /// Whether the GPU's memory is the machine's.
    pub shared: bool,
}

/// `ask` answered: what `held` can make again let go, each only while
/// the system, read after each, is short of what the merge needs. Freed
/// here, not on the let-go thread, since what is free is read next. The
/// shelf goes a little at first: where that much ([`grain`]) is not seen
/// to come free (an allocator that keeps it, as a Mac's may), no more of
/// it follows. The shelf is then
/// held to what is left on it.
pub(super) fn answer(ask: Ask, held: Held<'_>) {
    let Held {
        base,
        mut shelf,
        open,
        models,
        shared,
    } = held;
    let mut went = Went::default();
    let short = |went: &Went| {
        greycard_ai::runtime::trim_heap();
        let so_far = ask.before.saturating_add(went.pair + went.shelf);
        (ask.read)(so_far).map_or(0, |free| ask.needs.saturating_sub(free))
    };
    let first = short(&went);
    let mut left = first;
    if left > 0
        && let Some(b) = base
        && b.kept.holds(crate::stages::Keep::Base)
    {
        went.pair = b.kept.pair_bytes();
        if went.pair > 0 {
            drop(b.kept.drop_pair());
            left = short(&went);
        }
    }
    if let Some(shelf) = shelf.as_mut() {
        // Let go and not seen to come free, since what was short was
        // `mark`; and whether any was seen to.
        let (mut mark, mut unseen, mut comes) = (left, 0u64, false);
        while left > 0 {
            let step = if comes { left } else { left.min(ask.grain) };
            let (bases, bytes) = shelf.let_go_oldest(step, open);
            if bytes == 0 {
                break;
            }
            went.bases += bases;
            went.shelf += bytes;
            unseen += bytes;
            left = short(&went);
            if left.saturating_add(unseen / 2) <= mark {
                (mark, unseen, comes) = (left, 0, true);
            } else if !comes && unseen >= ask.grain {
                break;
            }
        }
        shelf.hold_to_what_is_left();
    }
    if left > 0
        && let Some((ai, others)) = models
    {
        let mut others: Vec<&mut Ai> = others.into_iter().filter_map(Option::as_mut).collect();
        went.sessions = ai.give_back_for_merge(&mut others, shared);
        if went.sessions {
            left = short(&went);
        }
    }
    let gib = crate::ai::gib_said;
    tracing::info!(
        "a merge {} GiB short of memory: the open frame's learned pair let go, {} GiB; {} of the \
         shelf's bases, {} GiB with what was beside them; the models' sessions {}; {} GiB short \
         now",
        gib(first),
        gib(went.pair),
        went.bases,
        gib(went.shelf),
        if went.sessions { "let go" } else { "kept" },
        gib(left)
    );
    // The merge may have gone meanwhile: no one is left to hear it.
    let _ = ask.done.send(went);
}
