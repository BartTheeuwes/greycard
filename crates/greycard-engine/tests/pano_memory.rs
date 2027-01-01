//! What a panorama's blend is reckoned to want (`merge::pano::wants`)
//! against what it holds, counted by the allocator from the frames'
//! placing to the file: made-up frames turned about the lens, laid on a
//! cylinder. The reckoning refuses a panorama the machine has not the
//! memory for, so it may not be under what is held, nor far over it.
//! Beside it the same with an allocator that keeps what it is given back
//! (`wants_kept`), as the Mac's seems to, which the count makes a model
//! of. And the same of the walk before it (`walk_wants`), by the
//! demosaics that hold unlike amounts. A binary of its own, since the
//! count is the whole process's, and its tests one at a time.

use std::alloc::{GlobalAlloc, Layout, System};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use greycard_core::merge::Noise;
use greycard_core::merge::testing::{
    mosaic_of, turned, write_dng_shot, write_xtrans_dng, xtrans_mosaic_of,
};
use greycard_edit::{Demosaic, Edit};
use greycard_engine::merge::Step;
use greycard_engine::merge::pano::{Options, pano, walk_wants};
use greycard_engine::merge::room::Develop;
use greycard_engine::walk::NoModels;

/// Blocks from this size are the model's to keep: a frame here is a
/// hundred and sixtieth of 102 MP, and a megabyte there is this.
const LARGE: usize = 8 << 10;

/// The most blocks the model holds of a kind.
const MOST: usize = 1 << 14;

/// An allocator that keeps every large block it is given back, and hands
/// one out again only for a request of over half its size, whole: the
/// free blocks' sizes, those handed out and where, and the bytes it has
/// had of the system. Plain loops, since every allocation runs them, in
/// a debug build too.
struct Keeping {
    free: [usize; MOST],
    free_count: usize,
    out: [(usize, usize); MOST],
    out_count: usize,
    had: usize,
}

static KEEPING: Mutex<Keeping> = Mutex::new(Keeping {
    free: [0; MOST],
    free_count: 0,
    out: [(0, 0); MOST],
    out_count: 0,
    had: 0,
});

/// The model's lock, whatever a test that failed under it left. Nothing
/// under it allocates.
fn keeping() -> MutexGuard<'static, Keeping> {
    KEEPING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A block handed out at `at` for `size` bytes: the smallest free one
/// that serves, or a new one.
fn asked(at: *mut u8, size: usize) {
    if size < LARGE {
        return;
    }
    let mut k = keeping();
    let k = &mut *k;
    let mut best = usize::MAX;
    let mut block = usize::MAX;
    let mut i = 0;
    while i < k.free_count {
        let of = k.free[i];
        if of >= size && of - size < size && of < block {
            best = i;
            block = of;
        }
        i += 1;
    }
    if best == usize::MAX {
        block = size;
        k.had += size;
    } else {
        k.free_count -= 1;
        k.free[best] = k.free[k.free_count];
    }
    // Past a table's end a block is lost, and the next like it is had
    // anew: the count is then over, never under.
    if k.out_count < MOST {
        k.out[k.out_count] = (at as usize, block);
        k.out_count += 1;
    }
}

/// The size of the block handed out at `at`, no longer there: called
/// before the system has its place back, when another may be handed out
/// at it. [`given_back`] then frees it.
fn leaving(at: *mut u8, size: usize) -> Option<usize> {
    if size < LARGE {
        return None;
    }
    let mut k = keeping();
    let k = &mut *k;
    let mut i = k.out_count;
    while i > 0 {
        i -= 1;
        if k.out[i].0 == at as usize {
            let block = k.out[i].1;
            k.out_count -= 1;
            k.out[i] = k.out[k.out_count];
            return Some(block);
        }
    }
    None
}

fn given_back(block: Option<usize>) {
    if let Some(size) = block {
        let mut k = keeping();
        let k = &mut *k;
        if k.free_count < MOST {
            k.free[k.free_count] = size;
            k.free_count += 1;
        }
    }
}

/// Every byte the process has live, and the most it has had since the
/// mark was last reset.
struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn grown(by: usize) {
    let now = LIVE.fetch_add(by, Ordering::SeqCst) + by;
    PEAK.fetch_max(now, Ordering::SeqCst);
}

/// The merge's try of the allocator is not the blend's, and larger than
/// all of it at this size.
fn counted(layout: &Layout) -> bool {
    layout.size() != greycard_ai::ram::PROBE
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's contract, passed on.
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() && counted(&layout) {
            grown(layout.size());
            asked(p, layout.size());
        }
        p
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's contract, passed on.
        let p = unsafe { System.alloc_zeroed(layout) };
        if !p.is_null() && counted(&layout) {
            grown(layout.size());
            asked(p, layout.size());
        }
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if counted(&layout) {
            LIVE.fetch_sub(layout.size(), Ordering::SeqCst);
            given_back(leaving(ptr, layout.size()));
        }
        // SAFETY: the caller's contract, passed on.
        unsafe { System.dealloc(ptr, layout) };
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let old = leaving(ptr, layout.size());
        // SAFETY: the caller's contract, passed on.
        let p = unsafe { System.realloc(ptr, layout, new_size) };
        if p.is_null() {
            // The old block stands, lost to the model: the merge fails.
            return p;
        }
        // Grown where it is as the live bytes have it; moved as the model
        // has it, the new block had before the old one goes.
        asked(p, new_size);
        given_back(old);
        if new_size >= layout.size() {
            grown(new_size - layout.size());
        } else {
            LIVE.fetch_sub(layout.size() - new_size, Ordering::SeqCst);
        }
        p
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// Held by each test: the counts are the whole process's.
static ALONE: Mutex<()> = Mutex::new(());

const W: usize = 960;
const H: usize = 640;
/// 30 mm on a full-frame sensor 960 pixels wide.
const FOCAL: f64 = 800.0;

fn lenses() -> Arc<greycard_lens::Database> {
    let mut db = greycard_lens::Database::default();
    db.read_xml(
        "<lensdatabase version=\"2\"><camera><maker>Synthetic</maker><model>Pano</model>\
         <mount>None</mount><cropfactor>1</cropfactor></camera></lensdatabase>",
    )
    .unwrap();
    Arc::new(db)
}

/// What the blend of `n` frames `step` radians apart is reckoned to want
/// and what it held, each over what was held when they were placed: the
/// most live at once, and what the model that keeps had by the end.
struct Merged {
    wants: u64,
    held: u64,
    wants_kept: u64,
    kept: u64,
}

fn merged(n: usize, step: f64) -> Merged {
    let dir: PathBuf =
        std::env::temp_dir().join(format!("greycard-pano-memory-{n}-{}", std::process::id()));
    greycard_core::testing::remove_dir_retry(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let files: Vec<PathBuf> = (0..n)
        .map(|k| {
            let path = dir.join(format!("IMG_{k}.dng"));
            let yaw = (k as f64 - (n - 1) as f64 / 2.0) * step;
            let samples = mosaic_of(W, H, 1.0, Noise::ASSUMED, 40 + k as u64, |x, y, c| {
                turned(x, y, c, W, H, FOCAL, yaw)
            });
            write_dng_shot(&path, samples, (W, H), (1, 100), 100, "Pano", Some(30));
            path
        })
        .collect();
    // As a process of its own: the merge before left nothing to reuse.
    keeping().free_count = 0;
    let before = AtomicUsize::new(0);
    let had_before = AtomicUsize::new(0);
    let report = pano(
        &files,
        &Edit::default(),
        &Options {
            lenses: Some(lenses()),
            ..Options::default()
        },
        &mut NoModels,
        &|s: Step| {
            if s == Step::Placing {
                let live = LIVE.load(Ordering::SeqCst);
                before.store(live, Ordering::SeqCst);
                PEAK.store(live, Ordering::SeqCst);
                had_before.store(keeping().had, Ordering::SeqCst);
            }
        },
    )
    .unwrap();
    let held = PEAK.load(Ordering::SeqCst) - before.load(Ordering::SeqCst);
    let kept = keeping().had - had_before.load(Ordering::SeqCst);
    greycard_core::testing::remove_dir_retry(&dir);
    Merged {
        wants: report.wants_bytes,
        held: held as u64,
        wants_kept: report.wants_kept_bytes,
        kept: kept as u64,
    }
}

/// Few frames and many, a little overlap and nearly all of it: what is
/// held is within what was reckoned, and more than two thirds of it.
/// With an allocator that keeps what it is given back more is held than
/// the plain reckoning has, and it is within its own, and more than two
/// fifths of that: 0.50 to 0.72 of it, on one thread to thirty-two.
#[test]
fn a_blend_holds_what_it_is_reckoned_to() {
    let _alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
    for (n, step) in [(2, 0.45), (7, 0.45), (5, 0.12), (12, 0.45), (9, 0.3)] {
        let Merged {
            wants,
            held,
            wants_kept,
            kept,
        } = merged(n, step);
        println!(
            "{n} frames {step} apart: reckoned {:.1} MB, held {:.1} MB",
            wants as f64 / 1e6,
            held as f64 / 1e6
        );
        println!(
            "  kept what it frees: reckoned {:.1} MB, held {:.1} MB",
            wants_kept as f64 / 1e6,
            kept as f64 / 1e6
        );
        assert!(
            held <= wants,
            "{n} at {step}: {held} held, {wants} reckoned"
        );
        assert!(
            3 * held > 2 * wants,
            "{n} at {step}: {held} held, {wants} reckoned"
        );
        assert!(
            kept <= wants_kept && 5 * kept > 2 * wants_kept,
            "{n} at {step}: {kept} kept, {wants_kept} reckoned"
        );
        assert!(kept > held, "{n} at {step}: {kept} kept, {held} live");
    }
}

/// What the walk of two frames holds at its most, from the start to
/// their placing, by `demosaic` on the X-Trans mosaic or the Bayer one.
fn walked((w, h): (usize, usize), xtrans: bool, demosaic: Demosaic) -> u64 {
    let dir: PathBuf =
        std::env::temp_dir().join(format!("greycard-pano-walk-{}", std::process::id()));
    greycard_core::testing::remove_dir_retry(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let focal = FOCAL * w as f64 / W as f64;
    let files: Vec<PathBuf> = (0..2)
        .map(|k| {
            let path = dir.join(format!("IMG_{k}.dng"));
            let light =
                |x: usize, y: usize, c: usize| turned(x, y, c, w, h, focal, k as f64 * 0.2 - 0.1);
            let seed = 40 + k as u64;
            if xtrans {
                let samples = xtrans_mosaic_of(w, h, 1.0, Noise::ASSUMED, seed, light);
                write_xtrans_dng(&path, samples, w, h, (1, 100), "Pano");
            } else {
                let samples = mosaic_of(w, h, 1.0, Noise::ASSUMED, seed, light);
                write_dng_shot(&path, samples, (w, h), (1, 100), 100, "Pano", Some(30));
            }
            path
        })
        .collect();
    // The readers' pooled buffer had before the count, as in `hdr_room.rs`.
    greycard_core::decode::probe_path(&files[0]).unwrap();
    let live = LIVE.load(Ordering::SeqCst);
    PEAK.store(live, Ordering::SeqCst);
    let held = AtomicUsize::new(0);
    pano(
        &files,
        &Edit {
            demosaic,
            ..Edit::default()
        },
        &Options {
            lenses: Some(lenses()),
            ..Options::default()
        },
        &mut NoModels,
        &|s: Step| {
            if s == Step::Placing {
                held.store(PEAK.load(Ordering::SeqCst) - live, Ordering::SeqCst);
            }
        },
    )
    .unwrap();
    greycard_core::testing::remove_dir_retry(&dir);
    held.into_inner() as u64
}

/// The walk is within what it is reckoned to want, Mimizan's too, and
/// Mimizan's is more than half of it. What each thread works in, up to
/// 3 MB, is the reserve's: a large part of a frame this small, and none
/// to speak of in a real one.
#[test]
fn a_walk_holds_what_it_is_reckoned_to() {
    let _alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
    let threads = 3_000_000 * rayon::current_num_threads() as u64;
    let default = Demosaic::default();
    // The threads and the tables made once, out of the way.
    walked((W, H), false, default);
    for (size, xtrans, demosaic, develop) in [
        ((W, H), false, default, Develop::Demosaic),
        ((W, H), false, Demosaic::Rcd, Develop::Demosaic),
        ((W, H), true, default, Develop::Demosaic),
        ((480, 320), true, Demosaic::Mimizan, Develop::Mimizan),
        (
            (480, 320),
            true,
            Demosaic::MimizanBilinear,
            Develop::Mimizan,
        ),
    ] {
        let pixels = size.0 * size.1;
        let held = walked(size, xtrans, demosaic);
        let wants = walk_wants(2, pixels, develop, None);
        println!(
            "a walk by {demosaic:?}, X-Trans {xtrans}: reckoned {:.0} bytes a pixel, held {:.0}",
            wants as f64 / pixels as f64,
            held as f64 / pixels as f64
        );
        assert!(
            held <= wants + threads,
            "{demosaic:?}: {held} held, {wants} reckoned"
        );
        if develop == Develop::Mimizan {
            assert!(
                2 * held > wants,
                "{demosaic:?}: {held} held, {wants} reckoned"
            );
        }
    }
}
