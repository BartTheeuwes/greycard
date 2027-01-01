use super::known::*;
use super::*;
use greycard_edit::meta::Flag;

fn scratch(what: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "greycard-delete-{what}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Every file under `dir`, by its path below it, sorted.
fn all(dir: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if e.file_type().unwrap().is_dir() {
                walk(root, &p, out);
            } else {
                out.push(p.strip_prefix(root).unwrap().to_string_lossy().into_owned());
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

/// A shoot of five: A with a `.gcd` beside and an XMP of each name,
/// B with its `.gcd` under the hidden folder, C with nothing, D a
/// JPEG beside a raw of the same stem sharing an XMP, and a note
/// that is no one's.
fn shoot(dir: &Path) -> Vec<PathBuf> {
    let names = ["A.CR3", "B.CR3", "C.CR3", "D.CR3", "D.JPG"];
    let files: Vec<PathBuf> = names.iter().map(|n| dir.join(n)).collect();
    for f in &files {
        std::fs::write(f, b"raw").unwrap();
    }
    let mut s = Sidecar::default();
    s.meta.flag = Flag::Reject;
    s.save(&files[0]).unwrap();
    greycard_edit_io::xmp::save(&files[0], &s.meta, None).unwrap();
    std::fs::write(
        greycard_edit_io::xmp::long_path(&files[0]),
        greycard_edit_io::xmp::fresh(&s.meta, None),
    )
    .unwrap();
    s.save_unchecked(&files[1], Placement::Folder).unwrap();
    std::fs::write(dir.join("D.xmp"), b"shared").unwrap();
    std::fs::write(dir.join("notes.txt"), b"mine").unwrap();
    files
}

fn never(_: &[PathBuf]) -> Result<(), String> {
    panic!("the trash is not for a permanent delete");
}

#[test]
fn the_sheet_offers_the_trash_where_there_is_one_and_never_both_unasked() {
    // A platform with a trash: the trash alone.
    assert_eq!(
        offer(true, false),
        Offer {
            trash: true,
            permanent: false
        }
    );
    // The trash refused this folder before: both, the trash still
    // the default and the permanent one a choice.
    assert_eq!(
        offer(true, true),
        Offer {
            trash: true,
            permanent: true
        }
    );
    // No trash at all: the permanent one alone.
    for refused in [false, true] {
        assert_eq!(
            offer(false, refused),
            Offer {
                trash: false,
                permanent: true
            }
        );
    }
    // Every platform this is built for has one.
    const { assert!(TRASH_SUPPORTED) };
}

#[test]
fn a_permanent_delete_takes_the_frames_and_their_sidecars_and_nothing_else() {
    let dir = scratch("selection");
    let files = shoot(&dir);
    let ok = allowed(std::slice::from_ref(&dir));
    // A, B and the JPEG of D.
    let chosen = [files[0].clone(), files[1].clone(), files[4].clone()];
    let p = plan(&chosen, &[], &ok, false);
    assert!(p.refused.is_empty(), "{:?}", p.refused);
    assert_eq!(p.frames.len(), 3);
    // A's .gcd and both XMPs, B's .gcd under the hidden folder;
    // D's XMP is the raw's and the JPEG's both, so neither's.
    assert_eq!(p.sidecars(), 4);
    let done = delete(&p, How::Permanent, &ok, never);
    assert_eq!(done.frames, chosen);
    assert_eq!(done.sidecars, 4);
    assert_eq!(done.vanished, 0);
    assert!(done.failed.is_empty() && done.trash_refused.is_none());
    assert_eq!(all(&dir), ["C.CR3", "D.CR3", "D.xmp", "notes.txt"]);
    greycard_render::testing::remove_dir_retry(&dir);
}

/// What saves put aside beside a frame's `.gcd`, in either place
/// (other writers' files kept, files that would not parse), goes to
/// the trash with it; names of the shape that are another frame's,
/// or none of ours, stay.
#[test]
fn what_saves_put_aside_goes_to_the_trash_with_the_frame() {
    let dir = scratch("asides");
    let bin = dir.join("bin");
    let shoot_dir = dir.join("shoot");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(shoot_dir.join(greycard_edit::SIDECAR_FOLDER)).unwrap();
    let files = shoot(&shoot_dir);
    for name in [
        "A.CR3.gcd.other",
        "A.CR3.gcd.3.other",
        "A.CR3.gcd.bad",
        ".greycard/A.CR3.gcd.2.other",
        "A.CR3.gcd.1.other",
        "AA.CR3.gcd.other",
        "C.CR3.gcd.other",
    ] {
        std::fs::write(shoot_dir.join(name), b"x").unwrap();
    }
    let ok = allowed(std::slice::from_ref(&shoot_dir));
    let p = plan(&[files[0].clone()], &[], &ok, false);
    assert_eq!(
        p.sidecars(),
        3 + 4,
        "the .gcd, two XMPs, and four set aside"
    );
    let trashed = std::cell::RefCell::new(Vec::new());
    let done = delete(&p, How::Trash, &ok, |paths: &[PathBuf]| {
        for p in paths {
            let to = bin.join(trashed.borrow().len().to_string());
            greycard_core::testing::rename_retry(p, &to);
            trashed
                .borrow_mut()
                .push(p.strip_prefix(&shoot_dir).unwrap().to_path_buf());
        }
        Ok(())
    });
    assert_eq!(done.sidecars, 7);
    let mut trashed = trashed.into_inner();
    trashed.sort();
    let want: Vec<PathBuf> = [
        ".greycard/A.CR3.gcd.2.other",
        "A.CR3",
        "A.CR3.gcd",
        "A.CR3.gcd.3.other",
        "A.CR3.gcd.bad",
        "A.CR3.gcd.other",
        "A.CR3.xmp",
        "A.xmp",
    ]
    .iter()
    .map(PathBuf::from)
    .collect();
    assert_eq!(trashed, want);
    for stays in ["A.CR3.gcd.1.other", "AA.CR3.gcd.other", "C.CR3.gcd.other"] {
        assert!(shoot_dir.join(stays).exists(), "{stays}");
    }
    greycard_render::testing::remove_dir_retry(&dir);
}

/// A raw takes the camera's JPEG beside it, the JPEG's own sidecar
/// and the short XMP the two share, said in the summary; apart, or
/// with the JPEG chosen as a frame of its own, the raw goes alone.
#[test]
fn a_raw_takes_its_jpeg_and_their_shared_xmp_unless_apart() {
    let dir = scratch("pair");
    for name in [
        "P.CR3",
        "P.JPG",
        "P.xmp",
        "P.JPG.gcd",
        "Q.CR3",
        "Q.JPG",
        "R.CR3",
    ] {
        std::fs::write(dir.join(name), b"x").unwrap();
    }
    let ok = allowed(std::slice::from_ref(&dir));
    let p = plan(&[dir.join("P.CR3"), dir.join("R.CR3")], &[], &ok, false);
    assert!(p.refused.is_empty(), "{:?}", p.refused);
    assert_eq!(p.frames[0].companions, [dir.join("P.JPG")]);
    assert!(p.frames[1].companions.is_empty());
    assert_eq!(p.companions(), 1);
    assert_eq!(p.sidecars(), 2, "the JPEG's .gcd and the pair's XMP");
    let done = delete(&p, How::Permanent, &ok, never);
    assert_eq!(
        (done.frames.len(), done.companions.len(), done.sidecars),
        (2, 1, 2)
    );
    assert_eq!(all(&dir), ["Q.CR3", "Q.JPG"]);
    assert_eq!(
        summary(&done, How::Permanent, &[]),
        "deleted permanently: 2 frames, 1 camera JPEG and 2 sidecars"
    );
    // Half a pair, a JPEG that would not go with its raw, is said.
    let half = Deleted {
        companions_left: vec![(dir.join("P.JPG"), "denied".into())],
        ..done.clone()
    };
    assert!(
        summary(&half, How::Permanent, &[])
            .ends_with("; 1 camera JPEG left where it was when its raw went (P.JPG: denied)"),
        "{}",
        summary(&half, How::Permanent, &[])
    );
    // Apart, the raw is planned alone; and a JPEG chosen beside its
    // raw is a frame of its own, not the raw's.
    let p = plan(&[dir.join("Q.CR3")], &[], &ok, true);
    assert!(p.frames[0].companions.is_empty());
    let both = [dir.join("Q.CR3"), dir.join("Q.JPG")];
    let p = plan(&both, &both, &ok, false);
    assert_eq!(p.frames.len(), 2);
    assert_eq!(p.companions(), 0);
    greycard_render::testing::remove_dir_retry(&dir);
}

/// Issue 469: an export of ours named as the camera's JPEG beside
/// its raw is no companion. A delete of the raw leaves it, and takes
/// the raw's short XMP, which the export makes no claim on; one with
/// no packet that the raw's sidecar records is left too. The camera's
/// JPEG beside another raw goes with it as ever.
#[test]
fn a_raw_leaves_an_export_of_ours_named_as_its_jpeg() {
    use greycard_core::testing::exports;
    let dir = scratch("export");
    for name in ["P.CR3", "P.xmp", "Q.CR3", "R.CR3"] {
        std::fs::write(dir.join(name), b"x").unwrap();
    }
    exports::write_later(&dir.join("P.jpg"), &exports::marked_jpeg("P.CR3"));
    std::fs::write(dir.join("Q.JPG"), exports::plain_jpeg()).unwrap();
    // R's exported with no packet, as under Metadata None, and on
    // record in its sidecar.
    let (r, out) = (dir.join("R.CR3"), dir.join("R.jpg"));
    let mut bytes = exports::plain_jpeg();
    bytes.extend(b"R");
    exports::write_later(&out, &bytes);
    let mut sidecar = Sidecar::default();
    let edit = sidecar.current().clone();
    assert!(sidecar.record_export(
        &edit,
        greycard_edit::Exported {
            file: out.to_string_lossy().into_owned(),
            preset: None,
            at: 1,
            fingerprint: None,
            bytes: Some(bytes.len() as u64),
            hash: Some(blake3::hash(&bytes).to_hex().to_string()),
        }
    ));
    sidecar.save(&r).unwrap();
    let ok = allowed(std::slice::from_ref(&dir));
    let chosen = [dir.join("P.CR3"), dir.join("Q.CR3"), r.clone()];
    let p = plan(&chosen, &[], &ok, false);
    assert!(p.refused.is_empty(), "{:?}", p.refused);
    assert!(p.frames[0].companions.is_empty());
    assert_eq!(p.frames[0].sidecars, [dir.join("P.xmp")]);
    assert_eq!(p.frames[1].companions, [dir.join("Q.JPG")]);
    assert!(p.frames[2].companions.is_empty());
    delete(&p, How::Permanent, &ok, never);
    assert_eq!(all(&dir), ["P.jpg", "R.jpg"]);
    greycard_render::testing::remove_dir_retry(&dir);
}

/// What a delete of 2,000 of the camera's pairs, each raw with a
/// sidecar, reads on the window's thread to tell the JPEGs from
/// exports of ours. With the library's rows of the folder: no head
/// and no sidecar, a stat of each JPEG and of each raw's `.gcd`
/// only. Without them: each JPEG's head once, kept for the next
/// plan, and each raw's sidecar, since a JPEG with no packet of ours
/// may be an export under Metadata None that the sidecar records.
#[test]
fn a_plan_over_the_cameras_pairs_reads_each_head_once_and_none_the_index_knows() {
    use greycard_core::kept::{reads_of, unwatch_reads_under, watch_reads_under};
    const PAIRS: usize = 2000;
    let root = scratch("camera-pairs");
    let dir = root.join("shoot");
    std::fs::create_dir_all(&dir).unwrap();
    let (raws, jpegs) = camera_pairs(&dir, PAIRS);
    let (lib, marks) = indexed(&root.join("library.sqlite"), &[&dir]);
    let ok = allowed(std::slice::from_ref(&dir));
    let heads = || jpegs.iter().map(|j| reads_of(j)).sum::<u64>();
    watch_reads_under(&dir, std::time::Duration::ZERO);
    let known = plan_with(
        &raws,
        companions_known(&raws, &[], false, Some(&marks)),
        &ok,
    );
    let by_index = (heads(), sidecars_read(&dir));
    let p = plan(&raws, &[], &ok, false);
    let first = (heads(), sidecars_read(&dir));
    let again = plan(&raws, &[], &ok, false);
    let second = (heads(), sidecars_read(&dir));
    unwatch_reads_under(&dir);
    assert_eq!(by_index, (0, 0), "the index's rows, nothing read");
    assert_eq!(first, (PAIRS as u64, PAIRS), "each head and sidecar once");
    assert_eq!(second, (PAIRS as u64, 2 * PAIRS), "the heads kept");
    assert_eq!(p.companions(), PAIRS);
    assert_eq!(known, p);
    assert_eq!(again, p);
    drop(lib);
    greycard_render::testing::remove_dir_retry(&root);
}

/// Issue 469, a shoot copied with its exports by a copy that keeps
/// no times: a raw and an export of ours of one time. A delete of
/// the raw leaves the export, by its packet, and leaves one with no
/// packet that the raw's sidecar records; the camera's JPEG of the
/// same time goes with its raw. With the index's rows too, a JPEG
/// written over since the index read it is read again.
#[test]
fn a_raw_copied_with_its_export_leaves_it_whatever_the_times() {
    use greycard_core::testing::exports;
    let root = scratch("copied");
    let dir = root.join("shoot");
    std::fs::create_dir_all(&dir).unwrap();
    let chosen = copied_shoot(&dir);
    let ok = allowed(std::slice::from_ref(&dir));
    let check = |p: &Plan| {
        assert!(p.refused.is_empty(), "{:?}", p.refused);
        assert!(p.frames[0].companions.is_empty(), "the export stays");
        assert_eq!(p.frames[1].companions, [dir.join("Q.JPG")]);
        assert!(p.frames[2].companions.is_empty(), "the recorded one stays");
    };
    check(&plan(&chosen, &[], &ok, false));
    let (lib, marks) = indexed(&root.join("library.sqlite"), &[&dir]);
    let known = |chosen: &[PathBuf]| {
        plan_with(
            chosen,
            companions_known(chosen, &[], false, Some(&marks)),
            &ok,
        )
    };
    check(&known(&chosen));
    // The camera's JPEG written over with an export since the pass:
    // its row is stale, so it is read, and stays.
    exports::write_later(&dir.join("Q.JPG"), &exports::marked_jpeg("Q.CR3"));
    assert!(known(&chosen).frames[1].companions.is_empty());
    let p = plan(&chosen, &[], &ok, false);
    delete(&p, How::Permanent, &ok, never);
    assert_eq!(all(&dir), ["P.jpg", "Q.JPG", "R.jpg"]);
    drop(lib);
    greycard_render::testing::remove_dir_retry(&root);
}

/// An export retouched in a program that drops our mark is neither
/// marked nor the bytes on record: a delete of its raw leaves it by
/// the record's name and folder, with the index's rows and without.
/// The camera's JPEG goes, its raw exported elsewhere or never.
#[test]
fn a_retouched_export_stays_when_its_raw_is_deleted() {
    for by_index in [false, true] {
        let root = scratch(if by_index {
            "retouched-known"
        } else {
            "retouched"
        });
        let dir = root.join("shoot");
        std::fs::create_dir_all(&dir).unwrap();
        let raws = retouched_shoot(&dir);
        let (lib, marks) = indexed(&root.join("library.sqlite"), &[&dir]);
        let ok = allowed(std::slice::from_ref(&dir));
        let found = companions_known(&raws, &[], false, by_index.then_some(&marks));
        let p = plan_with(&raws, found, &ok);
        assert!(p.refused.is_empty(), "{:?}", p.refused);
        delete(&p, How::Permanent, &ok, never);
        assert_eq!(all(&dir), ["P.jpg"], "by index: {by_index}");
        drop(lib);
        greycard_render::testing::remove_dir_retry(&root);
    }
}

/// A `.dng` beside the camera's raw, exported and the export
/// retouched: a delete of the camera's raw, which the JPEG pairs with
/// by name, or of both raws, leaves it, with the index's rows and
/// without, and when the export was written while the sheet was open.
#[test]
fn a_retouched_export_of_the_dng_stays_when_the_cameras_raw_is_deleted() {
    use greycard_core::testing::exports;
    for (by_index, both) in [(false, false), (false, true), (true, false), (true, true)] {
        let root = scratch("retouched-dng");
        let dir = root.join("shoot");
        std::fs::create_dir_all(&dir).unwrap();
        let raws = [dir.join("P.CR3"), dir.join("P.DNG")];
        for raw in &raws {
            std::fs::write(raw, b"x").unwrap();
        }
        let jpeg = dir.join("P.jpg");
        std::fs::write(&jpeg, exports::plain_jpeg()).unwrap();
        let before = stamped(companions_known(&raws, &[], false, None));
        assert_eq!(before[&raws[0]].len(), 1, "the camera's so far");
        recorded_export(&raws[1], &jpeg, b"P");
        let mut retouched = exports::plain_jpeg();
        retouched.extend(b"retouched");
        std::fs::write(&jpeg, &retouched).unwrap();
        assert!(still_companions(before, &[]).is_empty());
        set_times(&dir, yesterday());
        let (lib, marks) = indexed(&root.join("library.sqlite"), &[&dir]);
        let ok = allowed(std::slice::from_ref(&dir));
        let chosen = if both { &raws[..] } else { &raws[..1] };
        let found = companions_known(chosen, &[], false, by_index.then_some(&marks));
        delete(&plan_with(chosen, found, &ok), How::Permanent, &ok, never);
        assert!(!raws[0].exists());
        assert!(jpeg.is_file(), "by index: {by_index}, both: {both}");
        drop(lib);
        greycard_render::testing::remove_dir_retry(&root);
    }
}

/// Issue 469: a raw whose `.gcd` will not parse, or a newer build
/// wrote speaking of exports, keeps the JPEG beside it with the
/// index's rows too: the row says the `.gcd` is not to be taken at
/// its word, so the sidecar is asked, and fails safe.
#[test]
fn a_raw_whose_sidecar_will_not_read_leaves_its_jpeg() {
    for broken in [true, false] {
        let root = scratch(if broken { "broken-gcd" } else { "newer-gcd" });
        let dir = root.join("shoot");
        std::fs::create_dir_all(&dir).unwrap();
        let (lib, marks, raw, jpeg) = unsure_sidecar(&root.join("library.sqlite"), &dir, broken);
        let row = &marks[&greycard_library::key_folder(&dir).join("IMG_1.CR3")];
        assert!(row.sidecar_unsure && !row.exported, "{row:?}");
        let ok = allowed(std::slice::from_ref(&dir));
        let chosen = std::slice::from_ref(&raw);
        let p = plan_with(
            chosen,
            companions_known(chosen, &[], false, Some(&marks)),
            &ok,
        );
        assert!(p.frames[0].companions.is_empty(), "broken {broken}");
        delete(&p, How::Permanent, &ok, never);
        assert!(jpeg.is_file());
        drop(lib);
        greycard_render::testing::remove_dir_retry(&root);
    }
}

/// Issue 469: a JPEG the index cannot vouch for, whose head will not
/// read, stays with the index's rows as without them.
#[test]
fn a_jpeg_whose_head_will_not_read_stays_with_the_index_too() {
    use greycard_core::testing::exports;
    let root = scratch("head-fails");
    let dir = root.join("shoot");
    std::fs::create_dir_all(&dir).unwrap();
    let (raws, jpegs) = camera_pairs(&dir, 1);
    let (lib, marks) = indexed(&root.join("library.sqlite"), &[&dir]);
    // Written over since the pass, and not to be read.
    let mut other = exports::plain_jpeg();
    other.extend(b"since");
    std::fs::write(&jpegs[0], &other).unwrap();
    set_time(&jpegs[0], yesterday());
    greycard_edit_io::ours::fail_reads_of(&jpegs[0]);
    let ok = allowed(std::slice::from_ref(&dir));
    let known = plan_with(
        &raws,
        companions_known(&raws, &[], false, Some(&marks)),
        &ok,
    );
    let blind = plan(&raws, &[], &ok, false);
    greycard_edit_io::ours::read_again(&jpegs[0]);
    assert!(known.frames[0].companions.is_empty());
    assert!(blind.frames[0].companions.is_empty());
    drop(lib);
    greycard_render::testing::remove_dir_retry(&root);
}

/// Issue 469: a raw come beside an export of ours whose row is from
/// before schema 37 (its mark never looked for) leaves the export:
/// the row vouches for nothing, so the export is read.
#[test]
fn a_raw_come_beside_an_export_from_before_the_step_leaves_it() {
    let root = scratch("before-step");
    let dir = root.join("shoot");
    std::fs::create_dir_all(&dir).unwrap();
    let (lib, marks, raw, export) = export_from_before_the_step(&root.join("library.sqlite"), &dir);
    let row = &marks[&greycard_library::key_folder(&dir).join("IMG_1.jpg")];
    assert!(!row.read && row.made_from.is_none());
    let ok = allowed(std::slice::from_ref(&dir));
    let chosen = std::slice::from_ref(&raw);
    let p = plan_with(
        chosen,
        companions_known(chosen, &[], false, Some(&marks)),
        &ok,
    );
    assert!(p.frames[0].companions.is_empty(), "{:?}", p.frames[0]);
    delete(&p, How::Permanent, &ok, never);
    assert!(export.is_file());
    drop(lib);
    greycard_render::testing::remove_dir_retry(&root);
}

/// Issue 469: a camera's JPEG written over with an export of ours
/// while the delete's sheet is open stays at the confirm; another
/// companion, unchanged, goes as the sheet said.
#[test]
fn a_jpeg_written_over_while_the_sheet_is_open_is_asked_again() {
    use greycard_core::testing::exports;
    let dir = scratch("confirm");
    for n in ["P", "Q"] {
        std::fs::write(dir.join(format!("{n}.CR3")), b"x").unwrap();
        std::fs::write(dir.join(format!("{n}.JPG")), exports::plain_jpeg()).unwrap();
    }
    let raws = [dir.join("P.CR3"), dir.join("Q.CR3")];
    let found = stamped(companions_known(&raws, &[], false, None));
    assert_eq!(found.len(), 2);
    exports::write_later(&dir.join("P.JPG"), &exports::marked_jpeg("P.CR3"));
    let at_confirm = still_companions(found, &[]);
    assert!(!at_confirm.contains_key(&raws[0]), "{at_confirm:?}");
    assert_eq!(at_confirm[&raws[1]], [dir.join("Q.JPG")]);
    let ok = allowed(std::slice::from_ref(&dir));
    let p = plan_with(&raws, at_confirm, &ok);
    delete(&p, How::Permanent, &ok, never);
    assert_eq!(all(&dir), ["P.JPG"]);
    greycard_render::testing::remove_dir_retry(&dir);
}

/// Issue 469: the index's row is taken for a file only while it can
/// vouch for the file as it is on disk now; in every other case the
/// file is read. Each case a pair of its own, against a pass a day
/// old, said by whether the JPEG goes with its raw and what was
/// read: the JPEG's head, the raw's sidecar.
#[test]
fn a_row_the_disk_has_moved_on_from_is_read_past() {
    use greycard_core::kept::{reads_of, unwatch_reads_under, watch_reads_under};
    use greycard_core::testing::exports;
    let root = scratch("stale");
    let dir = root.join("shoot");
    std::fs::create_dir_all(&dir).unwrap();
    let names = [
        "Fresh", "Replaced", "SameTime", "Recorded", "Coarse", "Grown", "JpegGone", "GcdGone",
    ];
    for n in names {
        std::fs::write(dir.join(format!("{n}.CR3")), b"x").unwrap();
        std::fs::write(dir.join(format!("{n}.JPG")), exports::plain_jpeg()).unwrap();
        Sidecar::default()
            .save(&dir.join(format!("{n}.CR3")))
            .unwrap();
    }
    // Coarse: a sidecar padded to the length it will have once it
    // records an export, so the record changes neither its size nor,
    // on a coarse clock, its time: only that it was written a moment
    // ago says the row may be behind.
    let (raw, jpg) = (dir.join("Coarse.CR3"), dir.join("Coarse.JPG"));
    let plain = std::fs::read(gcd(&raw)).unwrap();
    let bytes = recorded_export(&raw, &jpg, b"C");
    let recording = std::fs::read(gcd(&raw)).unwrap();
    let mut padded = plain.clone();
    padded.resize(recording.len(), b' ');
    std::fs::write(gcd(&raw), &padded).unwrap();
    std::fs::write(&jpg, &bytes).unwrap();
    let day = yesterday();
    set_times(&dir, day);
    let now = std::time::SystemTime::now() - std::time::Duration::from_secs(1);
    set_time(&gcd(&raw), now);
    let (lib, marks) = indexed(&root.join("library.sqlite"), &[&dir]);

    // Since the pass:
    // Replaced: the JPEG written over with an export of ours.
    let older = day - std::time::Duration::from_secs(3600);
    std::fs::write(
        dir.join("Replaced.JPG"),
        exports::marked_jpeg("Replaced.CR3"),
    )
    .unwrap();
    set_time(&dir.join("Replaced.JPG"), older);
    // SameTime: the same, given back the time the row has.
    std::fs::write(
        dir.join("SameTime.JPG"),
        exports::marked_jpeg("SameTime.CR3"),
    )
    .unwrap();
    set_time(&dir.join("SameTime.JPG"), day);
    let row = |n: &str| &marks[&greycard_library::key_folder(&dir).join(n)];
    assert_eq!(
        greycard_library::mtime_of(&std::fs::metadata(dir.join("SameTime.JPG")).unwrap()),
        row("SameTime.JPG").mtime
    );
    // Recorded: the JPEG an export with no packet, now on record in
    // the raw's sidecar, both of another time than the row's.
    let (raw, jpg) = (dir.join("Recorded.CR3"), dir.join("Recorded.JPG"));
    let bytes = recorded_export(&raw, &jpg, b"R");
    std::fs::write(&jpg, &bytes).unwrap();
    set_time(&jpg, older);
    set_time(&gcd(&raw), older);
    // Coarse: the record written over the padding, of the same size
    // and the time the row has.
    let raw = dir.join("Coarse.CR3");
    std::fs::write(gcd(&raw), &recording).unwrap();
    set_time(&gcd(&raw), now);
    assert_eq!(row("Coarse.CR3").sidecar_size, Some(recording.len() as u64));
    assert!(!row("Coarse.CR3").exported, "the pass saw no record");
    // Grown: the same, of the time the row has and another size.
    let (raw, jpg) = (dir.join("Grown.CR3"), dir.join("Grown.JPG"));
    let at = std::fs::metadata(gcd(&raw)).unwrap().modified().unwrap();
    let bytes = recorded_export(&raw, &jpg, b"G");
    std::fs::write(&jpg, &bytes).unwrap();
    set_time(&jpg, older);
    set_time(&gcd(&raw), at);
    // JpegGone and GcdGone: a file the row is of, removed.
    std::fs::remove_file(dir.join("JpegGone.JPG")).unwrap();
    std::fs::remove_file(gcd(&dir.join("GcdGone.CR3"))).unwrap();

    let raws: Vec<PathBuf> = names.iter().map(|n| dir.join(format!("{n}.CR3"))).collect();
    watch_reads_under(&dir, std::time::Duration::ZERO);
    let before = sidecars_read(&dir);
    let found = companions_known(&raws, &[], false, Some(&marks));
    let asked: Vec<PathBuf> = greycard_edit_io::ours::RECORD_READS
        .lock()
        .unwrap()
        .iter()
        .filter(|p| p.starts_with(&dir))
        .skip(before)
        .cloned()
        .collect();
    let heads: Vec<u64> = names
        .iter()
        .map(|n| reads_of(&dir.join(format!("{n}.JPG"))))
        .collect();
    unwatch_reads_under(&dir);
    let goes = |n: &str| {
        found
            .get(&dir.join(format!("{n}.CR3")))
            .is_some_and(|c| c.contains(&dir.join(format!("{n}.JPG"))))
    };
    let read = |n: &str| asked.contains(&dir.join(format!("{n}.CR3")));
    // (goes with its raw, head read, sidecar read)
    let said = |n: &str, i: usize| (goes(n), heads[i] > 0, read(n));
    assert_eq!(said("Fresh", 0), (true, false, false), "the row vouches");
    assert_eq!(said("Replaced", 1), (false, true, false), "another time");
    assert_eq!(said("SameTime", 2), (false, true, false), "another size");
    assert_eq!(said("Recorded", 3), (false, true, true), "another .gcd");
    assert_eq!(
        said("Coarse", 4),
        (false, false, true),
        "a .gcd just written"
    );
    assert_eq!(
        said("Grown", 5),
        (false, true, true),
        "a .gcd of another size"
    );
    assert_eq!(
        said("JpegGone", 6),
        (false, false, false),
        "nothing to ask of"
    );
    assert_eq!(said("GcdGone", 7), (true, false, true), "the .gcd gone");
    drop(lib);
    greycard_render::testing::remove_dir_retry(&root);
}

/// Issue 229: another program's sidecar of the stem (`P.on1`) is no
/// picture. A raw's short XMP beside one goes with the raw, and so
/// does the one a raw and its JPEG share; the `.on1` stays.
#[test]
fn another_programs_sidecar_of_the_stem_leaves_the_short_xmp_with_the_raw() {
    let dir = scratch("on1");
    for name in [
        "P.CR3", "P.xmp", "P.on1", "Q.CR3", "Q.JPG", "Q.xmp", "Q.on1",
    ] {
        std::fs::write(dir.join(name), b"x").unwrap();
    }
    let ok = allowed(std::slice::from_ref(&dir));
    let p = plan(&[dir.join("P.CR3"), dir.join("Q.CR3")], &[], &ok, false);
    assert!(p.refused.is_empty(), "{:?}", p.refused);
    assert_eq!(p.frames[0].sidecars, [dir.join("P.xmp")]);
    assert_eq!(p.frames[1].sidecars, [dir.join("Q.xmp")]);
    delete(&p, How::Permanent, &ok, never);
    assert_eq!(all(&dir), ["P.on1", "Q.on1"]);
    greycard_render::testing::remove_dir_retry(&dir);
}

/// The first `.ORF` in `GREYCARD_SAMPLES` with its `.ORI` beside
/// it, copied to a scratch folder with a stem XMP: deleted with the
/// ORI there, the XMP goes with the ORF; with the ORF gone first,
/// it stays, nobody's. Nothing is touched beside the samples.
#[test]
#[ignore = "reads the folder named by GREYCARD_SAMPLES"]
fn the_samples_orf_deleted_beside_its_ori() {
    let Some(samples) = std::env::var_os("GREYCARD_SAMPLES").map(PathBuf::from) else {
        eprintln!("set GREYCARD_SAMPLES to a folder with an ORF and its ORI");
        return;
    };
    let mut orfs: Vec<PathBuf> = std::fs::read_dir(&samples)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("orf")))
        .filter(|p| p.with_extension("ORI").is_file())
        .collect();
    orfs.sort();
    let orf = orfs.first().expect("an ORF with its ORI");
    for gone_first in [false, true] {
        let dir = scratch("samples-ori");
        let (here, ori) = (
            dir.join(orf.file_name().unwrap()),
            dir.join(orf.with_extension("ORI").file_name().unwrap()),
        );
        std::fs::copy(orf, &here).unwrap();
        std::fs::copy(orf.with_extension("ORI"), &ori).unwrap();
        let xmp = greycard_edit_io::xmp::short_path(&here);
        std::fs::write(&xmp, b"<x/>").unwrap();
        if gone_first {
            std::fs::remove_file(&here).unwrap();
        }
        let ok = allowed(std::slice::from_ref(&dir));
        let p = plan(std::slice::from_ref(&here), &[], &ok, false);
        let done = delete(&p, How::Permanent, &ok, never);
        println!(
            "ORF {}: {} sidecars went; left {:?}",
            if gone_first { "gone first" } else { "there" },
            done.sidecars,
            all(&dir)
        );
        assert_eq!(xmp.exists(), gone_first);
        assert!(ori.exists());
        greycard_render::testing::remove_dir_retry(&dir);
    }
}

/// A High Res Shot's merge goes with its JPEG and the stem's XMP;
/// its single frame stays, with its own sidecars, and takes none of
/// the merge's.
#[test]
fn an_orf_takes_the_stems_xmp_and_leaves_its_ori_whole() {
    let dir = scratch("ori");
    for name in [
        "P.ORF",
        "P.ORI",
        "P.JPG",
        "P.xmp",
        "P.ORF.gcd",
        "P.ORI.gcd",
        "P.ORI.xmp",
    ] {
        std::fs::write(dir.join(name), b"x").unwrap();
    }
    // A JPEG and sidecars that read, the ORI's too: where one will
    // not, the JPEG is left as an export of ours may be.
    std::fs::write(
        dir.join("P.JPG"),
        greycard_core::testing::exports::plain_jpeg(),
    )
    .unwrap();
    std::fs::write(dir.join("P.ORF.gcd"), b"{}").unwrap();
    std::fs::write(dir.join("P.ORI.gcd"), b"{}").unwrap();
    let ok = allowed(std::slice::from_ref(&dir));
    let ori = plan(&[dir.join("P.ORI")], &[], &ok, false);
    assert!(ori.frames[0].companions.is_empty());
    assert_eq!(ori.sidecars(), 2, "its .gcd and its own XMP");
    let p = plan(&[dir.join("P.ORF")], &[], &ok, false);
    assert_eq!(p.frames[0].companions, [dir.join("P.JPG")]);
    assert_eq!(p.sidecars(), 2, "its .gcd and the stem's XMP");
    delete(&p, How::Permanent, &ok, never);
    assert_eq!(all(&dir), ["P.ORI", "P.ORI.gcd", "P.ORI.xmp"]);
    greycard_render::testing::remove_dir_retry(&dir);

    // The ORF gone from the disk already: a delete of the ORF
    // takes its `.gcd` alone, and the ORI's takes its own only;
    // the stem's XMP is neither's and stays.
    let dir = scratch("ori-gone");
    for name in ["P.ORI", "P.ORI.gcd", "P.xmp", "P.ORF.gcd"] {
        std::fs::write(dir.join(name), b"x").unwrap();
    }
    let ok = allowed(std::slice::from_ref(&dir));
    let p = plan(&[dir.join("P.ORF")], &[], &ok, false);
    assert_eq!(p.sidecars(), 1, "its .gcd, not the stem's XMP");
    delete(&p, How::Permanent, &ok, never);
    assert_eq!(all(&dir), ["P.ORI", "P.ORI.gcd", "P.xmp"]);
    let ori = plan(&[dir.join("P.ORI")], &[], &ok, false);
    assert_eq!(ori.sidecars(), 1, "its .gcd alone");
    delete(&ori, How::Permanent, &ok, never);
    assert_eq!(all(&dir), ["P.xmp"]);
    greycard_render::testing::remove_dir_retry(&dir);
}

#[test]
fn a_path_outside_the_folder_or_a_link_is_refused_whole() {
    let dir = scratch("outside");
    let shoot_dir = dir.join("shoot");
    let elsewhere = dir.join("elsewhere");
    std::fs::create_dir_all(&shoot_dir).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    let files = shoot(&shoot_dir);
    let away = elsewhere.join("E.CR3");
    std::fs::write(&away, b"raw").unwrap();
    let ok = allowed(std::slice::from_ref(&shoot_dir));
    // Outside the folder; and through `..` back out of it.
    let sneaky = shoot_dir.join("..").join("elsewhere").join("E.CR3");
    let p = plan(&[away.clone(), sneaky, files[2].clone()], &[], &ok, false);
    assert_eq!(p.frames.len(), 1);
    assert_eq!(p.refused.len(), 2);
    assert!(p.refused[0].1.contains("not in the folder open"));
    let done = delete(&p, How::Permanent, &ok, never);
    assert_eq!(done.frames, [files[2].clone()]);
    assert!(away.exists());
    #[cfg(unix)]
    {
        // A frame that is a link, and a frame whose sidecar is:
        // each stays, whole, and the file linked to is untouched.
        let link = shoot_dir.join("L.CR3");
        std::os::unix::fs::symlink(&away, &link).unwrap();
        let linked_gcd = Sidecar::path_for(&files[3]);
        std::os::unix::fs::symlink(&away, &linked_gcd).unwrap();
        let p = plan(&[link.clone(), files[3].clone()], &[], &ok, false);
        assert!(p.frames.is_empty(), "{p:?}");
        assert!(p.refused[0].1.contains("is a link"));
        assert!(p.refused[1].1.contains("is a link"));
        // A hidden folder that is a link to elsewhere: B's sidecar
        // is outside, and B stays.
        let hidden = shoot_dir.join(SIDECAR_FOLDER);
        greycard_core::testing::rename_retry(&hidden, dir.join("hidden"));
        std::os::unix::fs::symlink(dir.join("hidden"), &hidden).unwrap();
        let p = plan(std::slice::from_ref(&files[1]), &[], &ok, false);
        assert!(p.frames.is_empty(), "{p:?}");
        assert!(link.exists() && away.exists() && files[3].exists());
        assert!(files[1].exists());
    }
    greycard_render::testing::remove_dir_retry(&dir);
}

#[test]
fn a_frame_gone_between_the_sheet_and_the_confirm_is_counted_gone() {
    let dir = scratch("vanished");
    let files = shoot(&dir);
    let ok = allowed(std::slice::from_ref(&dir));
    let p = plan(&[files[0].clone(), files[2].clone()], &[], &ok, false);
    // Both gone by another hand, one of them with its sidecar.
    std::fs::remove_file(&files[0]).unwrap();
    std::fs::remove_file(&files[2]).unwrap();
    std::fs::remove_file(Sidecar::path_for(&files[0])).unwrap();
    let done = delete(&p, How::Permanent, &ok, never);
    assert_eq!(done.frames, [files[0].clone(), files[2].clone()]);
    assert_eq!(done.vanished, 2);
    // A's two XMPs were still there, and went.
    assert_eq!(done.sidecars, 2);
    assert!(done.failed.is_empty());
    let hidden_b = Path::new(SIDECAR_FOLDER).join("B.CR3.gcd");
    assert_eq!(
        all(&dir),
        [
            hidden_b.to_string_lossy().as_ref(),
            "B.CR3",
            "D.CR3",
            "D.JPG",
            "D.xmp",
            "notes.txt"
        ]
    );
    // And a whole folder gone: nothing to do, nothing panics.
    greycard_render::testing::remove_dir_retry(&dir);
    let done = delete(&p, How::Permanent, &ok, never);
    assert!(done.frames.is_empty());
    assert_eq!(done.failed.len(), 2);
}

/// The trash's side, with a stand-in for the trash: the frames and
/// their sidecars go in one call, that refused a call a frame, or a
/// call a frame from the start, and a refusal stops there with the
/// rest where they were and nothing deleted for good in its place.
#[test]
fn a_trash_that_refuses_stops_the_delete_and_deletes_nothing_for_good() {
    for (most, expected) in [(FINDER, &[7, 4, 2][..]), (ONE_FRAME, &[4, 2])] {
        let dir = scratch("trash");
        let bin = dir.join("bin");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let files = shoot(&shoot_dir);
        let ok = allowed(std::slice::from_ref(&shoot_dir));
        let calls = std::cell::RefCell::new(Vec::new());
        // Takes A's, refuses B's.
        let stand_in = |paths: &[PathBuf]| {
            calls.borrow_mut().push(paths.len());
            if paths.iter().any(|p| p.ends_with("B.CR3")) {
                return Err("no trash on this disk".to_string());
            }
            for p in paths {
                greycard_core::testing::rename_retry(p, bin.join(p.file_name().unwrap()));
            }
            Ok(())
        };
        let chosen = [files[0].clone(), files[1].clone(), files[2].clone()];
        let p = plan(&chosen, &[], &ok, false);
        let done = delete_in(&p, How::Trash, &ok, most, stand_in);
        assert_eq!(*calls.borrow(), expected);
        assert_eq!(done.frames, [files[0].clone()]);
        assert_eq!(done.sidecars, 3);
        let r = done.trash_refused.clone().unwrap();
        assert_eq!(r.frame, files[1]);
        assert_eq!(r.why, "no trash on this disk");
        assert!(!r.frame_gone && r.sidecars_gone == 0);
        assert_eq!(done.untried, 1);
        assert!(files[1].exists() && files[2].exists());
        assert!(Sidecar::path_in(&files[1], Placement::Folder).exists());
        assert_eq!(all(&bin), ["A.CR3", "A.CR3.gcd", "A.CR3.xmp", "A.xmp"]);
        let said = summary(&done, How::Trash, &[]);
        assert_eq!(
            said,
            "moved to the trash: 1 frame and 3 sidecars; the trash refused B.CR3 \
         (no trash on this disk); 2 frames still where they were: ask again to \
         delete permanently"
        );
        greycard_render::testing::remove_dir_retry(&dir);
    }
}

/// The trash stops at its first error: here it takes the raw and
/// refuses the sidecar. The frame is gone and counted so, and the
/// status says the sidecar stayed rather than that the raw was
/// refused.
#[test]
fn a_trash_that_takes_the_raw_and_refuses_the_sidecar_is_said_as_it_was() {
    let dir = scratch("half");
    let bin = dir.join("bin");
    let shoot_dir = dir.join("shoot");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(&shoot_dir).unwrap();
    let files = shoot(&shoot_dir);
    let ok = allowed(std::slice::from_ref(&shoot_dir));
    let stand_in = |paths: &[PathBuf]| {
        greycard_core::testing::rename_retry(&paths[0], bin.join(paths[0].file_name().unwrap()));
        Err("the sidecar would not go".to_string())
    };
    // B, whose one sidecar is under the hidden folder, then C.
    let p = plan(&[files[1].clone(), files[2].clone()], &[], &ok, false);
    let done = delete_in(&p, How::Trash, &ok, FINDER, stand_in);
    assert_eq!(done.frames, [files[1].clone()]);
    assert_eq!(done.sidecars, 0);
    assert_eq!(done.untried, 1);
    let r = done.trash_refused.clone().unwrap();
    assert!(r.frame_gone);
    assert_eq!(r.left, [Sidecar::path_in(&files[1], Placement::Folder)]);
    assert!(!files[1].exists() && files[2].exists());
    assert_eq!(all(&bin), ["B.CR3"]);
    assert_eq!(
        summary(&done, How::Trash, &[]),
        "moved to the trash: 1 frame and 0 sidecars; the trash took B.CR3 but \
         refused B.CR3.gcd (left in .greycard): the sidecar would not go; 1 frame \
         still where it was: ask again to delete permanently"
    );
    greycard_render::testing::remove_dir_retry(&dir);
}

/// A shoot of `n` raws, each with its JPEG, its `.gcd`, and an XMP,
/// planned, and an empty folder beside it for the trash.
fn many(what: &str, n: usize) -> (PathBuf, PathBuf, Vec<PathBuf>, Plan, Vec<PathBuf>) {
    let dir = scratch(what);
    let bin = dir.join("bin");
    let shoot_dir = dir.join("shoot");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(&shoot_dir).unwrap();
    let frames: Vec<PathBuf> = (0..n)
        .map(|i| shoot_dir.join(format!("F{i:03}.CR3")))
        .collect();
    let doomed = frames.iter().map(|f| Doomed {
        frame: f.clone(),
        companions: vec![f.with_extension("JPG")],
        sidecars: vec![Sidecar::path_for(f), f.with_extension("xmp")],
    });
    let plan = Plan {
        frames: doomed.collect(),
        refused: Vec::new(),
    };
    for d in &plan.frames {
        for p in std::iter::once(&d.frame)
            .chain(&d.companions)
            .chain(&d.sidecars)
        {
            std::fs::write(p, b"file").unwrap();
        }
    }
    let ok = allowed(std::slice::from_ref(&shoot_dir));
    (dir, bin, frames, plan, ok)
}

fn take(p: &Path, bin: &Path) {
    greycard_core::testing::rename_retry(p, bin.join(p.file_name().unwrap()));
}

/// `plan` deleted a frame to a call, as it was before the batches:
/// what a delete in batches has to come out as.
fn a_call_a_frame(
    plan: &Plan,
    ok: &[PathBuf],
    trash: impl Fn(&[PathBuf]) -> Result<(), String>,
) -> Deleted {
    let mut out = Deleted::default();
    for (n, d) in plan.frames.iter().enumerate() {
        let one = Plan {
            frames: vec![d.clone()],
            refused: Vec::new(),
        };
        let done = delete_in(&one, How::Trash, ok, ONE_FRAME, &trash);
        out.frames.extend(done.frames);
        out.vanished += done.vanished;
        out.sidecars += done.sidecars;
        out.companions.extend(done.companions);
        out.failed.extend(done.failed);
        if done.trash_refused.is_some() {
            out.trash_refused = done.trash_refused;
            out.untried = plan.frames.len() - n - 1;
            break;
        }
    }
    out
}

#[test]
fn many_frames_go_in_few_calls_each_whole_in_one() {
    for n in [
        0,
        1,
        FINDER.frames,
        FINDER.frames + 1,
        3 * FINDER.frames + 5,
    ] {
        let (dir, bin, frames, p, ok) = many("many", n);
        let calls = std::cell::RefCell::new(Vec::new());
        let done = delete_in(&p, How::Trash, &ok, FINDER, |paths: &[PathBuf]| {
            calls.borrow_mut().push(paths.to_vec());
            paths.iter().for_each(|p| take(p, &bin));
            Ok(())
        });
        let calls = calls.into_inner();
        assert_eq!(calls.len(), n.div_ceil(FINDER.frames));
        // Each frame's four files side by side, the frame first.
        for call in &calls {
            assert!(call.len() <= 4 * FINDER.frames);
            for four in call.chunks(4) {
                let stem = four[0].file_stem().unwrap().to_str().unwrap();
                assert!(four[0].ends_with(format!("{stem}.CR3")));
                assert!(four.iter().all(|p| {
                    let name = p.file_name().unwrap().to_str().unwrap();
                    name.starts_with(stem)
                }));
            }
        }
        assert_eq!(done.frames, frames);
        assert_eq!((done.sidecars, done.companions.len()), (2 * n, n));
        assert_eq!((done.vanished, done.untried), (0, 0));
        assert!(done.trash_refused.is_none() && done.failed.is_empty());
        assert_eq!(all(&bin).len(), 4 * n);
        greycard_render::testing::remove_dir_retry(&dir);
    }
}

/// Only the Finder is asked for many frames at once: elsewhere each
/// frame has a call of its own, and none after the one refused.
#[test]
fn only_the_finder_is_given_more_than_a_frame_a_call() {
    let mac = cfg!(target_os = "macos");
    assert_eq!(BATCH, if mac { FINDER } else { ONE_FRAME });
    assert_eq!(ONE_FRAME.frames, 1);
    let (dir, bin, frames, p, ok) = many("bound", 5);
    let calls = std::cell::RefCell::new(Vec::new());
    // Goes on past what it refuses, as the Recycle Bin does.
    let done = delete(&p, How::Trash, &ok, |paths: &[PathBuf]| {
        calls.borrow_mut().push(paths.len());
        let (stay, go): (Vec<_>, Vec<_>) = paths.iter().partition(|p| **p == frames[2]);
        go.into_iter().for_each(|p| take(p, &bin));
        if stay.is_empty() {
            Ok(())
        } else {
            Err("in use".to_string())
        }
    });
    assert_eq!(done.trash_refused.as_ref().unwrap().frame, frames[2]);
    if mac {
        assert_eq!(*calls.borrow(), [20]);
    } else {
        assert_eq!(*calls.borrow(), [4, 4, 4]);
        assert_eq!((done.frames.len(), done.untried), (2, 2));
        assert_eq!(all(&bin).len(), 11);
    }
    greycard_render::testing::remove_dir_retry(&dir);
}

/// The paths of one call stay under the bytes a command line may
/// have, whole frames to a call, and a frame over them goes alone.
#[test]
fn long_paths_make_a_batch_shorter() {
    let dir = scratch("long");
    let mut deep = dir.clone();
    // Short of the 260 of Windows with a file's name after it.
    while deep.as_os_str().len() < 150 {
        deep.push("a folder's name");
    }
    std::fs::create_dir_all(&deep).unwrap();
    let ok = allowed(std::slice::from_ref(&deep));
    let doomed = |n: usize, sidecars: usize| {
        let frame = deep.join(format!("F{n}.CR3"));
        std::fs::write(&frame, b"raw").unwrap();
        let sidecars = (0..sidecars)
            .map(|s| {
                let p = deep.join(format!("F{n}.{s}.xmp"));
                std::fs::write(&p, b"xmp").unwrap();
                p
            })
            .collect();
        Doomed {
            frame,
            companions: Vec::new(),
            sidecars,
        }
    };
    let bytes = |call: &[PathBuf]| -> usize {
        call.iter()
            .map(|p| p.as_os_str().len() + PATH_OVERHEAD)
            .sum()
    };
    let p = Plan {
        frames: vec![doomed(0, 150), doomed(1, 150), doomed(2, 500), doomed(3, 0)],
        refused: Vec::new(),
    };
    let calls = std::cell::RefCell::new(Vec::new());
    let done = delete_in(&p, How::Trash, &ok, FINDER, |paths: &[PathBuf]| {
        calls.borrow_mut().push(paths.to_vec());
        for p in paths {
            std::fs::remove_file(p).unwrap();
        }
        Ok(())
    });
    assert_eq!(done.frames.len(), 4);
    let calls = calls.into_inner();
    for call in &calls {
        let frames = call
            .iter()
            .filter(|p| p.extension().is_some_and(|e| e == "CR3"))
            .count();
        assert!(bytes(call) <= FINDER.bytes || frames == 1);
    }
    assert!(bytes(&calls[calls.len() - 2]) > FINDER.bytes);
    assert_eq!(calls.last().unwrap().len(), 1);
    greycard_render::testing::remove_dir_retry(&dir);
}

/// One file refused in a batch, whichever of a frame's it is, by a
/// trash that stops at its first error, one that refuses a call
/// whole, and one that is asked with a frame gone already: what
/// went, what stayed, and what is said are a call a frame's.
#[test]
fn a_file_refused_in_a_batch_comes_out_as_a_call_a_frame() {
    for whole in [false, true] {
        for bad in ["F003.CR3", "F003.JPG", "F003.xmp", "F000.CR3", "F005.xmp"] {
            let run = |most: Option<Batch>| {
                let (dir, bin, frames, p, ok) = many("refused", 6);
                std::fs::remove_file(&frames[1]).unwrap();
                let trash = |paths: &[PathBuf]| {
                    let refused = |p: &PathBuf| p.ends_with(bad);
                    if whole && paths.iter().any(refused) {
                        return Err("refused".to_string());
                    }
                    for p in paths {
                        if refused(p) {
                            return Err("refused".to_string());
                        }
                        take(p, &bin);
                    }
                    Ok(())
                };
                let done = match most {
                    Some(most) => delete_in(&p, How::Trash, &ok, most, trash),
                    None => a_call_a_frame(&p, &ok, trash),
                };
                let said = summary(&done, How::Trash, &[]);
                let r = done.trash_refused.clone().unwrap();
                let left = (r.left.len(), r.sidecars_gone, r.frame_gone, r.was_gone);
                let counts = (done.frames.len(), done.vanished, done.sidecars);
                let jpegs = (done.companions.len(), done.untried);
                let disk = (all(&bin), all(&dir.join("shoot")));
                greycard_render::testing::remove_dir_retry(&dir);
                (said, left, counts, jpegs, disk)
            };
            let each = run(None);
            assert_eq!(run(Some(FINDER)), each, "{bad}, whole: {whole}");
            assert_eq!(run(Some(ONE_FRAME)), each, "{bad}, whole: {whole}");
        }
    }
}

/// A trash that takes what it can and fails for the rest, as the
/// Recycle Bin does: the frames after the one refused that went are
/// counted gone, and the rest are where they were.
#[test]
fn frames_gone_after_the_one_refused_are_counted_gone() {
    let (dir, bin, frames, p, ok) = many("skips", 7);
    let calls = std::cell::Cell::new(0);
    let done = delete_in(&p, How::Trash, &ok, FINDER, |paths: &[PathBuf]| {
        calls.set(calls.get() + 1);
        // Of F001 nothing goes, F003 leaves its XMP, F004 is left
        // whole, and F006 leaves its JPEG.
        let stays = |p: &PathBuf| {
            let name = p.file_name().unwrap().to_str().unwrap();
            name.starts_with("F001")
                || name == "F003.xmp"
                || name.starts_with("F004")
                || name == "F006.JPG"
        };
        for p in paths.iter().filter(|p| !stays(p)) {
            take(p, &bin);
        }
        if paths.iter().any(stays) {
            return Err("some would not go".to_string());
        }
        Ok(())
    });
    assert_eq!(calls.get(), 2);
    let gone = [0, 2, 3, 5, 6].map(|n: usize| frames[n].clone());
    assert_eq!(done.frames, gone);
    assert_eq!((done.sidecars, done.companions.len()), (9, 4));
    // The JPEG left without its raw is said, as a permanent delete
    // says it.
    let jpeg = frames[6].with_extension("JPG");
    assert_eq!(
        done.companions_left,
        [(jpeg, "some would not go".to_string())]
    );
    let r = done.trash_refused.as_ref().unwrap();
    assert_eq!(r.frame, frames[1]);
    assert!(!r.frame_gone && r.left.len() == 3);
    assert_eq!(done.untried, 1);
    assert!(frames[1].exists() && frames[4].exists());
    greycard_render::testing::remove_dir_retry(&dir);
}

/// A call that fails after some of its files went, where each frame
/// goes on its own: every frame goes, and nothing is refused.
#[test]
fn a_call_that_fails_part_way_is_made_again_a_frame_at_a_time() {
    let (dir, bin, frames, p, ok) = many("part-way", FINDER.frames + 3);
    let calls = std::cell::RefCell::new(Vec::new());
    let done = delete_in(&p, How::Trash, &ok, FINDER, |paths: &[PathBuf]| {
        calls.borrow_mut().push(paths.len());
        // Two whole frames, then no more in this call.
        let most = if paths.len() > 4 * 10 { 8 } else { paths.len() };
        paths[..most].iter().for_each(|p| take(p, &bin));
        if most < paths.len() {
            return Err("too many".to_string());
        }
        Ok(())
    });
    let mut expected = vec![4 * FINDER.frames];
    expected.extend([4].repeat(FINDER.frames - 2));
    expected.push(12);
    assert_eq!(calls.into_inner(), expected);
    assert_eq!(done.frames, frames);
    assert_eq!(done.sidecars, 2 * frames.len());
    assert!(done.trash_refused.is_none() && done.untried == 0);
    greycard_render::testing::remove_dir_retry(&dir);
}

/// A call that takes every file and fails all the same stops the
/// delete there; one that says it took them all and did not is not
/// believed of the frames it left.
#[test]
fn a_calls_answer_is_held_against_the_disk() {
    let (dir, bin, frames, p, ok) = many("all-gone", FINDER.frames + 2);
    let done = delete_in(&p, How::Trash, &ok, FINDER, |paths: &[PathBuf]| {
        paths.iter().for_each(|p| take(p, &bin));
        Err("no answer".to_string())
    });
    assert_eq!(done.frames, frames[..FINDER.frames]);
    let r = done.trash_refused.as_ref().unwrap();
    assert_eq!(r.frame, frames[FINDER.frames - 1]);
    assert!(r.frame_gone && r.left.is_empty());
    assert_eq!(done.untried, 2);
    greycard_render::testing::remove_dir_retry(&dir);

    let (dir, bin, frames, p, ok) = many("not-gone", 3);
    let calls = std::cell::RefCell::new(Vec::new());
    let done = delete_in(&p, How::Trash, &ok, FINDER, |paths: &[PathBuf]| {
        calls.borrow_mut().push(paths.len());
        // The first five alone: F001's raw with F000.
        paths.iter().take(5).for_each(|p| take(p, &bin));
        Ok(())
    });
    assert_eq!(calls.into_inner(), [12, 3, 4]);
    assert_eq!(done.frames, frames);
    assert_eq!((done.vanished, done.sidecars), (0, 6));
    assert_eq!(all(&bin).len(), 12);
    greycard_render::testing::remove_dir_retry(&dir);
}

/// A drive pulled out while the trash has a batch: nothing is at any
/// path then, and no frame of it is counted deleted.
#[test]
fn a_folder_that_goes_away_under_the_trash_counts_nothing_deleted() {
    for n in [1, 5] {
        let (dir, _, frames, p, ok) = many("pulled", n);
        let (shoot_dir, away) = (dir.join("shoot"), dir.join("away"));
        let done = delete_in(&p, How::Trash, &ok, FINDER, |_: &[PathBuf]| {
            greycard_core::testing::rename_retry(&shoot_dir, &away);
            Err("the disk is gone".to_string())
        });
        assert!(done.frames.is_empty() && done.companions.is_empty());
        assert_eq!(done.sidecars, 0);
        let refused = usize::from(done.trash_refused.is_some());
        assert_eq!(refused + done.failed.len() + done.untried, frames.len());
        assert!(summary(&done, How::Trash, &[]).starts_with("nothing was deleted"));
        assert_eq!(all(&away).len(), 4 * n);
        greycard_render::testing::remove_dir_retry(&dir);
    }
}

/// A frame named twice is in no call twice: the second time it is
/// found gone, as it was with a call a frame.
#[test]
fn a_frame_named_twice_is_gone_already_the_second_time() {
    let (dir, bin, frames, mut p, ok) = many("twice", 2);
    p.frames.push(p.frames[0].clone());
    let done = delete_in(&p, How::Trash, &ok, FINDER, |paths: &[PathBuf]| {
        assert_eq!(paths.len(), 8);
        paths.iter().for_each(|p| take(p, &bin));
        Ok(())
    });
    assert_eq!(done.frames.len(), 3);
    assert_eq!(done.frames[2], frames[0]);
    assert_eq!((done.vanished, done.sidecars), (1, 4));
    greycard_render::testing::remove_dir_retry(&dir);
}

/// A raw gone before the confirm, and the trash refusing the
/// sidecar it left: the frame is counted gone already, and the
/// status does not say the trash took it.
#[test]
fn a_raw_gone_before_and_its_sidecar_refused_is_not_said_as_trashed() {
    let dir = scratch("gone-refused");
    let files = shoot(&dir);
    let ok = allowed(std::slice::from_ref(&dir));
    let p = plan(std::slice::from_ref(&files[0]), &[], &ok, false);
    std::fs::remove_file(&files[0]).unwrap();
    let done = delete(&p, How::Trash, &ok, |_: &[PathBuf]| {
        Err("refused".to_string())
    });
    assert_eq!(done.frames, [files[0].clone()]);
    assert_eq!(done.vanished, 1);
    let r = done.trash_refused.clone().unwrap();
    assert!(r.frame_gone && r.was_gone);
    assert_eq!(r.left.len(), 3);
    assert_eq!(
        summary(&done, How::Trash, &[]),
        "moved to the trash: 1 frame and 0 sidecars (1 gone already); A.CR3 was \
         gone already, and the trash refused A.CR3.gcd (left in the folder), \
         A.CR3.xmp (left in the folder), A.xmp (left in the folder): refused"
    );
    greycard_render::testing::remove_dir_retry(&dir);
}

/// `delete` checks each path again whatever the plan says: a plan
/// made by hand with a frame outside the folder deletes nothing
/// of it, and a folder swapped for a link after the plan was made
/// is refused at the confirm.
#[test]
fn delete_refuses_what_the_plan_should_not_have_held() {
    let dir = scratch("handmade");
    let shoot_dir = dir.join("shoot");
    let elsewhere = dir.join("elsewhere");
    std::fs::create_dir_all(&shoot_dir).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    // The symlink swap below is unix only; the files are the
    // shoot's either way.
    #[cfg_attr(not(unix), allow(unused_variables))]
    let files = shoot(&shoot_dir);
    let away = elsewhere.join("A.CR3");
    std::fs::write(&away, b"raw").unwrap();
    let ok = allowed(std::slice::from_ref(&shoot_dir));
    let handmade = Plan {
        frames: vec![Doomed {
            frame: away.clone(),
            companions: Vec::new(),
            sidecars: Vec::new(),
        }],
        refused: Vec::new(),
    };
    let done = delete(&handmade, How::Permanent, &ok, never);
    assert!(done.frames.is_empty());
    assert_eq!(done.failed.len(), 1);
    assert!(away.exists());
    let said = summary(&done, How::Permanent, &[]);
    assert!(said.ends_with("; 1 frame not deleted (A.CR3: A.CR3 is not in the folder open)"));
    #[cfg(unix)]
    {
        // Planned, then the folder swapped for a link to one
        // holding files of the same names.
        let p = plan(&files[..2], &[], &ok, false);
        assert_eq!(p.frames.len(), 2);
        std::fs::write(elsewhere.join("B.CR3"), b"raw").unwrap();
        greycard_core::testing::rename_retry(&shoot_dir, dir.join("moved"));
        std::os::unix::fs::symlink(&elsewhere, &shoot_dir).unwrap();
        let done = delete(&p, How::Permanent, &ok, never);
        assert!(done.frames.is_empty());
        assert_eq!(done.failed.len(), 2);
        assert!(away.exists() && elsewhere.join("B.CR3").exists());
        assert!(dir.join("moved").join("A.CR3").exists());
    }
    greycard_render::testing::remove_dir_retry(&dir);
}

#[test]
fn an_emptied_rejects_folder_goes_and_one_with_anything_left_stays() {
    let dir = scratch("rejects");
    let rejects = dir.join("rejects");
    std::fs::create_dir_all(rejects.join(SIDECAR_FOLDER)).unwrap();
    std::fs::write(rejects.join("notes.txt"), b"mine").unwrap();
    remove_if_empty(&rejects);
    assert!(rejects.join("notes.txt").exists());
    assert!(!rejects.join(SIDECAR_FOLDER).exists());
    std::fs::remove_file(rejects.join("notes.txt")).unwrap();
    remove_if_empty(&rejects);
    assert!(!rejects.exists() && dir.exists());
    greycard_render::testing::remove_dir_retry(&dir);
}
