use super::*;
use std::time::Duration;

/// A folder of this test's own under the temporary directory, as the
/// file system spells it (macOS's temporary directory is behind a
/// link), removed when the guard drops.
fn dir(name: &str) -> greycard_engine::testing::Scratch {
    greycard_engine::testing::scratch_dir(&format!("import-{name}"))
}

fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn options(card: &Path, dest: &Path) -> Options {
    Options {
        source: card.to_path_buf(),
        destination: dest.to_path_buf(),
        subfolder: String::new(),
        name: "{name}".into(),
        preset: None,
        fresh: Default::default(),
        backup: None,
        library: None,
        placement: Some(Placement::Folder),
        profiles: Vec::new(),
        verify: false,
    }
}

fn go(o: &Options) -> Report {
    run(o, &scan(&o.source).unwrap(), &Job::default(), |_| {})
}

#[test]
fn time_tokens_import_milliseconds_and_resolve_collisions() {
    use greycard_library::fixture::{R5, write_frame_with_subseconds};
    let root = dir("time-tokens");
    let card = root.join("card");
    let dest = root.join("dest");
    std::fs::create_dir_all(&card).unwrap();
    std::fs::create_dir_all(&dest).unwrap();
    for (name, seed) in [("a.tif", 1), ("b.tif", 2)] {
        write_frame_with_subseconds(&card.join(name), &R5, seed, Some("007"));
    }
    write_frame_with_subseconds(&card.join("c.tif"), &R5, 3, None);
    let mut o = options(&card, &dest);
    o.name = "{yyyy}{mm}{dd}-{hours}{mins}{secs}-{ms}".into();
    let report = go(&o);
    assert!(report.error.is_none(), "{report:?}");
    assert_eq!(report.frames, 3);
    assert!(dest.join("20240824-153239-007.tif").exists());
    assert!(dest.join("20240824-153239-007-1.tif").exists());
    assert!(dest.join("20240824-153239-000.tif").exists());
    greycard_render::testing::remove_dir_retry(&root);
}

#[test]
fn time_tokens_read_a_raws_fractional_capture_time() {
    use greycard_library::fixture::write_mosaic_dng_with_subseconds;
    let root = dir("time-tokens-raw");
    let raw = root.join("a.dng");
    write_mosaic_dng_with_subseconds(&raw, "2024:08:24 15:32:39", "42");
    let pattern = "{hours}{mins}{secs}-{ms}";
    assert_eq!(
        naming::expand(pattern, &fields_of(&raw, 1)).unwrap(),
        "153239-420"
    );
    let frame = crate::export_name::Frame {
        source: raw.clone(),
        shot: Some(crate::export_name::read_shot(&raw)),
        ..Default::default()
    };
    assert_eq!(
        crate::export_name::stem(pattern, &frame, 1, 1).unwrap(),
        "153239-420"
    );
    greycard_render::testing::remove_dir_retry(&root);
}

fn go_with_sequence_path(o: &Options, path: &Path) -> Report {
    run_with_sequence_path(
        o,
        &scan(&o.source).unwrap(),
        &Job::default(),
        |_| {},
        Some(path.to_path_buf()),
    )
}

/// Every file under `dir`, hidden ones included, links not followed.
fn all(d: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
        let p = e.path();
        if e.file_type().unwrap().is_dir() {
            out.extend(all(&p));
        } else {
            out.push(p);
        }
    }
    out.sort();
    out
}

/// No file in `dir` or under it has a temporary's name.
fn no_temporaries(dir: &Path) {
    let tmp: Vec<_> = all(dir)
        .into_iter()
        .filter(|f| name_of(f).ends_with(TEMPORARY))
        .collect();
    assert!(tmp.is_empty(), "{tmp:?}");
}

/// A raw takes its JPEG and its XMP, a picture alone is a frame, a
/// video and an XMP with no frame are left, and hidden files are
/// not seen. Nothing here needs to be a real raw: the scan goes by
/// the names.
#[test]
fn a_card_is_read_into_frames_and_companions() {
    let root = dir("scan");
    let card = root.join("DCIM");
    let a = card.join("100CANON");
    let b = card.join("101CANON");
    for (f, body) in [
        (a.join("IMG_0001.CR3"), b"raw1".as_slice()),
        (a.join("IMG_0001.JPG"), b"jpg1"),
        (a.join("IMG_0001.CR3.xmp"), b"<x/>"),
        (a.join("IMG_0002.JPG"), b"jpg2"),
        (a.join("MVI_0003.MP4"), b"mov"),
        (a.join("IMG_0004.xmp"), b"<x/>"),
        (a.join("._IMG_0001.CR3"), b"mac"),
        (b.join("IMG_0001.CR3"), b"raw1b"),
        (b.join("IMG_0001.xmp"), b"<x/>"),
    ] {
        write(&f, body);
    }
    let s = scan(&card).unwrap();
    assert_eq!(
        s.items,
        vec![
            Item {
                file: a.join("IMG_0001.CR3"),
                companions: vec![a.join("IMG_0001.CR3.xmp"), a.join("IMG_0001.JPG")],
            },
            Item {
                file: a.join("IMG_0002.JPG"),
                companions: vec![],
            },
            Item {
                file: b.join("IMG_0001.CR3"),
                companions: vec![b.join("IMG_0001.xmp")],
            },
        ]
    );
    assert_eq!(s.left, vec![a.join("IMG_0004.xmp"), a.join("MVI_0003.MP4")]);
    assert_eq!(s.files(), 6);
    assert_eq!(
        companion_name(
            &a.join("IMG_0001.CR3"),
            Path::new("x/2026-0001.CR3"),
            &a.join("IMG_0001.CR3.xmp")
        ),
        "2026-0001.CR3.xmp"
    );
}

/// Two raws of one stem are two frames, and the camera's JPEG goes
/// with the camera's raw rather than the DNG made from it, as the
/// browser pairs them, though the DNG comes first by name.
#[test]
fn the_jpeg_of_two_raws_of_one_stem_goes_with_the_cameras() {
    let root = dir("scan-two");
    let card = root.join("DCIM");
    for (f, body) in [
        ("DSCF0001.DNG", b"dng".as_slice()),
        ("DSCF0001.JPG", b"jpg"),
        ("DSCF0001.RAF", b"raf"),
    ] {
        write(&card.join(f), body);
    }
    let s = scan(&card).unwrap();
    assert_eq!(
        s.items,
        vec![
            Item {
                file: card.join("DSCF0001.DNG"),
                companions: vec![],
            },
            Item {
                file: card.join("DSCF0001.RAF"),
                companions: vec![card.join("DSCF0001.JPG")],
            },
        ]
    );
}

/// A High Res Shot's merge (`.ORF`) and its single frame (`.ORI`)
/// are two frames: the JPEG and the shared `P1.xmp` go with the
/// ORF, the XMP naming a raw whole with that raw. An ORI alone
/// takes nothing by its stem: the JPEG is a frame of its own, and
/// the short XMP is left.
#[test]
fn a_high_res_shot_and_its_single_frame_are_two_frames() {
    let root = dir("scan-ori");
    let card = root.join("DCIM").join("100OMSYS");
    for name in [
        "P1.ORI",
        "P1.ORI.xmp",
        "P1.JPG",
        "P1.ORF",
        "P1.ORF.xmp",
        "P1.xmp",
        "P2.ORI",
        "P2.ORI.xmp",
        "P2.JPG",
        "P2.xmp",
    ] {
        write(&card.join(name), name.as_bytes());
    }
    let s = scan(&card).unwrap();
    let at = |name: &str| card.join(name);
    assert_eq!(
        s.items,
        vec![
            Item {
                file: at("P1.ORF"),
                companions: vec![at("P1.JPG"), at("P1.ORF.xmp"), at("P1.xmp")],
            },
            Item {
                file: at("P1.ORI"),
                companions: vec![at("P1.ORI.xmp")],
            },
            Item {
                file: at("P2.JPG"),
                companions: vec![],
            },
            Item {
                file: at("P2.ORI"),
                companions: vec![at("P2.ORI.xmp")],
            },
        ]
    );
    assert_eq!(s.left, [at("P2.xmp")]);
    greycard_render::testing::remove_dir_retry(&root);
}

/// A Pentax card: each `.PEF` is a frame that takes its JPEG and its
/// XMP, and the import copies all three.
#[test]
fn a_pentax_raw_is_a_frame_and_imports_with_its_companions() {
    let root = dir("scan-pef");
    let card = root.join("card/DCIM/100_0101");
    for name in [
        "IMGP0001.PEF",
        "IMGP0001.JPG",
        "IMGP0001.xmp",
        "imgp0002.pef",
    ] {
        write(&card.join(name), name.as_bytes());
    }
    let o = options(&root.join("card/DCIM"), &root.join("photos"));
    let s = scan(&o.source).unwrap();
    let at = |name: &str| card.join(name);
    assert_eq!(
        s.items,
        vec![
            Item {
                file: at("IMGP0001.PEF"),
                companions: vec![at("IMGP0001.JPG"), at("IMGP0001.xmp")],
            },
            Item {
                file: at("imgp0002.pef"),
                companions: vec![],
            },
        ]
    );
    assert!(s.left.is_empty(), "{:?}", s.left);
    let r = go(&o);
    assert_eq!(r.error, None);
    assert_eq!((r.frames, r.files), (2, 4));
    for name in [
        "IMGP0001.PEF",
        "IMGP0001.JPG",
        "IMGP0001.xmp",
        "imgp0002.pef",
    ] {
        let got = std::fs::read(root.join("photos").join(name)).unwrap();
        assert_eq!(got, name.as_bytes(), "{name}");
    }
    no_temporaries(&root);
    greycard_render::testing::remove_dir_retry(&root);
}

/// A Hasselblad card: each `.3FR` is a frame that takes its JPEG and
/// its XMP, and the import copies all three.
#[test]
fn a_hasselblad_raw_is_a_frame_and_imports_with_its_companions() {
    let root = dir("scan-3fr");
    let card = root.join("card/DCIM/100HBLAD");
    let names = [
        "B0000001.3FR",
        "B0000001.JPG",
        "B0000001.xmp",
        "b0000002.3fr",
    ];
    for name in names {
        write(&card.join(name), name.as_bytes());
    }
    let o = options(&root.join("card/DCIM"), &root.join("photos"));
    let s = scan(&o.source).unwrap();
    let at = |name: &str| card.join(name);
    assert_eq!(
        s.items,
        vec![
            Item {
                file: at("B0000001.3FR"),
                companions: vec![at("B0000001.JPG"), at("B0000001.xmp")],
            },
            Item {
                file: at("b0000002.3fr"),
                companions: vec![],
            },
        ]
    );
    assert!(s.left.is_empty(), "{:?}", s.left);
    let r = go(&o);
    assert_eq!(r.error, None);
    assert_eq!((r.frames, r.files), (2, 4));
    for name in names {
        let got = std::fs::read(root.join("photos").join(name)).unwrap();
        assert_eq!(got, name.as_bytes(), "{name}");
    }
    no_temporaries(&root);
    greycard_render::testing::remove_dir_retry(&root);
}

/// An older Canon card: each `.CRW` is a frame that takes its JPEG and
/// its XMP, and the import copies all three.
#[test]
fn a_canon_crw_is_a_frame_and_imports_with_its_companions() {
    let root = dir("scan-crw");
    let card = root.join("card/DCIM/100CANON");
    let names = [
        "CRW_0001.CRW",
        "CRW_0001.JPG",
        "CRW_0001.xmp",
        "crw_0002.crw",
    ];
    for name in names {
        write(&card.join(name), name.as_bytes());
    }
    let o = options(&root.join("card/DCIM"), &root.join("photos"));
    let s = scan(&o.source).unwrap();
    let at = |name: &str| card.join(name);
    assert_eq!(
        s.items,
        vec![
            Item {
                file: at("CRW_0001.CRW"),
                companions: vec![at("CRW_0001.JPG"), at("CRW_0001.xmp")],
            },
            Item {
                file: at("crw_0002.crw"),
                companions: vec![],
            },
        ]
    );
    assert!(s.left.is_empty(), "{:?}", s.left);
    let r = go(&o);
    assert_eq!(r.error, None);
    assert_eq!((r.frames, r.files), (2, 4));
    for name in names {
        let got = std::fs::read(root.join("photos").join(name)).unwrap();
        assert_eq!(got, name.as_bytes(), "{name}");
    }
    no_temporaries(&root);
    greycard_render::testing::remove_dir_retry(&root);
}

/// Every way an XMP is named finds its frame: the stem's raw for
/// `X.xmp`, the raw it names whole in any case, the raw of a
/// camera JPEG for darktable's `IMG.JPG.xmp`, a lone JPEG for its
/// own, of two raws of a stem the one it names or else the one the
/// JPEG goes with, and one naming a raw not there the stem's raw.
#[test]
fn an_xmp_goes_with_the_frame_its_name_says() {
    let root = dir("scan-xmp");
    let card = root.join("DCIM");
    for name in [
        "A.RAF",
        "A.xmp",
        "B.RAF",
        "B.RAF.xmp",
        "c.raf",
        "C.RAF.XMP",
        "D.CR3",
        "D.JPG",
        "D.JPG.xmp",
        "E.JPG",
        "E.JPG.xmp",
        "F.DNG",
        "F.DNG.xmp",
        "F.JPG",
        "F.JPG.xmp",
        "F.RAF",
        "F.xmp",
        "G.xmp",
        "H.DNG",
        "H.CR2.xmp",
    ] {
        write(&card.join(name), name.as_bytes());
    }
    let s = scan(&card).unwrap();
    let at = |name: &str| card.join(name);
    let item = |file: &str, companions: &[&str]| Item {
        file: at(file),
        companions: companions.iter().map(|c| at(c)).collect(),
    };
    assert_eq!(
        s.items,
        vec![
            item("A.RAF", &["A.xmp"]),
            item("B.RAF", &["B.RAF.xmp"]),
            item("D.CR3", &["D.JPG", "D.JPG.xmp"]),
            item("E.JPG", &["E.JPG.xmp"]),
            item("F.DNG", &["F.DNG.xmp"]),
            item("F.RAF", &["F.JPG", "F.JPG.xmp", "F.xmp"]),
            item("H.DNG", &["H.CR2.xmp"]),
            item("c.raf", &["C.RAF.XMP"]),
        ]
    );
    assert_eq!(s.left, [at("G.xmp")]);
    greycard_render::testing::remove_dir_retry(&root);
}

/// Every frame lands under its name, the companions beside it
/// under the same new name, each verified, the card untouched, and
/// a backup made of each; the same card again is all "already
/// there", even under another name.
#[test]
fn an_import_copies_verifies_and_backs_up_and_a_second_is_already_there() {
    let root = dir("copy");
    let card = root.join("card/DCIM/100CANON");
    write(&card.join("IMG_0001.CR3"), &vec![7u8; 3 * CHUNK + 5]);
    write(&card.join("IMG_0001.JPG"), b"camera jpeg");
    write(&card.join("IMG_0002.CR3"), &vec![9u8; 1000]);
    let card_before: Vec<_> = all(&root.join("card"))
        .into_iter()
        .map(|p| (p.clone(), std::fs::read(&p).unwrap()))
        .collect();
    let dest = root.join("photos");
    let backup = root.join("backup");
    let mut o = options(&root.join("card/DCIM"), &dest);
    o.name = "shoot-{seq}".into();
    o.subfolder = "set".into();
    o.backup = Some(backup.clone());
    check(&o).unwrap();
    let s = scan(&o.source).unwrap();
    let mut seen = Vec::new();
    let r = run(&o, &s, &Job::default(), |progress| {
        if let Progress::Importing(i, n, name) = progress {
            seen.push((i, n, name.to_string()));
        }
    });
    assert_eq!(r.error, None);
    assert_eq!((r.frames, r.files, r.backed_up), (2, 3, 3));
    assert_eq!(r.bytes, (3 * CHUNK + 5 + 11 + 1000) as u64);
    assert_eq!(
        seen,
        vec![(0, 2, "IMG_0001.CR3".into()), (1, 2, "IMG_0002.CR3".into())]
    );
    for (name, from) in [
        ("shoot-0001.CR3", "IMG_0001.CR3"),
        ("shoot-0001.JPG", "IMG_0001.JPG"),
        ("shoot-0002.CR3", "IMG_0002.CR3"),
    ] {
        let want = std::fs::read(card.join(from)).unwrap();
        assert_eq!(std::fs::read(dest.join("set").join(name)).unwrap(), want);
        assert_eq!(std::fs::read(backup.join("set").join(name)).unwrap(), want);
    }
    assert_eq!(r.main_folder(), Some(dest.join("set").as_path()));
    // The card as it was, and no sidecar with no preset.
    let card_after: Vec<_> = all(&root.join("card"))
        .into_iter()
        .map(|p| (p.clone(), std::fs::read(&p).unwrap()))
        .collect();
    assert_eq!(card_after, card_before);
    assert!(
        !dest
            .join("set")
            .join(greycard_edit::SIDECAR_FOLDER)
            .exists()
    );
    no_temporaries(&root);

    // Again, under another pattern: nothing copied.
    o.name = "{name}".into();
    let again = run(&o, &s, &Job::default(), |_| {});
    assert_eq!((again.frames, again.already, again.files), (0, 2, 0));
    assert!(!dest.join("set/IMG_0001.CR3").exists());
    assert!(
        again.line(&dest).contains("2 already there"),
        "{}",
        again.line(&dest)
    );
}

#[test]
fn date_sequence_continues_across_import_jobs_and_destinations() {
    let root = dir("date-seq");
    let first_card = root.join("first-card/DCIM");
    let second_card = root.join("second-card/DCIM");
    let first_file = first_card.join("IMG_0001.CR3");
    let second_file = second_card.join("IMG_0002.CR3");
    write(&first_file, b"first frame");
    write(&second_file, b"second frame");

    let captured = std::time::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    for file in [&first_file, &second_file] {
        std::fs::File::options()
            .write(true)
            .open(file)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(captured))
            .unwrap();
    }

    let sequence_file = root.join("counters.json");
    let first_destination = root.join("first-destination");
    let mut first = options(&first_card, &first_destination);
    first.name = "{date}-{date-seq}".into();
    let imported = go_with_sequence_path(&first, &sequence_file);
    assert_eq!(
        (imported.frames, imported.error.is_none()),
        (1, true),
        "{imported:?}"
    );
    assert!(
        all(&first_destination)
            .iter()
            .any(|p| name_of(p).ends_with("-0001.CR3"))
    );

    let again = go_with_sequence_path(&first, &sequence_file);
    assert_eq!((again.already, again.frames), (1, 0), "{again:?}");

    let second_destination = root.join("second-destination");
    let mut second = options(&second_card, &second_destination);
    second.subfolder = "seq-{date-seq}".into();
    let imported = go_with_sequence_path(&second, &sequence_file);
    assert_eq!(
        (imported.frames, imported.error.is_none()),
        (1, true),
        "{imported:?}"
    );
    assert!(all(&second_destination).iter().any(|p| {
        p.parent()
            .and_then(Path::file_name)
            .is_some_and(|name| name == "seq-0002")
    }));
    greycard_render::testing::remove_dir_retry(&root);
}

#[test]
fn date_sequence_numbers_only_new_frames_beside_total_and_is_untouched_without_it() {
    let root = dir("date-seq-total");
    let card = root.join("card/DCIM");
    let dest = root.join("photos");
    let captured = std::time::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    for (name, body) in [
        ("01.CR3", &b"already"[..]),
        ("02.CR3", b"new one"),
        ("03.CR3", b"new two"),
    ] {
        let file = card.join(name);
        write(&file, body);
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(captured))
            .unwrap();
    }
    write(&dest.join("old.CR3"), b"already");
    let sequence_file = root.join("counters.json");

    // Without the token, the counters are neither read nor made.
    let mut plain = options(&card, &root.join("plain"));
    plain.name = "{seq} of {total}".into();
    let report = go_with_sequence_path(&plain, &sequence_file);
    assert_eq!((report.frames, report.error), (3, None));
    assert!(!sequence_file.exists());

    // The frame already there takes no number, and `{total}` counts
    // the two new ones as it does alone.
    let mut o = options(&card, &dest);
    o.name = "{seq} of {total} {date-seq}".into();
    let report = go_with_sequence_path(&o, &sequence_file);
    assert_eq!(report.error, None);
    assert_eq!((report.frames, report.already), (2, 1));
    for name in ["0002 of 2 0001.CR3", "0003 of 2 0002.CR3"] {
        assert!(dest.join(name).is_file(), "{name}");
    }
    greycard_render::testing::remove_dir_retry(&root);
}

#[test]
fn total_counts_new_frames_including_duplicates_on_the_card() {
    for verify in [false, true] {
        let root = dir(if verify { "total-verify" } else { "total-fast" });
        let card = root.join("card/DCIM");
        let dest = root.join("photos");
        let backup = root.join("backup");
        write(&card.join("01.CR3"), b"already");
        write(&card.join("02.CR3"), b"new one");
        write(&card.join("02.JPG"), b"jpeg");
        write(&card.join("03.CR3"), b"new one");
        write(&card.join("04.CR3"), b"new two");
        write(&dest.join("old.CR3"), b"already");
        let mut o = options(&card, &dest);
        o.name = "{seq} of {total}".into();
        o.subfolder = "set-{total}".into();
        o.backup = Some(backup.clone());
        o.verify = verify;
        let report = go(&o);
        assert_eq!(report.error, None);
        assert_eq!((report.frames, report.already), (2, 2));
        for path in ["0002 of 2.CR3", "0002 of 2.JPG", "0004 of 2.CR3"] {
            assert!(dest.join("set-2").join(path).is_file(), "{path}");
            assert!(backup.join("set-2").join(path).is_file(), "{path}");
        }
        greycard_render::testing::remove_dir_retry(&root);
    }
}

#[test]
fn total_uses_the_selected_duplicate_comparison_within_the_card() {
    let root = dir("total-card-verify");
    let card = root.join("card/DCIM");
    let body = vec![7; 3 * greycard_library::hash::HEAD];
    let mut different_middle = body.clone();
    different_middle[greycard_library::hash::HEAD + 1] = 8;
    write(&card.join("01.CR3"), &body);
    write(&card.join("02.CR3"), &different_middle);
    for (verify, count) in [(false, 1), (true, 2)] {
        let dest = root.join(if verify { "verified" } else { "fast" });
        let mut o = options(&card, &dest);
        o.name = "{seq} of {total}".into();
        o.verify = verify;
        let report = go(&o);
        assert_eq!(report.error, None);
        assert_eq!(report.frames, count);
        assert!(dest.join(format!("0001 of {count}.CR3")).is_file());
    }
    greycard_render::testing::remove_dir_retry(&root);
}

#[test]
fn date_sequence_starts_over_for_a_different_capture_day() {
    let root = dir("date-seq-days");
    let path = root.join("counters.json");
    let day = Day {
        year: 2026,
        month: 9,
        day: 24,
        hour: 0,
        minute: 0,
        second: 0,
    };
    let next_day = Day { day: 25, ..day };
    assert_eq!(date_sequence_at(&path, day, true).unwrap(), 1);
    assert_eq!(date_sequence_at(&path, day, true).unwrap(), 2);
    assert_eq!(date_sequence_at(&path, next_day, true).unwrap(), 1);
    greycard_render::testing::remove_dir_retry(&root);
}

#[test]
fn total_excludes_a_frame_matching_an_earlier_companion() {
    let root = dir("total-companion");
    let card = root.join("card/DCIM");
    write(&card.join("01/A.CR3"), b"raw");
    write(&card.join("01/A.JPG"), b"camera jpeg");
    write(&card.join("02/B.JPG"), b"camera jpeg");
    let dest = root.join("photos");
    let mut o = options(&card, &dest);
    o.name = "{seq} of {total}".into();
    let report = go(&o);
    assert_eq!(report.error, None);
    assert_eq!((report.frames, report.already), (1, 1));
    assert!(dest.join("0001 of 1.CR3").is_file());
    assert!(dest.join("0001 of 1.JPG").is_file());
    greycard_render::testing::remove_dir_retry(&root);
}

#[test]
fn date_sequence_reservations_from_concurrent_jobs_do_not_overlap() {
    let root = dir("date-seq-concurrent");
    let path = root.join("counters.json");
    let day = Day {
        year: 2026,
        month: 9,
        day: 24,
        hour: 0,
        minute: 0,
        second: 0,
    };
    let mut numbers = std::thread::scope(|scope| {
        let jobs: Vec<_> = (0..16)
            .map(|_| scope.spawn(|| date_sequence_at(&path, day, true).unwrap()))
            .collect();
        jobs.into_iter()
            .map(|job| job.join().unwrap())
            .collect::<Vec<_>>()
    });
    numbers.sort_unstable();
    assert_eq!(numbers, (1..=16).collect::<Vec<_>>());
    assert_eq!(date_sequence_at(&path, day, false).unwrap(), 17);
    greycard_render::testing::remove_dir_retry(&root);
}

#[test]
fn total_stops_if_a_companion_collision_changes_the_plan() {
    let root = dir("total-companion-collision");
    let card = root.join("card/DCIM");
    write(&card.join("01/A.CR3"), b"raw");
    write(&card.join("01/A.JPG"), b"camera jpeg");
    write(&card.join("02/B.JPG"), b"camera jpeg");
    let dest = root.join("photos");
    write(&dest.join("0001 of 1.JPG"), b"another jpeg");
    let mut o = options(&card, &dest);
    o.name = "{seq} of {total}".into();
    let report = go(&o);
    assert!(report.error.is_some());
    assert_eq!(report.frames, 1);
    assert_eq!(
        std::fs::read(dest.join("0001 of 1.JPG")).unwrap(),
        b"another jpeg"
    );
    assert!(!dest.join("0002 of 1.JPG").exists());
    greycard_render::testing::remove_dir_retry(&root);
}

#[test]
fn total_preflight_can_stop_without_copying() {
    let root = dir("total-cancel");
    let card = root.join("card/DCIM");
    let dest = root.join("photos");
    write(&card.join("01.CR3"), b"first");
    write(&card.join("02.CR3"), b"second");
    let mut o = options(&card, &dest);
    o.name = "{total}-{name}".into();
    let job = Job::default();
    let report = run(&o, &scan(&card).unwrap(), &job, |progress| {
        if matches!(progress, Progress::Checking(1, _, _)) {
            job.cancel();
        }
    });
    assert!(report.canceled);
    assert_eq!(report.frames, 0);
    assert!(all(&dest).is_empty());
    greycard_render::testing::remove_dir_retry(&root);
}

#[test]
fn date_sequence_preview_does_not_reserve_and_bad_counters_are_not_replaced() {
    let root = dir("date-seq-preview");
    let path = root.join("counters.json");
    let day = Day {
        year: 2026,
        month: 9,
        day: 24,
        hour: 0,
        minute: 0,
        second: 0,
    };
    assert_eq!(date_sequence_at(&path, day, false).unwrap(), 1);
    assert!(!path.exists());
    assert_eq!(date_sequence_at(&path, day, true).unwrap(), 1);
    assert_eq!(date_sequence_at(&path, day, false).unwrap(), 2);
    assert_eq!(date_sequence_at(&path, day, true).unwrap(), 2);
    // Replaced whole, through no temporary file left beside it.
    let mut names: Vec<String> = all(&root).iter().map(|p| name_of(p)).collect();
    names.sort();
    assert_eq!(names, ["counters.json", "counters.json.lock"]);
    std::fs::write(&path, b"not JSON").unwrap();
    assert!(date_sequence_at(&path, day, false).is_err());
    assert!(date_sequence_at(&path, day, true).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"not JSON");
    greycard_render::testing::remove_dir_retry(&root);
}

/// A counter file that will not read stops the import with a line in
/// the user's words, the file and the parser's complaint left to the
/// log.
#[test]
fn a_bad_counter_file_stops_the_import_in_plain_words() {
    let root = dir("date-seq-bad");
    let card = root.join("card/DCIM");
    write(&card.join("IMG_0001.CR3"), b"frame");
    let sequence_file = root.join("counters.json");
    std::fs::write(&sequence_file, b"not JSON").unwrap();
    let dest = root.join("photos");
    let mut o = options(&card, &dest);
    o.name = "{date}-{date-seq}".into();
    let report = go_with_sequence_path(&o, &sequence_file);
    let (_, why) = report.error.as_ref().expect("the import stopped");
    assert_eq!(why, "the date sequence counter could not be read or saved");
    assert_eq!(report.frames, 0);
    greycard_render::testing::remove_dir_retry(&root);
}

/// The counters are kept in greycard's data folder as the library
/// finds its own, `XDG_DATA_HOME` and all.
#[test]
fn the_counters_are_beside_the_library() {
    let library = greycard_library::Library::user_path().expect("a data folder");
    let counters = date_sequence_path().unwrap();
    assert_eq!(
        counters.parent().and_then(Path::parent),
        library.parent(),
        "{}",
        counters.display()
    );
}

#[test]
fn total_verification_stops_when_canceled() {
    let root = dir("total-hash-cancel");
    let file = root.join("frame.CR3");
    write(&file, b"frame");
    let job = Job::default();
    job.cancel();
    assert!(hash_for_plan(&file, Some(&job)).is_err());
    greycard_render::testing::remove_dir_retry(&root);
}

#[test]
fn total_preflight_stops_if_a_source_changes_before_copying() {
    let root = dir("total-changed");
    let card = root.join("card/DCIM");
    let dest = root.join("photos");
    let file = card.join("01.CR3");
    write(&file, b"before");
    let mut o = options(&card, &dest);
    o.name = "{total}-{name}".into();
    let report = run(&o, &scan(&card).unwrap(), &Job::default(), |progress| {
        if matches!(progress, Progress::Importing(0, _, _)) {
            write(&file, b"changed size");
        }
    });
    assert!(report.error.is_some());
    assert_eq!(report.frames, 0);
    assert!(all(&dest).is_empty());
    greycard_render::testing::remove_dir_retry(&root);
}

#[test]
fn total_preflight_stops_if_an_existing_match_changes() {
    let root = dir("total-match-changed");
    let card = root.join("card/DCIM");
    let dest = root.join("photos");
    write(&card.join("01.CR3"), b"same");
    let existing = dest.join("old.CR3");
    write(&existing, b"same");
    let mut o = options(&card, &dest);
    o.name = "{total}-{name}".into();
    o.verify = true;
    let report = run(&o, &scan(&card).unwrap(), &Job::default(), |progress| {
        if matches!(progress, Progress::Importing(0, _, _)) {
            write(&existing, b"changed size");
        }
    });
    assert!(report.error.is_some());
    assert_eq!(report.frames, 0);
    assert_eq!(std::fs::read(&existing).unwrap(), b"changed size");
    greycard_render::testing::remove_dir_retry(&root);
}

#[test]
fn total_preflight_reports_a_missing_source_before_copying() {
    let root = dir("total-unreadable");
    let card = root.join("card/DCIM");
    let dest = root.join("photos");
    write(&card.join("01.CR3"), b"first");
    let missing = card.join("02.CR3");
    write(&missing, b"second");
    let mut o = options(&card, &dest);
    o.name = "{total}-{name}".into();
    let report = run(&o, &scan(&card).unwrap(), &Job::default(), |progress| {
        if matches!(progress, Progress::Checking(1, _, _)) {
            std::fs::remove_file(&missing).unwrap();
        }
    });
    assert!(report.error.is_some());
    assert_eq!(report.frames, 0);
    assert!(all(&dest).is_empty());
    greycard_render::testing::remove_dir_retry(&root);
}

#[test]
fn total_excludes_a_frame_found_in_the_library() {
    let root = dir("total-library");
    let library_folder = root.join("library");
    write(&library_folder.join("old.CR3"), b"already indexed");
    let db = root.join("library.sqlite");
    greycard_library::Library::open(&db)
        .unwrap()
        .index_folder(&library_folder, &mut |_| {})
        .unwrap();
    let card = root.join("card/DCIM");
    write(&card.join("01.CR3"), b"already indexed");
    write(&card.join("02.CR3"), b"new frame");
    let dest = root.join("photos");
    let mut o = options(&card, &dest);
    o.library = Some(db);
    o.name = "{seq} of {total}".into();
    let report = go(&o);
    assert_eq!(report.error, None);
    assert_eq!((report.frames, report.already), (1, 1));
    assert!(dest.join("0002 of 1.CR3").is_file());
    greycard_render::testing::remove_dir_retry(&root);
}

/// A folder in the destination that cannot be read (`lost+found` at a
/// drive's root) is passed over, as the walk without `{total}` does:
/// the import goes on, and the files it can read still count as there.
#[cfg(unix)]
#[test]
fn total_passes_over_an_unreadable_folder_in_the_destination() {
    use std::os::unix::fs::PermissionsExt;
    let root = dir("total-unreadable-folder");
    let card = root.join("card/DCIM");
    write(&card.join("01.CR3"), b"already");
    write(&card.join("02.CR3"), b"new frame");
    let dest = root.join("photos");
    write(&dest.join("old.CR3"), b"already");
    let locked = dest.join("lost+found");
    write(&locked.join("lost.CR3"), b"lost");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    // As root the folder still reads, and there is nothing to test.
    if std::fs::read_dir(&locked).is_ok() {
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        greycard_render::testing::remove_dir_retry(&root);
        return;
    }
    let mut o = options(&card, &dest);
    o.name = "{seq} of {total}".into();
    let report = go(&o);
    // Restored before the asserts, so the cleanup always can.
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(report.error, None);
    assert_eq!((report.frames, report.already), (1, 1));
    assert!(dest.join("0002 of 1.CR3").is_file());
    greycard_render::testing::remove_dir_retry(&root);
}

/// A frame already there is known without its probe, which reads the
/// raw's metadata (it once read most raws whole: off a slow card that
/// was most of a second a frame before a single new one was copied).
/// The first run probes each new frame; the second, all of them there,
/// none.
#[test]
fn a_frame_already_there_is_not_probed() {
    let root = dir("unprobed");
    let card = root.join("card/DCIM/100OMSYS");
    write(&card.join("P0000001.ORF"), &vec![3u8; 70_000]);
    write(&card.join("P0000002.ORF"), &vec![4u8; 90_000]);
    let dest = root.join("dest");
    let o = options(&root.join("card/DCIM"), &dest);
    let first = go(&o);
    assert_eq!((first.frames, first.error), (2, None));
    let probed = probed_under(&card);
    assert_eq!(probed, 2, "each new frame probed once");

    let again = go(&o);
    assert_eq!((again.already, again.frames, again.error), (2, 0, None));
    assert_eq!(
        probed_under(&card) - probed,
        0,
        "a frame already there probed"
    );
    greycard_render::testing::remove_dir_retry(&root);
}

/// A frame already there still gets its companions and its backup:
/// a run with no backup then one with a backup leaves a full backup,
/// and a companion missing from the destination is put back.
#[test]
fn a_frame_already_there_still_gets_its_companions_and_backup() {
    let root = dir("already");
    let card = root.join("card/DCIM/100CANON");
    write(&card.join("IMG_0001.CR3"), b"raw one");
    write(&card.join("IMG_0001.JPG"), b"jpeg one");
    write(&card.join("IMG_0002.CR3"), b"raw two");
    let dest = root.join("dest");
    let mut o = options(&root.join("card/DCIM"), &dest);
    let first = go(&o);
    assert_eq!((first.frames, first.files), (2, 3));
    std::fs::remove_file(dest.join("IMG_0001.JPG")).unwrap();

    let backup = root.join("backup");
    o.backup = Some(backup.clone());
    let second = go(&o);
    assert_eq!(second.error, None);
    assert_eq!((second.frames, second.already), (0, 2));
    assert_eq!(second.files, 1, "the JPEG put back");
    assert_eq!(
        std::fs::read(dest.join("IMG_0001.JPG")).unwrap(),
        b"jpeg one"
    );
    assert_eq!(second.backed_up, 3);
    for name in ["IMG_0001.CR3", "IMG_0001.JPG", "IMG_0002.CR3"] {
        assert_eq!(
            std::fs::read(backup.join(name)).unwrap(),
            std::fs::read(card.join(name)).unwrap()
        );
    }
    // A third run has nothing left to do.
    let third = go(&o);
    assert_eq!((third.files, third.backed_up, third.already), (0, 0, 2));
}

/// A name that is there with other bytes is never
/// written over; the frame goes in as `-1` and the line says so.
#[test]
fn a_name_taken_by_another_file_goes_in_numbered() {
    let root = dir("taken");
    let card = root.join("card/DCIM");
    write(&card.join("IMG_0001.CR3"), b"from the card");
    write(&card.join("IMG_0001.JPG"), b"its jpeg");
    write(&card.join("IMG_0002.CR3"), b"second");
    let dest = root.join("dest");
    write(&dest.join("IMG_0001.CR3"), b"last year's frame");
    let r = go(&options(&card, &dest));
    assert_eq!((r.frames, r.renamed, r.already), (2, 1, 0));
    assert_eq!(
        std::fs::read(dest.join("IMG_0001.CR3")).unwrap(),
        b"last year's frame"
    );
    assert_eq!(
        std::fs::read(dest.join("IMG_0001-1.CR3")).unwrap(),
        b"from the card"
    );
    // The JPEG follows its frame's new name.
    assert_eq!(
        std::fs::read(dest.join("IMG_0001-1.JPG")).unwrap(),
        b"its jpeg"
    );
    assert!(
        r.line(&dest).contains("1 renamed with -1"),
        "{}",
        r.line(&dest)
    );

    // A companion whose name is another file's is said too.
    let card2 = root.join("card2/DCIM");
    write(&card2.join("IMG_0009.CR3"), b"nine");
    write(&card2.join("IMG_0009.JPG"), b"nine's jpeg");
    write(&dest.join("IMG_0009.JPG"), b"some other jpeg");
    let r = go(&options(&card2, &dest));
    assert_eq!((r.frames, r.companions_left), (1, 1));
    assert!(
        r.line(&dest).contains("1 JPEG or XMP not copied"),
        "{}",
        r.line(&dest)
    );
}

/// Two frames of one name in one run (two folders of the card)
/// are told apart rather than one written over the other.
#[test]
fn two_frames_of_one_name_in_a_run_both_land() {
    let root = dir("twice");
    let card = root.join("card/DCIM");
    write(&card.join("100CANON/IMG_0001.CR3"), b"first body");
    write(&card.join("101CANON/IMG_0001.CR3"), b"second body");
    let dest = root.join("dest");
    let r = go(&options(&card, &dest));
    assert_eq!(r.frames, 2);
    // Its own frame's name is not "another file's".
    assert_eq!(r.renamed, 0);
    assert_eq!(
        std::fs::read(dest.join("IMG_0001.CR3")).unwrap(),
        b"first body"
    );
    assert_eq!(
        std::fs::read(dest.join("IMG_0001-1.CR3")).unwrap(),
        b"second body"
    );
}

/// The stop is heard between frames: the frame in hand lands whole,
/// the rest are not begun, and nothing half-written is left.
#[test]
fn a_cancel_lands_the_frame_in_hand_and_leaves_no_partial_file() {
    let root = dir("cancel");
    let card = root.join("card/DCIM");
    for i in 1..=4 {
        write(
            &card.join(format!("IMG_000{i}.CR3")),
            &vec![i as u8; CHUNK + 17],
        );
    }
    let dest = root.join("dest");
    let job = Job::default();
    let r = run(
        &options(&card, &dest),
        &scan(&card).unwrap(),
        &job,
        |progress| {
            if matches!(progress, Progress::Importing(1, _, _)) {
                job.cancel();
            }
        },
    );
    assert!(r.canceled);
    assert_eq!(r.frames, 2);
    let landed: Vec<_> = all(&dest).iter().map(|p| name_of(p)).collect();
    assert_eq!(landed, vec!["IMG_0001.CR3", "IMG_0002.CR3"]);
    assert_eq!(
        std::fs::read(dest.join("IMG_0002.CR3")).unwrap().len(),
        CHUNK + 17
    );
    assert!(r.line(&dest).starts_with("import stopped: 2 of 4 frames"));
    no_temporaries(&root);
}

/// Stop pressed while a frame is checked against what is there stops
/// the run; a copy that then fails (a full disk) is still the error.
#[test]
fn a_stop_during_the_check_stops_and_a_copy_error_is_still_the_error() {
    let root = dir("stop-or-error");
    let card = root.join("card/DCIM");
    write(&card.join("01.CR3"), b"same");
    let dest = root.join("photos");
    write(&dest.join("old.CR3"), b"same");
    let mut o = options(&card, &dest);
    o.name = "{total}-{name}".into();
    let job = Job::default();
    let r = run(&o, &scan(&card).unwrap(), &job, |progress| {
        if matches!(progress, Progress::Importing(0, _, _)) {
            job.cancel();
        }
    });
    assert!(r.canceled);
    assert_eq!(r.error, None);

    // The folder the frame goes in is a file: the copy cannot land.
    write(&card.join("02.CR3"), b"new");
    write(&dest.join("set"), b"in the way");
    o.subfolder = "set".into();
    let job = Job::default();
    let r = run(&o, &scan(&card).unwrap(), &job, |progress| {
        if matches!(progress, Progress::Importing(1, _, _)) {
            job.cancel();
        }
    });
    assert!(!r.canceled);
    let (file, _) = r.error.expect("the copy's error is reported");
    assert_eq!(file, card.join("02.CR3"));
    greycard_render::testing::remove_dir_retry(&root);
}

/// A card that fails partway through a file: the error names the
/// file, no file of that name is made, and the temporary is gone.
#[test]
fn a_read_error_leaves_nothing_behind() {
    struct Dying(usize);
    impl Read for Dying {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.0 == 0 {
                return Err(std::io::Error::other("I/O error on the card"));
            }
            let k = buf.len().min(self.0);
            buf[..k].fill(3);
            self.0 -= k;
            Ok(k)
        }
    }
    let root = dir("dying");
    let to = root.join("dest/IMG_0001.CR3");
    let e = land_from(&mut Dying(CHUNK + 100), None, None, &to, None).unwrap_err();
    assert!(format!("{e:#}").contains("I/O error on the card"), "{e:#}");
    assert!(!to.exists());
    no_temporaries(&root);
    // A read that ends short of the file's size is not a smaller
    // file.
    let e = land_from(&mut &b"short"[..], None, Some(9), &to, None).unwrap_err();
    assert!(format!("{e:#}").contains("read 5 bytes of the 9"), "{e:#}");
    assert!(!to.exists());
    no_temporaries(&root);

    // A bad file in a run stops the run there and says which.
    let card = root.join("card/DCIM");
    write(&card.join("IMG_0001.CR3"), b"fine");
    write(&card.join("IMG_0002.CR3"), b"fine too");
    let dest = root.join("run");
    let mut s = scan(&card).unwrap();
    // Gone between the scan and its copy, as a card pulled out.
    std::fs::remove_file(card.join("IMG_0001.CR3")).unwrap();
    s.items.swap(0, 1);
    let r = run(&options(&card, &dest), &s, &Job::default(), |_| {});
    assert_eq!(r.frames, 1);
    let (file, _) = r.error.clone().expect("the missing file stops it");
    assert_eq!(file, card.join("IMG_0001.CR3"));
    assert!(r.line(&dest).contains("IMG_0001.CR3"), "{}", r.line(&dest));
    no_temporaries(&root);
}

/// The index's hash reads the head and the size, so a copy whose
/// tail is wrong has the same one; the verify's whole-file hash
/// does not.
#[test]
fn a_copy_wrong_in_its_tail_passes_the_head_hash_and_fails_the_whole_one() {
    let root = dir("tail");
    let mut body = vec![5u8; greycard_library::hash::HEAD + 4096];
    let good = root.join("good.CR3");
    std::fs::write(&good, &body).unwrap();
    *body.last_mut().unwrap() = 6;
    let bad = root.join("bad.CR3");
    std::fs::write(&bad, &body).unwrap();
    assert_eq!(
        greycard_library::hash_file(&good).unwrap(),
        greycard_library::hash_file(&bad).unwrap()
    );
    assert_ne!(hash_whole(&good).unwrap(), hash_whole(&bad).unwrap());
    // And a backup checked against a hash it does not have is
    // refused, nothing written.
    let to = root.join("backup/good.CR3");
    let e = land(&bad, &to, Some(&hash_whole(&good).unwrap())).unwrap_err();
    assert!(format!("{e:#}").contains("no longer matches"), "{e:#}");
    assert!(!to.exists());
    no_temporaries(&root);
}

/// The library knows a copy by its head and size; a card file that
/// differs from it in its last byte is not that copy. And
/// a row on a camera card (the other slot of a two-slot body,
/// browsed in the editor) is not an import.
#[test]
fn the_library_is_trusted_only_for_the_same_bytes_off_the_card() {
    let root = dir("library");
    let mut body = vec![4u8; greycard_library::hash::HEAD + 4096];
    let dest = root.join("dest");
    write(&dest.join("IMG_0001.CR3"), &body);
    let slot2 = root.join("slot2/DCIM/100CANON");
    write(&slot2.join("IMG_0002.CR3"), b"on the other card");
    let db = root.join("library.sqlite");
    {
        let mut lib = greycard_library::Library::open(&db).unwrap();
        lib.index_folder(&dest, &mut |_| {}).unwrap();
        lib.index_folder(&slot2, &mut |_| {}).unwrap();
    }
    *body.last_mut().unwrap() = 5;
    let card = root.join("card/DCIM");
    write(&card.join("IMG_0001.CR3"), &body);
    write(&card.join("IMG_0002.CR3"), b"on the other card");
    // The destination is elsewhere, so only the library can say.
    let elsewhere = root.join("elsewhere");
    let mut o = options(&card, &elsewhere);
    o.library = Some(db);
    let r = go(&o);
    assert_eq!(r.error, None);
    assert_eq!((r.frames, r.already), (2, 0), "{r:?}");
    assert_eq!(std::fs::read(elsewhere.join("IMG_0001.CR3")).unwrap(), body);

    // The same bytes, off any card: already there.
    let card3 = root.join("card3/DCIM");
    write(
        &card3.join("IMG_0001.CR3"),
        &std::fs::read(dest.join("IMG_0001.CR3")).unwrap(),
    );
    let mut o = options(&card3, &root.join("third"));
    o.library = Some(root.join("library.sqlite"));
    let r = go(&o);
    assert_eq!((r.frames, r.already), (0, 1), "{r:?}");
}

/// A frame already there is known by its size, its head and its
/// tail: a copy whose middle differs passes by default, which is
/// the price of a re-run that does not read the whole card, and
/// `verify` catches it. The tail catches a copy cut short or
/// changed at its end either way.
#[test]
fn verify_catches_a_middle_the_head_and_tail_do_not() {
    let root = dir("middle");
    let big = 3 * greycard_library::hash::HEAD;
    let body: Vec<u8> = (0..big).map(|i| (i % 251) as u8).collect();
    let card = root.join("card/DCIM");
    write(&card.join("IMG_0001.CR3"), &body);
    let mut middle = body.clone();
    middle[big / 2] ^= 0xff;
    let mut tail = body.clone();
    *tail.last_mut().unwrap() ^= 0xff;

    let dest = root.join("dest");
    write(&dest.join("IMG_0001.CR3"), &middle);
    let by_default = go(&options(&card, &dest));
    assert_eq!((by_default.already, by_default.frames), (1, 0));
    let mut o = options(&card, &dest);
    o.verify = true;
    let verified = go(&o);
    assert_eq!((verified.already, verified.frames), (0, 1), "{verified:?}");
    assert_eq!(std::fs::read(dest.join("IMG_0001-1.CR3")).unwrap(), body);

    let dest = root.join("tail");
    write(&dest.join("IMG_0001.CR3"), &tail);
    let r = go(&options(&card, &dest));
    assert_eq!((r.already, r.frames), (0, 1), "{r:?}");
    assert!(
        !same_bytes(
            &card.join("IMG_0001.CR3"),
            &dest.join("IMG_0001.CR3"),
            false
        )
        .unwrap()
    );
}

/// A link out of the destination does not make the
/// card's own files look imported, and a link back up the card's
/// tree does not list a frame over and over.
#[cfg(unix)]
#[test]
fn links_are_not_followed_in_either_walk() {
    let root = dir("links");
    let card = root.join("card/DCIM");
    write(&card.join("100CANON/IMG_0001.CR3"), b"a raw");
    std::os::unix::fs::symlink("..", card.join("100CANON/loop")).unwrap();
    let s = scan(&card).unwrap();
    assert_eq!(s.items.len(), 1, "{:?}", s.items);
    let dest = root.join("dest");
    std::fs::create_dir_all(&dest).unwrap();
    std::os::unix::fs::symlink(&root, dest.join("loop")).unwrap();
    let r = go(&options(&card, &dest));
    assert_eq!((r.frames, r.already), (1, 0), "{r:?}");
}

/// Another program's package on the source (an Apple Photos library
/// on a disk from a Mac) is not gone into, by the walk or the count; a
/// source that is one is walked.
#[test]
fn a_package_on_the_source_is_not_walked() {
    let root = dir("package");
    let source = root.join("disk");
    write(&source.join("2024/IMG_0001.CR3"), b"a raw");
    let photos = source.join("Photos Library.photoslibrary");
    write(&photos.join("originals/0/IMG_0002.CR3"), b"a raw");
    let mut out = Vec::new();
    walk(&source, &mut |p, _| out.push(p)).unwrap();
    assert_eq!(out, [source.join("2024/IMG_0001.CR3")]);
    assert_eq!(subfolders(&source), 1);
    let mut out = Vec::new();
    walk(&photos, &mut |p, _| out.push(p)).unwrap();
    assert_eq!(out, [photos.join("originals/0/IMG_0002.CR3")]);
}

/// The preset is one named step in the sidecar where the Settings
/// sheet puts sidecars, as a preset laid by hand is.
#[test]
fn a_preset_is_one_named_step_where_the_setting_puts_it() {
    let root = dir("preset");
    let card = root.join("card/DCIM");
    std::fs::create_dir_all(&card).unwrap();
    greycard_library::fixture::write_frame(
        &card.join("IMG_0001.tif"),
        &greycard_library::fixture::R5,
        1,
    );
    let mut edit = greycard_edit::Edit::default();
    edit.light.exposure = 0.7;
    let preset = Preset::from_edit("Faded film", &edit, &[greycard_edit::Section::Light]);
    for (placement, dest) in [
        (Placement::Folder, root.join("folder")),
        (Placement::Beside, root.join("beside")),
    ] {
        let mut o = options(&card, &dest);
        o.preset = Some(preset.clone());
        o.placement = Some(placement);
        o.subfolder = "{yyyy}/{date} {camera}".into();
        let r = go(&o);
        assert_eq!((r.frames, r.preset), (1, 1), "{r:?}");
        // The EXIF's day and camera, not the file's time.
        let file = dest.join("2024/2024-08-24 Canon EOS R5/IMG_0001.tif");
        assert!(file.is_file());
        assert_eq!(
            greycard_edit::Sidecar::find(&file),
            Some(greycard_edit::Sidecar::path_in(&file, placement))
        );
        let sidecar = greycard_edit::Sidecar::load_as_file(&file)
            .unwrap()
            .unwrap();
        assert_eq!(sidecar.history.len(), 1);
        assert_eq!(sidecar.current_label(), Some("Preset: Faded film"));
        assert_eq!(sidecar.current().light.exposure, 0.7);
    }
    // Sidecars off: no preset laid, nothing written.
    let mut o = options(&card, &root.join("none"));
    o.preset = Some(preset);
    o.placement = None;
    let r = go(&o);
    assert_eq!((r.frames, r.preset), (1, 0));
    assert!(greycard_edit::Sidecar::find(&root.join("none/IMG_0001.tif")).is_none());
}

/// A raw that comes with a Lightroom XMP holding a develop lands
/// with it as its first state, under the preset when one is laid,
/// and the report counts it; a raw without one is as it was, and a
/// frame already there is not taken again.
#[test]
fn a_lightroom_xmp_that_comes_with_a_raw_is_its_first_state() {
    // Written by hand: a stop brighter and three stars.
    const PACKET: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
   xmp:Rating="3" crs:Exposure2012="+1.00" crs:HasSettings="True"/>
 </rdf:RDF>
</x:xmpmeta>"#;
    let root = dir("lightroom");
    let card = root.join("card/DCIM");
    write(&card.join("IMG_0001.CR3"), b"not a raw");
    write(&card.join("IMG_0001.xmp"), PACKET.as_bytes());
    write(&card.join("IMG_0002.CR3"), b"not a raw either");
    let dest = root.join("to");
    let mut o = options(&card, &dest);
    o.name = "shoot-{name}".into();
    let mut edit = greycard_edit::Edit::default();
    edit.color.saturation = 0.2;
    o.preset = Some(Preset::from_edit(
        "Rich",
        &edit,
        &[greycard_edit::Section::Color],
    ));
    let r = go(&o);
    assert_eq!((r.frames, r.lightroom, r.preset), (2, 1, 2), "{r:?}");
    assert!(
        r.line(&dest).contains(", 1 with a Lightroom edit"),
        "{}",
        r.line(&dest)
    );
    let load = |name: &str| {
        greycard_edit::Sidecar::load_as_file(&dest.join(name))
            .unwrap()
            .unwrap()
    };
    let taken = load("shoot-IMG_0001.CR3");
    let labels: Vec<_> = taken
        .history
        .iter()
        .map(|s| s.label().map(String::from))
        .chain([taken.current_label().map(String::from)])
        .collect();
    assert_eq!(
        labels,
        [
            None,
            Some("Imported from Lightroom".into()),
            Some("Preset: Rich".into())
        ]
    );
    assert!((taken.current().light.exposure - 1.0).abs() < 1e-6);
    assert_eq!(taken.current().color.saturation, 0.2);
    assert_eq!(taken.meta.rating, 3);
    let bare = load("shoot-IMG_0002.CR3");
    assert_eq!(bare.history.len(), 1, "the preset alone");
    assert_eq!(bare.current().light.exposure, 0.0);
    // Again: both already there, nothing taken.
    let again = go(&o);
    assert_eq!((again.already, again.lightroom), (2, 0), "{again:?}");
    assert!(!again.line(&dest).contains("Lightroom"));
    assert_eq!(load("shoot-IMG_0001.CR3").history.len(), 2);
    greycard_render::testing::remove_dir_retry(&root);
}

/// A turned crop in the XMP that Lightroom let run past the picture's
/// edge (no Constrain Crop) lands with Past the edge on, and the line
/// says so; one it held there is drawn in, and one on the picture is
/// carried as it was, neither of them counted with it.
#[test]
fn a_lightroom_crop_let_past_the_edge_is_counted_and_said() {
    let packet = |crop: &str| {
        format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
   crs:Exposure2012="+1.00" crs:HasCrop="True" {crop} crs:HasSettings="True"/>
 </rdf:RDF>
</x:xmpmeta>"#
        )
    };
    let whole = r#"crs:CropLeft="0" crs:CropTop="0" crs:CropRight="1" crs:CropBottom="1" crs:CropAngle="5""#;
    let root = dir("lightroom-past-edge");
    let card = root.join("card/DCIM");
    std::fs::create_dir_all(&card).unwrap();
    // Each its own width, so no two frames are the same bytes.
    for (name, width, crop) in [
        (
            "ON",
            300,
            r#"crs:CropLeft="0.25" crs:CropTop="0" crs:CropRight="0.75" crs:CropBottom="1""#
                .to_string(),
        ),
        ("IN", 302, format!(r#"{whole} crs:CropConstrainToWarp="1""#)),
        ("PAST", 304, whole.to_string()),
    ] {
        greycard_library::fixture::write_mosaic_dng_of(
            &card.join(format!("{name}.DNG")),
            "RGGB",
            "Synthetic",
            "Mosaic",
            (width, 200),
        );
        write(&card.join(format!("{name}.xmp")), packet(&crop).as_bytes());
    }
    let dest = root.join("to");
    let r = go(&options(&card, &dest));
    assert_eq!((r.frames, r.lightroom, r.past_edge), (3, 3, 1), "{r:?}");
    let line = r.line(&dest);
    assert!(
        line.contains(", 1 crop reaches past the picture's edge")
            && !line.contains("Past the edge on"),
        "{line}"
    );
    let past = |name: &str| {
        greycard_edit::Sidecar::load_as_file(&dest.join(format!("{name}.DNG")))
            .unwrap()
            .unwrap()
            .current()
            .geometry
            .past_edge
    };
    assert_eq!((past("ON"), past("IN"), past("PAST")), (false, false, true));
    greycard_render::testing::remove_dir_retry(&root);
}

/// A preset's camera profile made for another body is
/// left off a frame, as §162 leaves it off a frame of a set.
#[test]
fn a_preset_s_camera_profile_is_left_off_another_body() {
    let root = dir("profile");
    let card = root.join("card/DCIM");
    std::fs::create_dir_all(&card).unwrap();
    greycard_library::fixture::write_frame(
        &card.join("IMG_0001.tif"),
        &greycard_library::fixture::R5,
        1,
    );
    let mut edit = greycard_edit::Edit::default();
    edit.light.exposure = 0.4;
    edit.camera.profile = greycard_edit::camera::ProfileChoice::Named("z9".into());
    let preset = Preset::from_edit(
        "Nikon look",
        &edit,
        &[
            greycard_edit::Section::Light,
            greycard_edit::Section::Camera,
        ],
    );
    let mut o = options(&card, &root.join("dest"));
    o.preset = Some(preset);
    o.profiles = vec![greycard_edit::camera::Entry {
        name: "z9".into(),
        path: root.join("z9.dcp"),
        title: None,
        unique_camera_model: Some("Nikon Z 9".into()),
        copyright: None,
        same_as: None,
        tone_curve: false,
    }];
    let r = go(&o);
    assert_eq!((r.frames, r.preset, r.profile_left_off), (1, 1, 1), "{r:?}");
    let sidecar = greycard_edit::Sidecar::load_as_file(&root.join("dest/IMG_0001.tif"))
        .unwrap()
        .unwrap();
    assert_eq!(sidecar.current().light.exposure, 0.4);
    assert_eq!(
        sidecar.current().camera.profile,
        greycard_edit::Edit::default().camera.profile
    );
    assert!(
        r.line(Path::new("x"))
            .contains("camera profile left off 1 frame")
    );
}

/// Nothing on the card is a destination or a
/// backup, beside `DCIM` as well as under it, whether the folder is
/// there yet or not and however the path is spelled; nor is a folder
/// that holds the source.
#[test]
fn nothing_on_the_card_or_around_the_source_is_written_to() {
    let root = dir("check");
    let card = root.join("EOS_DIGITAL");
    std::fs::create_dir_all(card.join("DCIM/100CANON")).unwrap();
    let source = card.join("DCIM");
    let mut o = options(&source, &source.join("out"));
    assert!(check(&o).is_err());
    // Beside DCIM, on the card.
    o.destination = card.join("Imported");
    let e = check(&o).unwrap_err().to_string();
    assert!(e.contains("is on the card"), "{e}");
    // The card itself, which holds the source.
    o.destination = card.clone();
    assert!(check(&o).is_err());
    // Spelled with `..`, and not there yet.
    o.destination = root.join("elsewhere/../EOS_DIGITAL/new/deeper");
    assert!(check(&o).is_err());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&card, root.join("card-link")).unwrap();
        o.destination = root.join("card-link/new");
        assert!(check(&o).is_err());
    }
    // A folder of pictures imported into the folder holding it.
    let pics = root.join("pics");
    std::fs::create_dir_all(pics.join("dump")).unwrap();
    let o2 = options(&pics.join("dump"), &pics);
    let e = check(&o2).unwrap_err().to_string();
    assert!(e.contains("holds the source"), "{e}");

    o.destination = root.join("dest");
    o.backup = Some(card.join("backup"));
    assert!(check(&o).is_err());
    o.backup = Some(root.join("dest/backup"));
    assert!(check(&o).is_err());
    o.backup = Some(root.join("backup"));
    check(&o).unwrap();
    o.name = "{nope}".into();
    assert!(check(&o).is_err());
    // The card is where the DCIM is, from any folder under it.
    assert_eq!(card_root(&source.join("100CANON")), card);
    assert_eq!(
        resolve(&root.join("a/../EOS_DIGITAL/x/y")),
        card.join("x").join("y")
    );
}

/// The rename never replaces a file, and a temporary
/// a killed run left more than a day ago is swept, a fresh one not.
#[test]
fn the_rename_never_replaces_and_stale_temporaries_go() {
    let root = dir("rename");
    let (a, b) = (root.join("a"), root.join("b"));
    std::fs::write(&a, b"new").unwrap();
    std::fs::write(&b, b"there first").unwrap();
    let e = rename_noreplace(&a, &b).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read(&b).unwrap(), b"there first");
    assert!(a.exists());
    rename_noreplace(&a, &root.join("c")).unwrap();
    assert!(!a.exists() && root.join("c").exists());

    let dest = root.join("dest");
    // A process id no system hands out, so taken for gone.
    let gone = 2_147_483_646u32;
    let stale = dest.join(format!(".IMG_0001.CR3.{gone}-0.greycard-import"));
    let fresh = dest.join(format!(".IMG_0002.CR3.{gone}-1.greycard-import"));
    let running = dest.join(format!(
        ".IMG_0004.CR3.{}-2.greycard-import",
        std::process::id()
    ));
    // This build's shape, as old and its process gone.
    let stale_now = dest.join(format!(".~IMG_0005.CR3.{gone}-3.greycard-import"));
    let two_days = std::time::Duration::from_secs(2 * 24 * 60 * 60);
    for (f, old) in [
        (&stale, true),
        (&fresh, false),
        (&running, true),
        (&stale_now, true),
    ] {
        write(f, b"half");
        if old {
            std::fs::File::options()
                .write(true)
                .open(f)
                .unwrap()
                .set_modified(std::time::SystemTime::now() - two_days)
                .unwrap();
        }
    }
    assert_eq!(temporary_pid(&name_of(&stale)), Some(gone));
    let card = root.join("card/DCIM");
    write(&card.join("IMG_0003.CR3"), b"three");
    go(&options(&card, &dest));
    assert!(!stale.exists(), "old and its process gone");
    assert!(!stale_now.exists(), "this build's shape too");
    assert!(fresh.exists(), "written within the day");
    #[cfg(unix)]
    assert!(running.exists(), "its process is running");
    // The card's time goes on the file once it has its name, not on
    // the temporary a sweep would judge by it.
    let when = std::fs::metadata(card.join("IMG_0003.CR3"))
        .unwrap()
        .modified()
        .unwrap();
    assert_eq!(
        std::fs::metadata(dest.join("IMG_0003.CR3"))
            .unwrap()
            .modified()
            .unwrap(),
        when
    );
    // Two temporaries for one name are two names.
    assert_ne!(temporary(&b), temporary(&b));
}

/// A file of the same size but another head is not read further,
/// and the card file is not read whole.
#[test]
fn a_different_head_is_not_read_whole() {
    let root = dir("heads");
    let dest = root.join("dest");
    write(&dest.join("other.CR3"), &vec![1u8; 5000]);
    let card = root.join("IMG.CR3");
    write(&card, &vec![2u8; 5000]);
    let mut existing = Existing::under(&dest, &|| false);
    let mut c = CardFile::new(&card, 5000);
    assert_eq!(existing.holds(&mut c, None).unwrap(), None);
    assert!(existing.wholes.is_empty());
    assert!(c.whole.is_none(), "the card file was not read whole");
}

#[test]
fn a_card_is_a_volume_with_a_dcim_folder() {
    let root = dir("volumes");
    std::fs::create_dir_all(root.join("BACKUP")).unwrap();
    std::fs::create_dir_all(root.join("EOS_DIGITAL/DCIM/100CANON")).unwrap();
    std::fs::create_dir_all(root.join("ZZZ/DCIM")).unwrap();
    let v = volumes_under(&root);
    assert_eq!(v.len(), 3);
    assert_eq!(find_card(&v), Some(root.join("EOS_DIGITAL/DCIM")));
    assert_eq!(find_card(&v[..1]), None);
    assert!(volumes_under(&root.join("not there")).is_empty());
    assert_eq!(
        same_device(&root.join("BACKUP"), &root.join("ZZZ")),
        Some(true)
    );
}

/// The card is found by its `DCIM`, looked for no higher than the
/// source's mount and never at the home folder: a phone-sync tool's
/// `~/DCIM` does not make everything under home a card, and a folder
/// of pictures on a data drive may go beside itself on that drive.
#[test]
fn a_dcim_in_home_or_none_at_all_is_not_a_card() {
    let root = dir("home");
    let home = root.join("fh");
    std::fs::create_dir_all(home.join("DCIM")).unwrap();
    let shoot = home.join("Downloads/shoot");
    std::fs::create_dir_all(&shoot).unwrap();
    assert_eq!(dcim_root(&shoot, Some(&home)), None);
    // Without the home folder in the way it would have been one.
    assert_eq!(dcim_root(&shoot, None), Some(home.clone()));
    let eos = root.join("EOS_DIGITAL");
    std::fs::create_dir_all(eos.join("DCIM/100CANON")).unwrap();
    assert_eq!(
        dcim_root(&eos.join("DCIM/100CANON"), Some(&home)),
        Some(eos.clone())
    );

    // A data drive's incoming folder into a folder beside it.
    let data = root.join("data");
    write(&data.join("incoming/IMG_0001.CR3"), b"raw");
    let o = options(&data.join("incoming"), &data.join("2026"));
    check(&o).unwrap();
    assert_eq!(card_root(&data.join("incoming")), data.join("incoming"));
    let r = go(&o);
    assert_eq!(r.frames, 1);
    // Never inside the source, nor holding it.
    assert!(check(&options(&data.join("incoming"), &data.join("incoming/out"))).is_err());
    assert!(check(&options(&data.join("incoming"), &data)).is_err());
}

/// A backup name holding other bytes moves the frame's backup on to
/// `-1`, and a re-run finds that copy rather than making `-2`;
/// the companion follows as `X-1.CR3.xmp`.
#[test]
fn a_backup_name_taken_is_numbered_once_and_found_again() {
    let root = dir("backup-names");
    let card = root.join("card/DCIM");
    write(&card.join("IMG_0002.CR3"), b"the card's raw");
    write(&card.join("IMG_0002.CR3.xmp"), b"<x/>");
    let dest = root.join("dest");
    let backup = root.join("backup");
    write(&backup.join("IMG_0002.CR3"), b"another raw");
    let mut o = options(&card, &dest);
    o.backup = Some(backup.clone());
    let first = go(&o);
    assert_eq!(first.backed_up, 2, "{first:?}");
    assert_eq!(
        std::fs::read(backup.join("IMG_0002-1.CR3")).unwrap(),
        b"the card's raw"
    );
    assert_eq!(
        std::fs::read(backup.join("IMG_0002-1.CR3.xmp")).unwrap(),
        b"<x/>"
    );
    for _ in 0..2 {
        let again = go(&o);
        assert_eq!((again.backed_up, again.already), (0, 1), "{again:?}");
    }
    let mut names: Vec<_> = all(&backup).iter().map(|p| name_of(p)).collect();
    names.sort();
    assert_eq!(
        names,
        vec!["IMG_0002-1.CR3", "IMG_0002-1.CR3.xmp", "IMG_0002.CR3"]
    );
}

/// The `-n` goes before the extension and the name is cut to make
/// room for it and the companion's tail, never the other way round.
#[test]
fn a_numbered_name_keeps_within_the_limit() {
    let long = Path::new("d").join(format!("{}.CR3", "a".repeat(300)));
    for (n, reserve) in [(1, 0), (2, 4), (10, 4)] {
        let got = numbered(&long, n, reserve);
        let name = name_of(&got);
        assert!(name.len() + reserve <= naming::LONGEST, "{}", name.len());
        assert!(name.ends_with(&format!("-{n}.CR3")), "{name}");
    }
    assert_eq!(
        name_of(&numbered(Path::new("d/DSC-0042.CR3"), 1, 0)),
        "DSC-0042-1.CR3"
    );
}

/// A frame's name is cut to leave room for its companion's longer
/// tail, so a raw and its `.CR3.xmp` keep one stem however long the
/// pattern makes it.
#[test]
fn a_long_name_leaves_room_for_the_companion() {
    let root = dir("long-pair");
    let card = root.join("card/DCIM");
    write(&card.join("IMG_0001.CR3"), b"raw");
    write(&card.join("IMG_0001.CR3.xmp"), b"<x/>");
    let dest = root.join("dest");
    let mut o = options(&card, &dest);
    o.name = format!("{}{{seq}}", "a".repeat(196));
    let r = go(&o);
    assert_eq!(r.files, 2, "{r:?}");
    let names: Vec<_> = all(&dest).iter().map(|p| name_of(p)).collect();
    let raw = names.iter().find(|n| n.ends_with(".CR3")).unwrap();
    let xmp = names.iter().find(|n| n.ends_with(".CR3.xmp")).unwrap();
    assert_eq!(format!("{raw}.xmp"), *xmp);
    assert!(xmp.len() <= naming::LONGEST, "{}", xmp.len());
}

/// A source with two subfolders, and a frame in the source itself:
/// `{folder}` makes the two again under the destination and puts
/// the third straight in it; `{date}/{folder}` nests them under the
/// day. The backup takes the same folders.
#[test]
fn the_folder_token_keeps_the_sources_subfolders() {
    let root = dir("folder-token");
    let job = root.join("job");
    write(&job.join("ceremony/A001.CR3"), b"a1");
    write(&job.join("ceremony/A001.JPG"), b"a1 jpeg");
    write(&job.join("reception/late/B001.CR3"), b"b1");
    write(&job.join("C001.CR3"), b"c1");
    let dest = root.join("photos");
    let backup = root.join("backup");
    std::fs::create_dir_all(&dest).unwrap();
    std::fs::create_dir_all(&backup).unwrap();
    let mut o = options(&job, &dest);
    o.subfolder = "{folder}".into();
    o.backup = Some(backup.clone());
    o.placement = None;
    let r = go(&o);
    assert!(r.error.is_none(), "{r:?}");
    assert_eq!(r.frames, 3);
    let rel = |d: &Path| -> Vec<String> {
        all(d)
            .iter()
            .map(|p| {
                p.strip_prefix(d)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect()
    };
    let want = [
        "C001.CR3",
        "ceremony/A001.CR3",
        "ceremony/A001.JPG",
        "reception/late/B001.CR3",
    ];
    assert_eq!(rel(&dest), want);
    assert_eq!(rel(&backup), want);

    // Nested under the day: the day the files say, their own
    // modification day here.
    let nested = root.join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    let mut o = options(&job, &nested);
    o.subfolder = "{date}/{folder}".into();
    o.placement = None;
    let r = go(&o);
    assert!(r.error.is_none(), "{r:?}");
    let day = |f: &str| {
        let fields = fields_of(&job.join(f), 1);
        naming::expand("{date}", &fields).unwrap()
    };
    let got = rel(&nested);
    assert!(
        got.contains(&format!("{}/C001.CR3", day("C001.CR3"))),
        "{got:?}"
    );
    assert!(
        got.contains(&format!(
            "{}/reception/late/B001.CR3",
            day("reception/late/B001.CR3")
        )),
        "{got:?}"
    );
    assert_eq!(got.len(), 4, "{got:?}");
    greycard_render::testing::remove_dir_retry(&root);
}

/// A camera string or a stem from a file's own data never adds a
/// level or climbs out of the destination (§262's rule).
#[test]
fn a_name_from_file_data_stays_inside_the_destination() {
    let dest = Path::new("/dest");
    let mut o = options(Path::new("/card"), dest);
    o.subfolder = "{camera}/{date} {camera}".into();
    o.name = "{camera}-{name}".into();
    for camera in ["../x", "a/b", "..", "..\\..\\x", "/etc/passwd", "a/../../b"] {
        let mut f = sample();
        f.camera = camera.into();
        f.name = format!("{camera}stem");
        let rel = relative(&o, Path::new("/card/IMG_0001.CR3"), &f).unwrap();
        for c in rel.components() {
            assert!(
                matches!(c, std::path::Component::Normal(_)),
                "{camera:?} gave {rel:?}"
            );
        }
        let name = rel.file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            !name.contains(['/', '\\']) && name.ends_with(".CR3"),
            "{name}"
        );
        assert!(rel.components().count() <= 3, "{camera:?} gave {rel:?}");
        assert!(dest.join(&rel).starts_with(dest));
    }
    let mut f = sample();
    f.camera = "../x".into();
    let rel = relative(&o, Path::new("/card/IMG_0001.CR3"), &f).unwrap();
    assert_eq!(rel, Path::new("_._x/2026-01-01 .._x/_._x-IMG_0001.CR3"));
}

/// Bytes no two of which repeat soon: `n` of them from `seed`.
fn noise(n: usize, seed: u64) -> Vec<u8> {
    let mut s = seed | 1;
    (0..n)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            s as u8
        })
        .collect()
}

/// What a landing did, in order, as a test sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Did {
    Read,
    Beat,
    Sync(u64),
}

/// A reader of `bytes` that writes each read into `log`.
struct Logged<'a>(&'a [u8], &'a std::cell::RefCell<Vec<Did>>);

impl Read for Logged<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.1.borrow_mut().push(Did::Read);
        self.0.read(buf)
    }
}

/// `n` bytes landed at `to` with `far`, each sync taken to have lasted
/// `took`: what was done, the hash and the byte count.
fn land_logged(n: usize, to: &Path, far: bool, took: Duration) -> (Vec<Did>, String, u64) {
    let body = noise(n, n as u64 + 7);
    let log = std::cell::RefCell::new(Vec::new());
    let beat = || log.borrow_mut().push(Did::Beat);
    let on_sync = |pending: u64| {
        // Every sync comes before the copy has its name.
        assert!(!to.exists(), "synced after it was named");
        log.borrow_mut().push(Did::Sync(pending));
        Some(took)
    };
    let how = Landing {
        beat: &beat,
        far,
        on_sync: Some(&on_sync),
        ..Landing::default()
    };
    let (hash, bytes) = land_with(
        &mut Logged(&body, &log),
        None,
        Some(n as u64),
        to,
        None,
        &how,
    )
    .unwrap();
    assert_eq!(std::fs::read(to).unwrap(), body);
    assert_eq!(hash, blake3::hash(&body).to_hex().to_string());
    assert_eq!(hash, hash_whole(to).unwrap());
    (log.into_inner(), hash, bytes)
}

fn syncs(log: &[Did]) -> Vec<u64> {
    log.iter()
        .filter_map(|d| match d {
            Did::Sync(n) => Some(*n),
            _ => None,
        })
        .collect()
}

/// The step follows the link: half after a sync over 3 s, twice after
/// one under 1 s, between a quarter megabyte and two.
#[test]
fn the_step_halves_when_slow_and_doubles_when_quick() {
    let (s, mb) = (Duration::from_secs(1), 1u64 << 20);
    assert_eq!(next_step(mb, s / 2), 2 * mb);
    assert_eq!(next_step(2 * mb, s / 2), 2 * mb);
    assert_eq!(next_step(mb + 1, s / 2), 2 * mb);
    assert_eq!(next_step(mb, 2 * s), mb);
    assert_eq!(next_step(mb, 4 * s), mb / 2);
    assert_eq!(next_step(mb / 4, 40 * s), mb / 4);
}

/// A copy to a share syncs in steps that follow how long each sync
/// took, a beat right after each before the next read, so no sync
/// sends the whole file; the last, the one that makes it whole on the
/// disk, comes before it is read back and named. Its bytes and their
/// hash are the source's, at a size that is no multiple of a step and
/// at none at all; a local copy syncs once.
#[test]
fn a_copy_to_a_share_syncs_in_steps_and_lands_the_same_bytes() {
    let root = dir("steps");
    let (mb, kb) = (1u64 << 20, 1u64 << 10);
    let (quick, slow, middling) = (
        Duration::from_millis(500),
        Duration::from_secs(5),
        Duration::from_secs(2),
    );
    for (n, far, took, want) in [
        // Quick: 1, then 2 MB at most.
        (
            13 * mb + 12_345,
            true,
            quick,
            vec![mb, 2 * mb, 2 * mb, 2 * mb, 2 * mb, 2 * mb, 2 * mb, 12_345],
        ),
        // Slow: halved down to a quarter megabyte.
        (
            2 * mb + 100,
            true,
            slow,
            vec![mb, 512 * kb, 256 * kb, 256 * kb, 100],
        ),
        // In between: the step it has.
        (3 * mb, true, middling, vec![mb, mb, mb, 0]),
        (0, true, quick, vec![0]),
        (5 * mb + 1, false, quick, vec![5 * mb + 1]),
    ] {
        let to = root.join(format!("{n}-{far}-{}.CR3", took.as_millis()));
        let (log, _, bytes) = land_logged(n as usize, &to, far, took);
        assert_eq!(bytes, n);
        assert_eq!(syncs(&log), want, "{n} {far} {took:?}");
        // A beat straight after every sync, before anything is read.
        for (i, d) in log.iter().enumerate() {
            if matches!(d, Did::Sync(_)) {
                assert_eq!(log.get(i + 1), Some(&Did::Beat), "{n}: {log:?}");
            }
        }
    }
    no_temporaries(&root);
    greycard_render::testing::remove_dir_retry(&root);
}

/// A share whose client sends the writes only at a sync, with a watch
/// eight times a step's upload and shorter than the whole file's:
/// synced in steps, the copy beats through it and is never set aside.
/// And a read-back that is still a read-back: a copy changed after it
/// was written is refused, stepped or not.
#[test]
fn a_slow_upload_beats_through_its_syncs() {
    use crate::archive::{Heard, supervise};
    let root = dir("upload");
    let n = 21 * STEP_FIRST as usize + 999;
    let body = noise(n, 3);
    let to = root.join("IMG_0001.CR3");
    let (tx, rx) = std::sync::mpsc::channel();
    let job_to = to.clone();
    supervise(
        "test upload",
        Duration::from_millis(1600),
        move |beat| {
            // 100 ms a megabyte: 200 ms for the largest step, over 2 s
            // for the whole file at once.
            let on_sync = |pending: u64| {
                std::thread::sleep(Duration::from_millis(pending * 100 / (1 << 20)));
                None
            };
            let how = Landing {
                beat: &**beat,
                far: true,
                on_sync: Some(&on_sync),
                ..Landing::default()
            };
            land_with(&mut &body[..], None, None, &job_to, None, &how).map_err(|e| format!("{e:#}"))
        },
        move |h| {
            let _ = tx.send(match h {
                Heard::Done { result, late } => Some((result, late)),
                Heard::Aside | Heard::Lost => None,
            });
        },
    )
    .unwrap();
    let (result, late) = rx
        .recv_timeout(Duration::from_secs(30))
        .unwrap()
        .expect("set aside while it was moving");
    assert!(!late);
    assert_eq!(result.unwrap().1, n as u64);

    let bad = root.join("IMG_0002.CR3");
    let tamper = |p: &Path| std::fs::write(p, b"not the same").unwrap();
    let how = Landing {
        far: true,
        tamper: Some(&tamper),
        ..Landing::default()
    };
    let e = land_with(
        &mut &noise(3 * STEP_FIRST as usize + 5, 9)[..],
        None,
        None,
        &bad,
        None,
        &how,
    )
    .unwrap_err();
    assert!(format!("{e:#}").contains("does not read back"), "{e:#}");
    assert!(!bad.exists());
    no_temporaries(&root);
    greycard_render::testing::remove_dir_retry(&root);
}

/// A share that refuses the full flush as unsupported, as SMB on
/// macOS refuses `F_FULLFSYNC`, still takes the copy: the plain flush
/// stands in, and the copy lands and reads back whole, on a share's
/// stepped syncs too. A flush that fails for real still fails it.
#[test]
fn a_copy_lands_where_the_full_flush_is_refused() {
    let root = dir("flush-refused");
    let refused = || Err(std::io::Error::from(std::io::ErrorKind::Unsupported));
    let body = noise(3 * STEP_FIRST as usize + 5, 11);
    for far in [false, true] {
        let to = root.join(format!("IMG_{}.CR3", u8::from(far)));
        let how = Landing {
            far,
            full_sync: Some(&refused),
            ..Landing::default()
        };
        let (hash, bytes) = land_with(&mut &body[..], None, None, &to, None, &how).unwrap();
        assert_eq!(bytes, body.len() as u64);
        assert_eq!(std::fs::read(&to).unwrap(), body);
        assert_eq!(hash, hash_whole(&to).unwrap());
    }
    let lost = || Err(std::io::Error::other("lost"));
    let bad = root.join("IMG_2.CR3");
    let how = Landing {
        full_sync: Some(&lost),
        ..Landing::default()
    };
    let e = land_with(&mut &body[..], None, None, &bad, None, &how).unwrap_err();
    assert!(format!("{e:#}").contains("lost"), "{e:#}");
    assert!(!bad.exists());
    no_temporaries(&root);
    greycard_render::testing::remove_dir_retry(&root);
}

/// A share on a slow link takes seconds over a read: each read of the
/// copy and of a hash asks for no more than a quarter megabyte, so a
/// read as slow as that (250 ms each here, against a watch of 2 s)
/// beats in time.
#[test]
fn a_slow_read_beats_in_time() {
    use crate::archive::{Heard, supervise};
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;
    struct Slow(Vec<u8>, usize, Arc<AtomicUsize>);
    impl Read for Slow {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.2.fetch_max(buf.len(), Ordering::Relaxed);
            std::thread::sleep(Duration::from_millis(buf.len() as u64 * 1000 / (1 << 20)));
            let k = buf.len().min(self.0.len() - self.1);
            buf[..k].copy_from_slice(&self.0[self.1..self.1 + k]);
            self.1 += k;
            Ok(k)
        }
    }
    let root = dir("slow-read");
    let body = noise((1 << 20) + 777, 5);
    let to = root.join("IMG_0001.CR3");
    let (tx, rx) = std::sync::mpsc::channel();
    let most = Arc::new(AtomicUsize::new(0));
    let (job_body, job_to, job_most) = (body.clone(), to.clone(), most.clone());
    supervise(
        "test slow read",
        Duration::from_secs(2),
        move |beat| {
            let how = Landing {
                beat: &**beat,
                ..Landing::default()
            };
            let landed = land_with(
                &mut Slow(job_body.clone(), 0, job_most.clone()),
                None,
                None,
                &job_to,
                None,
                &how,
            )
            .map_err(|e| format!("{e:#}"));
            let hashed = hash_reader_beating(&mut Slow(job_body, 0, job_most), &**beat)
                .map_err(|e| e.to_string());
            (landed, hashed)
        },
        move |h| {
            let _ = tx.send(match h {
                Heard::Done { result, late } => Some((result, late)),
                Heard::Aside | Heard::Lost => None,
            });
        },
    )
    .unwrap();
    let ((landed, hashed), late) = rx
        .recv_timeout(Duration::from_secs(30))
        .unwrap()
        .expect("set aside while it was reading");
    assert!(!late);
    assert!(
        most.load(Ordering::Relaxed) <= 256 << 10,
        "a read too big to beat in time"
    );
    let want = blake3::hash(&body).to_hex().to_string();
    assert_eq!(landed.unwrap().0, want);
    assert_eq!(hashed.unwrap().0, want);
    assert_eq!(std::fs::read(&to).unwrap(), body);
    greycard_render::testing::remove_dir_retry(&root);
}

/// The Name pattern takes the time of day as the export's does: a
/// frame with no EXIF is named by its file's local time, to the
/// second, and a specifier the export refuses is refused here too.
#[test]
fn an_import_name_takes_the_time_of_day() {
    let root = dir("time-name");
    let card = root.join("card/DCIM");
    let file = card.join("IMG_0001.CR3");
    write(&file, b"not a raw");
    let when = std::time::UNIX_EPOCH + Duration::from_secs(1_790_000_000);
    std::fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(when)
        .unwrap();
    let dest = root.join("dest");
    let mut o = options(&card, &dest);
    o.name = "{date:%Y%m%d-%H%M%S}".into();
    check(&o).unwrap();
    let r = go(&o);
    assert_eq!(r.frames, 1);
    let local: chrono::DateTime<chrono::Local> = when.into();
    let want = format!("{}.CR3", local.format("%Y%m%d-%H%M%S"));
    assert_eq!(std::fs::read(dest.join(&want)).unwrap(), b"not a raw");
    o.name = "{date:%h%M%s}".into();
    assert!(check(&o).is_err());
    greycard_render::testing::remove_dir_retry(&root);
}

/// A raw its camera rated, imported off the card with a preset: the
/// `.gcd` the import writes for it holds the camera's stars, which the
/// first `.gcd` would otherwise keep out of the frame for good.
#[test]
fn an_import_with_a_preset_keeps_the_camera_s_stars() {
    let root = dir("camera-stars");
    let card = root.join("card/DCIM");
    std::fs::create_dir_all(&card).unwrap();
    let three = greycard_library::fixture::camera_packet("3");
    let rated = greycard_library::fixture::Rated {
        packet: Some(&three),
        tag: None,
    };
    greycard_library::fixture::write_rated_dng(&card.join("IMG_0001.dng"), (400, 300), &rated);
    let mut edit = greycard_edit::Edit::default();
    edit.light.exposure = 0.7;
    let preset = Preset::from_edit("Press", &edit, &[greycard_edit::Section::Light]);
    let dest = root.join("dest");
    let mut o = options(&card, &dest);
    o.preset = Some(preset);
    o.placement = Some(Placement::Beside);
    let r = go(&o);
    assert_eq!((r.frames, r.preset), (1, 1), "{r:?}");
    let s = greycard_edit::Sidecar::load_as_file(&dest.join("IMG_0001.dng"))
        .unwrap()
        .unwrap();
    assert_eq!(s.current_label(), Some("Preset: Press"));
    assert_eq!(s.meta.rating, 3, "the camera's stars");
    greycard_render::testing::remove_dir_retry(&root);
}

/// The import's preset is a step on the start the settings give a new
/// edit, the lens switch and the default preset in it, with the frame's
/// lift as its open reads it. With no preset nothing is written.
#[test]
fn an_import_s_preset_stacks_on_the_default_start() {
    use greycard_core::testing::raf::raf_head;
    use greycard_edit::{DisplayCurve, Edit, Section};
    use greycard_edit_io::on_disk::{Fresh, Lift, fresh_sidecar_lifted};
    let root = dir("preset-stacks");
    let card = root.join("card/DCIM");
    write(
        &card.join("DSCF0001.RAF"),
        &raf_head(Some(1), Some(400), None),
    );
    let look = Edit {
        display_curve: DisplayCurve::Agx,
        ..Edit::default()
    };
    let default = Preset::from_edit("Soft", &look, &[Section::DisplayCurve]);
    let mut edit = Edit::default();
    edit.light.tone.contrast = 1.7;
    let preset = Preset::from_edit("Press", &edit, &[Section::Light]);
    for (name, fresh) in [
        ("lens", Fresh::lens(false)),
        ("both", Fresh::with_preset(false, &default)),
    ] {
        let dest = root.join(name);
        let mut o = options(&card, &dest);
        o.preset = Some(preset.clone());
        o.placement = Some(Placement::Beside);
        o.fresh = fresh.clone();
        let r = go(&o);
        assert_eq!((r.frames, r.preset), (1, 1), "{r:?}");
        let file = dest.join("DSCF0001.RAF");
        let opens = fresh_sidecar_lifted(&file, &fresh, Lift::Read);
        assert!(opens.current().lift.is_some(), "it has a lift");
        let s = greycard_edit::Sidecar::load_as_file(&file)
            .unwrap()
            .unwrap();
        assert_eq!(s.current_label(), Some("Preset: Press"));
        assert_eq!(s.current().light.tone.contrast, 1.7);
        assert!(!s.current().lens.enabled, "{name}: the lens switch");
        let agx = s.current().display_curve == DisplayCurve::Agx;
        assert_eq!(agx, name == "both");
        assert_eq!(s.history[0].edit(), opens.current(), "{name}: the root");
        assert_eq!(s.noted_start(None).is_some(), agx, "{name}: noted");
    }
    let mut o = options(&card, &root.join("none"));
    o.fresh = Fresh::with_preset(false, &default);
    assert_eq!(go(&o).preset, 0);
    assert!(greycard_edit::Sidecar::find(&root.join("none/DSCF0001.RAF")).is_none());
    greycard_render::testing::remove_dir_retry(&root);
}

/// A raw imported beside its own `.gcd`, restored there without it and
/// from before version 10, one bare state in it, under a default preset: a state at the preset's own
/// values was an edit and is kept whole under the import's step; one at
/// the built-in default was only opened, and the step's root is the
/// default preset's start.
#[test]
fn an_import_judges_an_old_state_by_the_plain_start() {
    use greycard_edit::{DisplayCurve, Edit, Line, Section, Sidecar};
    use greycard_edit_io::on_disk::Fresh;
    let root = dir("preset-old-state");
    let agx = Edit {
        display_curve: DisplayCurve::Agx,
        ..Edit::default()
    };
    let default = Preset::from_edit("Soft", &agx, &[Section::DisplayCurve]);
    let mut edit = Edit::default();
    edit.light.tone.contrast = 1.7;
    let preset = Preset::from_edit("Press", &edit, &[Section::Light]);
    let made = agx.clone().with_left_out();
    let opened = Edit::default().with_left_out();
    for (name, old, root_is) in [("made", &made, &made), ("opened", &opened, &agx)] {
        let card = root.join(name).join("DCIM");
        let raw = card.join("IMG_0001.CR3");
        write(&raw, &[7; 64]);
        let s = Sidecar {
            line: Line::of(old.clone(), 0).unwrap(),
            ..Sidecar::default()
        };
        let mut file: serde_json::Value = serde_json::from_str(&s.to_json()).unwrap();
        file["current"]["version"] = 9.into();
        let dest = root.join(name).join("dest");
        let there = Sidecar::path_for(&dest.join("IMG_0001.CR3"));
        write(&there, file.to_string().as_bytes());
        let mut o = options(&card, &dest);
        o.preset = Some(preset.clone());
        o.placement = Some(Placement::Beside);
        o.fresh = Fresh::with_preset(true, &default);
        assert_eq!(go(&o).preset, 1);
        let s = Sidecar::load_as_file(&dest.join("IMG_0001.CR3"))
            .unwrap()
            .unwrap();
        assert_eq!(s.current().light.tone.contrast, 1.7);
        assert!(s.history[0].edit().develops_as(root_is), "{name}");
    }
    greycard_render::testing::remove_dir_retry(&root);
}

/// A stop ends the look over the destination within the folder in
/// hand, not after the whole tree: on a slow share that tree was
/// minutes, with Stop and the window's close waiting on it.
#[test]
fn a_stop_ends_the_look_over_the_destination() {
    let root = dir("look-stop");
    let dest = root.join("dest");
    for i in 0..40 {
        write(
            &dest.join(format!("{i:02}/a/IMG_{i:04}.CR3")),
            &[i as u8; 9],
        );
    }
    let whole = Existing::under(&dest, &|| false);
    assert_eq!(
        (whole.folders, whole.files(), whole.stopped),
        (81, 40, false)
    );

    let asked = std::cell::Cell::new(0);
    let cut = Existing::under(&dest, &|| {
        asked.set(asked.get() + 1);
        asked.get() > 6
    });
    assert!(cut.stopped);
    assert!(
        cut.folders <= 3,
        "{} folders read after a stop",
        cut.folders
    );
    greycard_render::testing::remove_dir_retry(&root);
}

/// A run canceled while it looks the destination over copies nothing
/// and says it was stopped.
#[test]
fn a_run_canceled_before_its_first_frame_copies_nothing() {
    let root = dir("look-cancel");
    let card = root.join("card/DCIM/100CANON");
    write(&card.join("IMG_0001.CR3"), &[1u8; 500]);
    let dest = root.join("dest");
    write(&dest.join("old/IMG_9999.CR3"), &[2u8; 500]);
    let o = options(&root.join("card/DCIM"), &dest);
    let job = Job::default();
    job.cancel();
    let r = run(&o, &scan(&o.source).unwrap(), &job, |_| {});
    assert_eq!((r.canceled, r.frames, r.files), (true, 0, 0), "{r:?}");
    assert!(!dest.join("IMG_0001.CR3").exists());
    greycard_render::testing::remove_dir_retry(&root);
}

/// A frame is already there under any name in any folder under the
/// destination, a date folder other than the one it would go to
/// included, sized as the listing gives it; one in a hidden folder is
/// not, as before.
#[test]
fn a_frame_under_another_folder_of_the_destination_is_already_there() {
    let root = dir("look-elsewhere");
    let card = root.join("card/DCIM/100CANON");
    write(&card.join("IMG_0001.CR3"), &vec![5u8; 2 * CHUNK + 3]);
    write(&card.join("IMG_0002.CR3"), &vec![6u8; 700]);
    let dest = root.join("dest");
    write(
        &dest.join("2023/2023-05-01/deep/renamed.CR3"),
        &vec![5u8; 2 * CHUNK + 3],
    );
    write(&dest.join(".hidden/IMG_0002.CR3"), &vec![6u8; 700]);
    let mut o = options(&root.join("card/DCIM"), &dest);
    o.subfolder = "2026-01-01".into();
    let r = go(&o);
    assert_eq!(
        (r.already, r.frames, r.error.clone()),
        (1, 1, None),
        "{r:?}"
    );
    assert!(!dest.join("2026-01-01/IMG_0001.CR3").exists());
    assert!(dest.join("2026-01-01/IMG_0002.CR3").exists());
    greycard_render::testing::remove_dir_retry(&root);
}

/// A temporary's name is never AppleDouble's `._`, a camera's
/// `_DSC1234.NEF` included, and the process id is read from this build's
/// shape and from the one 0.14 and before wrote.
#[test]
fn a_temporary_is_never_apple_double_s_and_both_shapes_read() {
    let name = name_of(&temporary(Path::new("/card/_DSC1234.NEF")));
    assert!(name.starts_with(".~_DSC1234.NEF."), "{name}");
    assert!(!name.starts_with("._"), "{name}");
    assert_eq!(temporary_pid(&name), Some(std::process::id()));
    assert_eq!(
        temporary_pid("._DSC1234.NEF.4242-0.greycard-import"),
        Some(4242)
    );
    assert_eq!(
        temporary_pid(".~_DSC1234.NEF.4242-0.greycard-import"),
        Some(4242)
    );
    let backup = name_of(&temporary_ending(
        Path::new("/nas/_DSC1234.NEF"),
        crate::archive::TEMPORARY,
    ));
    assert!(backup.starts_with(".~_DSC1234.NEF."), "{backup}");
}

/// Writes `body` at `path`, its modification time noon of `day`
/// (`YYYY-MM-DD`) on this computer's clock, as a camera stamps a frame.
fn write_on(path: &Path, body: &[u8], day: &str) {
    use chrono::TimeZone;
    write(path, body);
    let date = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").unwrap();
    let noon = chrono::Local
        .from_local_datetime(&date.and_hms_opt(12, 0, 0).unwrap())
        .earliest()
        .unwrap();
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(noon.into()))
        .unwrap();
}

fn date(day: &str) -> chrono::NaiveDate {
    chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").unwrap()
}

/// The kinds and the days choose frames whole: a raw's JPEG stays on
/// the card with Raws, the XMP written for that JPEG with it, the raw's
/// own XMP goes; a pair is on its raw's day whatever its JPEG's says;
/// and what the choice leaves is counted as left on the card.
#[test]
fn a_choice_takes_frames_by_kind_and_day_and_keeps_pairs_whole() {
    let root = dir("choice");
    let card = root.join("DCIM");
    write_on(&card.join("IMG_0001.CR3"), b"raw1", "2026-03-01");
    // Saved a day later than its raw: still the raw's day.
    write_on(&card.join("IMG_0001.JPG"), b"jpg1", "2026-03-02");
    write_on(&card.join("IMG_0001.CR3.xmp"), b"<x/>", "2026-03-01");
    write_on(&card.join("IMG_0001.JPG.xmp"), b"<y/>", "2026-03-01");
    write_on(&card.join("IMG_0002.JPG"), b"jpg2", "2026-03-01");
    write_on(&card.join("IMG_0003.CR3"), b"raw3", "2026-03-02");
    write_on(&card.join("MVI_0004.MP4"), b"mov", "2026-03-02");
    let s = scan(&card).unwrap();
    assert_eq!(s.items.len(), 3);
    assert_eq!(
        s.days(Kinds::All),
        [(date("2026-03-01"), 2), (date("2026-03-02"), 1)]
    );
    assert_eq!(
        s.days(Kinds::Raws),
        [(date("2026-03-01"), 1), (date("2026-03-02"), 1)]
    );

    // All, every day: the scan as it was.
    let all = s.chosen(&Choice::default());
    assert_eq!(
        (all.items.clone(), all.left.clone()),
        (s.items.clone(), s.left.clone())
    );

    // Raws: the lone JPEG and the raw's JPEG (and its XMP) stay.
    let raws = s.chosen(&Choice {
        kinds: Kinds::Raws,
        ..Choice::default()
    });
    assert_eq!(
        raws.items,
        vec![
            Item {
                file: card.join("IMG_0001.CR3"),
                companions: vec![card.join("IMG_0001.CR3.xmp")],
            },
            Item {
                file: card.join("IMG_0003.CR3"),
                companions: vec![],
            },
        ]
    );
    assert_eq!(
        raws.left,
        vec![
            card.join("IMG_0001.JPG"),
            card.join("IMG_0001.JPG.xmp"),
            card.join("IMG_0002.JPG"),
            card.join("MVI_0004.MP4"),
        ]
    );
    assert_eq!(raws.files(), 3);

    // The second day left out: the pair goes whole, JPEG and all.
    let first_day = s.chosen(&Choice {
        kinds: Kinds::All,
        days_out: [date("2026-03-02")].into_iter().collect(),
    });
    assert_eq!(
        first_day
            .items
            .iter()
            .map(|i| i.file.clone())
            .collect::<Vec<_>>(),
        [card.join("IMG_0001.CR3"), card.join("IMG_0002.JPG")]
    );
    assert_eq!(first_day.items[0].companions.len(), 3);
    assert_eq!(
        first_day.left,
        vec![card.join("IMG_0003.CR3"), card.join("MVI_0004.MP4")]
    );

    // Both: one frame.
    let both = s.chosen(&Choice {
        kinds: Kinds::Raws,
        days_out: [date("2026-03-01")].into_iter().collect(),
    });
    assert_eq!(both.items.len(), 1);
    assert_eq!(both.items[0].file, card.join("IMG_0003.CR3"));
    greycard_render::testing::remove_dir_retry(&root);
}

/// An import of a chosen scan copies only what it takes, and `{total}`
/// and the duplicate check count only that: a frame left out is
/// neither copied, counted new, nor counted as already there.
#[test]
fn the_total_and_the_duplicate_check_count_only_the_chosen_frames() {
    let root = dir("choice-total");
    let card = root.join("card/DCIM");
    let dest = root.join("photos");
    write_on(&card.join("a.CR3"), b"already", "2026-03-01");
    write_on(&card.join("a.JPG"), b"jpeg a", "2026-03-01");
    write_on(&card.join("b.CR3"), b"new b", "2026-03-02");
    write_on(&card.join("c.JPG"), b"lone c", "2026-03-01");
    write_on(&card.join("d.CR3"), b"new d", "2026-03-01");
    write(&dest.join("old.CR3"), b"already");
    let s = scan(&card).unwrap();
    let mut o = options(&card, &dest);
    o.name = "{name}-{total}".into();

    // Raws of the first day: a is there, d is the one new frame; b
    // (another day), a's JPEG and c (JPEGs) stay on the card.
    let chosen = s.chosen(&Choice {
        kinds: Kinds::Raws,
        days_out: [date("2026-03-02")].into_iter().collect(),
    });
    let report = run(&o, &chosen, &Job::default(), |_| {});
    assert_eq!(report.error, None);
    assert_eq!((report.total, report.frames, report.already), (2, 1, 1));
    assert!(dest.join("d-1.CR3").is_file());
    for gone in [
        "b-1.CR3", "b-2.CR3", "c-1.JPG", "c-2.JPG", "old.JPG", "a-1.JPG",
    ] {
        assert!(!dest.join(gone).exists(), "{gone}");
    }

    // The second day alone, every kind: b is new and alone in the total.
    let chosen = s.chosen(&Choice {
        kinds: Kinds::All,
        days_out: [date("2026-03-01")].into_iter().collect(),
    });
    let report = run(&o, &chosen, &Job::default(), |_| {});
    assert_eq!(report.error, None);
    assert_eq!((report.total, report.frames, report.already), (1, 1, 0));
    assert!(dest.join("b-1.CR3").is_file());
    assert!(!dest.join("c-1.JPG").exists());
    greycard_render::testing::remove_dir_retry(&root);
}

/// The day a frame is listed under at first is its file's time; read,
/// it is the day its date folder gets, its EXIF's, and the choice and
/// the import go by that one.
#[test]
fn a_frame_read_is_listed_under_its_date_folders_day() {
    use greycard_library::fixture::{R5, write_frame_with_subseconds};
    use std::time::SystemTime;
    let root = dir("choice-exif");
    let card = root.join("card");
    let dest = root.join("dest");
    std::fs::create_dir_all(&card).unwrap();
    std::fs::create_dir_all(&dest).unwrap();
    // Taken 2024-08-24, the file written a day later than any clock
    // would have it: a copy made since.
    let shot = card.join("a.tif");
    write_frame_with_subseconds(&shot, &R5, 1, None);
    let later = SystemTime::now() - Duration::from_secs(86_400);
    std::fs::File::options()
        .write(true)
        .open(&shot)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(later))
        .unwrap();
    let taken = date("2024-08-24");
    let mut s = scan(&card).unwrap();
    assert_ne!(s.days(Kinds::All), [(taken, 1)]);
    assert_eq!(s.undated(), std::slice::from_ref(&shot));
    assert!(s.date_all(&|| false, |_, _, _| {}));
    assert!(s.undated().is_empty());
    assert_eq!(s.days(Kinds::All), [(taken, 1)]);
    let mut o = options(&card, &dest);
    o.subfolder = "{date}".into();
    let left_out = s.chosen(&Choice {
        kinds: Kinds::All,
        days_out: [taken].into_iter().collect(),
    });
    assert!(left_out.items.is_empty());
    let report = run(&o, &s.chosen(&Choice::default()), &Job::default(), |_| {});
    assert_eq!((report.frames, report.error), (1, None));
    assert!(dest.join("2024-08-24/a.tif").is_file());
    // A stop ends the reading.
    let mut again = scan(&card).unwrap();
    assert!(!again.date_all(&|| true, |_, _, _| {}));
    greycard_render::testing::remove_dir_retry(&root);
}

/// Raws whose EXIF day is not their files': the import reads the days
/// the sheet had not, and a frame that moves into a day left out is not
/// copied, the report saying how many the days left out. A frame read
/// already is named from that read, not probed again.
#[test]
fn a_raw_moved_into_a_day_left_out_at_import_is_not_copied_and_said() {
    use greycard_library::fixture::write_mosaic_dng_with_subseconds;
    let root = dir("choice-raws");
    let card = root.join("card");
    let dest = root.join("dest");
    std::fs::create_dir_all(&dest).unwrap();
    // a and c read by the sheet; b, written on the 24th but shot on the
    // 25th, not yet.
    for (name, taken, written) in [
        ("a.dng", "2024:08:24 12:00:00", "2024-08-24"),
        ("b.dng", "2024:08:25 12:00:00", "2024-08-24"),
        ("c.dng", "2024:08:25 12:00:00", "2024-08-25"),
    ] {
        let f = card.join(name);
        std::fs::create_dir_all(&card).unwrap();
        write_mosaic_dng_with_subseconds(&f, taken, "00");
        let body = std::fs::read(&f).unwrap();
        write_on(&f, &body, written);
    }
    let mut s = scan(&card).unwrap();
    for name in ["a.dng", "c.dng"] {
        let f = card.join(name);
        s.take_read(&f, read_frame(&f));
    }
    assert_eq!(
        s.days(Kinds::Raws),
        [(date("2024-08-24"), 2), (date("2024-08-25"), 1)]
    );
    let choice = Choice {
        kinds: Kinds::Raws,
        days_out: [date("2024-08-25")].into_iter().collect(),
    };
    assert_eq!(s.chosen(&choice).items.len(), 2, "the count shown");
    let mut o = options(&card, &dest);
    o.subfolder = "{date}".into();
    let before = probed_under(&card);
    let mut lines = Vec::new();
    let (taken, report) = run_chosen(&o, s, &choice, &Job::default(), |p| lines.push(p.line()));
    assert_eq!(report.error, None);
    assert_eq!(taken.items.len(), 1);
    assert_eq!(report.frames, 1);
    assert!(dest.join("2024-08-24/a.dng").is_file());
    assert!(!dest.join("2024-08-24/b.dng").exists());
    assert!(!dest.join("2024-08-25").exists());
    assert_eq!(report.left_by_day, Some(2));
    assert!(
        report
            .line(&dest)
            .contains(", 2 frames left out by their days"),
        "{}",
        report.line(&dest)
    );
    // b read once, a not again.
    assert_eq!(probed_under(&card) - before, 1);
    // The day's reading is its own line, then the copy's.
    assert_eq!(lines.first().map(String::as_str), Some("reading b.dng..."));
    // Nothing moved, nothing said.
    let mut s = scan(&card).unwrap();
    assert!(s.date_all(&|| false, |_, _, _| {}));
    let dest2 = root.join("dest2");
    std::fs::create_dir_all(&dest2).unwrap();
    let (_, report) = run_chosen(&options(&card, &dest2), s, &choice, &Job::default(), |_| {});
    assert_eq!((report.frames, report.left_by_day), (1, None));
    greycard_render::testing::remove_dir_retry(&root);
}

/// A destination whose picture was deleted by hand and its sidecar left,
/// rated 5, and a card with one frame of that name: `now` on the card,
/// `was` in the library at the destination, if it is given. The import's
/// report, whether the frame has the plain name, and the rating it
/// opens with.
fn onto_a_sidecar_left(
    now: &[u8],
    was: Option<&[u8]>,
    placement: Placement,
    before: impl FnOnce(&mut greycard_library::Library, &Path),
) -> (Report, bool, u8) {
    use greycard_edit::Sidecar;
    let root = dir("leftover");
    let card = root.join("card/DCIM");
    write(&card.join("IMG_0001.CR3"), now);
    let dest = root.join("dest");
    std::fs::create_dir_all(&dest).unwrap();
    let raw = dest.join("IMG_0001.CR3");
    let mut old = Sidecar::default();
    old.meta.rating = 5;
    old.save_unchecked(&raw, placement).unwrap();
    let mut o = options(&card, &dest);
    if let Some(was) = was {
        write(&raw, was);
        let db = root.join("library.sqlite");
        let mut lib = greycard_library::Library::open(&db).unwrap();
        lib.index_folder(&dest, &mut |_| {}).unwrap();
        std::fs::remove_file(&raw).unwrap();
        assert!(lib.by_path(&raw).unwrap().is_some());
        before(&mut lib, &raw);
        o.library = Some(db);
    }
    let r = go(&o);
    let landed = all(&dest)
        .into_iter()
        .find(|f| f.extension().is_some_and(|x| x == "CR3"))
        .expect("the frame landed");
    let rating = Sidecar::load_as_file(&landed)
        .unwrap()
        .map_or(0, |s| s.meta.rating);
    let plain = landed.file_name() == raw.file_name();
    greycard_render::testing::remove_dir_retry(&root);
    (r, plain, rating)
}

/// A name the library knows another picture had, of the same size or
/// not, is not given to a new frame while that one's sidecar is there:
/// it would open with the old one's edit and rating.
#[test]
fn an_import_does_not_take_on_another_pictures_edit() {
    for placement in [Placement::Folder, Placement::Beside] {
        for was in [&b"the old one"[..], b"an older, longer one"] {
            let (r, plain, rating) =
                onto_a_sidecar_left(b"a new frame", Some(was), placement, |_, _| {});
            assert_eq!((r.frames, r.renamed), (1, 1), "{r:?}");
            assert_eq!((plain, rating), (false, 0), "{placement:?}");
        }
    }
}

/// The same picture imported again after its raw was deleted takes its
/// own name back, and its edit.
#[test]
fn a_picture_imported_again_has_its_name_and_edit_back() {
    let (r, plain, rating) = onto_a_sidecar_left(
        b"the frame",
        Some(b"the frame"),
        Placement::Folder,
        |_, _| {},
    );
    assert_eq!((r.frames, r.renamed), (1, 0), "{r:?}");
    assert_eq!((plain, rating), (true, 5));
}

/// With no library to ask, a sidecar without its picture is taken for
/// the frame's own: sidecars restored first, then the card.
#[test]
fn with_no_library_a_frame_takes_the_sidecar_of_its_name() {
    let (r, plain, rating) = onto_a_sidecar_left(b"the frame", None, Placement::Folder, |_, _| {});
    assert_eq!((r.frames, r.renamed), (1, 0), "{r:?}");
    assert_eq!((plain, rating), (true, 5));
}

/// The same with a library that has forgotten the picture.
#[test]
fn a_picture_the_library_forgot_takes_the_sidecar_of_its_name() {
    let (r, plain, rating) = onto_a_sidecar_left(
        b"a new frame",
        Some(b"the old one"),
        Placement::Folder,
        |lib, raw| {
            lib.index_folder(raw.parent().unwrap(), &mut |_| {})
                .unwrap();
            assert_eq!(lib.prune_missing().unwrap(), 1);
            assert!(lib.by_path(raw).unwrap().is_none());
        },
    );
    assert_eq!((r.frames, r.renamed), (1, 0), "{r:?}");
    assert_eq!((plain, rating), (true, 5));
}
