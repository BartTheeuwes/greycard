//! Compress history: what it makes of a history, what it leaves where
//! it is, its undo, and the join of a compressed copy with copies that
//! still have the steps it took out.

use std::path::{Path, PathBuf};

use super::{Compared, Side, Stamp, compare, join, join_check, state_ids};
use crate::setting::moved;
use crate::{Adjustment, Edit, Exported, Placement, Sidecar};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "greycard-compress-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The default edit at an Exposure, a Shadows, and a Saturation.
fn look(exposure: f32, shadows: f32, saturation: f32) -> Edit {
    let mut e = Edit::default();
    e.light.exposure = exposure;
    e.light.tone.shadows = shadows;
    e.color.saturation = saturation;
    e
}

fn save(s: &mut Sidecar, raw: &Path, at: u64, host: &str) {
    s.save_unchecked_stamped(
        raw,
        Placement::Beside,
        &Stamp {
            at,
            host: host.into(),
        },
    )
    .unwrap();
}

fn reread(raw: &Path) -> Sidecar {
    Sidecar::read_as_file(&Sidecar::path_for(raw)).unwrap()
}

/// Every state's Exposure, Shadows, and Saturation, the current last.
fn looks(s: &Sidecar) -> Vec<(f32, f32, f32)> {
    let of = |e: &Edit| (e.light.exposure, e.light.tone.shadows, e.color.saturation);
    s.history
        .iter()
        .map(|s| of(s.edit()))
        .chain([of(s.current())])
        .collect()
}

/// Exposure, Shadows, Exposure, Saturation, Shadows, Exposure: the
/// six steps of the issue.
fn interleaved() -> Sidecar {
    let mut s = Sidecar::default();
    for (e, c, x) in [
        (1.0, 0.0, 0.0),
        (1.0, 0.2, 0.0),
        (2.0, 0.2, 0.0),
        (2.0, 0.2, 0.3),
        (2.0, 0.4, 0.3),
        (3.0, 0.4, 0.3),
    ] {
        s.record(look(e, c, x));
    }
    s
}

/// The six steps come out as three, one a setting, in the order each
/// setting last moved: Saturation, Shadows, Exposure. The current
/// state, its id, and the first state are as they were, and each state
/// taken out leaves a tombstone.
#[test]
fn interleaved_steps_come_out_one_a_setting_in_the_order_each_last_moved() {
    let mut s = interleaved();
    s.fill_ids();
    let before = s.clone();
    assert!(s.can_compress_history(&[]));
    assert!(s.compress_history(&[]));
    assert_eq!(
        looks(&s),
        [
            (0.0, 0.0, 0.0),
            (0.0, 0.0, 0.3),
            (0.0, 0.4, 0.3),
            (3.0, 0.4, 0.3)
        ]
    );
    let states: Vec<&Edit> = s
        .history
        .iter()
        .map(|s| s.edit())
        .chain([s.current()])
        .collect();
    for pair in states.windows(2) {
        assert_eq!(moved(pair[0], pair[1]).len(), 1, "one setting a step");
    }
    assert_eq!(s.history[0], before.history[0]);
    assert_eq!(s.current_id(), before.current_id());
    // Each new state hangs off the one before it.
    for pair in s.history.windows(2) {
        assert_eq!(pair[1].parent(), pair[0].id());
    }
    let gone: Vec<String> = state_ids(&before)[1..before.history.len()].to_vec();
    let mut laid: Vec<&String> = s.cleared.keys().collect();
    laid.sort();
    let mut want: Vec<&String> = gone.iter().collect();
    want.sort();
    assert_eq!(laid, want);
    // Once is enough.
    assert!(!s.can_compress_history(&[]));
    assert!(!s.compress_history(&[]));
}

/// A history with one step a setting already, or too short to have a
/// run, has nothing to compress.
#[test]
fn a_history_of_one_step_a_setting_has_nothing_to_compress() {
    let mut s = Sidecar::default();
    assert!(!s.can_compress_history(&[]));
    s.record(look(1.0, 0.0, 0.0));
    assert!(!s.can_compress_history(&[]));
    s.record(look(1.0, 0.2, 0.0));
    s.record(look(1.0, 0.2, 0.3));
    assert!(!s.can_compress_history(&[]));
    assert!(!s.compress_history(&[]));
}

/// A setting moved and brought back where it started goes with its
/// steps.
#[test]
fn a_setting_brought_back_where_it_started_goes() {
    let mut s = Sidecar::default();
    s.record(look(1.0, 0.0, 0.0));
    s.record(look(0.0, 0.0, 0.0));
    s.record(look(0.0, 0.2, 0.0));
    assert!(s.compress_history(&[]));
    assert_eq!(looks(&s), [(0.0, 0.0, 0.0), (0.0, 0.2, 0.0)]);
}

/// A step with words of its own (a preset), a state an export was made
/// from, a state a job holds, and a mask added each stay where they
/// are, the state before them too; the runs between are compressed
/// apart.
#[test]
fn steps_with_words_records_jobs_and_masks_added_stay_where_they_are() {
    // A preset.
    let mut s = Sidecar::default();
    s.record(look(1.0, 0.0, 0.0));
    s.record(look(2.0, 0.0, 0.0));
    s.record_as(look(2.0, 0.5, 0.5), Some("Preset: Night".into()));
    s.record(look(3.0, 0.5, 0.5));
    s.record(look(4.0, 0.5, 0.5));
    assert!(s.compress_history(&[]));
    assert_eq!(
        looks(&s),
        [
            (0.0, 0.0, 0.0),
            (2.0, 0.0, 0.0),
            (2.0, 0.5, 0.5),
            (4.0, 0.5, 0.5)
        ]
    );
    assert_eq!(s.history[2].label(), Some("Preset: Night"));

    // An export, and a job's edit.
    for held in [false, true] {
        let mut s = Sidecar::default();
        s.record(look(1.0, 0.0, 0.0));
        s.record(look(2.0, 0.0, 0.0));
        let kept = s.current().clone();
        if !held {
            s.record_export(
                &kept,
                Exported {
                    file: "/out/IMG_0001.jpg".into(),
                    preset: None,
                    at: 1,
                    fingerprint: None,
                    bytes: None,
                    hash: None,
                },
            );
        }
        s.record(look(3.0, 0.0, 0.0));
        s.record(look(4.0, 0.0, 0.0));
        let jobs = if held { vec![kept] } else { Vec::new() };
        assert!(s.compress_history(&jobs));
        assert_eq!(
            looks(&s),
            [(0.0, 0.0, 0.0), (2.0, 0.0, 0.0), (4.0, 0.0, 0.0)],
            "held by a job: {held}"
        );
        assert_eq!(s.history[1].exports.len(), usize::from(!held));
    }

    // A mask added: the Exposures either side are not one run.
    let mut s = Sidecar::default();
    s.record(look(1.0, 0.0, 0.0));
    s.record(look(2.0, 0.0, 0.0));
    let mut masked = look(2.0, 0.0, 0.0);
    masked.adjustments.push(Adjustment {
        id: 1,
        ..Default::default()
    });
    s.record(masked.clone());
    masked.light.exposure = 3.0;
    s.record(masked.clone());
    masked.adjustments[0].look.light.exposure = 1.0;
    s.record(masked.clone());
    masked.light.exposure = 4.0;
    s.record(masked);
    assert!(s.compress_history(&[]));
    assert_eq!(
        looks(&s).iter().map(|l| l.0).collect::<Vec<_>>(),
        [0.0, 2.0, 2.0, 2.0, 4.0],
        "Original, 2 before the mask, the mask, its Exposure, then 4"
    );
}

/// What was undone stays to redo, and the snapshots stay.
#[test]
fn what_was_undone_and_the_snapshots_stay() {
    let mut s = interleaved();
    s.take_snapshot("Kept", 10);
    s.record(look(5.0, 0.4, 0.3));
    s.undo();
    let snapshots = s.snapshots.clone();
    assert!(s.compress_history(&[]));
    assert_eq!(s.redo.len(), 1);
    assert_eq!(s.snapshots, snapshots);
    assert!(s.redo());
    assert_eq!(s.current().light.exposure, 5.0);
}

/// Undo takes the compress back whole, tombstones and all; Redo does it
/// again as it was; a step after it makes Undo an ordinary one.
#[test]
fn undo_takes_a_compress_back_and_redo_does_it_again() {
    let mut s = interleaved();
    s.fill_ids();
    let before = s.clone();
    assert!(s.compress_history(&[]));
    let compressed = s.clone();
    let shape = |s: &Sidecar| {
        (
            looks(s),
            state_ids(s),
            s.cleared.keys().cloned().collect::<Vec<_>>(),
        )
    };
    for _ in 0..2 {
        assert!(s.can_undo());
        assert!(s.undo());
        assert_eq!(shape(&s), shape(&before));
        assert!(s.cleared.is_empty());
        assert!(s.can_redo());
        assert!(s.redo());
        assert_eq!(shape(&s), shape(&compressed));
    }
    // A step after the compress: Undo is that step's, and the compress
    // stays.
    s.record(look(9.0, 0.4, 0.3));
    assert!(s.undo());
    assert_eq!(shape(&s).0, shape(&compressed).0);
    assert!(s.undo());
    assert_eq!(looks(&s).len(), 3, "an ordinary step back");
}

/// An export and a hand-over whose jobs were still out at the compress
/// land on their state after it: Undo puts the history from before back
/// with the records on that state, and Redo puts the compressed one back
/// with them too. Records that land after the Undo are carried back by
/// the Redo the same way.
#[test]
fn records_landing_after_a_compress_stay_through_its_undo_and_redo() {
    let exported = |at: u64| Exported {
        file: format!("/out/IMG_{at}.jpg"),
        preset: None,
        at,
        fingerprint: None,
        bytes: None,
        hash: None,
    };
    let handed = |at: u64| crate::HandedOver {
        app: "Retoucher".into(),
        at,
    };
    let mut s = Sidecar::default();
    s.record(look(1.0, 0.0, 0.0));
    s.record(look(2.0, 0.0, 0.0));
    let kept = s.current().clone();
    s.record(look(2.0, 0.2, 0.0));
    s.record(look(3.0, 0.2, 0.0));
    s.record(look(3.0, 0.4, 0.0));
    let records = |s: &Sidecar| {
        let step = s
            .history
            .iter()
            .find(|st| *st.edit() == kept)
            .expect("the jobs' state stays");
        (step.exports.clone(), step.handed.clone())
    };
    // The jobs hold their state through the compress, and land after.
    assert!(s.compress_history(std::slice::from_ref(&kept)));
    let compressed = looks(&s);
    assert!(s.record_export(&kept, exported(1)));
    assert!(s.record_handed(&kept, handed(2)));
    let first = (vec![exported(1)], vec![handed(2)]);
    assert_eq!(records(&s), first);

    assert!(s.undo());
    assert!(looks(&s).len() > compressed.len(), "the steps back");
    assert_eq!(records(&s), first, "carried back by the Undo");
    // More land while the history from before is in place.
    assert!(s.record_export(&kept, exported(3)));
    assert!(s.record_handed(&kept, handed(4)));
    let all = (vec![exported(1), exported(3)], vec![handed(2), handed(4)]);
    assert_eq!(records(&s), all);

    assert!(s.redo());
    assert_eq!(looks(&s), compressed);
    assert_eq!(records(&s), all, "carried on by the Redo");
    // And back again, each record still once.
    assert!(s.undo());
    assert_eq!(records(&s), all);
}

/// Saved and read back, the compressed history is the file's, ids,
/// parents, and tombstones; its Undo was the session's.
#[test]
fn a_compress_saved_and_read_back_is_for_good() {
    let dir = scratch("for-good");
    let raw = dir.join("IMG_0001.CR3");
    let mut s = interleaved();
    assert!(s.compress_history(&[]));
    save(&mut s, &raw, 100, "desk");
    let back = reread(&raw);
    assert_eq!(looks(&back), looks(&s));
    assert_eq!(state_ids(&back), state_ids(&s));
    assert_eq!(back.cleared, s.cleared);
    for (a, b) in back.history.iter().zip(&s.history) {
        assert_eq!(a.parent(), b.parent());
    }
    let mut back = back;
    assert!(back.undo());
    assert_eq!(looks(&back).len(), 3, "an ordinary step back");
    greycard_core::testing::remove_dir_retry(&dir);
}

/// The interleaved history saved on the desk and copied to the laptop:
/// both read back.
fn two_places(dir: &Path) -> (Sidecar, Sidecar, PathBuf, PathBuf) {
    let desk = dir.join("desk").join("IMG_0001.CR3");
    let laptop = dir.join("laptop").join("IMG_0001.CR3");
    std::fs::create_dir_all(desk.parent().unwrap()).unwrap();
    std::fs::create_dir_all(laptop.parent().unwrap()).unwrap();
    let mut s = interleaved();
    save(&mut s, &desk, 100, "desk");
    std::fs::copy(Sidecar::path_for(&desk), Sidecar::path_for(&laptop)).unwrap();
    (reread(&desk), reread(&laptop), desk, laptop)
}

/// The routine case: the other copy untouched since. It is behind the
/// compressed one, which goes over it whole; a join either way is the
/// compress, with no state recorded again.
#[test]
fn a_compressed_copy_and_an_untouched_one_join_as_the_compress() {
    let dir = scratch("untouched");
    let (mut desk, laptop, desk_raw, _) = two_places(&dir);
    assert!(desk.compress_history(&[]));
    save(&mut desk, &desk_raw, 200, "desk");
    let desk = reread(&desk_raw);
    assert_eq!(compare(&laptop, &desk), Compared::Behind(Side::Local));
    assert_eq!(compare(&desk, &laptop), Compared::Behind(Side::Other));
    for j in [join(&desk, &laptop), join(&laptop, &desk)] {
        assert_eq!(looks(&j), looks(&desk));
        assert_eq!(state_ids(&j), state_ids(&desk));
    }
    join_check::check(&desk, &laptop);
    greycard_core::testing::remove_dir_retry(&dir);
}

/// The compressed copy's history in `j`, exactly: every state it holds,
/// in its order, each once, none it took out, and the tombstones with
/// it; and every state of `older` the compress did not take out still
/// there.
fn ends_compressed(j: &Sidecar, compressed: &Sidecar, older: &Sidecar, case: &str) {
    let held = state_ids(j);
    let mut once = held.clone();
    once.sort();
    once.dedup();
    assert_eq!(
        once.len(),
        held.len(),
        "{case}: a step doubled: {:?}",
        looks(j)
    );
    assert_eq!(held, state_ids(compressed), "{case}: {:?}", looks(j));
    assert_eq!(looks(j), looks(compressed), "{case}");
    assert_eq!(j.current(), compressed.current(), "{case}");
    assert_eq!(j.cleared, compressed.cleared, "{case}");
    for id in state_ids(older) {
        assert!(
            held.contains(&id) != compressed.cleared.contains_key(&id),
            "{case}: {id} lost, or back from the copy: {:?}",
            looks(j)
        );
    }
}

/// Issue 436: a copy compressed, then joined with an older copy that
/// still has every step, ends with the compressed history, no step lost
/// or doubled. The older copy untouched, as the archive's copy left
/// behind is, or with a rating of its own given before or after the
/// compress, so the two went their own ways and the archive joins them
/// rather than copy one over the other (`archive::compare_sidecars`).
/// Either way round, and again after the join is written to both as the
/// archive writes it, with the second join nothing new.
#[test]
fn a_compressed_copy_joined_with_an_older_uncompressed_one_ends_compressed() {
    for rated_at in [None, Some(150), Some(300)] {
        let case = format!("rated at {rated_at:?}");
        let dir = scratch("older");
        let (mut desk, mut laptop, desk_raw, laptop_raw) = two_places(&dir);
        assert_eq!(looks(&laptop).len(), 7);
        assert!(desk.compress_history(&[]));
        save(&mut desk, &desk_raw, 200, "desk");
        let desk = reread(&desk_raw);
        assert_eq!(looks(&desk).len(), 4, "{case}");
        if let Some(at) = rated_at {
            laptop.meta.rating = 3;
            save(&mut laptop, &laptop_raw, at, "laptop");
        }
        let laptop = reread(&laptop_raw);
        let rating = if rated_at.is_some() {
            3
        } else {
            desk.meta.rating
        };
        if rated_at.is_none() {
            assert_eq!(compare(&laptop, &desk), Compared::Behind(Side::Local));
        } else {
            assert_ne!(compare(&desk, &laptop), Compared::Behind(Side::Other));
        }
        for (j, way) in [
            (join(&desk, &laptop), "desk first"),
            (join(&laptop, &desk), "laptop first"),
        ] {
            ends_compressed(&j, &desk, &laptop, &format!("{case}, {way}"));
            assert_eq!(j.meta.rating, rating, "{case}, {way}");
        }
        join_check::check(&desk, &laptop);

        // The join written to both, as `archive::join_sidecars` does,
        // and the two met again: the same history, nothing added.
        let mut j = join(&laptop, &desk);
        save(&mut j, &laptop_raw, 400, "laptop");
        j.write_to(&Sidecar::path_for(&desk_raw)).unwrap();
        let (desk2, laptop2) = (reread(&desk_raw), reread(&laptop_raw));
        assert_eq!(compare(&desk2, &laptop2), Compared::Same, "{case}");
        for again in [
            join(&desk2, &laptop2),
            join(&laptop2, &desk2),
            join(&desk2, &laptop),
        ] {
            ends_compressed(&again, &desk, &laptop, &format!("{case}, again"));
            assert_eq!(again.meta.rating, rating, "{case}, again");
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }
}

/// The other copy edited after the common point, saved before or after
/// the compress: the steps taken out do not come back from either side,
/// the other copy's edit is kept, the compressed states are kept, and
/// the join is the same from either side.
///
/// Saved after the compress, the other copy is the newer, and the
/// compressed run is the older copy's own branch in the join, the
/// desk's current recorded again at its end and the laptop's after it,
/// reconciled: the compress's new states hang off a state the other
/// copy has, but the states after them do not hang off them, so the
/// join cannot tell them from an edit made apart. As any two copies
/// edited apart join (§233), and as a look renamed does (§724).
#[test]
fn a_compressed_copy_joined_with_one_edited_since_brings_nothing_back_and_loses_nothing() {
    for laptop_at in [150, 300] {
        let dir = scratch("edited");
        let (mut desk, mut laptop, desk_raw, laptop_raw) = two_places(&dir);
        assert!(desk.compress_history(&[]));
        save(&mut desk, &desk_raw, 200, "desk");
        let desk = reread(&desk_raw);
        laptop.record(look(-1.0, 0.4, 0.3));
        save(&mut laptop, &laptop_raw, laptop_at, "laptop");
        let laptop = reread(&laptop_raw);
        assert_eq!(compare(&desk, &laptop), Compared::Diverged);
        let gone: Vec<&String> = desk.cleared.keys().collect();
        let made = state_ids(&desk);
        for j in [join(&desk, &laptop), join(&laptop, &desk)] {
            let held = state_ids(&j);
            assert!(
                gone.iter().all(|id| !held.contains(id)),
                "a state taken out came back at {laptop_at}: {:?}",
                looks(&j)
            );
            assert!(
                made.iter().all(|id| held.contains(id)),
                "a compressed state lost at {laptop_at}: {:?}",
                looks(&j)
            );
            assert!(looks(&j).contains(&(-1.0, 0.4, 0.3)), "{:?}", looks(&j));
            assert_eq!(j.cleared, desk.cleared);
        }
        let ab = join(&desk, &laptop);
        assert_eq!(ab, join(&laptop, &desk));
        if laptop_at == 150 {
            // The desk's the newer: its compressed history, then the
            // laptop's edit, then the desk's current reconciled.
            assert_eq!(
                looks(&ab),
                [
                    (0.0, 0.0, 0.0),
                    (0.0, 0.0, 0.3),
                    (0.0, 0.4, 0.3),
                    (3.0, 0.4, 0.3),
                    (-1.0, 0.4, 0.3),
                    (3.0, 0.4, 0.3)
                ]
            );
        } else {
            assert_eq!(ab.current().light.exposure, -1.0);
        }
        join_check::check(&desk, &laptop);
        greycard_core::testing::remove_dir_retry(&dir);
    }
}

/// A third copy, still with the old steps and an edit of its own, met
/// after the desk and the laptop joined: the tombstones travelled with
/// the join, so nothing taken out comes back from it either.
#[test]
fn a_third_copy_brings_back_nothing_the_first_took_out() {
    let dir = scratch("third");
    let (mut desk, mut laptop, desk_raw, laptop_raw) = two_places(&dir);
    let studio_raw = dir.join("studio").join("IMG_0001.CR3");
    std::fs::create_dir_all(studio_raw.parent().unwrap()).unwrap();
    std::fs::copy(
        Sidecar::path_for(&laptop_raw),
        Sidecar::path_for(&studio_raw),
    )
    .unwrap();
    let mut studio = reread(&studio_raw);
    assert!(desk.compress_history(&[]));
    save(&mut desk, &desk_raw, 200, "desk");
    laptop.record(look(-1.0, 0.4, 0.3));
    save(&mut laptop, &laptop_raw, 300, "laptop");
    let mut j = join(&reread(&desk_raw), &reread(&laptop_raw));
    save(&mut j, &laptop_raw, 400, "laptop");
    let j = reread(&laptop_raw);
    studio.record(look(7.0, 0.4, 0.3));
    save(&mut studio, &studio_raw, 350, "studio");
    let studio = reread(&studio_raw);
    let gone: Vec<&String> = desk.cleared.keys().collect();
    for k in [join(&j, &studio), join(&studio, &j)] {
        let held = state_ids(&k);
        assert!(gone.iter().all(|id| !held.contains(id)), "{:?}", looks(&k));
        let shown: Vec<f32> = looks(&k).iter().map(|l| l.0).collect();
        assert!(shown.contains(&-1.0) && shown.contains(&7.0), "{shown:?}");
    }
    join_check::check(&j, &studio);
    greycard_core::testing::remove_dir_retry(&dir);
}

/// Two copies from before revisions, compared by their state ids: the
/// compressed one is not behind the one that still has the steps, so
/// it is not written over with them.
#[test]
fn a_compressed_copy_is_not_behind_one_that_still_has_the_steps() {
    let mut s = interleaved();
    s.fill_ids();
    let mut compressed = s.clone();
    assert!(compressed.compress_history(&[]));
    assert_eq!(compare(&compressed, &s), Compared::Diverged);
    assert_eq!(compare(&s, &compressed), Compared::Diverged);
    for j in [join(&compressed, &s), join(&s, &compressed)] {
        let held = state_ids(&j);
        assert!(compressed.cleared.keys().all(|id| !held.contains(id)));
        assert_eq!(j.current(), compressed.current());
    }
    join_check::check(&compressed, &s);
}
