//! What a focus stack is reckoned to want (`merge::focus::wants`)
//! against what it holds, counted by the allocator from its first frame
//! to its file, by each demosaic that holds its own: made-up frames on
//! the Bayer mosaic and the X-Trans one. The reckoning refuses a stack
//! the machine has not the memory for, so it may not be under what is
//! held. A binary of its own, since the count is the whole process's.

use std::alloc::{GlobalAlloc, Layout, System};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use greycard_core::merge::Noise;
use greycard_core::merge::testing::{
    mosaic_of, scene, write_dng, write_merged, write_xtrans_dng, xtrans_mosaic_of,
};
use greycard_edit::{Demosaic, Edit};
use greycard_engine::merge::focus::{Options, stack, wants};
use greycard_engine::merge::room::Develop;
use greycard_engine::walk::NoModels;

/// Every byte the process has live, and the most it has had since the
/// mark was last reset.
struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn grown(by: usize) {
    let now = LIVE.fetch_add(by, Ordering::SeqCst) + by;
    PEAK.fetch_max(now, Ordering::SeqCst);
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's contract, passed on.
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            grown(layout.size());
        }
        p
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's contract, passed on.
        let p = unsafe { System.alloc_zeroed(layout) };
        if !p.is_null() {
            grown(layout.size());
        }
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Ordering::SeqCst);
        // SAFETY: the caller's contract, passed on.
        unsafe { System.dealloc(ptr, layout) };
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: the caller's contract, passed on.
        let p = unsafe { System.realloc(ptr, layout, new_size) };
        if p.is_null() {
            return p;
        }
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

/// What a frame is of.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Of {
    Bayer,
    XTrans,
    /// Already demosaiced.
    Linear,
}

/// The most the stack of `n` frames holds over what was held before it.
fn stacked(n: usize, (w, h): (usize, usize), of: Of, demosaic: Demosaic) -> u64 {
    let dir: PathBuf =
        std::env::temp_dir().join(format!("greycard-focus-memory-{}", std::process::id()));
    greycard_core::testing::remove_dir_retry(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let files: Vec<PathBuf> = (0..n)
        .map(|k| {
            let path = dir.join(format!("IMG_{k}.dng"));
            let light = |x: usize, y: usize, c: usize| scene(x, y, c, w, h);
            let seed = 9 + k as u64;
            if of == Of::XTrans {
                let samples = xtrans_mosaic_of(w, h, 1.0, Noise::ASSUMED, seed, light);
                write_xtrans_dng(&path, samples, w, h, (1, 100), "Stack");
                return path;
            }
            let samples = mosaic_of(w, h, 1.0, Noise::ASSUMED, seed, light);
            write_dng(&path, samples, w, h, (1, 100), "Stack");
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
    // The readers' pooled buffer had before the count, as in `hdr_room.rs`.
    greycard_core::decode::probe_path(&files[0]).unwrap();
    let live = LIVE.load(Ordering::SeqCst);
    PEAK.store(live, Ordering::SeqCst);
    stack(&files, &edit, &Options::default(), &mut NoModels, &|_| {}).unwrap();
    let held = PEAK.load(Ordering::SeqCst) - live;
    greycard_core::testing::remove_dir_retry(&dir);
    held as u64
}

/// By each demosaic the stack is within what it is reckoned to want, and
/// Mimizan's is more than half of it. What each thread works in, up to
/// 3 MB, is a large part of a frame this small, and none to speak of in
/// a real one, as in `pano_memory.rs`.
#[test]
fn a_stack_holds_what_it_is_reckoned_to() {
    let threads = 3_000_000 * rayon::current_num_threads() as u64;
    let default = Demosaic::default();
    let (small, tiny) = ((960, 640), (480, 320));
    // The threads and the tables made once, out of the way.
    stacked(2, small, Of::Bayer, default);
    for (n, size, of, demosaic, develop) in [
        (3, small, Of::Bayer, default, Develop::Demosaic),
        (3, small, Of::Bayer, Demosaic::Rcd, Develop::Demosaic),
        (3, small, Of::Linear, default, Develop::Linear),
        (3, small, Of::XTrans, default, Develop::Demosaic),
        (2, tiny, Of::XTrans, Demosaic::Mimizan, Develop::Mimizan),
        (
            2,
            tiny,
            Of::XTrans,
            Demosaic::MimizanBilinear,
            Develop::Mimizan,
        ),
    ] {
        let pixels = size.0 * size.1;
        let held = stacked(n, size, of, demosaic);
        let wants = wants(n, pixels, develop, false);
        println!(
            "{n} {of:?} by {demosaic:?}: reckoned {:.0} bytes a pixel, held {:.0}",
            wants as f64 / pixels as f64,
            held as f64 / pixels as f64
        );
        assert!(
            held <= wants + threads,
            "{of:?}, {demosaic:?}: {held} held, {wants} reckoned"
        );
        if develop == Develop::Mimizan {
            assert!(
                2 * held > wants,
                "{demosaic:?}: {held} held, {wants} reckoned"
            );
        }
    }
}
