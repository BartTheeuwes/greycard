//! A merge short of the machine's memory beside a worker that holds some
//! of it: what goes, what stays, and what the editor does after.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use greycard_ai::ram::Freed;
use greycard_core::merge::Noise;
use greycard_core::merge::testing::{mosaic_of, scene, write_dng};
use greycard_edit::Edit;

use super::ahead_tests::raws;
use super::merge_memory::{MergeMemory, Went};
use super::prefetch::said;
use super::shelf::Budget;
use super::tests::open_under;
use super::{Heading, Job, Neighbor, Outcome, Side, Worker};
use crate::merge::give::{Editor, Holder};
use crate::merge::pano::KEEP_FREE;
use crate::merge::{Options, Report, hdr};

const WAIT: Duration = Duration::from_secs(60);

/// A worker whose develops land on the channel, `Err` for a failed one.
fn worker() -> (Worker, Receiver<Result<u64, u64>>) {
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    let worker = Worker::new(move |o| {
        let landed = match o {
            Outcome::Developed { generation, .. } => Ok(generation),
            Outcome::Failed { generation, .. } => Err(generation),
            _ => return,
        };
        let _ = tx.lock().unwrap().send(landed);
    });
    (worker, rx)
}

/// A bracket of three a stop apart, in a folder of its own.
fn bracket(what: &str) -> (crate::testing::Scratch, Vec<PathBuf>) {
    let dir = crate::testing::scratch_dir(what);
    let (w, h) = (192, 128);
    let files = (0..3)
        .map(|k| {
            let path = dir.join(format!("IMG_{k}.dng"));
            let gain = 2f32.powi(k - 1);
            let samples = mosaic_of(w, h, gain, Noise::ASSUMED, 9 + k as u64, |x, y, c| {
                scene(x, y, c, w, h)
            });
            write_dng(&path, samples, w, h, (1, 400 >> k), "Bracket");
            path
        })
        .collect();
    (dir, files)
}

fn merged(files: &[PathBuf], memory: &Arc<MergeMemory>) -> anyhow::Result<Report> {
    hdr(
        files,
        &Edit::default(),
        &Options {
            freed: Some(Freed::GivenBack),
            editor: Some(Editor(memory.clone())),
            on_exists: greycard_core::output::OnExists::Overwrite,
            ..Options::default()
        },
        &mut crate::walk::NoModels,
        &|_: crate::merge::Step| {},
    )
}

/// Whether the last open of `name` took its base from the shelf, by how
/// many had `before`.
fn from_shelf(name: &str) -> usize {
    let line = format!("the base of {name} from the shelf");
    said(name).iter().filter(|l| **l == line).count()
}

fn went(memory: &MergeMemory) -> Vec<Went> {
    memory.each.lock().unwrap().clone()
}

/// The files of `dir` that are not the bracket's.
fn left(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with("IMG_") || n.contains("HDR"))
        .collect()
}

/// A bracket merged after a cull, the shelf full of the frames left. One
/// that fits lets nothing go. One that fits only in what the shelf holds
/// is made, the oldest frames gone and no more than it was short of, to
/// the same bytes. One that cannot fit even then is refused, with nothing
/// written. The open frame develops after each, and the shelf fills
/// again once the merge is over.
#[test]
fn a_merge_after_a_cull_has_the_shelf_s_memory() {
    let names = ["mm-A.dng", "mm-B.dng", "mm-C.dng", "mm-D.dng", "mm-E.dng"];
    let (dir, p) = raws("merge-memory", &names);
    let (dir2, files) = bracket("merge-memory-hdr");
    let (worker, rx) = worker();
    worker.shelf_by_test(Budget::Bytes(1 << 30));
    let mut generation = 0;
    let mut lands = |job: &dyn Fn(u64) -> Job| {
        generation += 1;
        worker.send(job(generation));
        assert_eq!(rx.recv_timeout(WAIT).expect("a develop"), Ok(generation));
    };
    // The cull: each frame looked at, the last left open.
    for path in &p {
        lands(&|g| open_under(path, Edit::default(), g));
    }
    let draws = |g| {
        let mut edit = Edit::default();
        edit.light.exposure = g as f32 / 10.0;
        Job::Develop {
            edit,
            generation: g,
            turn: 0,
            of: None,
        }
    };

    // Room for it: nothing goes, and nothing is asked of the worker.
    let room = worker.merge_memory_by_test(|_| Some(u64::MAX));
    let free = merged(&files, &room).unwrap();
    let bytes = std::fs::read(&free.out).unwrap();
    std::fs::remove_file(&free.out).unwrap();
    assert_eq!(went(&room), []);
    drop(room);
    lands(&draws);

    // What one frame on the shelf holds: a byte short, the oldest goes.
    let one = worker.merge_memory_by_test(Some);
    one.let_go(1);
    let [first] = went(&one)[..] else {
        panic!("one ask");
    };
    assert_eq!((first.pair, first.bases, first.sessions), (0, 1, false));
    let frame = first.shelf;
    assert!(frame > 0);
    drop(one);

    // Short by a frame and a byte: two go, and it is made.
    let needs = free.wants_bytes + KEEP_FREE;
    let tight = worker.merge_memory_by_test(move |went| Some(needs - frame - 1 + went));
    let made = merged(&files, &tight).unwrap();
    assert!(std::fs::read(&made.out).unwrap() == bytes);
    std::fs::remove_file(&made.out).unwrap();
    let two = Went {
        bases: 2,
        shelf: 2 * frame,
        ..Went::default()
    };
    assert_eq!(went(&tight), [two]);
    // While it is held, the frame left is shelved only in place of the
    // one there.
    lands(&draws);
    lands(&|g| open_under(&p[0], Edit::default(), g));
    drop(tight);
    lands(&|g| open_under(&p[3], Edit::default(), g));
    let taken = |k: usize| from_shelf(names[k]);
    assert_eq!([taken(0), taken(1), taken(2), taken(3)], [0; 4]);

    // The hold over, the frames left stay again.
    lands(&|g| open_under(&p[1], Edit::default(), g));
    lands(&|g| open_under(&p[0], Edit::default(), g));
    lands(&|g| open_under(&p[3], Edit::default(), g));
    assert_eq!([taken(0), taken(3)], [1, 1]);

    // Past what all of it gives: refused, and the open frame still draws.
    let never = worker.merge_memory_by_test(|went| Some(KEEP_FREE + went));
    let said = merged(&files, &never).unwrap_err().to_string();
    assert!(
        said.starts_with("these frames need about 1.") && said.contains("close other programs"),
        "{said}"
    );
    assert_eq!(left(&dir2), [""; 0]);
    let [all] = went(&never)[..] else {
        panic!("one ask");
    };
    assert!(all.bases >= 2 && all.pair == 0, "{all:?}");
    drop(never);
    lands(&draws);
    worker.stop();
    crate::testing::remove_dir_retry(&dir);
    crate::testing::remove_dir_retry(&dir2);
}

/// No neighbor is prefetched into what a merge was let have, and the
/// prefetches go on once it is over.
#[test]
fn nothing_is_prefetched_into_a_merge_s_memory() {
    let names = ["mp-A.dng", "mp-B.dng"];
    let (dir, p) = raws("merge-prefetch", &names);
    let (worker, rx) = worker();
    worker.shelf_by_test(Budget::Bytes(1 << 30));
    worker.send(open_under(&p[0], Edit::default(), 1));
    assert_eq!(rx.recv_timeout(WAIT).expect("a develop"), Ok(1));
    let memory = worker.merge_memory_by_test(|_| Some(0));
    memory.let_go(1);
    assert_eq!(went(&memory), [Went::default()]);
    worker.neighbors(
        1,
        Heading::steady(Side::Next),
        vec![Neighbor {
            path: p[1].clone(),
            edit: Edit::default(),
            turn: 0,
            seed_blend: false,
            side: Side::Next,
            steps: 1,
            read_first: None,
        }],
    );
    let fetched = || said(names[1]).iter().any(|l| l.starts_with("prefetched"));
    std::thread::sleep(Duration::from_millis(1500));
    assert!(!fetched(), "{:?}", said(names[1]));
    drop(memory);
    let asked = std::time::Instant::now();
    while !fetched() {
        assert!(asked.elapsed() < WAIT, "prefetched once the merge is over");
        std::thread::sleep(Duration::from_millis(10));
    }
    worker.stop();
    crate::testing::remove_dir_retry(&dir);
}

/// A worker that does not come to the ask in time lets nothing go for it
/// later, and one that has stopped answers at once.
#[test]
fn an_ask_the_worker_does_not_come_to_is_taken_back() {
    let (dir, p) = raws("merge-busy", &["mb-A.dng", "mb-B.dng", "mb-C.dng"]);
    let (worker, rx) = worker();
    worker.shelf_by_test(Budget::Bytes(1 << 30));
    let lands = |generation| assert_eq!(rx.recv_timeout(WAIT).expect("lands"), Ok(generation));
    worker.send(open_under(&p[0], Edit::default(), 1));
    lands(1);
    let (held, go) = worker.hold_open_by_test();
    worker.send(open_under(&p[1], Edit::default(), 2));
    held.recv_timeout(WAIT).expect("the open reads its file");
    let memory = worker.merge_memory_by_test(|_| Some(0));
    assert_eq!(
        memory.ask_by_test(u64::MAX, Duration::from_millis(50)),
        None
    );
    drop(memory);
    drop(go);
    lands(2);
    worker.send(open_under(&p[0], Edit::default(), 3));
    lands(3);
    assert_eq!(from_shelf("mb-A.dng"), 1, "kept");
    let memory = worker.merge_memory_by_test(|_| Some(0));
    worker.stop();
    assert_eq!(memory.ask_by_test(u64::MAX, WAIT), None);
    crate::testing::remove_dir_retry(&dir);
}

/// A little more goes than the merge is short of, so it is not refused
/// for a reading that falls before it reads again.
#[test]
fn a_merge_is_let_have_a_little_over() {
    let (dir, p) = raws("merge-over", &["mo-A.dng", "mo-B.dng"]);
    let (worker, rx) = worker();
    worker.shelf_by_test(Budget::Bytes(1 << 30));
    for (path, g) in p.iter().zip(1..) {
        worker.send(open_under(path, Edit::default(), g));
        assert_eq!(rx.recv_timeout(WAIT).expect("a develop"), Ok(g));
    }
    for (over, bases) in [(0, 0), (1, 1)] {
        let memory = worker.merge_memory_over_by_test(|went| Some(5 + went), over);
        memory.let_go(5);
        assert_eq!(went(&memory)[0].bases, bases);
    }
    worker.stop();
    crate::testing::remove_dir_retry(&dir);
}

/// The hold on the prefetches and the shelf ends with its merge, however
/// that ends: made, refused, or panicked; and with two at once, with the
/// last of them.
#[test]
fn the_hold_ends_however_the_merge_does() {
    let (dir, files) = bracket("merge-hold-ends");
    let (worker, _rx) = worker();
    let held = || worker.queue.0.lock().unwrap().merges_hold;
    let short_once = || worker.merge_memory_by_test(|_| Some(0));

    let told = std::sync::atomic::AtomicBool::new(false);
    let memory = worker.merge_memory_by_test(move |_| {
        // Short when the merge asks and room when it reads again.
        told.swap(true, std::sync::atomic::Ordering::SeqCst)
            .then_some(u64::MAX)
            .or(Some(0))
    });
    merged(&files, &memory).unwrap();
    assert_eq!((went(&memory).len(), held()), (1, 1));
    drop(memory);
    assert_eq!(held(), 0, "made");

    let memory = short_once();
    merged(&files, &memory).unwrap_err();
    assert_eq!(held(), 1);
    drop(memory);
    assert_eq!(held(), 0, "refused");

    let memory = short_once();
    let died = std::thread::spawn(move || {
        memory.let_go(1);
        panic!("a merge that dies");
    });
    assert!(died.join().is_err());
    assert_eq!(held(), 0, "panicked");

    let (a, b) = (short_once(), short_once());
    a.let_go(1);
    a.let_go(1);
    b.let_go(1);
    assert_eq!(held(), 2);
    drop(a);
    assert_eq!(held(), 1);
    drop(b);
    assert_eq!(held(), 0, "both");
    worker.stop();
    crate::testing::remove_dir_retry(&dir);
}
