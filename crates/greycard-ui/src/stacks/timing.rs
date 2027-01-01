//! How long the window's thread is held by taking many stacks apart with
//! the carried copies on, and by putting them back: timed, not judged.
//!
//! `GREYCARD_STACK_TIMING` names a folder on the disk to time (the
//! system's temporary folder may be memory, where a sync is free);
//! `GREYCARD_STACK_COUNTS` the counts, "200,5000" for none;
//! `GREYCARD_STACK_APART` how many of them to take apart, all for none.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use greycard_library::collections::{Reference, hint_of};

use super::Store;

#[test]
#[ignore = "a timing, for a person to read"]
fn many_stacks_taken_apart_with_carried_copies() {
    let var = |name: &str| std::env::var(name).ok();
    let counts = var("GREYCARD_STACK_COUNTS").unwrap_or("200,5000".into());
    let most: usize = var("GREYCARD_STACK_APART").map_or(usize::MAX, |n| n.parse().unwrap());
    for n in counts.split(',').map(|n| n.parse::<usize>().unwrap()) {
        let dir = match var("GREYCARD_STACK_TIMING") {
            Some(d) => PathBuf::from(d).join(format!("{}-{n}", std::process::id())),
            None => crate::testing::scratch_dir("stacks-timing").to_path_buf(),
        };
        let (collections, shoot) = (dir.join("collections"), dir.join("shoot"));
        std::fs::create_dir_all(&shoot).unwrap();
        let files: Vec<PathBuf> = (0..n * 3)
            .map(|i| shoot.join(format!("x{i:05}.tif")))
            .collect();
        let refs = files.chunks(3).map(|some| {
            some.iter()
                .map(|p| Reference {
                    hash: format!("{:064x}", p.as_os_str().len()),
                    hint: hint_of(p),
                    version: None,
                })
                .collect()
        });
        let mut store = Store::load(greycard_library::stacks::dir_in(&collections));
        let ids = store.make_all(refs.collect()).0;
        // The carrier's record that each was written to the shoot, and
        // not the five thousand writes that would make it.
        let written: serde_json::Map<String, serde_json::Value> = ids
            .iter()
            .map(|id| {
                let at = serde_json::json!({"rev": "0".repeat(64), "folders": [shoot]});
                (id.clone(), at)
            })
            .collect();
        let state = serde_json::json!({"version": 1, "written": written, "gone": []});
        let kept = collections.join(crate::carried::DIR);
        std::fs::create_dir_all(&kept).unwrap();
        std::fs::write(kept.join("state.json"), state.to_string()).unwrap();
        store.carrier = Some(Arc::new(crate::carried::Carrier::start(&collections, None)));

        let mut store = store.threaded(|| {});
        let apart = n.min(most);
        let started = Instant::now();
        let step = store.unstack_all(ids.iter().take(apart).map(String::as_str));
        eprintln!(
            "{n} stacks, {apart} taken apart: {:?} held",
            started.elapsed()
        );
        store.wait();
        eprintln!("  on the disk after {:?}", started.elapsed());
        let started = Instant::now();
        store.step_back(&step);
        eprintln!("  put back: {:?} held", started.elapsed());
        store.wait();
        eprintln!("  on the disk after {:?}", started.elapsed());
        assert_eq!(store.list.len(), n);
        // The carrier's own writes over before the folder goes.
        let carrier = store.carrier.take().unwrap();
        carrier.wait(std::time::Duration::from_secs(600));
        drop(store);
        greycard_core::testing::remove_dir_retry(&dir);
    }
}
