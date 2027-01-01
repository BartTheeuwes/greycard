//! What a run of HDR merges holds, one after another, against what one is
//! asked for (`merge::room`): a merge lets its frames go before the next
//! begins, so a run of many wants the memory of one. Counted by the
//! allocator; a binary of its own, since the count is the whole
//! process's.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use greycard_core::merge::Noise;
use greycard_core::merge::testing::{mosaic, write_dng};
use greycard_edit::Edit;
use greycard_engine::merge::{Deghost, Options, hdr};
use greycard_engine::walk::NoModels;

struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn grown(by: usize) {
    let now = LIVE.fetch_add(by, Ordering::SeqCst) + by;
    PEAK.fetch_max(now, Ordering::SeqCst);
}

/// The merge's try of the allocator, larger than all of the merge at this
/// size, is not counted.
fn counted(size: usize) -> bool {
    size != greycard_ai::ram::PROBE
}

// The default `alloc_zeroed` goes through `alloc`.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's contract, passed on.
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() && counted(layout.size()) {
            grown(layout.size());
        }
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller's contract, passed on.
        unsafe { System.dealloc(ptr, layout) };
        if counted(layout.size()) {
            LIVE.fetch_sub(layout.size(), Ordering::SeqCst);
        }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: the caller's contract, passed on.
        let p = unsafe { System.realloc(ptr, layout, new_size) };
        if !p.is_null() {
            // Grown where it is, as `hdr_room.rs` counts it.
            if new_size >= layout.size() {
                grown(new_size - layout.size());
            } else {
                LIVE.fetch_sub(layout.size() - new_size, Ordering::SeqCst);
            }
        }
        p
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

#[test]
fn a_run_of_merges_holds_what_one_is_asked_for() {
    let (w, h) = (960, 640);
    let dir = std::env::temp_dir().join(format!("greycard-hdr-memory-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let files: Vec<_> = [(1.0 / 3.8, (1, 400)), (1.0, (1, 100)), (3.8, (1, 25))]
        .into_iter()
        .enumerate()
        .map(|(k, (gain, shutter))| {
            let path = dir.join(format!("IMG_{k}.dng"));
            let samples = mosaic(w, h, gain, Noise::ASSUMED, 9 + k as u64);
            write_dng(&path, samples, w, h, shutter, "Bracket");
            path
        })
        .collect();
    // Each beside the last, and what it was asked for. The deghosting's
    // lists are off: nearly empty here, they are reckoned full.
    let options = Options {
        deghost: Deghost::Off,
        ..Options::default()
    };
    let merge = || {
        hdr(&files, &Edit::default(), &options, &mut NoModels, &|_| ())
            .unwrap()
            .wants_bytes as usize
    };
    // The pool's threads and the tables made once, out of the way.
    merge();
    let live = LIVE.load(Ordering::SeqCst);
    PEAK.store(live, Ordering::SeqCst);
    let wants = merge();
    let one = PEAK.load(Ordering::SeqCst) - live;
    for _ in 0..4 {
        assert_eq!(merge(), wants);
    }
    let run = PEAK.load(Ordering::SeqCst) - live;
    let left = LIVE.load(Ordering::SeqCst).saturating_sub(live);
    greycard_core::testing::remove_dir_retry(&dir);
    println!("asked {wants}; one held {one}, a run of five {run}, {left} left after");
    assert!(run <= wants, "{run} held by the run, {wants} asked for one");
    assert!(2 * one > wants, "{one} held by one: two would fit {wants}");
    // A frame walked is three floats a pixel.
    let frame = w * h * 3 * size_of::<f32>();
    assert!(left < frame / 2, "{left} still held after the run");
}
