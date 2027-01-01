use super::*;
use std::io::{Read, Seek, SeekFrom};

/// A little generator of our own, so the ranges are the same at every
/// run.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

/// The pooled buffers let go, so the next take allocates.
fn empty_pool(buffers: &Buffers) {
    let mut s = buffers.lock();
    s.pooled.clear();
    s.pooled_bytes = 0;
}

/// Over random lengths and random ranges written with random bytes,
/// shared with a decoder's source or not: the buffer taken again, at
/// its whole capacity, reads as zeros everywhere.
#[test]
fn a_buffer_taken_again_reads_as_zeros_everywhere() {
    let buffers = Buffers::leaked(8 * CLASS);
    let mut rng = Lcg(7);
    for round in 0..200 {
        let len = 1 + rng.below(3 * CLASS) as usize;
        let mut taken = buffers.take(len).unwrap();
        for _ in 0..rng.below(12) {
            let at = rng.below(len as u64 + 1) as usize;
            let n = rng.below(256 * 1024).min((len - at) as u64) as usize;
            let byte = 1 + rng.below(255) as u8;
            taken.write(at..at + n).fill(byte);
        }
        if round % 2 == 0 {
            let filled = taken.into_filled();
            drop(filled.source());
            drop(filled);
        } else {
            drop(taken);
        }
        let (cap, n) = buffers.pooled();
        assert_eq!(n, 1, "round {round}: pooled");
        // Taken for a file its capacity long, the most it may show.
        let again = buffers.take(cap as usize).unwrap();
        assert_eq!(buffers.pooled().1, 0, "round {round}: from the pool");
        assert_eq!(again.len() as u64, cap);
        assert!(again.iter().all(|&b| b == 0), "round {round}");
        drop(again);
        empty_pool(buffers);
    }
}

/// A small file's buffer taken after a large file's was written and
/// given back is the large one's, and shows none of its bytes, nor
/// does it past the small file's end when taken again for the large.
#[test]
fn a_small_files_buffer_shows_none_of_a_large_files_bytes() {
    let buffers = Buffers::leaked(8 * CLASS);
    let large = (2 * CLASS + 12345) as usize;
    let mut taken = buffers.take(large).unwrap();
    taken.write(0..large).fill(0xa5);
    drop(taken.into_filled());
    let mut small = buffers.take(1000).unwrap();
    assert_eq!(small.len(), 1000);
    assert_eq!(buffers.pooled().1, 0, "the large one, from the pool");
    assert!(small.iter().all(|&b| b == 0));
    small.write(0..10).fill(1);
    drop(small);
    let whole = buffers.take(3 * CLASS as usize).unwrap();
    assert!(whole.iter().all(|&b| b == 0));
}

/// A buffer the decoder still holds a share of at its return is let go
/// and counted, not pooled.
#[test]
fn a_buffer_the_decoder_keeps_is_not_pooled() {
    let buffers = Buffers::leaked(8 * CLASS);
    let filled = buffers.take(100).unwrap().into_filled();
    let source = filled.source();
    drop(filled);
    assert_eq!(buffers.pooled().1, 0);
    assert_eq!(buffers.live(), (0, 0));
    assert_eq!(buffers.lock().since.kept, 1);
    drop(source);
}

/// A buffer taken for one use is its length, leaves the pool as it was,
/// and is let go.
#[test]
fn a_buffer_taken_unpooled_is_let_go() {
    let buffers = Buffers::leaked(8 * CLASS);
    drop(buffers.take(100).unwrap());
    let pooled = buffers.pooled();
    let mut taken = buffers.take_unpooled(1000).unwrap();
    taken.write(0..10).fill(1);
    assert_eq!(buffers.live(), (1000, 1));
    assert_eq!(buffers.pooled(), pooled);
    drop(taken.into_filled());
    assert_eq!(buffers.live(), (0, 0));
    assert_eq!(buffers.pooled(), pooled);
}

/// A buffer over half the budget is not pooled.
#[test]
fn a_buffer_over_half_the_budget_is_not_pooled() {
    let buffers = Buffers::leaked(3 * CLASS);
    drop(buffers.take(2 * CLASS as usize).unwrap());
    assert_eq!(buffers.pooled().1, 0);
    drop(buffers.take(CLASS as usize).unwrap());
    assert_eq!(buffers.pooled().1, 1);
}

fn scratch(what: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("greycard-buffers-{what}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The most bytes and buffers out at once while `readers` threads each
/// read the two ends of their own file `len` bytes long (a sparse file,
/// no room on the disk) through a sparse read on a gate of `budget`
/// bytes, holding each a moment.
fn most_out(what: &str, readers: usize, len: u64, budget: u64) -> (u64, usize) {
    let dir = scratch(what);
    let buffers = Buffers::leaked(budget);
    let most = Arc::new(Mutex::new((0u64, 0usize)));
    let threads: Vec<_> = (0..readers)
        .map(|i| {
            let path = dir.join(format!("{i}.raw"));
            std::fs::File::create(&path).unwrap().set_len(len).unwrap();
            let most = most.clone();
            std::thread::spawn(move || {
                let file = std::fs::File::open(&path).unwrap();
                let mut sparse = super::super::sparse::Sparse::new_in(file, len, buffers).unwrap();
                sparse.fetch(0, 4096).unwrap();
                sparse.seek(SeekFrom::End(-8)).unwrap();
                let mut end = [0u8; 8];
                sparse.read_exact(&mut end).unwrap();
                {
                    let out = buffers.live();
                    let mut m = most.lock().unwrap();
                    *m = (m.0.max(out.0), m.1.max(out.1));
                }
                std::thread::sleep(Duration::from_millis(20));
                drop(sparse.into_parts());
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    crate::testing::remove_dir_retry(&dir);
    assert_eq!(buffers.live(), (0, 0));
    let m = *most.lock().unwrap();
    (m.0.max(buffers.peak()), m.1)
}

/// Twelve readers of files of 20 MB on a gate of three of their
/// buffers never have more out at once than the gate holds.
#[test]
fn readers_never_hold_more_than_the_budget() {
    let (bytes, n) = most_out("budget", 12, 20 << 20, 6 * CLASS);
    assert!(bytes <= 6 * CLASS, "{bytes}");
    assert!(n >= 1);
}

/// Files each larger than the budget are read one at a time.
#[test]
fn files_larger_than_the_budget_are_read_one_at_a_time() {
    let (_, n) = most_out("larger", 6, 3 * CLASS, 2 * CLASS);
    assert_eq!(n, 1);
}

/// With the gate full, a reader marked foreground is let in at once,
/// and one that is not waits for the room.
#[test]
fn the_foreground_never_waits() {
    let buffers = Buffers::leaked(CLASS);
    let (tell, held) = std::sync::mpsc::channel();
    let (done, release) = std::sync::mpsc::channel::<()>();
    // Another thread holds the whole budget.
    let holder = std::thread::spawn(move || {
        let taken = buffers.take(CLASS as usize).unwrap();
        tell.send(()).unwrap();
        release.recv().unwrap();
        drop(taken);
    });
    held.recv().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let tx2 = tx.clone();
    std::thread::spawn(move || {
        let taken = foreground(|| buffers.take(1000).unwrap());
        tx.send("foreground").unwrap();
        drop(taken);
    });
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(10)),
        Ok("foreground"),
        "the foreground waited"
    );
    std::thread::spawn(move || {
        let taken = buffers.take(1000).unwrap();
        tx2.send("background").unwrap();
        drop(taken);
    });
    assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
    done.send(()).unwrap();
    assert_eq!(rx.recv_timeout(Duration::from_secs(10)), Ok("background"));
    holder.join().unwrap();
}

/// A thread that holds a buffer takes a second without waiting: it
/// would wait on itself.
#[test]
fn a_holder_never_waits_for_a_second_buffer() {
    let buffers = Buffers::leaked(CLASS);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let first = buffers.take(1000).unwrap();
        let second = buffers.permit(CLASS);
        tx.send(()).unwrap();
        drop((first, second));
    });
    assert!(rx.recv_timeout(Duration::from_secs(10)).is_ok());
}

/// The budget from the machine's memory: a sixteenth of it, never more
/// than 2 GiB.
#[test]
fn the_budget_is_a_sixteenth_of_memory_to_two_gib() {
    assert_eq!(budget_for(8 << 30), 512 << 20);
    assert_eq!(budget_for(64 << 30), 2 << 30);
    assert_eq!(budget_for(256 << 30), 2 << 30);
}

/// A rayon worker goes through a full gate: the reader holding the
/// budget may be waiting on the same pool.
#[test]
fn a_rayon_worker_never_waits() {
    let buffers = Buffers::leaked(CLASS);
    let (done, holder) = hold_all(buffers);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    pool.spawn(move || {
        drop(buffers.take(1000).unwrap());
        tx.send(()).unwrap();
    });
    let through = rx.recv_timeout(Duration::from_secs(5));
    done.send(()).unwrap();
    holder.join().unwrap();
    assert!(through.is_ok(), "waited at the gate");
}

/// A thread holding the whole budget, until it is told to let go.
fn hold_all(
    buffers: &'static Buffers,
) -> (std::sync::mpsc::Sender<()>, std::thread::JoinHandle<()>) {
    let (tell, held) = std::sync::mpsc::channel();
    let (done, release) = std::sync::mpsc::channel::<()>();
    let holder = std::thread::spawn(move || {
        let taken = buffers.take(buffers.budget() as usize).unwrap();
        tell.send(()).unwrap();
        let _ = release.recv();
        drop(taken);
    });
    held.recv().unwrap();
    (done, holder)
}

/// A read that may never come back holds the whole budget: the reader
/// at the head of the line goes through after its wait, counted, and so
/// does the one behind it.
#[test]
fn a_buffer_never_given_back_stops_nobody_for_good() {
    let buffers = Buffers::leaked_letting(CLASS, Duration::from_millis(300));
    let (_never, _holder) = hold_all(buffers);
    let (tx, rx) = std::sync::mpsc::channel();
    for _ in 0..2 {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let taken = buffers.take(1000).unwrap();
            tx.send(()).unwrap();
            drop(taken);
        });
    }
    for _ in 0..2 {
        assert!(rx.recv_timeout(Duration::from_secs(10)).is_ok());
    }
    assert!(buffers.let_through() >= 1);
}

/// Behind a buffer never given back, the readers waiting go through one
/// a let-through, each timed from reaching the head of the line, not
/// all at once when the backlog is older than that.
#[test]
fn a_backlog_goes_through_one_a_let_through() {
    let wait = Duration::from_millis(400);
    let buffers = Buffers::leaked_letting(CLASS, wait);
    let (_never, _holder) = hold_all(buffers);
    let (tx, rx) = std::sync::mpsc::channel();
    let start = Instant::now();
    for _ in 0..3 {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let taken = buffers.take(1000).unwrap();
            tx.send(start.elapsed()).unwrap();
            drop(taken);
        });
    }
    let mut at: Vec<Duration> = (0..3)
        .map(|_| rx.recv_timeout(Duration::from_secs(10)).expect("through"))
        .collect();
    at.sort();
    assert!(at[1] - at[0] >= wait * 3 / 4, "{at:?}");
    assert!(at[2] - at[1] >= wait * 3 / 4, "{at:?}");
}

/// A reserve never waits: none with the gate full, and with room a
/// place the thread's next buffer takes over, given back after.
#[test]
fn a_reserve_never_waits_and_its_buffer_takes_its_place() {
    let buffers = Buffers::leaked(4 * CLASS);
    let (done, holder) = hold_all(buffers);
    let started = Instant::now();
    let full = std::thread::spawn(move || reserve_in(buffers, CLASS).is_some())
        .join()
        .unwrap();
    assert!(!full, "no place with the gate full");
    assert!(started.elapsed() < Duration::from_secs(2), "never waits");
    done.send(()).unwrap();
    holder.join().unwrap();
    std::thread::spawn(move || {
        let place = reserve_in(buffers, CLASS).expect("room");
        assert_eq!(buffers.live(), (CLASS, 1));
        let taken = buffers.take(1000).unwrap();
        assert_eq!(buffers.live().0, CLASS, "the buffer in the place's bytes");
        drop(taken);
        // Still holding the place: a whole-file read after never waits.
        assert_eq!(buffers.live().0, 0);
        let (done, holder) = hold_all(buffers);
        let started = Instant::now();
        drop(buffers.permit(CLASS));
        assert!(started.elapsed() < Duration::from_secs(2), "waited");
        done.send(()).unwrap();
        holder.join().unwrap();
        drop(place);
        assert_eq!(buffers.live(), (0, 0));
    })
    .join()
    .unwrap();
}

/// A reserve that fits the room left is had though a reader waits in
/// the line for more.
#[test]
fn a_reserve_that_fits_is_had_though_readers_wait() {
    let buffers = Buffers::leaked(4 * CLASS);
    let (tell, held) = std::sync::mpsc::channel();
    let (done, release) = std::sync::mpsc::channel::<()>();
    let holder = std::thread::spawn(move || {
        let permit = buffers.permit(2 * CLASS);
        tell.send(()).unwrap();
        let _ = release.recv();
        drop(permit);
    });
    held.recv().unwrap();
    let waiter = std::thread::spawn(move || drop(buffers.take(3 * CLASS as usize).unwrap()));
    std::thread::sleep(Duration::from_millis(300));
    let got = std::thread::spawn(move || reserve_in(buffers, CLASS).is_some())
        .join()
        .unwrap();
    done.send(()).unwrap();
    holder.join().unwrap();
    waiter.join().unwrap();
    assert!(got, "the read that fits waited on the line");
}

/// With the gate full, a read set aside (a network mount's) goes
/// through at once, counted apart from the budget.
#[test]
fn a_read_set_aside_never_waits_and_is_counted_apart() {
    let buffers = Buffers::leaked(CLASS);
    let (done, holder) = hold_all(buffers);
    let (tx, rx) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        let taken = aside(|| buffers.take(1000).unwrap());
        tx.send((buffers.aside_out(), buffers.live())).unwrap();
        drop(taken);
    });
    let (aside_out, live) = rx.recv_timeout(Duration::from_secs(10)).expect("waited");
    assert_eq!(aside_out, (CLASS, 1));
    assert_eq!(live, (CLASS, 1));
    done.send(()).unwrap();
    holder.join().unwrap();
    // The reader gives its read back after it has answered: wait for it.
    reader.join().unwrap();
    assert_eq!(buffers.aside_out(), (0, 0));
}

/// A reader waiting at the gate beats its thread's read beat, so a pass
/// watched for silence is not taken for one that stopped answering.
#[test]
fn a_reader_waiting_at_the_gate_beats() {
    let buffers = Buffers::leaked(CLASS);
    let (done, holder) = hold_all(buffers);
    let beats = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = beats.clone();
    let waiter = std::thread::spawn(move || {
        let beat: Arc<dyn Fn()> = Arc::new(move || {
            counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        });
        super::super::beating_reads(beat, || drop(buffers.take(1000).unwrap()));
    });
    std::thread::sleep(Duration::from_millis(1200));
    done.send(()).unwrap();
    waiter.join().unwrap();
    holder.join().unwrap();
    assert!(beats.load(std::sync::atomic::Ordering::Relaxed) >= 2);
}

/// A reader that waits leaves the pool as it is when letting the pooled
/// buffers go would not make its room: popped, they would be memory
/// nobody counts while it waits.
#[test]
fn a_waiter_pops_no_pooled_buffer_that_does_not_make_its_room() {
    let buffers = Buffers::leaked(4 * CLASS);
    drop(buffers.take(CLASS as usize).unwrap());
    assert_eq!(buffers.pooled(), (CLASS, 1));
    let (tell, held) = std::sync::mpsc::channel();
    let (done, release) = std::sync::mpsc::channel::<()>();
    let holder = std::thread::spawn(move || {
        let taken = buffers.permit(3 * CLASS);
        tell.send(()).unwrap();
        let _ = release.recv();
        drop(taken);
    });
    held.recv().unwrap();
    let waiter = std::thread::spawn(move || drop(buffers.take(2 * CLASS as usize).unwrap()));
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(buffers.pooled(), (CLASS, 1), "still pooled and counted");
    done.send(()).unwrap();
    waiter.join().unwrap();
    holder.join().unwrap();
}

/// A range past a buffer's end panics before it is kept to zero on the
/// buffer's return.
#[test]
fn a_write_past_the_end_is_not_kept() {
    let buffers = Buffers::leaked(4 * CLASS);
    let mut taken = buffers.take(100).unwrap();
    let past = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        taken.write(50..200).fill(1);
    }));
    assert!(past.is_err());
    assert!(taken.lease.as_ref().unwrap().written.is_empty());
}

/// [`expire`]'s tick lets go a buffer pooled past [`IDLE`] with nobody
/// calling in.
#[test]
fn an_idle_pool_empties_on_the_tick() {
    let buffers = Buffers::leaked(4 * CLASS);
    drop(buffers.take(100).unwrap());
    assert_eq!(buffers.pooled().1, 1);
    buffers.lock().pooled[0].1 -= IDLE;
    drop(buffers.lock().expire());
    assert_eq!(buffers.pooled().1, 0);
}

/// A buffer the system has not got is an error, and holds no place at
/// the gate after it: the next one is had at once.
#[test]
fn a_buffer_that_cannot_be_had_is_an_error() {
    let buffers = Buffers::leaked(4 * CLASS);
    for len in [
        usize::MAX,
        usize::MAX / 2,
        MOST_HELD as usize + 1,
        MOST_HELD as usize,
    ] {
        let kind = buffers.take(len).err().map(|e| e.kind());
        assert_eq!(kind, Some(std::io::ErrorKind::OutOfMemory), "{len}");
        assert_eq!(buffers.live(), (0, 0), "{len}");
    }
    let taken = buffers.take(100).unwrap();
    assert_eq!(buffers.live(), (CLASS, 1));
    drop(taken);
    drop(buffers.permit(u64::MAX));
    assert_eq!(buffers.live(), (0, 0));
}
