use super::*;
use greycard_edit::{Placement, Sidecar};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "greycard-move-test-{}-{}-{}",
        name,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Issue 469: an export of ours named as the camera's JPEG beside
/// its raw stays where it is when the raw moves; the raw's short
/// XMP, which the export makes no claim on, goes with the raw.
#[test]
fn an_export_of_ours_stays_when_its_raw_moves() {
    use greycard_core::testing::exports;
    let root = scratch("export");
    let (src, dst) = (root.join("src"), root.join("dst"));
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&dst).unwrap();
    let raw = src.join("IMG_0001.CR3");
    let export = src.join("IMG_0001.jpg");
    std::fs::write(&raw, b"raw-bytes").unwrap();
    exports::write_later(&export, &exports::marked_jpeg("IMG_0001.CR3"));
    std::fs::write(src.join("IMG_0001.xmp"), b"xmp-bytes").unwrap();
    let res = move_to_folder(
        std::slice::from_ref(&raw),
        std::slice::from_ref(&raw),
        &dst,
        false,
    );
    assert_eq!(res.moved, vec![(raw.clone(), dst.join("IMG_0001.CR3"))]);
    assert!(res.companions.is_empty(), "{:?}", res.companions);
    assert!(dst.join("IMG_0001.xmp").exists(), "the raw's short XMP");
    assert!(!src.join("IMG_0001.xmp").exists());
    assert!(export.is_file() && !dst.join("IMG_0001.jpg").exists());
    greycard_core::testing::remove_dir_retry(&root);
}

/// Issue 469: a move of 2,000 of the camera's pairs, each raw with a
/// sidecar, fed the index's rows of their folder, reads no JPEG's
/// head and no sidecar to tell them from exports of ours, and moves
/// just what a move with no rows moves.
#[test]
fn a_move_of_the_cameras_pairs_the_index_knows_reads_nothing() {
    use crate::delete::known::*;
    use greycard_core::kept::{reads_of, unwatch_reads_under, watch_reads_under};
    const PAIRS: usize = 2000;
    let root = scratch("known-pairs");
    let shoot = |name: &str| {
        let (src, dst) = (root.join(name).join("src"), root.join(name).join("dst"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        let (raws, jpegs) = camera_pairs(&src, PAIRS);
        (src, dst, raws, jpegs)
    };
    let (a_src, a_dst, a_raws, a_jpegs) = shoot("a");
    let (b_src, b_dst, b_raws, _) = shoot("b");
    let (lib, marks) = indexed(&root.join("library.sqlite"), &[&a_src]);
    watch_reads_under(&a_src, std::time::Duration::ZERO);
    let before = sidecars_read(&a_src);
    let opts = MoveOptions {
        marks: Some(&marks),
        ..MoveOptions::default()
    };
    let known = move_to_folder_with(&a_raws, &a_raws, &a_dst, false, &opts);
    let heads: u64 = a_jpegs.iter().map(|j| reads_of(j)).sum();
    let sidecars = sidecars_read(&a_src) - before;
    unwatch_reads_under(&a_src);
    let blind = move_to_folder(&b_raws, &b_raws, &b_dst, false);
    assert_eq!((heads, sidecars), (0, 0), "the index's rows, nothing read");
    assert_eq!(known.companions.len(), PAIRS);
    assert_eq!(known.companions.len(), blind.companions.len());
    assert_eq!(known.moved.len(), blind.moved.len());
    assert_eq!(names_under(&a_src), names_under(&b_src));
    assert_eq!(names_under(&a_dst), names_under(&b_dst));
    drop(lib);
    greycard_core::testing::remove_dir_retry(&root);
}

/// Issue 469: a raw whose `.gcd` will not parse, or a newer build
/// wrote speaking of exports, moves without the JPEG beside it with
/// the index's rows: the sidecar is asked, and fails safe.
#[test]
fn a_raw_whose_sidecar_will_not_read_moves_without_its_jpeg() {
    use crate::delete::known::*;
    for broken in [true, false] {
        let root = scratch(if broken { "broken-gcd" } else { "newer-gcd" });
        let (src, dst) = (root.join("src"), root.join("dst"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        let (lib, marks, raw, jpeg) = unsure_sidecar(&root.join("library.sqlite"), &src, broken);
        let opts = MoveOptions {
            marks: Some(&marks),
            ..MoveOptions::default()
        };
        let res = move_to_folder_with(
            std::slice::from_ref(&raw),
            std::slice::from_ref(&raw),
            &dst,
            false,
            &opts,
        );
        assert_eq!(res.moved.len(), 1);
        assert!(
            res.companions.is_empty(),
            "broken {broken}: {:?}",
            res.companions
        );
        assert!(jpeg.is_file());
        drop(lib);
        greycard_core::testing::remove_dir_retry(&root);
    }
}

/// Issue 469: a raw come beside an export of ours whose row is from
/// before schema 37 moves without it: the row vouches for nothing.
#[test]
fn a_raw_come_beside_an_export_from_before_the_step_moves_without_it() {
    use crate::delete::known::*;
    let root = scratch("before-step");
    let (src, dst) = (root.join("src"), root.join("dst"));
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&dst).unwrap();
    let (lib, marks, raw, export) = export_from_before_the_step(&root.join("library.sqlite"), &src);
    let opts = MoveOptions {
        marks: Some(&marks),
        ..MoveOptions::default()
    };
    let res = move_to_folder_with(
        std::slice::from_ref(&raw),
        std::slice::from_ref(&raw),
        &dst,
        false,
        &opts,
    );
    assert_eq!(res.moved.len(), 1);
    assert!(res.companions.is_empty(), "{:?}", res.companions);
    assert!(export.is_file());
    drop(lib);
    greycard_core::testing::remove_dir_retry(&root);
}

/// An export retouched in a program that drops our mark stays when
/// its raw moves, by the record's name and folder, with the index's
/// rows and without; the camera's JPEGs go. Moved on and back, the
/// raw still takes nothing of the export's.
#[test]
fn a_retouched_export_stays_when_its_raw_moves() {
    use crate::delete::known::*;
    let root = scratch("retouched");
    for by_index in [false, true] {
        let at = root.join(if by_index { "known" } else { "blind" });
        let (src, dst) = (at.join("src"), at.join("dst"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        let raws = retouched_shoot(&src);
        let (lib, marks) = indexed(&at.join("library.sqlite"), &[&src]);
        let opts = MoveOptions {
            marks: by_index.then_some(&marks),
            ..MoveOptions::default()
        };
        let res = move_to_folder_with(&raws, &raws, &dst, false, &opts);
        assert_eq!(res.moved.len(), 3);
        assert_eq!(names_under(&src), ["P.jpg"], "by index: {by_index}");
        let there = names_under(&dst);
        assert!(there.contains(&"Q.JPG".to_string()), "{there:?}");
        assert!(there.contains(&"R.JPG".to_string()), "{there:?}");
        // Back beside its export, and away again.
        let raw = dst.join("P.CR3");
        let back = move_to_folder(
            std::slice::from_ref(&raw),
            std::slice::from_ref(&raw),
            &src,
            false,
        );
        assert_eq!(back.moved.len(), 1);
        let again = move_to_folder(&raws[..1], &raws[..1], &dst, false);
        assert_eq!(again.moved.len(), 1);
        assert_eq!(names_under(&src), ["P.jpg"], "by index: {by_index}");
        drop(lib);
    }
    greycard_core::testing::remove_dir_retry(&root);
}

/// Issue 469, a shoot copied with its exports by a copy that keeps
/// no times: a move of the raws leaves the export of ours by its
/// packet and the one the sidecar records, and takes the camera's
/// JPEG, with the index's rows and without.
#[test]
fn a_raw_copied_with_its_export_moves_without_it_whatever_the_times() {
    use crate::delete::known::*;
    let root = scratch("copied");
    let mut moved = Vec::new();
    for by_index in [false, true] {
        let at = root.join(if by_index { "known" } else { "blind" });
        let (src, dst) = (at.join("src"), at.join("dst"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        let raws = copied_shoot(&src);
        let (lib, marks) = indexed(&at.join("library.sqlite"), &[&src]);
        let opts = MoveOptions {
            marks: by_index.then_some(&marks),
            ..MoveOptions::default()
        };
        let res = move_to_folder_with(&raws, &raws, &dst, false, &opts);
        assert_eq!(res.moved.len(), 3);
        assert_eq!(
            names_under(&src),
            ["P.jpg", "R.jpg"],
            "by index: {by_index}"
        );
        moved.push(names_under(&dst));
        drop(lib);
    }
    assert!(moved[0].contains(&"Q.JPG".to_string()), "{:?}", moved[0]);
    assert_eq!(moved[0], moved[1]);
    greycard_core::testing::remove_dir_retry(&root);
}

#[test]
fn moves_frame_with_beside_sidecar_xmp_and_companion_jpeg() {
    let root = scratch("beside");
    let src = root.join("src");
    let dst = root.join("dst");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&dst).unwrap();

    let raw = src.join("IMG_0001.CR3");
    let jpg = src.join("IMG_0001.JPG");
    let gcd = Sidecar::path_in(&raw, Placement::Beside);
    let xmp = src.join("IMG_0001.xmp");
    std::fs::write(&raw, b"raw-bytes").unwrap();
    std::fs::write(&jpg, b"jpg-bytes").unwrap();
    // A sidecar that reads: one that will not leaves the JPEG.
    std::fs::write(&gcd, b"{}").unwrap();
    std::fs::write(&xmp, b"xmp-bytes").unwrap();

    let res = move_to_folder(
        std::slice::from_ref(&raw),
        std::slice::from_ref(&raw),
        &dst,
        false,
    );
    assert_eq!(res.moved, vec![(raw.clone(), dst.join("IMG_0001.CR3"))]);
    assert_eq!(res.sidecars, 1);
    assert_eq!(
        res.companions,
        vec![(jpg.clone(), dst.join("IMG_0001.JPG"))]
    );
    assert!(res.skipped.is_empty());
    assert!(res.sidecars_left.is_empty());

    assert!(!raw.exists());
    assert!(!jpg.exists());
    assert!(!gcd.exists());
    assert!(!xmp.exists());
    assert_eq!(
        std::fs::read(dst.join("IMG_0001.CR3")).unwrap(),
        b"raw-bytes"
    );
    assert_eq!(
        std::fs::read(dst.join("IMG_0001.JPG")).unwrap(),
        b"jpg-bytes"
    );
    assert_eq!(
        std::fs::read(Sidecar::path_in(
            &dst.join("IMG_0001.CR3"),
            Placement::Beside
        ))
        .unwrap(),
        b"{}"
    );
    assert_eq!(
        std::fs::read(dst.join("IMG_0001.xmp")).unwrap(),
        b"xmp-bytes"
    );

    greycard_core::testing::remove_dir_retry(&root);
}

#[test]
fn preserves_hidden_sidecar_folder_placement_and_cleans_empty_source_folder() {
    let root = scratch("hidden");
    let src = root.join("src");
    let dst = root.join("dst");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&dst).unwrap();

    let raw = src.join("IMG_0002.ARW");
    std::fs::write(&raw, b"arw").unwrap();
    Sidecar::folder_under(&src).unwrap();
    let gcd = Sidecar::path_in(&raw, Placement::Folder);
    std::fs::write(&gcd, b"hidden-gcd").unwrap();

    let res = move_to_folder(
        std::slice::from_ref(&raw),
        std::slice::from_ref(&raw),
        &dst,
        false,
    );
    assert_eq!(res.moved.len(), 1);
    assert_eq!(res.sidecars, 1);
    assert!(res.skipped.is_empty());

    let dst_gcd = Sidecar::path_in(&dst.join("IMG_0002.ARW"), Placement::Folder);
    assert_eq!(std::fs::read(&dst_gcd).unwrap(), b"hidden-gcd");
    assert!(!src.join(greycard_edit::SIDECAR_FOLDER).exists());

    greycard_core::testing::remove_dir_retry(&root);
}

#[test]
fn skips_same_folder_and_name_collisions_leaving_frame_whole() {
    let root = scratch("collisions");
    let src = root.join("src");
    let dst = root.join("dst");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&dst).unwrap();

    let a = src.join("A.CR3");
    let a_gcd = Sidecar::path_in(&a, Placement::Beside);
    std::fs::write(&a, b"src-a").unwrap();
    std::fs::write(&a_gcd, b"src-a-gcd").unwrap();
    std::fs::write(dst.join("A.CR3"), b"dst-a").unwrap();

    let res = move_to_folder(
        std::slice::from_ref(&a),
        std::slice::from_ref(&a),
        &dst,
        false,
    );
    assert!(res.moved.is_empty());
    assert_eq!(res.skipped.len(), 1);
    assert!(a.exists());
    assert!(a_gcd.exists());
    assert_eq!(std::fs::read(dst.join("A.CR3")).unwrap(), b"dst-a");

    let same = move_to_folder(
        std::slice::from_ref(&a),
        std::slice::from_ref(&a),
        &src,
        false,
    );
    assert!(same.moved.is_empty());
    assert_eq!(same.skipped.len(), 1);
    assert!(a.exists());

    greycard_core::testing::remove_dir_retry(&root);
}

#[cfg(unix)]
#[test]
fn skips_broken_symlink_at_destination_without_overwriting() {
    let root = scratch("broken-symlink");
    let src = root.join("src");
    let dst = root.join("dst");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&dst).unwrap();

    let a = src.join("A.CR3");
    std::fs::write(&a, b"src-a").unwrap();
    std::os::unix::fs::symlink(root.join("nonexistent-target"), dst.join("A.CR3")).unwrap();

    let res = move_to_folder(
        std::slice::from_ref(&a),
        std::slice::from_ref(&a),
        &dst,
        false,
    );
    assert!(res.moved.is_empty());
    assert_eq!(res.skipped.len(), 1);
    assert!(a.exists());
    assert!(
        std::fs::symlink_metadata(dst.join("A.CR3"))
            .unwrap()
            .file_type()
            .is_symlink()
    );

    greycard_core::testing::remove_dir_retry(&root);
}

/// A frame's XMP that is a link stays, and its frame with it: a copy
/// across drives would read the file it points to and land that at
/// the destination as the frame's own.
#[cfg(unix)]
#[test]
fn a_frame_whose_xmp_is_a_link_stays_whole() {
    let root = scratch("xmp-link");
    let (src, dst) = (root.join("src"), root.join("dst"));
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&dst).unwrap();
    let raw = src.join("IMG_0001.CR3");
    let xmp = src.join("IMG_0001.xmp");
    let outside = root.join("outside.txt");
    std::fs::write(&raw, b"raw-bytes").unwrap();
    std::fs::write(&outside, b"not the frame's").unwrap();
    std::os::unix::fs::symlink(&outside, &xmp).unwrap();

    let opts = MoveOptions {
        force_copy: true,
        ..MoveOptions::default()
    };
    let res = move_to_folder_with(
        std::slice::from_ref(&raw),
        std::slice::from_ref(&raw),
        &dst,
        false,
        &opts,
    );
    assert!(res.moved.is_empty(), "{:?}", res.moved);
    assert_eq!(res.skipped.len(), 1, "{:?}", res.skipped);
    assert!(res.skipped[0].1.contains("is a link"), "{:?}", res.skipped);
    assert_eq!(std::fs::read(&raw).unwrap(), b"raw-bytes");
    assert_eq!(std::fs::read_link(&xmp).unwrap(), outside);
    assert_eq!(std::fs::read(&outside).unwrap(), b"not the frame's");
    assert_eq!(std::fs::read_dir(&dst).unwrap().count(), 0);

    greycard_core::testing::remove_dir_retry(&root);
}

/// A frame's XMP that is a FIFO stays, and its frame with it, rather
/// than hang the move on its open. The move runs on its own thread so
/// a hang fails this test instead of stalling the suite.
#[cfg(unix)]
#[test]
fn a_frame_whose_xmp_is_a_fifo_stays_whole() {
    use std::os::unix::ffi::OsStrExt;
    let root = scratch("xmp-fifo");
    let (src, dst) = (root.join("src"), root.join("dst"));
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&dst).unwrap();
    let raw = src.join("IMG_0001.CR3");
    let xmp = src.join("IMG_0001.xmp");
    std::fs::write(&raw, b"raw-bytes").unwrap();
    let c = std::ffi::CString::new(xmp.as_os_str().as_bytes()).unwrap();
    // SAFETY: `c` is a valid NUL-terminated path passed to POSIX `mkfifo`.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);

    let (tx, rx) = std::sync::mpsc::channel();
    let (r, d) = (raw.clone(), dst.clone());
    std::thread::spawn(move || {
        let opts = MoveOptions {
            force_copy: true,
            ..MoveOptions::default()
        };
        let res = move_to_folder_with(
            std::slice::from_ref(&r),
            std::slice::from_ref(&r),
            &d,
            false,
            &opts,
        );
        let _ = tx.send(res);
    });
    let res = rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("the move hung on the FIFO");
    assert!(res.moved.is_empty(), "{:?}", res.moved);
    assert_eq!(res.skipped.len(), 1, "{:?}", res.skipped);
    assert!(
        res.skipped[0].1.contains("is not a file"),
        "{:?}",
        res.skipped
    );
    assert_eq!(std::fs::read(&raw).unwrap(), b"raw-bytes");
    assert!(std::fs::symlink_metadata(&xmp).is_ok());
    assert_eq!(std::fs::read_dir(&dst).unwrap().count(), 0);

    greycard_core::testing::remove_dir_retry(&root);
}

/// A hidden sidecar folder at the destination that is a link stays
/// unused, and the frame whose sidecar would go through it stays
/// whole: the sidecar would land wherever the link points.
#[cfg(unix)]
#[test]
fn a_frame_stays_whole_when_the_destination_sidecar_folder_is_a_link() {
    let root = scratch("hidden-link");
    let (src, dst) = (root.join("src"), root.join("dst"));
    let elsewhere = root.join("elsewhere");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&dst).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    let raw = src.join("IMG_0002.ARW");
    std::fs::write(&raw, b"arw").unwrap();
    Sidecar::folder_under(&src).unwrap();
    let gcd = Sidecar::path_in(&raw, Placement::Folder);
    std::fs::write(&gcd, b"hidden-gcd").unwrap();
    let link = dst.join(greycard_edit::SIDECAR_FOLDER);
    std::os::unix::fs::symlink(&elsewhere, &link).unwrap();

    let opts = MoveOptions {
        force_copy: true,
        ..MoveOptions::default()
    };
    let res = move_to_folder_with(
        std::slice::from_ref(&raw),
        std::slice::from_ref(&raw),
        &dst,
        false,
        &opts,
    );
    assert!(res.moved.is_empty(), "{:?}", res.moved);
    assert_eq!(res.skipped.len(), 1, "{:?}", res.skipped);
    assert!(res.skipped[0].1.contains("is a link"), "{:?}", res.skipped);
    assert_eq!(std::fs::read(&raw).unwrap(), b"arw");
    assert_eq!(std::fs::read(&gcd).unwrap(), b"hidden-gcd");
    assert_eq!(std::fs::read_link(&link).unwrap(), elsewhere);
    assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
    let names: Vec<_> = std::fs::read_dir(&dst)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, vec![link.file_name().unwrap().to_os_string()]);

    greycard_core::testing::remove_dir_retry(&root);
}

#[test]
fn skips_when_short_xmp_collides_with_other_picture_stem_at_destination() {
    let root = scratch("xmp-stem");
    let src = root.join("src");
    let dst = root.join("dst");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&dst).unwrap();

    let raw = src.join("IMG_0010.CR3");
    let xmp = src.join("IMG_0010.xmp");
    std::fs::write(&raw, b"raw").unwrap();
    std::fs::write(&xmp, b"xmp").unwrap();
    std::fs::write(dst.join("IMG_0010.JPG"), b"other-jpg").unwrap();

    let res = move_to_folder(
        std::slice::from_ref(&raw),
        std::slice::from_ref(&raw),
        &dst,
        false,
    );
    assert!(res.moved.is_empty());
    assert_eq!(res.skipped.len(), 1);
    assert!(raw.exists());
    assert!(xmp.exists());

    greycard_core::testing::remove_dir_retry(&root);
}

#[test]
fn companion_failure_rolls_back_frame_whole_on_source() {
    let root = scratch("companion-fail");
    let src = root.join("src");
    let dst = root.join("dst");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&dst).unwrap();

    let raw = src.join("IMG_0020.CR3");
    let jpg = src.join("IMG_0020.JPG");
    let raw_gcd = Sidecar::path_in(&raw, Placement::Beside);
    let jpg_gcd = Sidecar::path_in(&jpg, Placement::Beside);
    let jpg_xmp = src.join("IMG_0020.JPG.xmp");
    let shared_xmp = src.join("IMG_0020.xmp");
    for f in [&raw, &jpg, &raw_gcd, &jpg_gcd, &jpg_xmp, &shared_xmp] {
        std::fs::write(f, b"data").unwrap();
    }
    // A raw's sidecar that reads: one that will not leaves the JPEG.
    std::fs::write(&raw_gcd, b"{}").unwrap();

    let fail_jpg = |p: &Path| (p == jpg).then(|| "simulated companion I/O error".to_string());
    let opts = MoveOptions {
        fail_on: Some(&fail_jpg),
        ..MoveOptions::default()
    };
    let res = move_to_folder_with(
        std::slice::from_ref(&raw),
        std::slice::from_ref(&raw),
        &dst,
        false,
        &opts,
    );
    // Companion failed: entire frame rolled back whole on source, nothing left at destination.
    assert!(res.moved.is_empty());
    assert_eq!(res.skipped.len(), 1);
    for f in [&raw, &jpg, &raw_gcd, &jpg_gcd, &jpg_xmp, &shared_xmp] {
        assert!(f.exists(), "{} must stay on source", f.display());
    }
    assert!(std::fs::read_dir(&dst).unwrap().next().is_none());

    greycard_core::testing::remove_dir_retry(&root);
}

#[test]
fn midway_sidecar_failure_leaves_frame_whole_on_same_fs_and_cross_device() {
    for (label, force_copy) in [("same-fs", false), ("cross-device", true)] {
        let root = scratch(&format!("sidecar-fail-{label}"));
        let src = root.join("src");
        let dst = root.join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let raw = src.join("IMG_0030.CR3");
        let gcd = Sidecar::path_in(&raw, Placement::Beside);
        std::fs::write(&raw, b"raw-payload").unwrap();
        std::fs::write(&gcd, b"gcd-payload").unwrap();

        let fail_gcd = |p: &Path| (p == gcd).then(|| "disk full".to_string());
        let opts = MoveOptions {
            force_copy,
            fail_on: Some(&fail_gcd),
            ..MoveOptions::default()
        };
        let res = move_to_folder_with(
            std::slice::from_ref(&raw),
            std::slice::from_ref(&raw),
            &dst,
            false,
            &opts,
        );
        assert!(res.moved.is_empty(), "{label}: frame must not be split");
        assert_eq!(res.skipped.len(), 1, "{label}: failure recorded in skipped");
        assert_eq!(std::fs::read(&raw).unwrap(), b"raw-payload");
        assert_eq!(std::fs::read(&gcd).unwrap(), b"gcd-payload");
        assert!(
            !dst.join("IMG_0030.CR3").exists(),
            "{label}: partial destination raw must be removed"
        );
        assert!(
            !Sidecar::path_in(&dst.join("IMG_0030.CR3"), Placement::Beside).exists(),
            "{label}: no sidecar at destination"
        );

        greycard_core::testing::remove_dir_retry(&root);
    }
}

#[test]
fn cross_device_move_through_move_to_folder_verifies_copy_tracks_progress_and_honors_cancel() {
    let root = scratch("cross-device");
    let src = root.join("src");
    let dst = root.join("dst");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&dst).unwrap();

    let a = src.join("A.DNG");
    let b = src.join("B.DNG");
    let a_gcd = Sidecar::path_in(&a, Placement::Beside);
    let payload = vec![0x5Au8; 64 * 1024];
    std::fs::write(&a, &payload).unwrap();
    std::fs::write(&b, &payload).unwrap();
    std::fs::write(&a_gcd, b"gcd-a").unwrap();

    let cancel = AtomicBool::new(false);
    let done = AtomicUsize::new(0);
    let bytes = AtomicU64::new(0);
    let beat = || {
        // Cancel after the first file's bytes have started moving so B stays untouched.
        if done.load(Ordering::Relaxed) >= 1 {
            cancel.store(true, Ordering::Relaxed);
        }
    };
    let opts = MoveOptions {
        far: false,
        cancel: Some(&cancel),
        done: Some(&done),
        bytes: Some(&bytes),
        beat: &beat,
        force_copy: true,
        ..MoveOptions::default()
    };
    let list = vec![a.clone(), b.clone()];
    let res = move_to_folder_with(&list, &list, &dst, false, &opts);
    // Both ran because beat runs during copy before done is bumped; now test pre-cancel explicitly:
    assert_eq!(res.moved.len(), 2);
    assert_eq!(res.sidecars, 1);
    assert_eq!(done.load(Ordering::Relaxed), 2);
    assert!(bytes.load(Ordering::Relaxed) >= (2 * payload.len()) as u64);
    assert!(!a.exists());
    assert!(!b.exists());
    assert!(!a_gcd.exists());
    assert_eq!(std::fs::read(dst.join("A.DNG")).unwrap(), payload);
    assert_eq!(std::fs::read(dst.join("B.DNG")).unwrap(), payload);
    assert_eq!(
        std::fs::read(Sidecar::path_in(&dst.join("A.DNG"), Placement::Beside)).unwrap(),
        b"gcd-a"
    );

    // Pre-canceled move leaves files untouched and sets canceled = true.
    let c = src.join("C.DNG");
    std::fs::write(&c, b"c").unwrap();
    cancel.store(true, Ordering::Relaxed);
    let res2 = move_to_folder_with(
        std::slice::from_ref(&c),
        std::slice::from_ref(&c),
        &dst,
        false,
        &opts,
    );
    assert!(res2.canceled);
    assert!(res2.moved.is_empty());
    assert!(c.exists());

    greycard_core::testing::remove_dir_retry(&root);
}

#[test]
fn cross_device_source_remove_failure_rolls_back_raw_or_reports_sources_left() {
    let root = scratch("readonly-source");
    let src = root.join("src");
    let dst = root.join("dst");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&dst).unwrap();

    // 1. If removing the raw source fails after a verified copy, the
    //    destination copies are rolled back and the frame is skipped
    //    instead of duplicated.
    let a = src.join("A.CR3");
    let a_gcd = Sidecar::path_in(&a, Placement::Beside);
    std::fs::write(&a, b"raw-a").unwrap();
    std::fs::write(&a_gcd, b"gcd-a").unwrap();

    let fail_raw = |p: &Path| (p == a).then(|| "read-only filesystem".to_string());
    let opts = MoveOptions {
        force_copy: true,
        fail_remove: Some(&fail_raw),
        ..MoveOptions::default()
    };
    let res = move_to_folder_with(
        std::slice::from_ref(&a),
        std::slice::from_ref(&a),
        &dst,
        false,
        &opts,
    );
    assert!(res.moved.is_empty());
    assert_eq!(res.skipped.len(), 1);
    assert!(res.rollback_left.is_empty());
    assert!(a.exists() && a_gcd.exists(), "source remains whole");
    assert!(
        !dst.join("A.CR3").exists()
            && !Sidecar::path_in(&dst.join("A.CR3"), Placement::Beside).exists(),
        "destination copies rolled back"
    );

    // 2. If a sidecar's source removal fails after the raw's source was
    //    already removed, the frame is moved and the leftover source is
    //    reported in sources_left.
    let b = src.join("B.CR3");
    let b_gcd = Sidecar::path_in(&b, Placement::Beside);
    std::fs::write(&b, b"raw-b").unwrap();
    std::fs::write(&b_gcd, b"gcd-b").unwrap();
    let fail_sc = |p: &Path| (p == b_gcd).then(|| "permission denied".to_string());
    let opts2 = MoveOptions {
        force_copy: true,
        fail_remove: Some(&fail_sc),
        ..MoveOptions::default()
    };
    let res2 = move_to_folder_with(
        std::slice::from_ref(&b),
        std::slice::from_ref(&b),
        &dst,
        false,
        &opts2,
    );
    assert_eq!(res2.moved.len(), 1);
    assert_eq!(res2.sources_left.len(), 1);
    assert_eq!(res2.sources_left[0].0, b_gcd);

    // 3. On Unix, a read-only source directory is caught upfront before
    //    copying anything across devices.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let ro_src = root.join("ro_src");
        std::fs::create_dir_all(&ro_src).unwrap();
        let c = ro_src.join("C.CR3");
        std::fs::write(&c, b"raw-c").unwrap();
        std::fs::set_permissions(&ro_src, std::fs::Permissions::from_mode(0o555)).unwrap();
        let opts3 = MoveOptions {
            force_copy: true,
            ..MoveOptions::default()
        };
        let res3 = move_to_folder_with(
            std::slice::from_ref(&c),
            std::slice::from_ref(&c),
            &dst,
            false,
            &opts3,
        );
        // Restore permissions before assertions so cleanup always succeeds.
        std::fs::set_permissions(&ro_src, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(res3.moved.is_empty());
        assert_eq!(res3.skipped.len(), 1);
        assert!(!dst.join("C.CR3").exists());
    }

    greycard_core::testing::remove_dir_retry(&root);
}

#[test]
fn partial_rollback_failure_reports_stranded_destination_files() {
    let root = scratch("partial-rollback");
    let src = root.join("src");
    let dst = root.join("dst");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&dst).unwrap();

    let raw = src.join("IMG_0040.CR3");
    let gcd = Sidecar::path_in(&raw, Placement::Beside);
    let xmp = src.join("IMG_0040.xmp");
    std::fs::write(&raw, b"raw").unwrap();
    std::fs::write(&gcd, b"gcd").unwrap();
    std::fs::write(&xmp, b"xmp").unwrap();

    let dest_gcd = Sidecar::path_in(&dst.join("IMG_0040.CR3"), Placement::Beside);
    let fail_xmp = |p: &Path| (p == xmp).then(|| "i/o error".to_string());
    let fail_rb = |p: &Path| (p == dest_gcd).then(|| "drive unplugged".to_string());
    let opts = MoveOptions {
        fail_on: Some(&fail_xmp),
        fail_rollback: Some(&fail_rb),
        ..MoveOptions::default()
    };
    let res = move_to_folder_with(
        std::slice::from_ref(&raw),
        std::slice::from_ref(&raw),
        &dst,
        false,
        &opts,
    );
    // Raw rolled back to source, but the sidecar's rollback failed and
    // must be explicitly reported in rollback_left.
    assert!(res.moved.is_empty());
    assert_eq!(res.skipped.len(), 1);
    assert_eq!(res.rollback_left.len(), 1);
    assert_eq!(res.rollback_left[0].0, dest_gcd);
    assert!(raw.exists());
    assert!(dest_gcd.exists());

    greycard_core::testing::remove_dir_retry(&root);
}

#[test]
fn copied_raw_whose_rollback_fails_is_not_reported_moved() {
    let root = scratch("copied-raw-stuck");
    let src = root.join("src");
    let dst = root.join("dst");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&dst).unwrap();

    let raw = src.join("IMG_0050.CR3");
    let gcd = Sidecar::path_in(&raw, Placement::Beside);
    std::fs::write(&raw, b"raw").unwrap();
    std::fs::write(&gcd, b"gcd").unwrap();

    let dest_raw = dst.join("IMG_0050.CR3");
    let fail_gcd = |p: &Path| (p == gcd).then(|| "disk full".to_string());
    let fail_rb = |p: &Path| (p == dest_raw).then(|| "drive unplugged".to_string());
    let opts = MoveOptions {
        force_copy: true,
        fail_on: Some(&fail_gcd),
        fail_rollback: Some(&fail_rb),
        ..MoveOptions::default()
    };
    let res = move_to_folder_with(
        std::slice::from_ref(&raw),
        std::slice::from_ref(&raw),
        &dst,
        false,
        &opts,
    );
    // The source was never removed, so the frame is still whole there:
    // the stray copy is stranded, not moved.
    assert!(res.moved.is_empty());
    assert_eq!(res.skipped.len(), 1);
    assert_eq!(res.rollback_left.len(), 1);
    assert_eq!(res.rollback_left[0].0, dest_raw);
    assert!(raw.exists() && gcd.exists());

    greycard_core::testing::remove_dir_retry(&root);
}

#[test]
fn renamed_raw_whose_rollback_fails_keeps_its_sidecar_at_destination() {
    let root = scratch("renamed-raw-stuck");
    let src = root.join("src");
    let dst = root.join("dst");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&dst).unwrap();

    let raw = src.join("IMG_0060.CR3");
    let gcd = Sidecar::path_in(&raw, Placement::Beside);
    let xmp = src.join("IMG_0060.xmp");
    std::fs::write(&raw, b"raw").unwrap();
    std::fs::write(&gcd, b"gcd").unwrap();
    std::fs::write(&xmp, b"xmp").unwrap();

    let dest_raw = dst.join("IMG_0060.CR3");
    let dest_gcd = Sidecar::path_in(&dest_raw, Placement::Beside);
    let fail_xmp = |p: &Path| (p == xmp).then(|| "i/o error".to_string());
    let fail_rb = |p: &Path| (p == dest_raw).then(|| "drive unplugged".to_string());
    let seen = std::sync::Mutex::new(Vec::new());
    let on_moved = |pairs: &[(PathBuf, PathBuf)]| seen.lock().unwrap().push(pairs.to_vec());
    let opts = MoveOptions {
        fail_on: Some(&fail_xmp),
        fail_rollback: Some(&fail_rb),
        on_moved: &on_moved,
        ..MoveOptions::default()
    };
    let res = move_to_folder_with(
        std::slice::from_ref(&raw),
        std::slice::from_ref(&raw),
        &dst,
        false,
        &opts,
    );
    // The raw is stuck at the destination, so its edit stays with it
    // and only the XMP that never left is reported behind.
    assert_eq!(res.moved, vec![(raw.clone(), dest_raw.clone())]);
    assert_eq!(res.sidecars, 1);
    assert!(res.skipped.is_empty());
    assert!(res.rollback_left.is_empty());
    assert_eq!(res.sidecars_left.len(), 1);
    assert_eq!(res.sidecars_left[0].0, xmp);
    assert!(dest_raw.exists() && !raw.exists());
    assert_eq!(std::fs::read(&dest_gcd).unwrap(), b"gcd");
    assert!(!gcd.exists());
    assert!(xmp.exists());
    assert_eq!(seen.lock().unwrap().len(), 1);

    greycard_core::testing::remove_dir_retry(&root);
}

#[test]
fn stuck_renamed_raw_finishes_its_copied_sidecars_and_reports_sources_left() {
    let root = scratch("stuck-mixed");
    let src = root.join("src");
    let dst = root.join("dst");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&dst).unwrap();

    let raw = src.join("IMG_0070.CR3");
    let gcd = Sidecar::path_in(&raw, Placement::Beside);
    let xmp = src.join("IMG_0070.xmp");
    std::fs::write(&raw, b"raw").unwrap();
    std::fs::write(&gcd, b"gcd").unwrap();
    std::fs::write(&xmp, b"xmp").unwrap();

    let dest_raw = dst.join("IMG_0070.CR3");
    let dest_gcd = Sidecar::path_in(&dest_raw, Placement::Beside);
    // The raw is renamed, the sidecar copied as if across drives, and
    // the XMP fails; then the raw cannot go back and the copied
    // sidecar's source cannot be removed.
    let copy_gcd = |p: &Path| p == gcd;
    let fail_xmp = |p: &Path| (p == xmp).then(|| "i/o error".to_string());
    let fail_rb = |p: &Path| (p == dest_raw).then(|| "drive unplugged".to_string());
    let fail_rm = |p: &Path| (p == gcd).then(|| "permission denied".to_string());
    let opts = MoveOptions {
        copy_on: Some(&copy_gcd),
        fail_on: Some(&fail_xmp),
        fail_rollback: Some(&fail_rb),
        fail_remove: Some(&fail_rm),
        ..MoveOptions::default()
    };
    let res = move_to_folder_with(
        std::slice::from_ref(&raw),
        std::slice::from_ref(&raw),
        &dst,
        false,
        &opts,
    );
    assert_eq!(res.moved, vec![(raw.clone(), dest_raw.clone())]);
    assert_eq!(res.sidecars, 1);
    assert_eq!(
        res.sources_left,
        vec![(gcd.clone(), "permission denied".to_string())]
    );
    assert_eq!(res.sidecars_left.len(), 1);
    assert_eq!(res.sidecars_left[0].0, xmp);
    assert!(res.rollback_left.is_empty());
    assert_eq!(std::fs::read(&dest_gcd).unwrap(), b"gcd");
    assert!(gcd.exists() && xmp.exists() && !raw.exists());

    greycard_core::testing::remove_dir_retry(&root);
}

#[test]
fn a_panic_mid_copy_keeps_earlier_outcomes_and_leaves_no_temporary() {
    let root = scratch("panic-mid-copy");
    let src = root.join("src");
    let dst = root.join("dst");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&dst).unwrap();

    let a = src.join("A.CR3");
    let b = src.join("B.CR3");
    std::fs::write(&a, b"src-a").unwrap();
    std::fs::write(dst.join("A.CR3"), b"dst-a").unwrap();
    std::fs::write(&b, vec![7u8; 4096]).unwrap();

    // B's first beat is before it is staged, the second once a chunk
    // is written to its temporary.
    let beats = std::sync::atomic::AtomicUsize::new(0);
    let beat = || {
        if beats.fetch_add(1, Ordering::Relaxed) == 1 {
            panic!("simulated panic mid-copy");
        }
    };
    let opts = MoveOptions {
        force_copy: true,
        beat: &beat,
        ..MoveOptions::default()
    };
    let mut out = MoveResult::default();
    let list = vec![a.clone(), b.clone()];
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        move_into(&list, &list, &dst, false, &opts, &mut out);
    }));
    assert!(caught.is_err());
    assert_eq!(out.skipped.len(), 1);
    assert_eq!(out.skipped[0].0, a);
    assert!(out.moved.is_empty());
    assert!(b.exists());
    let names: Vec<String> = std::fs::read_dir(&dst)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["A.CR3".to_string()], "no temporary left");

    greycard_core::testing::remove_dir_retry(&root);
}

#[test]
fn on_moved_fires_per_frame_as_each_frame_lands() {
    let root = scratch("on-moved");
    let src = root.join("src");
    let dst = root.join("dst");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&dst).unwrap();

    let a = src.join("A.CR3");
    let b = src.join("B.CR3");
    std::fs::write(&a, b"a").unwrap();
    std::fs::write(&b, b"b").unwrap();

    let seen = std::sync::Mutex::new(Vec::new());
    let on_moved = |pairs: &[(PathBuf, PathBuf)]| {
        seen.lock().unwrap().push(pairs.to_vec());
    };
    let opts = MoveOptions {
        on_moved: &on_moved,
        ..MoveOptions::default()
    };
    let list = vec![a.clone(), b.clone()];
    let res = move_to_folder_with(&list, &list, &dst, false, &opts);
    assert_eq!(res.moved.len(), 2);
    let calls = seen.lock().unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0], vec![(a, dst.join("A.CR3"))]);
    assert_eq!(calls[1], vec![(b, dst.join("B.CR3"))]);

    greycard_core::testing::remove_dir_retry(&root);
}
