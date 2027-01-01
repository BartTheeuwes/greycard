//! What an HDR merge is reckoned to want (`merge::room`) against what it
//! holds, counted by the allocator from its first frame to its file:
//! made-up brackets, still, moved, and flickering, at two sizes. The
//! reckoning refuses a merge the machine has not the memory for, so it
//! may not be under what is held, nor far over it. Beside it the same
//! with an allocator that keeps what it is given back, as
//! `pano_memory.rs` models one, and with one that keeps it until it is
//! told to let it go. A binary of its own, since the count is
//! the whole process's; `RAYON_NUM_THREADS` moves the peak, and it is to
//! hold at any.

use std::alloc::{GlobalAlloc, Layout, System};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use greycard_core::merge::Noise;
use greycard_core::merge::testing::{
    mosaic_of, scene, write_dng, write_merged, write_xtrans_dng, xtrans_mosaic_of,
};
use greycard_edit::{Demosaic, Edit};
use greycard_engine::merge::{Deghost, Options, Step, hdr};
use greycard_engine::walk::NoModels;

/// Blocks from this size are the model's to keep: a frame here is a
/// hundred and sixtieth of 102 MP or a little more, and a megabyte there is this.
const LARGE: usize = 8 << 10;

/// The most blocks the model holds of a kind.
const MOST: usize = 1 << 14;

/// An allocator that keeps every large block it is given back, and hands
/// one out again only for a request of over half its size, whole: the
/// free blocks' sizes, those handed out and where, and the bytes it has
/// of the system now and has had at the most. Plain loops, since every allocation runs them, in
/// a debug build too.
struct Keeping {
    free: [usize; MOST],
    free_count: usize,
    out: [(usize, usize); MOST],
    out_count: usize,
    has: usize,
    most: usize,
}

impl Keeping {
    const NEW: Keeping = Keeping {
        free: [0; MOST],
        free_count: 0,
        out: [(0, 0); MOST],
        out_count: 0,
        has: 0,
        most: 0,
    };
}

/// One that keeps every block, and one that gives back what it has free
/// when it is told to ([`told`]).
static KEEPING: [Mutex<Keeping>; 2] = [const { Mutex::new(Keeping::NEW) }; 2];

/// A model's lock, whatever a test that failed under it left. Nothing
/// under it allocates.
fn keeping(model: usize) -> MutexGuard<'static, Keeping> {
    KEEPING[model]
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// The second model told to give back what it has free, as the merge
/// tells the allocator (`greycard_ai::runtime::trim_heap`).
fn told() {
    let mut k = keeping(1);
    let k = &mut *k;
    let mut i = 0;
    while i < k.free_count {
        k.has -= k.free[i];
        i += 1;
    }
    k.free_count = 0;
}

/// A block handed out at `at` for `size` bytes: the smallest free one
/// that serves, or a new one.
fn asked(at: *mut u8, size: usize) {
    if size < LARGE {
        return;
    }
    for model in 0..2 {
        let mut k = keeping(model);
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
            k.has += size;
            k.most = k.most.max(k.has);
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
}

/// The size of the block handed out at `at` in each model, no longer
/// there: called before the system has its place back, when another may
/// be handed out at it. [`given_back`] then frees it.
fn leaving(at: *mut u8, size: usize) -> [Option<usize>; 2] {
    let mut blocks = [None; 2];
    if size < LARGE {
        return blocks;
    }
    for (model, block) in blocks.iter_mut().enumerate() {
        let mut k = keeping(model);
        let k = &mut *k;
        let mut i = k.out_count;
        while i > 0 {
            i -= 1;
            if k.out[i].0 == at as usize {
                *block = Some(k.out[i].1);
                k.out_count -= 1;
                k.out[i] = k.out[k.out_count];
                break;
            }
        }
    }
    blocks
}

fn given_back(blocks: [Option<usize>; 2]) {
    for (model, block) in blocks.into_iter().enumerate() {
        if let Some(size) = block {
            let mut k = keeping(model);
            let k = &mut *k;
            if k.free_count < MOST {
                k.free[k.free_count] = size;
                k.free_count += 1;
            }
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

/// What a bracket's frames are of.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Of {
    /// A tripod's: nothing moves.
    Still,
    /// A hand's: each frame moved on the last.
    Moved,
    /// A tripod's whose light changes all over between the frames, so the
    /// deghosting sets aside nearly every pixel of each.
    Flicker,
    /// [`Of::Still`] on the X-Trans mosaic.
    XTrans,
    /// Frames already demosaiced.
    Linear,
}

/// What frame `k`'s light is over the scene's in a block: one of three,
/// so no exposure puts two frames level.
fn flicker(x: usize, y: usize, k: usize) -> f32 {
    let mut h = (x * 0x9E37 + y * 0x79B9 + k * 0x7F4A + 1) as u32;
    h = (h ^ (h >> 15)).wrapping_mul(0x85EB_CA6B);
    h ^= h >> 13;
    [0.4, 1.0, 2.5][(h % 3) as usize]
}

/// What a merge was reckoned to want and what it held over what was held
/// before it, the most live at once, and the same of the model that
/// keeps and of the one that is told.
struct Merged {
    wants: u64,
    held: u64,
    wants_kept: u64,
    kept: u64,
    wants_told: u64,
    told: u64,
}

fn merged(
    n: usize,
    (w, h): (usize, usize),
    of: Of,
    deghost: Deghost,
    demosaic: Demosaic,
) -> Merged {
    let dir: PathBuf =
        std::env::temp_dir().join(format!("greycard-hdr-room-{}", std::process::id()));
    greycard_core::testing::remove_dir_retry(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let files: Vec<PathBuf> = (0..n)
        .map(|k| {
            let path = dir.join(format!("IMG_{k}.dng"));
            // A stop a frame, five at the most, and round again.
            let stop = k % 5;
            let gain = 2f32.powi(stop as i32 - 2);
            let light = |x: usize, y: usize, c: usize| match of {
                Of::Moved => scene(x + 4 * k, y + 2 * k, c, w, h),
                Of::Flicker => flicker(x / 4, y / 4, k) * scene(x, y, c, w, h),
                _ => scene(x, y, c, w, h),
            };
            let shutter = (1, 1600 >> stop);
            let seed = 9 + k as u64;
            if of == Of::XTrans {
                let samples = xtrans_mosaic_of(w, h, gain, Noise::ASSUMED, seed, light);
                write_xtrans_dng(&path, samples, w, h, shutter, "Bracket");
                return path;
            }
            let samples = mosaic_of(w, h, gain, Noise::ASSUMED, seed, light);
            write_dng(&path, samples, w, h, shutter, "Bracket");
            if of == Of::Linear {
                let linear = dir.join(format!("LIN_{k}.dng"));
                write_merged(&path, &linear);
                return linear;
            }
            path
        })
        .collect();
    let edit = Edit {
        demosaic,
        ..Edit::default()
    };
    // The readers' pooled buffer, 16 MiB of pages hardly touched, had
    // before the count: it goes after 30 s unused, a slow case's time.
    greycard_core::decode::probe_path(&files[0]).unwrap();
    // As a process of its own: the merge before left nothing to reuse.
    let had = [0, 1].map(|model| {
        let mut k = keeping(model);
        k.free_count = 0;
        k.most = k.has;
        k.has
    });
    let live = LIVE.load(Ordering::SeqCst);
    PEAK.store(live, Ordering::SeqCst);
    let report = hdr(
        &files,
        &edit,
        &Options {
            deghost,
            ..Options::default()
        },
        &mut NoModels,
        // Where the merge has just told the allocator: after the
        // reference, after each frame, and before the writing.
        &|s: Step| match s {
            Step::Frame { index, .. } if index > 1 => told(),
            Step::Writing => told(),
            _ => (),
        },
    )
    .unwrap();
    let held = PEAK.load(Ordering::SeqCst) - live;
    let [kept, told] = [0, 1].map(|model| keeping(model).most - had[model]);
    greycard_core::testing::remove_dir_retry(&dir);
    let made = Merged {
        wants: report.wants_bytes,
        held: held as u64,
        wants_kept: report.wants_kept_bytes,
        kept: kept as u64,
        wants_told: report.wants_until_told_bytes,
        told: told as u64,
    };
    let a_pixel = |bytes: u64| bytes as f64 / (w * h) as f64;
    println!(
        "{n} {of:?} of {w}x{h}, deghosting {deghost:?}, {demosaic:?}: reckoned {:.0} bytes a \
         pixel, held {:.0}; kept what it frees: reckoned {:.0}, held {:.0}; until told: \
         reckoned {:.0}, held {:.0}",
        a_pixel(made.wants),
        a_pixel(made.held),
        a_pixel(made.wants_kept),
        a_pixel(made.kept),
        a_pixel(made.wants_told),
        a_pixel(made.told),
    );
    made
}

/// For Mimizan, which is slow.
const TINY: (usize, usize) = (480, 320);
const SMALL: (usize, usize) = (960, 640);
const LARGE_FRAME: (usize, usize) = (1440, 960);

/// Few frames and many, still and moved, on each mosaic and none, at two
/// sizes: what is held is within what was reckoned. Where the
/// deghosting's lists are off, or nearly as full as they are reckoned,
/// it is more than half of it. It is less where they are nearly empty,
/// since nothing says so before the frames are read, and on many threads
/// with a demosaic that works in less than AMaZE does.
#[test]
fn a_bracket_holds_what_it_is_reckoned_to() {
    let default = Demosaic::default();
    // The threads and the tables made once, out of the way.
    merged(2, SMALL, Of::Still, Deghost::Off, default);
    for (n, size, of, deghost, demosaic, close) in [
        (2, SMALL, Of::Still, Deghost::Off, default, true),
        (7, SMALL, Of::Still, Deghost::Off, default, true),
        (3, LARGE_FRAME, Of::Still, Deghost::Off, default, true),
        (3, LARGE_FRAME, Of::Moved, Deghost::Auto, default, true),
        (3, SMALL, Of::Moved, Deghost::On, default, false),
        (3, SMALL, Of::Flicker, Deghost::Auto, default, true),
        (2, SMALL, Of::Still, Deghost::Off, Demosaic::Rcd, false),
        (2, SMALL, Of::XTrans, Deghost::Off, default, false),
        (2, TINY, Of::XTrans, Deghost::Off, Demosaic::Mimizan, false),
        (2, SMALL, Of::Linear, Deghost::Off, default, false),
    ] {
        let Merged {
            wants,
            held,
            wants_kept,
            kept,
            wants_told,
            told,
        } = merged(n, size, of, deghost, demosaic);
        let what = format!("{n} {of:?} at {size:?}, {demosaic:?}");
        assert!(held <= wants, "{what}: {held} held, {wants} reckoned");
        assert!(
            kept <= wants_kept,
            "{what}: {kept} kept, {wants_kept} reckoned"
        );
        assert!(
            told <= wants_told && wants_told <= wants_kept,
            "{what}: {told} kept until told, {wants_told} reckoned"
        );
        if close {
            assert!(2 * held > wants, "{what}: {held} held, {wants} reckoned");
            assert!(
                5 * kept > 2 * wants_kept,
                "{what}: {kept} kept, {wants_kept} reckoned"
            );
        }
    }
}
