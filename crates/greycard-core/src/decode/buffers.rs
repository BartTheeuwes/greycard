//! The buffers a raw's length that the readers which walk a library
//! hold: the pieces of a file read into place (`decode::sparse`), its
//! two ends, and the files read whole. rawler reads from one buffer the
//! file's length, so a reader of a few hundred KB of metadata holds a
//! buffer of 100 MB; what it costs depends on how the system's
//! allocator hands one out. A fresh one is pages nobody has touched; a
//! large block the allocator recycles and is asked to zero is every
//! page written. So the buffers are ours, not the allocator's:
//!
//! - **A pool.** A buffer is allocated once, zeroed by the system
//!   (untouched pages), and kept while it is pooled. At rest it is all
//!   zeros. A reader takes one whose capacity fits, writes the pieces
//!   it reads, and on its return exactly the ranges it wrote are zeroed
//!   again: the only pages ever dirty are the ones a read wrote, and
//!   they are zeroed in place, not faulted in afresh. Capacities are
//!   rounded up to [`CLASS`], so a folder of mixed sizes reuses them.
//! - **A gate.** The bytes of buffers alive at once, pooled ones
//!   included, are held to a budget ([`set_physical_memory`]); a
//!   reader past it waits its turn, first come first served. A file
//!   read whole counts its size. One buffer larger than the budget is
//!   let through alone, and so is one that has waited [`LET_THROUGH`]
//!   since it reached the head of the line (a buffer held by a read
//!   that may never come back, a dying disk's, must not stop every
//!   reader behind it; timed from the head, not from arrival, so a
//!   backlog goes through one a [`LET_THROUGH`], not all at once).
//!   A reader that must not wait at all takes its place ahead with
//!   [`reserve`], which never waits: it is there now, or not.
//!   A thread already holding a buffer never waits for another (it
//!   would wait on itself), and nor does one marked [`foreground`], the
//!   frame the user is looking at, nor a rayon worker (the reader it
//!   would wait on may be waiting on the pool). A reader that waits beats the beat
//!   its thread reads under ([`super::beating_reads`]), so its wait is
//!   never taken for a read that stopped answering.
//! - **Aside.** Reads made under [`aside`] (a network mount's, already
//!   held to a few at once and timed by their own limit) never wait and
//!   are not counted against the budget, nor are pieces kept for later
//!   ([`Filled::set_aside`]); the log line counts them apart.
//!
//! The pool lets a buffer go after [`IDLE`] unused, at the next call in
//! or the next [`expire`] a caller's own tick makes, and all of them
//! when a caller says its passes are done ([`release_pooled`]).

use std::collections::HashMap;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

/// What a pooled buffer's capacity is rounded up to.
pub(crate) const CLASS: u64 = 16 << 20;

/// The most the buffers alive at once may hold, whatever the machine.
const MOST: u64 = 2 << 30;

/// The most a buffer or a file read whole is counted as: more than any
/// address space of ours holds. A longer one is refused before it waits
/// at the gate, and the counts cannot run over.
const MOST_HELD: u64 = 1 << 48;

/// How long a pooled buffer is kept unused.
const IDLE: Duration = Duration::from_secs(30);

/// How long the reader at the head of the line waits before it goes
/// through whatever the budget says.
const LET_THROUGH: Duration = Duration::from_secs(10);

/// How often a waiting reader beats its thread's read beat.
const BEAT: Duration = Duration::from_millis(250);

/// The pool and the gate.
pub(crate) struct Buffers {
    budget: AtomicU64,
    /// [`LET_THROUGH`], or a test's.
    let_through: Duration,
    state: Mutex<State>,
    turn: Condvar,
}

#[derive(Default)]
struct State {
    /// Bytes and buffers out with readers, counted against the budget.
    live: u64,
    live_n: usize,
    /// Bytes and buffers out and set aside from the budget ([`aside`],
    /// [`Filled::set_aside`]).
    aside: u64,
    aside_n: usize,
    /// Buffers at rest, all zeros, and when each came back.
    pooled: Vec<(Vec<u8>, Instant)>,
    pooled_bytes: u64,
    /// How many buffers each thread holds.
    holders: HashMap<ThreadId, usize>,
    /// The turns of the readers that wait: the next to give, and the
    /// one let in next.
    next: u64,
    serving: u64,
    since: Since,
}

/// What the log line says of the time since the last one.
#[derive(Default, Clone, Copy)]
struct Since {
    peak: u64,
    peak_n: usize,
    /// Buffers the decoder still held a share of at their return, and
    /// so were let go rather than pooled.
    kept: usize,
    waits: usize,
    longest: Duration,
    /// Readers let through after [`LET_THROUGH`] at the head.
    let_through: usize,
}

thread_local! {
    static FOREGROUND: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static ASIDE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The place [`reserve`] took, given up as this thread's first
    /// buffer is counted.
    static RESERVED: std::cell::RefCell<Option<Permit>> = const { std::cell::RefCell::new(None) };
}

/// `bytes` of the budget taken now, for the buffers this thread takes
/// next, or none when they do not fit the room left, whoever waits in
/// the line: never waits.
/// For a reader that would rather step aside than wait (the loupe's
/// reads ahead), so the thread stays free for a frame on screen. The
/// bytes go to the thread's first buffer; the thread waits for none of
/// its buffers until the guard drops.
pub fn reserve(bytes: u64) -> Option<impl Drop> {
    reserve_in(global(), bytes)
}

fn reserve_in(buffers: &'static Buffers, bytes: u64) -> Option<impl Drop + use<>> {
    struct Reserved;
    impl Drop for Reserved {
        fn drop(&mut self) {
            let held = RESERVED.with(|r| r.borrow_mut().take());
            drop(held);
        }
    }
    let permit = buffers.try_reserve(bytes)?;
    let was = RESERVED.with(|r| r.borrow_mut().replace(permit));
    drop(was);
    Some(Reserved)
}

/// `f` with its buffers set aside from the budget and never waiting: a
/// network mount's reads, which a few at once bound and their own limit
/// times. Counted apart in the log line.
pub fn aside<T>(f: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            ASIDE.with(|c| c.set(self.0));
        }
    }
    let _restore = Restore(ASIDE.with(|c| c.replace(true)));
    f()
}

/// Whether this thread's reads are set aside ([`aside`]).
pub fn reads_aside() -> bool {
    ASIDE.with(std::cell::Cell::get)
}

/// The whole budget held until the guard drops, for another crate's
/// test of a reader that must go through a full gate.
#[cfg(feature = "testing")]
pub fn hold_budget() -> impl Drop {
    let all = global().budget();
    foreground(|| global().permit(all))
}

/// All the budget but `free` bytes held until the guard drops, for
/// another crate's test.
#[cfg(feature = "testing")]
pub fn hold_all_but(free: u64) -> impl Drop {
    let held = global().budget().saturating_sub(free);
    foreground(|| global().permit(held))
}

/// A background reader's buffer of `len` bytes, taken at the gate as
/// any reader's is, waiting its turn: for another crate's test of a
/// line behind a full gate.
#[cfg(feature = "testing")]
pub fn take_in_line(len: usize) -> impl Drop {
    global().take(len).expect("a buffer")
}

/// A buffer pooled and unused past [`IDLE`] already, for another
/// crate's test of the tick that lets it go.
#[cfg(feature = "testing")]
pub fn pool_idle_buffer() {
    let then = Instant::now()
        .checked_sub(IDLE)
        .unwrap_or_else(Instant::now);
    let mut s = global().lock();
    s.pooled_bytes += CLASS;
    s.pooled.push((vec![0; CLASS as usize], then));
}

/// How many pooled buffers are unused past [`IDLE`], for a test.
#[cfg(feature = "testing")]
pub fn idle_pooled() -> usize {
    let now = Instant::now();
    let s = global().lock();
    s.pooled
        .iter()
        .filter(|(_, t)| now.duration_since(*t) >= IDLE)
        .count()
}

/// Let go the pooled buffers unused for [`IDLE`]: for a caller's own
/// periodic tick, so a pool nobody calls into empties all the same.
pub fn expire() {
    let gone = global().lock().expire();
    drop(gone);
}

/// `f` as the frame the user is looking at: its buffers are counted
/// and never wait at the gate.
pub fn foreground<T>(f: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            FOREGROUND.with(|c| c.set(self.0));
        }
    }
    let _restore = Restore(FOREGROUND.with(|c| c.replace(true)));
    f()
}

/// The buffers every reader shares.
pub(crate) fn global() -> &'static Buffers {
    static GLOBAL: std::sync::LazyLock<Buffers> = std::sync::LazyLock::new(|| Buffers::new(MOST));
    &GLOBAL
}

/// The budget from the machine's physical memory: the smaller of 2 GiB
/// and a sixteenth of it. Until a caller says, 2 GiB. Kept, too, for
/// [`physical_memory`].
pub fn set_physical_memory(bytes: u64) {
    PHYSICAL.store(bytes, Ordering::Relaxed);
    global().budget.store(budget_for(bytes), Ordering::Relaxed);
}

/// The machine's physical memory, as [`set_physical_memory`] was told.
static PHYSICAL: AtomicU64 = AtomicU64::new(16 << 30);

/// The machine's physical memory. Until a caller says, 16 GiB.
pub(crate) fn physical_memory() -> u64 {
    PHYSICAL.load(Ordering::Relaxed)
}

fn budget_for(physical: u64) -> u64 {
    MOST.min(physical / 16).max(1)
}

/// Let the pooled buffers go: the passes that used them are done.
pub fn release_pooled() {
    let gone = {
        let mut s = global().lock();
        s.pooled_bytes = 0;
        std::mem::take(&mut s.pooled)
    };
    drop(gone);
}

/// One line on the buffers for the log: those out and pooled now, and
/// the peak, the buffers the decoder kept, and the waits since the last
/// line.
pub fn said() -> String {
    global().said()
}

/// The error for a buffer of `len` bytes the system has not got, said in
/// the log.
fn none_to_be_had(len: usize) -> std::io::Error {
    log::warn!("no buffer of {len} bytes, a file's length, to be had");
    std::io::ErrorKind::OutOfMemory.into()
}

fn mib(bytes: u64) -> u64 {
    bytes.div_ceil(1 << 20)
}

impl Buffers {
    pub(crate) fn new(budget: u64) -> Self {
        Buffers {
            budget: AtomicU64::new(budget.max(1)),
            let_through: LET_THROUGH,
            state: Mutex::new(State::default()),
            turn: Condvar::new(),
        }
    }

    /// A gate of its own with `budget` bytes, for a test.
    #[cfg(test)]
    pub(crate) fn leaked(budget: u64) -> &'static Buffers {
        Box::leak(Box::new(Buffers::new(budget)))
    }

    /// [`Buffers::leaked`] whose head waiter goes through after
    /// `let_through`.
    #[cfg(test)]
    pub(crate) fn leaked_letting(budget: u64, let_through: Duration) -> &'static Buffers {
        Box::leak(Box::new(Buffers {
            let_through,
            ..Buffers::new(budget)
        }))
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn budget(&self) -> u64 {
        self.budget.load(Ordering::Relaxed)
    }

    fn said(&self) -> String {
        let mut s = self.lock();
        let since = std::mem::take(&mut s.since);
        let line = format!(
            "file-length buffers: {} out ({} MiB), {} aside ({} MiB), {} pooled ({} MiB), \
             peak {} ({} MiB), {} kept by the decoder, {} waits (longest {:.1} s), \
             {} let through, budget {} MiB",
            s.live_n,
            mib(s.live),
            s.aside_n,
            mib(s.aside),
            s.pooled.len(),
            mib(s.pooled_bytes),
            since.peak_n.max(s.live_n),
            mib(since.peak.max(s.live)),
            since.kept,
            since.waits,
            since.longest.as_secs_f64(),
            since.let_through,
            mib(self.budget()),
        );
        s.since.peak = s.live;
        s.since.peak_n = s.live_n;
        line
    }

    /// A buffer of `len` bytes, all zeros, from the pool or the system,
    /// once the gate lets it in. An error where the system has none that
    /// long: `len` is what the file says of itself.
    pub(crate) fn take(&'static self, len: usize) -> std::io::Result<Taken> {
        if len as u64 > MOST_HELD {
            return Err(none_to_be_had(len));
        }
        let cap = usize::try_from((len as u64).div_ceil(CLASS) * CLASS).unwrap_or(len);
        let (pooled, bytes, aside) = self.admit(cap as u64, true);
        // Its place at the gate, given back if no buffer is had.
        let mut place = Permit(Some(Lease::new(
            self,
            bytes,
            pooled.as_ref().map_or(cap, Vec::len),
            aside,
        )));
        let mut vec = match pooled {
            Some(vec) => vec,
            None => crate::fs::zeroed(cap).map_err(|_| none_to_be_had(len))?,
        };
        vec.truncate(len);
        Ok(Taken {
            vec,
            lease: place.0.take(),
        })
    }

    /// [`Buffers::take`] for one use: a buffer of `len` bytes and no
    /// more, not from the pool, and let go when it drops.
    pub(crate) fn take_unpooled(&'static self, len: usize) -> std::io::Result<Taken> {
        if len as u64 > MOST_HELD {
            return Err(none_to_be_had(len));
        }
        let (_, bytes, aside) = self.admit(len as u64, false);
        // Its place at the gate, given back if no buffer is had.
        let mut place = Permit(Some(Lease::new(self, bytes, 0, aside)));
        let vec = crate::fs::zeroed(len).map_err(|_| none_to_be_had(len))?;
        Ok(Taken {
            vec,
            lease: place.0.take(),
        })
    }

    /// Leave for a file of `bytes` read whole, once the gate lets it in.
    pub(crate) fn permit(&'static self, bytes: u64) -> Permit {
        let (_, bytes, aside) = self.admit(bytes.min(MOST_HELD), false);
        Permit(Some(Lease::new(self, bytes, 0, aside)))
    }

    /// Wait for room for `need` bytes, or a pooled buffer that holds
    /// them; the pooled one, if one was taken, the bytes counted, and
    /// whether they were set aside from the budget.
    fn admit(&self, need: u64, poolable: bool) -> (Option<Vec<u8>>, u64, bool) {
        let me = std::thread::current().id();
        let aside = ASIDE.with(std::cell::Cell::get);
        let mut s = self.lock();
        let gone = s.expire();
        // A rayon worker never waits: the reader holding the budget may
        // be waiting on the same pool, for its decode's parallel parts.
        let exempt = aside
            || FOREGROUND.with(std::cell::Cell::get)
            || s.holders.contains_key(&me)
            || rayon::current_thread_index().is_some();
        let ticket = (!exempt).then(|| {
            s.next += 1;
            s.next - 1
        });
        let started = Instant::now();
        let mut at_head: Option<Instant> = None;
        let mut waited = false;
        let mut popped = Vec::new();
        let taken = loop {
            let my_turn = ticket.is_none_or(|t| t == s.serving);
            if my_turn {
                let head = *at_head.get_or_insert_with(Instant::now);
                if poolable && let Some(i) = s.fitting(need) {
                    let (v, _) = s.pooled.swap_remove(i);
                    let bytes = v.len() as u64;
                    s.pooled_bytes -= bytes;
                    break (Some(v), bytes);
                }
                let budget = self.budget();
                // Pooled buffers let go only when that makes the room:
                // one popped while the reader waits would be memory
                // nobody counts.
                if s.live + need <= budget {
                    while s.live + s.pooled_bytes + need > budget
                        && let Some((v, _)) = s.pooled.pop()
                    {
                        s.pooled_bytes -= v.len() as u64;
                        popped.push(v);
                    }
                }
                if exempt || s.live == 0 || s.live + s.pooled_bytes + need <= budget {
                    break (None, need);
                }
                if head.elapsed() >= self.let_through {
                    s.since.let_through += 1;
                    break (None, need);
                }
            }
            waited = true;
            s = self
                .turn
                .wait_timeout(s, BEAT)
                .unwrap_or_else(|e| e.into_inner())
                .0;
            if let Some(beat) = super::read_beat() {
                drop(s);
                beat();
                s = self.lock();
            }
        };
        if ticket.is_some() {
            s.serving += 1;
            self.turn.notify_all();
        }
        if waited {
            s.since.waits += 1;
            s.since.longest = s.since.longest.max(started.elapsed());
        }
        if aside {
            s.aside += taken.1;
            s.aside_n += 1;
        } else {
            s.live += taken.1;
            s.live_n += 1;
            s.since.peak = s.since.peak.max(s.live);
            s.since.peak_n = s.since.peak_n.max(s.live_n);
        }
        *s.holders.entry(me).or_default() += 1;
        // The bytes a reserve took are now this buffer's. The place stays
        // until the reserve's guard drops, holding none, so the thread's
        // later reads (a whole-file fallback after this buffer is given
        // back) never wait either.
        RESERVED.with(|r| {
            if let Some(Permit(Some(lease))) = r.borrow_mut().as_mut() {
                s.live -= lease.bytes;
                lease.bytes = 0;
            }
        });
        drop(s);
        drop(gone);
        drop(popped);
        (taken.0, taken.1, aside)
    }

    /// [`reserve`]'s place: `bytes` counted now if they fit with nobody
    /// waiting, else none.
    fn try_reserve(&'static self, bytes: u64) -> Option<Permit> {
        let bytes = bytes.min(MOST_HELD);
        let me = std::thread::current().id();
        let mut s = self.lock();
        let gone = s.expire();
        let budget = self.budget();
        let mut popped = Vec::new();
        if s.live + bytes <= budget {
            while s.live + s.pooled_bytes + bytes > budget
                && let Some((v, _)) = s.pooled.pop()
            {
                s.pooled_bytes -= v.len() as u64;
                popped.push(v);
            }
        }
        // Whoever waits: a read ahead is small and brief, and a reader
        // in the line loses at most this room for one read.
        let fits = s.live == 0 || s.live + s.pooled_bytes + bytes <= budget;
        if fits {
            s.live += bytes;
            s.live_n += 1;
            s.since.peak = s.since.peak.max(s.live);
            s.since.peak_n = s.since.peak_n.max(s.live_n);
            *s.holders.entry(me).or_default() += 1;
        }
        drop(s);
        drop(gone);
        drop(popped);
        fits.then(|| Permit(Some(Lease::new(self, bytes, 0, false))))
    }

    /// `bytes` given back by `holder`'s lease, counted against the
    /// budget or set aside from it, with its buffer, all zeros, to pool
    /// when there is room.
    fn release(&self, bytes: u64, holder: ThreadId, aside: bool, back: Option<Vec<u8>>) {
        let mut s = self.lock();
        let mut gone = s.expire();
        if aside {
            s.aside -= bytes;
            s.aside_n -= 1;
        } else {
            s.live -= bytes;
            s.live_n -= 1;
        }
        if let Some(n) = s.holders.get_mut(&holder) {
            *n -= 1;
            if *n == 0 {
                s.holders.remove(&holder);
            }
        }
        if let Some(v) = back {
            let cap = v.len() as u64;
            let budget = self.budget();
            if cap > 0 && cap <= budget / 2 && s.live + s.pooled_bytes + cap <= budget {
                s.pooled_bytes += cap;
                s.pooled.push((v, Instant::now()));
            } else {
                gone.push(v);
            }
        }
        self.turn.notify_all();
        drop(s);
        drop(gone);
    }

    /// A lease's bytes moved from the budget's count to the count set
    /// aside: see [`Filled::set_aside`].
    fn move_aside(&self, bytes: u64) {
        let mut s = self.lock();
        s.live -= bytes;
        s.live_n -= 1;
        s.aside += bytes;
        s.aside_n += 1;
        self.turn.notify_all();
    }

    fn kept_by_decoder(&self) {
        self.lock().since.kept += 1;
    }

    #[cfg(test)]
    pub(crate) fn live(&self) -> (u64, usize) {
        let s = self.lock();
        (s.live, s.live_n)
    }

    #[cfg(test)]
    pub(crate) fn pooled(&self) -> (u64, usize) {
        let s = self.lock();
        (s.pooled_bytes, s.pooled.len())
    }

    #[cfg(test)]
    pub(crate) fn peak(&self) -> u64 {
        self.lock().since.peak
    }

    #[cfg(test)]
    pub(crate) fn aside_out(&self) -> (u64, usize) {
        let s = self.lock();
        (s.aside, s.aside_n)
    }

    #[cfg(test)]
    pub(crate) fn let_through(&self) -> usize {
        self.lock().since.let_through
    }
}

impl State {
    /// The pooled buffers unused for [`IDLE`], taken out to be let go
    /// once the lock is dropped.
    fn expire(&mut self) -> Vec<Vec<u8>> {
        let now = Instant::now();
        let mut gone = Vec::new();
        let mut i = 0;
        while i < self.pooled.len() {
            if now.duration_since(self.pooled[i].1) >= IDLE {
                let (v, _) = self.pooled.swap_remove(i);
                self.pooled_bytes -= v.len() as u64;
                gone.push(v);
            } else {
                i += 1;
            }
        }
        gone
    }

    /// The smallest pooled buffer that holds `need` bytes.
    fn fitting(&self, need: u64) -> Option<usize> {
        self.pooled
            .iter()
            .enumerate()
            .filter(|(_, (v, _))| v.len() as u64 >= need)
            .min_by_key(|(_, (v, _))| v.len())
            .map(|(i, _)| i)
    }
}

/// A buffer's or a whole read's place in the budget, and the ranges
/// written into the buffer since it was taken.
struct Lease {
    owner: &'static Buffers,
    bytes: u64,
    holder: ThreadId,
    /// The buffer's full length, as allocated: every byte of it was
    /// zeroed then. 0 for one that is not pooled.
    cap: usize,
    written: Vec<Range<usize>>,
    /// Set aside from the budget's count ([`aside`], [`Filled::set_aside`]).
    aside: AtomicBool,
}

impl Lease {
    fn new(owner: &'static Buffers, bytes: u64, cap: usize, aside: bool) -> Self {
        Lease {
            owner,
            bytes,
            holder: std::thread::current().id(),
            cap,
            written: Vec::new(),
            aside: AtomicBool::new(aside),
        }
    }

    /// Given back, with the buffer when it was got back whole.
    fn finish(self, back: Option<Vec<u8>>) {
        let back = back.filter(|_| self.cap != 0).map(|mut v| {
            for r in &self.written {
                v[r.clone()].fill(0);
            }
            assert!(self.cap <= v.capacity());
            // SAFETY: `v` was allocated `cap` bytes long and zeroed
            // (`fs::zeroed`) and then only truncated, which neither
            // writes nor drops a `u8`. The bytes past its length were
            // never reachable for writing since (rawler is given the
            // `Vec` behind an `Arc`, read-only, and we wrote only through
            // it below its length), so they are the zeros they were made
            // as: initialized, which is what `set_len` asks.
            unsafe { v.set_len(self.cap) };
            v
        });
        let aside = self.aside.load(Ordering::Acquire);
        self.owner.release(self.bytes, self.holder, aside, back);
    }
}

/// A buffer a file's length, all zeros but what was written into it.
pub(crate) struct Taken {
    vec: Vec<u8>,
    lease: Option<Lease>,
}

impl Taken {
    /// The bytes.
    pub(crate) fn as_slice(&self) -> &[u8] {
        &self.vec
    }

    /// `range` of the buffer to write into, kept to zero again on its
    /// return.
    pub(crate) fn write(&mut self, range: Range<usize>) -> &mut [u8] {
        let lease = self.lease.as_mut().expect("a lease until dropped");
        // Sliced first: a range past the end panics before it is kept.
        let out = &mut self.vec[range.clone()];
        match lease.written.last_mut() {
            Some(last) if last.end == range.start => last.end = range.end,
            _ => lease.written.push(range),
        }
        out
    }

    /// `f` given the buffer shared, as a decoder takes it, and the
    /// buffer back to write into after: for a reader that looks between
    /// writes. A share `f` keeps past its return is copied back, so the
    /// buffer is never lost.
    pub(crate) fn shared<T>(&mut self, f: impl FnOnce(Arc<Vec<u8>>) -> T) -> T {
        /// The buffer put back however `f` ends, a panic too.
        struct Back<'a> {
            to: &'a mut Vec<u8>,
            shared: Option<Arc<Vec<u8>>>,
        }
        impl Drop for Back<'_> {
            fn drop(&mut self) {
                if let Some(shared) = self.shared.take() {
                    *self.to = Arc::try_unwrap(shared).unwrap_or_else(|kept| {
                        // Never seen: rawler keeps no source past its
                        // decoder. A copy of the file's length, which the
                        // gate does not count.
                        log::warn!(
                            "a reader kept a shared buffer of {} bytes: copied",
                            kept.len()
                        );
                        debug_assert!(false, "a reader kept a shared buffer");
                        kept.to_vec()
                    });
                }
            }
        }
        let shared = Arc::new(std::mem::take(&mut self.vec));
        let back = Back {
            shared: Some(Arc::clone(&shared)),
            to: &mut self.vec,
        };
        let out = f(shared);
        drop(back);
        out
    }

    /// Done writing: the buffer to share with the decoder.
    pub(crate) fn into_filled(mut self) -> Filled {
        Filled {
            vec: Some(Arc::new(std::mem::take(&mut self.vec))),
            lease: self.lease.take(),
        }
    }
}

impl std::ops::Deref for Taken {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.vec
    }
}

impl Drop for Taken {
    fn drop(&mut self) {
        if let Some(lease) = self.lease.take() {
            lease.finish(Some(std::mem::take(&mut self.vec)));
        }
    }
}

/// A [`Taken`] buffer written and shared with the decoder: back to the
/// pool when it drops, if it is pooled and the decoder holds none of it
/// by then.
pub(crate) struct Filled {
    vec: Option<Arc<Vec<u8>>>,
    lease: Option<Lease>,
}

impl Filled {
    /// The buffer as rawler takes it. Drop the source before this, or
    /// the buffer is let go rather than pooled.
    pub(crate) fn source(&self) -> ::rawler::rawsource::RawSource {
        ::rawler::rawsource::RawSource::new_from_shared_vec(
            self.vec.clone().expect("a buffer until dropped"),
        )
    }

    /// Set aside from the budget's count: held for a later read of the
    /// same file by a reader waiting on others (a pass's reads ahead),
    /// which a reader waiting at the gate must not wait behind. Its cost
    /// is the pieces written into it, not its length; counted apart.
    pub(crate) fn set_aside(&self) {
        if let Some(lease) = &self.lease
            && !lease.aside.swap(true, Ordering::AcqRel)
        {
            lease.owner.move_aside(lease.bytes);
        }
    }
}

#[cfg(test)]
mod tests;

impl std::fmt::Debug for Filled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Filled({} bytes)", self.len())
    }
}

impl std::ops::Deref for Filled {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        self.vec.as_deref().map_or(&[], Vec::as_slice)
    }
}

impl Drop for Filled {
    fn drop(&mut self) {
        let (Some(vec), Some(lease)) = (self.vec.take(), self.lease.take()) else {
            return;
        };
        match Arc::try_unwrap(vec) {
            Ok(v) => lease.finish(Some(v)),
            Err(_) => {
                lease.owner.kept_by_decoder();
                lease.finish(None);
            }
        }
    }
}

/// A file read whole's place in the budget, given back when it drops.
pub(crate) struct Permit(Option<Lease>);

impl Permit {
    /// No place: for bytes already counted.
    pub(crate) fn none() -> Self {
        Permit(None)
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        if let Some(lease) = self.0.take() {
            lease.finish(None);
        }
    }
}
