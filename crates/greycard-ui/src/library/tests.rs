use std::cell::RefCell;

use super::*;
use crate::FilterState;
use greycard_edit::{Sidecar, meta};
use greycard_library::fixture::{A7, R5, R6, write_frame, write_mosaic_dng};
use slint::Model;

/// The window's folder pass says what the library found in it, a
/// folder's rename among it: the second half of a rename whose
/// first the watcher's pass over the old folder saw, which the
/// library pairs once and forgets.
#[test]
fn the_window_pass_says_a_rename_it_completes() {
    let dir = crate::testing::scratch_dir("window-pass-rename");
    let (shoot, renamed) = (dir.join("shoot"), dir.join("renamed"));
    std::fs::create_dir_all(&shoot).unwrap();
    for (i, frame) in [&R5, &R6, &A7].into_iter().enumerate() {
        write_frame(&shoot.join(format!("x{i}.tif")), frame, i as u16 + 1);
    }
    let mut lib = Library::open(&dir.join("library.sqlite")).unwrap();
    lib.index_tree(&dir, &mut |_| {}).unwrap();
    let was = greycard_library::key_folder(&shoot);
    greycard_core::testing::rename_retry(&shoot, &renamed);
    let report = lib.index_tree(&shoot, &mut |_| {}).unwrap();
    assert!(report.moved_folders.is_empty(), "{report:?}");
    let waits = Waits {
        wanted: Arc::new(AtomicU64::new(1)),
        files: Arc::new(AtomicUsize::new(0)),
        folders: Arc::new(AtomicBool::new(false)),
        added: Arc::new(AtomicUsize::new(0)),
        held: Arc::new(AtomicBool::new(false)),
        lightroom: Arc::new(Mutex::new(None)),
        busy: Arc::new(Busy::default()),
        score: mpsc::channel().0,
    };
    let pass = Pass {
        dirs: vec![renamed.clone()],
        generation: 1,
        started: Instant::now(),
        given_up: Vec::new(),
    };
    let said = std::cell::RefCell::new(None);
    let told = |t: Told| {
        if let Told::Indexed { report, .. } = t {
            *said.borrow_mut() = Some(report);
        }
    };
    assert!(window_pass(&mut lib, pass, &dir, &told, &|_| {}, &waits).is_none());
    let report = said.into_inner().expect("the pass said its report");
    assert_eq!(
        report.moved_folders,
        [(was, greycard_library::key_folder(&renamed))],
        "{report:?}"
    );
    assert_eq!(report.added, 3, "{report:?}");
    drop(lib);
    crate::testing::remove_dir_retry(&dir);
}

fn scratch(what: &str) -> crate::testing::Scratch {
    crate::testing::scratch_dir(&format!("ui-library-{what}"))
}

/// A folder of five frames on a library of the test's own: two
/// R6s, an R5, an A7, and a JPEG-like frame the index has not
/// reached. The index is written through a connection of its
/// own, as the indexer's thread would, and read through a
/// read-only one, as the window does.
fn folder(dir: &Path) -> (Vec<PathBuf>, Vec<Sidecar>, Library) {
    let files: Vec<PathBuf> = ["a.tif", "b.tif", "c.tif", "d.tif", "e.tif"]
        .iter()
        .map(|n| dir.join(n))
        .collect();
    write_frame(&files[0], &R6, 1);
    write_frame(&files[1], &R6, 2);
    write_frame(&files[2], &R5, 3);
    write_frame(&files[3], &A7, 4);
    let mut sidecars = vec![Sidecar::default(); files.len()];
    sidecars[0].meta.rating = 3;
    sidecars[0].meta.set_keywords(vec!["Harbor".into()]);
    sidecars[2].meta.rating = 4;
    sidecars[2]
        .meta
        .set_keywords(vec!["harbor".into(), "dusk".into()]);
    sidecars[3].meta.flag = meta::Flag::Pick;
    for (f, s) in files.iter().zip(&mut sidecars).take(4) {
        s.save(f).unwrap();
    }
    let db = dir.join("index").join("library.sqlite");
    let mut writer = Library::open(&db).unwrap();
    writer.index_folder(dir, &mut |_| {}).unwrap();
    greycard_library::score::score(&mut writer, 2, &|| false, &mut |_| {}).unwrap();
    // The fifth arrives after the pass: no row yet.
    write_frame(&files[4], &R6, 5);
    drop(writer);
    let reader = Library::open_read_only(&db).unwrap();
    (files, sidecars, reader)
}

/// A state over a folder of three, all indexed: an R5 at 23.9 mm
/// and ISO 100, an R6 at ISO 6400, and a mosaic DNG whose EXIF has
/// neither an ISO nor a focal length.
fn odd_state(app: &App, dir: &Path) -> State {
    let files: Vec<PathBuf> = ["a.tif", "b.tif", "c.dng"]
        .iter()
        .map(|n| dir.join(n))
        .collect();
    write_frame(
        &files[0],
        &greycard_library::fixture::Frame {
            focal: (239, 10),
            ..R5
        },
        1,
    );
    write_frame(&files[1], &R6, 2);
    write_mosaic_dng(&files[2], "RGGB");
    let db = dir.join("index").join("library.sqlite");
    let mut writer = Library::open(&db).unwrap();
    writer.index_folder(dir, &mut |_| {}).unwrap();
    drop(writer);
    let mut st = State::empty(files, app);
    st.sidecars = vec![Sidecar::default(); 3].into();
    st.views.index_reader = Some(Library::open_read_only(&db).unwrap());
    refresh_ids(&mut st);
    assert!(
        st.views.index_ids.iter().all(Option::is_some),
        "all indexed"
    );
    st
}

/// An older build's held-out ISO chip let a frame with no ISO
/// through; loaded now it is dropped, rather than turned into an
/// `iso!=` that would hide that frame.
#[test]
fn a_held_out_iso_chip_kept_by_an_older_build_hides_no_frame_without_one() {
    use crate::filter::SavedBar;
    let dir = scratch("held-out");
    let app = crate::testing::window(3);
    let mut st = odd_state(&app, &dir);
    let kept: filter::Saved = serde_json::from_str(
        r#"{"stars": 0, "exact": false, "flags": [], "labels": [], "text": "",
                "not_facets": {"iso": ["6400"], "focal": ["50"]}}"#,
    )
    .unwrap();
    st.views.filter = kept.filter();
    assert_eq!(st.views.filter.text, "");
    assert_eq!(shown(&st), [0, 1, 2], "the frame with no ISO stays");
    drop(st);
    crate::testing::remove_dir_retry(&dir);
}

/// A focal length off the whole millimeter is a stop of its own, and
/// the terms the range writes for it pass it at either end, through
/// the index's own SQL.
#[test]
fn a_focal_stop_off_the_whole_millimeter_passes_its_own_terms() {
    let dir = scratch("focal-tenth");
    let app = crate::testing::window(3);
    let mut st = odd_state(&app, &dir);
    let counts = narrowed_values(&st, Facet::Focal);
    assert_eq!(counts.len(), 2);
    let focal = crate::panel::filter_columns::column(&st, Facet::Focal, &[], 3);
    let keys: Vec<String> = (focal.chips.iter().skip(1))
        .map(|k| k.key.to_string())
        .collect();
    assert_eq!(keys, ["23.9", "50"]);
    for text in ["focal>=23.9", "focal<=23.9", "focal>=23.9 focal<=23.9"] {
        st.views.filter.text = text.into();
        st.views.index_passed = index_pass(&st);
        let shown = shown(&st);
        assert!(shown.contains(&0), "{text}: {shown:?}");
        assert!(!shown.contains(&2), "{text}: no focal length, no pass");
    }
    st.views.filter.text = "focal>=23.9 focal<=23.9".into();
    assert_eq!(shown(&st), [0]);
    drop(st);
    crate::testing::remove_dir_retry(&dir);
}

/// A state with the folder's files, sidecars and index, as the
/// window would have them after the first pass.
fn state(app: &App, dir: &Path) -> State {
    let (files, sidecars, reader) = folder(dir);
    let mut st = State::empty(files, app);
    st.sidecars = sidecars.into();
    st.views.index_reader = Some(reader);
    refresh_ids(&mut st);
    st
}

fn shown(st: &State) -> Vec<usize> {
    let pass = index_pass(st);
    let frames: Vec<filter::Frame> = st
        .files
        .iter()
        .zip(&st.sidecars)
        .zip(&pass)
        .map(|((path, s), &index)| filter::Frame {
            path,
            meta: &s.meta,
            index,
        })
        .collect();
    st.views.filter.apply(&frames)
}

/// A facet's counts, the index's answer brought up to the filter
/// first, as `rebuild_browser` brings it before the chips are
/// shown.
fn counts(st: &mut State, facet: Facet) -> Vec<(String, usize)> {
    st.views.index_passed = index_pass(st);
    facet_counts(st)
        .into_iter()
        .find(|(f, _)| *f == facet)
        .map(|(_, c)| c.into_iter().map(|c| (c.value, c.count)).collect())
        .unwrap_or_default()
}

fn pairs(want: &[(&str, usize)]) -> Vec<(String, usize)> {
    want.iter().map(|(v, n)| (v.to_string(), *n)).collect()
}

/// A camera chip is answered from the index, and a frame the
/// index has not reached yet stays until it has.
#[test]
fn a_facet_chip_filters_by_the_index_and_a_frame_without_a_row_stays() {
    let dir = scratch("chip");
    let app = crate::testing::window(5);
    let mut st = state(&app, &dir);
    assert_eq!(st.views.index_ids.iter().filter(|i| i.is_some()).count(), 4);
    assert_eq!(st.views.index_ids[4], None, "the fifth has no row");
    assert_eq!(shown(&st), [0, 1, 2, 3, 4]);

    st.views
        .filter
        .toggle_facet(Facet::Camera, "Canon EOS R6m2");
    // The two R6s, and the fifth, which the index cannot yet say
    // is an R6 or not.
    assert_eq!(shown(&st), [0, 1, 4]);
    // Two chips of a facet are either.
    st.views.filter.toggle_facet(Facet::Camera, "Canon EOS R5");
    assert_eq!(shown(&st), [0, 1, 2, 4]);
    // A second facet narrows.
    st.views.filter.toggle_facet(Facet::Iso, "100");
    assert_eq!(shown(&st), [2, 4]);

    // Once the fifth has a row the index's word stands.
    let db = st.views.index_reader.as_ref().unwrap().path().to_path_buf();
    Library::open(&db)
        .unwrap()
        .index_file(&st.files[4])
        .unwrap();
    refresh_ids(&mut st);
    assert!(st.views.index_ids[4].is_some());
    assert_eq!(shown(&st), [2]);
    st.views.filter.toggle_facet(Facet::Iso, "100");
    assert_eq!(shown(&st), [0, 1, 2, 4]);
    drop(st);
    crate::testing::remove_dir_retry(&dir);
}

/// A filter saved when a camera's JPEG and its raw were two chips still
/// finds the camera: its one chip is on, by the name shown, and a press
/// takes every spelling off.
#[test]
fn a_chip_picked_under_an_older_spelling_is_on_and_comes_off() {
    let dir = scratch("respelled");
    let app = crate::testing::window(5);
    let mut st = state(&app, &dir);
    let chips = |st: &mut State| -> Vec<(String, String, i32, bool)> {
        counts(st, Facet::Camera);
        narrowed_rows(st)
            .into_iter()
            .find(|r| r.code == filter::facet_slot(Facet::Camera) as i32)
            .unwrap()
            .chips
            .iter()
            .map(|c| (c.text.to_string(), c.key.to_string(), c.count, c.on))
            .collect()
    };
    for old in ["Canon EOS R6m2", "Canon EOS R6 Mark II"] {
        let at = filter::facet_slot(Facet::Camera);
        st.views.filter.facets[at].push(old.into());
    }
    // The two R6s, and the fifth, which has no row.
    assert_eq!(shown(&st), [0, 1, 4]);
    let on: Vec<_> = chips(&mut st).into_iter().filter(|c| c.3).collect();
    let [(text, key, 2, true)] = &on[..] else {
        panic!("one chip on, of two frames: {on:?}");
    };
    assert_eq!(text, "Canon EOS R6 Mark II");
    st.views.filter.toggle_facet(Facet::Camera, key);
    assert!(st.views.filter.chosen(Facet::Camera).is_empty());
    assert!(chips(&mut st).iter().all(|c| !c.3));

    // `--filter` in the file's own spelling picks the chip.
    st.launch.facets_wanted = vec![filter::Wanted {
        facet: Facet::Camera,
        value: "R6m2".into(),
        exact: false,
    }];
    assert!(choose_wanted(&mut st));
    assert_eq!(
        st.views.filter.chosen(Facet::Camera),
        ["Canon EOS R6 Mark II"]
    );
    drop(st);
    crate::testing::remove_dir_retry(&dir);
}

/// A facet's count is how many frames hold each value among the
/// frames the other groups leave, its own set aside: the meta
/// rows' rule, and what one chip pressed alone would list.
#[test]
fn a_facet_counts_what_the_other_tests_leave_and_its_own_is_set_aside() {
    let dir = scratch("counts");
    let app = crate::testing::window(5);
    let mut st = state(&app, &dir);
    assert_eq!(
        counts(&mut st, Facet::Camera),
        pairs(&[
            ("Canon EOS R6 Mark II", 2),
            ("Canon EOS R5", 1),
            ("Sony ILCE-7M4", 1)
        ])
    );
    assert_eq!(
        counts(&mut st, Facet::Lens),
        pairs(&[
            ("RF 50mm F1.8 STM", 2),
            ("FE 24-70mm F2.8 GM II", 1),
            ("RF 35mm F1.4L VCM", 1)
        ])
    );
    // ISO and the focal length are ranges, and are not counted.
    assert!(counts(&mut st, Facet::Iso).is_empty());
    assert!(counts(&mut st, Facet::Focal).is_empty());
    assert_eq!(
        counts(&mut st, Facet::Keyword),
        pairs(&[("harbor", 2), ("dusk", 1)])
    );

    // Three stars or more: the meta test narrows every facet.
    st.views.filter.stars = filter::Stars::AtLeast(3);
    assert_eq!(
        counts(&mut st, Facet::Camera),
        pairs(&[("Canon EOS R5", 1), ("Canon EOS R6 Mark II", 1)])
    );
    st.views.filter.stars = filter::Stars::default();

    // An R6 chip on: the camera row is unmoved, since its own
    // group is set aside; the others narrow to the R6s.
    st.views
        .filter
        .toggle_facet(Facet::Camera, "Canon EOS R6 Mark II");
    assert_eq!(
        counts(&mut st, Facet::Camera),
        pairs(&[
            ("Canon EOS R6 Mark II", 2),
            ("Canon EOS R5", 1),
            ("Sony ILCE-7M4", 1)
        ])
    );
    assert_eq!(
        counts(&mut st, Facet::Lens),
        pairs(&[("RF 50mm F1.8 STM", 2)])
    );
    assert_eq!(counts(&mut st, Facet::Keyword), pairs(&[("harbor", 1)]));

    // And the rule itself, chip by chip: a count is what that
    // chip alone, the other groups as they stand, would list of
    // the frames the index has rows for.
    st.views.filter.stars = filter::Stars::AtLeast(1);
    st.views.index_passed = index_pass(&st);
    for facet in Facet::ALL
        .into_iter()
        .filter(|f| filter::ranged(*f).is_none())
    {
        let rows = facet_counts(&st);
        let (_, chips) = rows.iter().find(|(f, _)| *f == facet).unwrap();
        for chip in chips {
            let mut alone = st.views.filter.clone();
            alone.facets[filter::facet_slot(facet)] = vec![chip.value.clone()];
            let saved = std::mem::replace(&mut st.views.filter, alone);
            let listed = shown(&st)
                .into_iter()
                .filter(|&i| st.views.index_ids[i].is_some())
                .count();
            st.views.filter = saved;
            assert_eq!(listed, chip.count, "{facet:?} {}", chip.value);
        }
    }

    // The keyword is counted from the sidecars in hand: a keyword
    // taken off in memory is off the count before any row knows,
    // which is also what `--no-sidecars` needs.
    st.views.filter = filter::Filter::default();
    st.sidecars[2].meta.set_keywords(Vec::new());
    assert_eq!(counts(&mut st, Facet::Keyword), pairs(&[("harbor", 1)]));
    // And it needs no index at all.
    st.views.index_reader = None;
    refresh_ids(&mut st);
    assert_eq!(counts(&mut st, Facet::Keyword), pairs(&[("harbor", 1)]));
    drop(st);
    crate::testing::remove_dir_retry(&dir);
}

/// The text field takes the §160 grammar: an EXIF term goes to
/// the index, a meta term is answered from the sidecar, and a
/// word is the word it always was.
#[test]
fn a_typed_term_is_answered_where_it_can_be() {
    let dir = scratch("typed");
    let app = crate::testing::window(5);
    let mut st = state(&app, &dir);
    st.views.filter.text = "camera:R6".into();
    assert_eq!(shown(&st), [0, 1, 4]);
    st.views.filter.text = "camera:R6 rating>=3".into();
    assert_eq!(shown(&st), [0]);
    st.views.filter.text = "iso>=3200 harbor".into();
    assert_eq!(shown(&st), [0]);
    // The focus score is the index's: every frame it scored, and
    // the one it has no row for, as for every term of the index.
    st.views.filter.text = "focus>=0".into();
    assert_eq!(shown(&st), [0, 1, 2, 3, 4]);
    st.views.filter.text = "focus>=0 rating>=3".into();
    assert_eq!(shown(&st), [0, 2]);
    // The sidecar's word, not the row's: a rating set in memory
    // counts before any index_file has run.
    st.sidecars[1].meta.rating = 5;
    st.views.filter.text = "rating=5".into();
    assert_eq!(shown(&st), [1]);
    // A term that does not parse is the word it was, and says so.
    st.views.filter.text = "rating>=9".into();
    assert_eq!(st.views.filter.typed().errors.len(), 1);
    assert_eq!(shown(&st), Vec::<usize>::new());
    drop(st);
    crate::testing::remove_dir_retry(&dir);
}

/// A facet row's key, its `code`: the facet's slot.
fn slot(facet: Facet) -> i32 {
    crate::filter::facet_slot(facet) as i32
}

/// The kind's row: counted from the paths, left out of a folder of
/// one kind until its chip is on, and a row of its own in a
/// folder of more. Its chip, or `--filter kind:raw`, holds every
/// frame to it from the start: one the index has no row for, and
/// every one with no index at all.
#[test]
fn the_kind_row_is_counted_from_the_paths_and_holds_a_frame_with_no_row() {
    let kind_row = |rows: &[FacetRow]| rows.iter().find(|r| r.code == slot(Facet::Kind)).cloned();
    let chips = |row: &FacetRow| -> Vec<(String, i32, bool)> {
        (0..row.chips.row_count())
            .map(|i| {
                let c = row.chips.row_data(i).unwrap();
                (c.text.to_string(), c.count, c.on)
            })
            .collect()
    };
    // All TIFFs: a row of one chip asks nothing, and is shown
    // disabled; with that chip on it is live, to be pressed off.
    let dir = scratch("onekind");
    let app = crate::testing::window(5);
    let mut st = state(&app, &dir);
    let rows = facet_rows(&st);
    assert!(
        rows.iter()
            .any(|r| r.code == slot(Facet::Camera) && !r.inert)
    );
    let row = kind_row(&rows).expect("the kind shown");
    assert!(row.inert, "one kind: disabled");
    assert_eq!(chips(&row), [("TIFF".to_string(), 5, false)]);
    st.views.filter.toggle_facet(Facet::Kind, "tiff");
    let row = kind_row(&facet_rows(&st)).expect("a kind on");
    assert!(!row.inert, "on, it can be pressed off");
    // The fifth, which the index has not reached, among them.
    assert_eq!(chips(&row), [("TIFF".to_string(), 5, true)]);
    drop(st);
    crate::testing::remove_dir_retry(&dir);

    // A synthetic raw beside two pictures, and a JPEG that
    // arrives after the pass: no row.
    let dir = scratch("twokinds");
    let files = vec![
        dir.join("a.dng"),
        dir.join("b.tif"),
        dir.join("c.tif"),
        dir.join("d.jpg"),
    ];
    write_mosaic_dng(&files[0], "RGGB");
    write_frame(&files[1], &R6, 1);
    write_frame(&files[2], &R5, 2);
    let db = dir.join("index").join("library.sqlite");
    Library::open(&db)
        .unwrap()
        .index_folder(&dir, &mut |_| {})
        .unwrap();
    image::RgbImage::from_pixel(4, 3, image::Rgb([90, 120, 150]))
        .save(&files[3])
        .unwrap();
    let app = crate::testing::window(4);
    let mut st = State::empty(files, &app);
    st.sidecars = vec![Sidecar::default(); 4].into();
    st.views.index_reader = Some(Library::open_read_only(&db).unwrap());
    refresh_ids(&mut st);
    assert_eq!(st.views.index_ids[3], None, "the JPEG has no row");
    let rows = facet_rows(&st);
    let kind = rows
        .iter()
        .find(|r| r.code == filter::facet_slot(Facet::Kind) as i32)
        .expect("a kind row");
    assert_eq!(kind.name, "File type");
    assert_eq!(
        chips(kind),
        [
            ("TIFF".to_string(), 2, false),
            ("JPEG".to_string(), 1, false),
            ("Raw".to_string(), 1, false)
        ]
    );
    // While the index is at work its progress stays up beside the
    // kind's row, which a mixed folder has from the start; with
    // rows and the index done, there is nothing to say.
    st.views.index_progress = Some((1, 4));
    crate::panel::cull::show_filter(&st, &app);
    assert!(facet_rows(&st).iter().any(|r| r.code == slot(Facet::Kind)));
    assert_eq!(
        app.global::<FilterState>().get_facet_note(),
        "Indexing the folder: 1 of 4"
    );
    st.views.index_progress = None;
    crate::panel::cull::show_filter(&st, &app);
    assert_eq!(app.global::<FilterState>().get_facet_note(), "");
    assert_eq!(
        facet_note(&st, false),
        "No camera, lens, or date in these files' EXIF"
    );

    // `--filter kind:raw` has the chip on before any frame is read,
    // and the JPEG the index has not reached is not shown.
    let (text, wanted) = filter::from_cli("kind:raw");
    assert!(text.is_empty());
    st.views.filter = filter::Filter::default();
    assert!(st.views.filter.choose_at_once(wanted).is_empty());
    assert_eq!(st.views.filter.chosen(Facet::Kind), ["raw".to_string()]);
    assert_eq!(shown(&st), [0]);
    // The JPEG chip the bar hands back, the same.
    st.views.filter.toggle_facet(Facet::Kind, "raw");
    st.views.filter.toggle_facet(Facet::Kind, "jpeg");
    assert_eq!(shown(&st), [3]);

    // With no index at all the row is there and the chip holds.
    st.views.index_reader = None;
    refresh_ids(&mut st);
    let row = kind_row(&facet_rows(&st)).expect("a kind row with no index");
    assert_eq!(row.chips.row_count(), 3);
    assert_eq!(shown(&st), [3]);
    drop(st);
    crate::testing::remove_dir_retry(&dir);

    // One kind and an index with no rows: the disabled kind does not
    // hide the note that says why there is nothing else.
    let dir = scratch("onekind-norows");
    let files = vec![dir.join("a.tif"), dir.join("b.tif")];
    write_frame(&files[0], &R6, 1);
    write_frame(&files[1], &R5, 2);
    let db = dir.join("index").join("library.sqlite");
    drop(Library::open(&db).unwrap());
    let app = crate::testing::window(2);
    let mut st = State::empty(files, &app);
    st.sidecars = vec![Sidecar::default(); 2].into();
    st.views.index_reader = Some(Library::open_read_only(&db).unwrap());
    refresh_ids(&mut st);
    // The note is counted while a Metadata column is open.
    metadata_on_screen(&app);
    crate::panel::cull::show_filter(&st, &app);
    assert_eq!(
        app.global::<FilterState>().get_facet_note(),
        "No camera, lens, or date in these files' EXIF"
    );
    drop(st);
    crate::testing::remove_dir_retry(&dir);
}

/// The window's side: a facet chip pressed on the bar narrows the
/// browser, and the bar shows the chip on with its count.
#[test]
fn a_chip_pressed_on_the_bar_narrows_the_browser() {
    use crate::testing::{state_for, window};
    let dir = scratch("bar");
    let app = window(0);
    let (files, sidecars, reader) = folder(&dir);
    let (state, _worker) = state_for(&app, files);
    {
        let mut st = state.borrow_mut();
        st.sidecars = sidecars.into();
        st.views.index_reader = Some(reader);
        refresh_ids(&mut st);
        crate::panel::browser::rebuild_browser(&mut st, &app);
    }
    assert_eq!(app.global::<FilterState>().get_shown(), 5);
    let camera = facet_rows(&state.borrow())
        .into_iter()
        .next()
        .expect("a camera row");
    assert_eq!(camera.name, "Camera");
    assert_eq!(camera.chips.row_count(), 3);
    app.global::<FilterState>().invoke_facet_toggled(
        filter::facet_slot(Facet::Camera) as i32,
        "Canon EOS R6m2".into(),
        false,
    );
    assert_eq!(state.borrow().views.shown, [0, 1, 4]);
    assert_eq!(app.global::<FilterState>().get_shown(), 3);
    assert!(app.global::<FilterState>().get_on());
    let camera = facet_rows(&state.borrow()).into_iter().next().unwrap();
    let chip = camera.chips.row_data(0).unwrap();
    assert_eq!(
        (chip.key.as_str(), chip.count, chip.on),
        ("Canon EOS R6m2", 2, true)
    );
    // Clear lets it go with the rest.
    app.global::<FilterState>().invoke_cleared();
    assert_eq!(state.borrow().views.shown, [0, 1, 2, 3, 4]);
    // The callbacks hold the state too; its connection goes here.
    state.borrow_mut().views.index_reader = None;
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// The indexer says it is busy from its start until it has nothing
/// in hand, and goes idle again after a pass it is asked for: what
/// keeps Forget missing from taking a frame a pass still to come
/// would find moved.
#[test]
fn the_indexer_is_busy_from_an_ask_until_its_pass_is_done() {
    let dir = scratch("busy");
    let shoot = dir.join("shoot");
    std::fs::create_dir_all(&shoot).unwrap();
    write_frame(&shoot.join("a.tif"), &R6, 1);
    let db = dir.join("library.sqlite");
    let (tx, rx) = std::sync::mpsc::channel();
    let indexer = Indexer::start(db, move |told| {
        let _ = tx.send(told);
    })
    .expect("the indexer starts");
    let idle = |indexer: &Indexer| {
        let since = Instant::now();
        while indexer.busy(&HashSet::new(), &[]) {
            assert!(since.elapsed() < Duration::from_secs(20), "never idle");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    idle(&indexer);
    indexer.roots(vec![dir.to_path_buf()]);
    loop {
        match rx.recv_timeout(Duration::from_secs(20)) {
            Ok(Told::Background { launch: true, .. }) => break,
            Ok(_) => {}
            Err(e) => panic!("{e}"),
        }
    }
    idle(&indexer);
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// Held ([`Indexer::hold`]), a root's pass in the background is not
/// begun: nothing under the root is indexed and no pass is said done,
/// while a folder the window asks for is indexed all the same. Let go,
/// the pass that waited runs.
#[test]
fn a_background_pass_held_waits_and_runs_when_let_go() {
    let dir = scratch("held");
    let (root, shoot) = (dir.join("root"), dir.join("shoot"));
    std::fs::create_dir_all(root.join("day")).unwrap();
    std::fs::create_dir_all(&shoot).unwrap();
    write_frame(&root.join("day").join("x.tif"), &R6, 1);
    write_frame(&root.join("day").join("y.tif"), &R5, 2);
    let a = shoot.join("a.tif");
    write_frame(&a, &R6, 3);
    let (tx, rx) = mpsc::channel();
    let indexer = Indexer::start(dir.join("data").join("library.sqlite"), move |told| {
        let _ = tx.send(told);
    })
    .expect("the indexer starts");
    wait_for(&rx, &|t| matches!(t, Told::Opened(_)));
    indexer.hold(true);
    indexer.roots(vec![root.clone()]);
    // The window's folder, behind the root's ask: indexed, the root's
    // pass not begun before it or beside it.
    indexer.folders(folders_of(std::slice::from_ref(&a)), 1);
    let background =
        |t: &Told| matches!(t, Told::Background { .. } | Told::BackgroundProgress { .. });
    let told = wait_for(&rx, &|t| matches!(t, Told::Indexed { .. }) || background(t));
    assert!(matches!(told, Told::Indexed { .. }), "{told:?}");
    // Longer than the held thread's wait between its looks at the asks.
    let until = Instant::now() + Duration::from_secs(1);
    while Instant::now() < until {
        if let Ok(told) = rx.recv_timeout(Duration::from_millis(50)) {
            assert!(!background(&told), "{told:?}");
        }
    }
    assert_eq!(indexed_under(&dir, &root), 0, "walked while held");
    indexer.hold(false);
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background { path, error, .. } => {
            assert_eq!(path, root);
            assert_eq!(error, None);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(indexed_under(&dir, &root), 2);
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A root's first walk does not say how far it is; the next launch's
/// does, of the files the index holds, and begins at the folder the last
/// one had reached when a quit cut it short.
#[test]
fn a_root_walked_again_says_how_far_and_begins_where_a_quit_left_it() {
    let dir = scratch("root-progress");
    let root = dir.join("root");
    for (i, d) in ["a", "b", "c"].iter().enumerate() {
        std::fs::create_dir_all(root.join(d)).unwrap();
        write_frame(&root.join(d).join("x.tif"), &R6, i as u16);
    }
    let root = dunce::canonicalize(&root).unwrap();
    let db = dir.join("data").join("library.sqlite");
    let launch = || {
        let (tx, rx) = mpsc::channel();
        let looked = Arc::new(Mutex::new(Vec::new()));
        let seen = looked.clone();
        let indexer = Indexer::start_with(
            db.clone(),
            move |told| {
                let _ = tx.send(told);
            },
            Guard {
                each_file: Some(Arc::new(move |file: &Path| {
                    seen.lock().unwrap().push(file.to_path_buf());
                })),
                ..Guard::default()
            },
        )
        .expect("the indexer starts");
        indexer.roots(vec![root.clone()]);
        let mut said = Vec::new();
        loop {
            match rx.recv_timeout(Duration::from_secs(20)).unwrap() {
                Told::RootProgress { root, done, total } => said.push((root, done, total)),
                Told::Background { error, .. } => {
                    assert_eq!(error, None);
                    break;
                }
                _ => {}
            }
        }
        indexer.stop(Duration::from_secs(20));
        let looked = std::mem::take(&mut *looked.lock().unwrap());
        (said, looked)
    };
    let of =
        |d: &[&str]| -> Vec<PathBuf> { d.iter().map(|d| root.join(d).join("x.tif")).collect() };
    assert_eq!(launch(), (vec![], of(&["a", "b", "c"])), "a first walk");
    let again = vec![(root.clone(), 0, 3)];
    assert_eq!(launch(), (again.clone(), of(&["a", "b", "c"])));
    // As a walk that had reached `b` leaves it.
    #[cfg(unix)]
    {
        let hex = |p: &Path| -> String {
            p.as_os_str()
                .as_encoded_bytes()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect()
        };
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute(
            "INSERT INTO meta (name, value) VALUES (?, ?)",
            [format!("walk_place {}", hex(&root)), hex(&root.join("b"))],
        )
        .unwrap();
        drop(conn);
        assert_eq!(launch(), (again.clone(), of(&["b", "c", "a"])));
        assert_eq!(
            launch(),
            (again, of(&["a", "b", "c"])),
            "done, from its top"
        );
    }
    crate::testing::remove_dir_retry(&dir);
}

/// A panic on the indexer's thread is said to the window as a
/// failure, not left as a pass that never ends.
#[test]
fn a_panic_on_the_indexer_thread_is_a_failure_the_window_hears() {
    let dir = scratch("panic");
    let db = dir.join("library.sqlite");
    let (tx, rx) = std::sync::mpsc::channel();
    let indexer = Indexer::start(db, move |told| {
        if matches!(told, Told::Opened(_)) {
            panic!("a bug");
        }
        let _ = tx.send(told);
    })
    .expect("the indexer starts");
    match rx.recv_timeout(Duration::from_secs(20)) {
        Ok(Told::Failed {
            message, notice, ..
        }) => {
            assert!(message.contains("a bug"), "{message}");
            assert_eq!(notice, format!("No library index: {message}"));
        }
        other => panic!("{other:?}"),
    }
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// Any library that would not open is said for the session: a
/// folder opened after clears the row's error, and the failure stays.
#[test]
fn a_library_that_would_not_open_is_said_through_a_folder_opened() {
    use crate::testing::{state_for, window};
    let app = window(0);
    let (state, _worker) = state_for(&app, Vec::new());
    told(
        &app,
        Told::failed("library database: file is not a database".into()),
    );
    let notice = "No library index: library database: file is not a database";
    assert_eq!(
        app.global::<FilterState>().get_facet_note().as_str(),
        notice
    );
    // As a folder's open does.
    state.borrow_mut().views.index_error = None;
    crate::panel::cull::show_filter(&state.borrow(), &app);
    assert_eq!(
        app.global::<FilterState>().get_facet_note().as_str(),
        notice
    );
}

/// A later build's library, opened as the window opens it: refused
/// with not a byte of it moved and nothing left beside it, the log
/// told everything, and the header saying why before where, the path
/// once and last, so a narrow bar cuts the path and keeps the reason.
/// The roots are still listed.
#[test]
fn a_newer_library_is_said_reason_first_and_left_as_it_was() {
    use crate::testing::{state_for, window};
    let dir = scratch("newer");
    let (data, root) = (dir.join("data"), dir.join("archive"));
    std::fs::create_dir_all(&root).unwrap();
    let db = data.join("library.sqlite");
    drop(Library::open(&db).unwrap());
    let ours = greycard_library::SCHEMA_VERSION;
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.pragma_update(None, "user_version", ours + 1).unwrap();
    drop(conn);
    let listing = || {
        let mut names: Vec<String> = std::fs::read_dir(&data)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    let before = (std::fs::read(&db).unwrap(), listing());
    assert_eq!(before.1, ["library.sqlite"]);

    let (tx, rx) = std::sync::mpsc::channel();
    let indexer = Indexer::start(db.clone(), move |told| {
        let _ = tx.send(told);
    })
    .expect("the indexer starts");
    let failed = rx.recv_timeout(Duration::from_secs(20)).unwrap();
    indexer.stop(Duration::from_secs(20));
    let after = (std::fs::read(&db).unwrap(), listing());
    assert!(after.0 == before.0, "the library's bytes moved");
    assert_eq!(after.1, before.1, "beside the library");
    let Told::Failed { message, notice } = failed else {
        panic!("{failed:?}");
    };
    // The log keeps the schema numbers; the path is named once in each.
    let path = db.display().to_string();
    assert!(
        message.contains(&format!("is schema {}", ours + 1))
            && message.contains(&format!("({ours})")),
        "{message}"
    );
    assert_eq!(message.matches(&path).count(), 1, "{message}");
    assert_eq!(
        notice,
        format!(
            "The library index is from a newer greycard and was left alone. Use that \
             version, or close greycard and rename the file to start a new one: {path}"
        )
    );
    assert_eq!(notice.matches(&path).count(), 1, "{notice}");

    let app = window(0);
    let (state, _worker) = state_for(&app, Vec::new());
    state.borrow_mut().views.library.roots.add(&root).unwrap();
    told(
        &app,
        Told::Failed {
            message,
            notice: notice.clone(),
        },
    );
    assert_eq!(
        app.global::<FilterState>().get_facet_note().as_str(),
        notice.as_str()
    );
    // A folder opened clears the row's error, as a pass's; this stays.
    state.borrow_mut().views.index_error = None;
    crate::panel::cull::show_filter(&state.borrow(), &app);
    assert_eq!(
        app.global::<FilterState>().get_facet_note().as_str(),
        notice.as_str()
    );
    crate::roots::show(&state.borrow(), &app);
    assert_eq!(
        app.get_library_roots().row_count(),
        1,
        "the roots still listed"
    );
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// A library another process holds locked past the writer's
/// timeout: the pass says so in `Indexed`, so the window can say
/// busy and ask again, rather than report a pass that did
/// nothing as a folder with no EXIF.
#[test]
fn a_locked_library_is_an_error_in_the_pass_not_an_empty_folder() {
    let dir = scratch("locked");
    let shoot = dir.join("shoot");
    std::fs::create_dir_all(&shoot).unwrap();
    write_frame(&shoot.join("a.tif"), &R6, 1);
    let db = dir.join("library.sqlite");
    drop(Library::open(&db).unwrap());
    let (tx, rx) = std::sync::mpsc::channel();
    let indexer = Indexer::start(db.clone(), move |told| {
        let _ = tx.send(told);
    })
    .expect("the indexer starts");
    let wait = || rx.recv_timeout(Duration::from_secs(30)).expect("an answer");
    assert!(matches!(wait(), Told::Opened(_)));
    let holder = rusqlite::Connection::open(&db).unwrap();
    holder.execute_batch("BEGIN IMMEDIATE").unwrap();
    indexer.folders(vec![shoot.clone()], 1);
    loop {
        match wait() {
            Told::Indexed { error, .. } => {
                assert!(error.is_some(), "the lock was said");
                break;
            }
            Told::Progress { .. } => {}
            other => panic!("{other:?}"),
        }
    }
    holder.execute_batch("ROLLBACK").unwrap();
    drop(holder);
    indexer.folders(vec![shoot], 2);
    match wait() {
        Told::Indexed { error, report, .. } => {
            assert_eq!(error, None);
            assert_eq!(report.added, 1);
        }
        other => panic!("{other:?}"),
    }
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// The passes' wait for the library's lock ends by the clock, not by how
/// many sleeps it took: here two tries take longer than the wait, as on a
/// busy machine. The next wait has its whole time again.
#[test]
fn the_wait_for_a_locked_library_is_by_the_clock() {
    let wait = Duration::from_millis(200);
    LANE_LOCK_WAIT.set(wait);
    assert!(lane_busy(0));
    std::thread::sleep(wait);
    assert!(!lane_busy(1), "given up, on the second try");
    assert!(lane_busy(0), "a wait of its own");
}

/// A guard with a short wait for the library's lock, on the indexer's
/// connection and the passes' alike, that answers a write kept out for
/// `writes_for`.
fn lock_guard(writes_for: Duration) -> Guard {
    Guard {
        lock_wait: Duration::from_millis(50),
        writes_for,
        writes_again: Duration::from_millis(100),
        ..Guard::default()
    }
}

/// Two frames of a folder indexed by an indexer with `guard`, then the
/// library's lock held by another: the folder, the library, the indexer,
/// what it tells, and the holder.
fn locked_out(
    dir: &Path,
    guard: Guard,
) -> (
    PathBuf,
    PathBuf,
    Indexer,
    mpsc::Receiver<Told>,
    rusqlite::Connection,
) {
    let shoot = dir.join("shoot");
    std::fs::create_dir_all(&shoot).unwrap();
    write_frame(&shoot.join("a.tif"), &R6, 1);
    write_frame(&shoot.join("b.tif"), &R5, 2);
    let db = dir.join("data").join("library.sqlite");
    let (tx, rx) = mpsc::channel();
    let indexer = Indexer::start_with(
        db.clone(),
        move |told| {
            let _ = tx.send(told);
        },
        guard,
    )
    .expect("the indexer starts");
    indexer.folders(vec![shoot.clone()], 1);
    wait_for(&rx, &|t| matches!(t, Told::Indexed { .. }));
    // The scorer's write done, so the lock is the test's alone.
    wait_for(&rx, &|t| matches!(t, Told::Scored(_)));
    let holder = rusqlite::Connection::open(&db).unwrap();
    holder.busy_timeout(Duration::from_secs(20)).unwrap();
    holder.execute_batch("BEGIN IMMEDIATE").unwrap();
    (shoot, db, indexer, rx, holder)
}

/// Moves asked while another connection holds the library's lock well
/// past the wait for it, one on from the other, and a delete behind
/// them: all in the rows once the lock is let go, in their order, and
/// each answered.
#[test]
fn moves_kept_out_by_the_librarys_lock_land_once_it_is_let_go() {
    let dir = scratch("moves-locked");
    let (shoot, db, indexer, rx, holder) = locked_out(&dir, lock_guard(Duration::from_secs(60)));
    let reader = Library::open_read_only(&db).unwrap();
    let (a, b) = (shoot.join("a.tif"), shoot.join("b.tif"));
    let id = reader.by_path(&a).unwrap().unwrap().id;
    let (mid, end) = (shoot.join("mid"), shoot.join("end"));
    std::fs::create_dir_all(&mid).unwrap();
    std::fs::create_dir_all(&end).unwrap();
    let (at_mid, at_end) = (mid.join("a.tif"), end.join("a.tif"));
    greycard_core::testing::rename_retry(&a, &at_mid);
    indexer.moved(vec![(a.clone(), at_mid.clone())]);
    // Twenty times the wait for the lock.
    std::thread::sleep(Duration::from_secs(1));
    greycard_core::testing::rename_retry(&at_mid, &at_end);
    indexer.moved(vec![(at_mid.clone(), at_end.clone())]);
    std::fs::remove_file(&b).unwrap();
    indexer.forget(vec![b.clone()]);
    std::thread::sleep(Duration::from_millis(300));
    while let Ok(told) = rx.try_recv() {
        assert!(
            !matches!(
                told,
                Told::Moved(_) | Told::NotWritten(_) | Told::Forgotten(..)
            ),
            "{told:?} while the lock is held"
        );
    }
    assert!(indexer.busy(&Default::default(), &[]), "still owed");
    holder.execute_batch("ROLLBACK").unwrap();
    let mut through = Vec::new();
    loop {
        match wait_for(&rx, &|t| {
            matches!(
                t,
                Told::Moved(_) | Told::NotWritten(_) | Told::Forgotten(..)
            )
        }) {
            Told::Moved(folders) => through.extend(folders),
            Told::Forgotten(n, _) => {
                assert_eq!(n, 1);
                break;
            }
            other => panic!("{other:?}"),
        }
    }
    for dir in [&shoot, &mid, &end] {
        assert!(through.contains(dir), "{through:?}");
    }
    let row = reader.by_path(&at_end).unwrap().unwrap();
    assert_eq!((row.id, row.missing), (id, false));
    for gone in [&a, &at_mid, &b] {
        assert!(reader.by_path(gone).unwrap().is_none(), "{gone:?}");
    }
    indexer.stop(Duration::from_secs(20));
    drop((reader, holder));
    crate::testing::remove_dir_retry(&dir);
}

/// A frame deleted, and another moved to its path before the lock let
/// the delete in: the row is the frame that is there.
#[test]
fn a_move_onto_a_deleted_frames_path_outlives_the_delete() {
    let dir = scratch("moves-order");
    let (shoot, db, indexer, rx, holder) = locked_out(&dir, lock_guard(Duration::from_secs(60)));
    let reader = Library::open_read_only(&db).unwrap();
    let (a, b) = (shoot.join("a.tif"), shoot.join("b.tif"));
    let id = reader.by_path(&b).unwrap().unwrap().id;
    std::fs::remove_file(&a).unwrap();
    indexer.forget(vec![a.clone()]);
    std::thread::sleep(Duration::from_millis(300));
    greycard_core::testing::rename_retry(&b, &a);
    indexer.moved(vec![(b.clone(), a.clone())]);
    std::thread::sleep(Duration::from_millis(300));
    holder.execute_batch("ROLLBACK").unwrap();
    wait_for(&rx, &|t| matches!(t, Told::FilesIndexed(..)));
    let row = reader.by_path(&a).unwrap().expect("the frame there now");
    assert_eq!((row.id, row.missing), (id, false));
    assert!(reader.by_path(&b).unwrap().is_none());
    indexer.stop(Duration::from_secs(20));
    drop((reader, holder));
    crate::testing::remove_dir_retry(&dir);
}

/// A lock held past every wait: a folder's only frame moved out and
/// another deleted are answered as not written, and so is the folder
/// pass asked behind them; let go, both are in the rows, the moved one
/// with its id, though its old folder is empty.
#[test]
fn writes_kept_out_past_the_wait_are_answered_and_still_land() {
    let dir = scratch("moves-owed");
    let (shoot, db, indexer, rx, holder) = locked_out(&dir, lock_guard(Duration::from_millis(300)));
    let reader = Library::open_read_only(&db).unwrap();
    let (from, b) = (shoot.join("a.tif"), shoot.join("b.tif"));
    let id = reader.by_path(&from).unwrap().unwrap().id;
    let there = dir.join("there");
    std::fs::create_dir_all(&there).unwrap();
    let to = there.join("a.tif");
    greycard_core::testing::rename_retry(&from, &to);
    std::fs::remove_file(&b).unwrap();
    assert_eq!(std::fs::read_dir(&shoot).unwrap().count(), 0, "emptied");
    indexer.moved(vec![(from.clone(), to.clone())]);
    indexer.forget(vec![b.clone()]);
    let mut answered = Vec::new();
    while answered.len() < 2 {
        match wait_for(&rx, &|t| {
            matches!(
                t,
                Told::Moved(_) | Told::NotWritten(_) | Told::Forgotten(..)
            )
        }) {
            Told::NotWritten(folders) => answered.extend(folders),
            other => panic!("{other:?}"),
        }
    }
    for dir in [&shoot, &there] {
        assert!(answered.contains(dir), "{answered:?}");
    }
    // A pass's own wait outlasted too.
    indexer.folders(vec![there.clone(), shoot.clone()], 2);
    match wait_for(&rx, &|t| matches!(t, Told::Indexed { .. })) {
        Told::Indexed { error, .. } => assert!(error.is_some()),
        other => panic!("{other:?}"),
    }
    assert!(indexer.busy(&Default::default(), &[]), "still owed");
    holder.execute_batch("ROLLBACK").unwrap();
    wait_for(&rx, &|t| matches!(t, Told::Moved(_)));
    match wait_for(&rx, &|t| matches!(t, Told::Forgotten(..))) {
        Told::Forgotten(n, _) => assert_eq!(n, 1),
        other => panic!("{other:?}"),
    }
    let row = reader.by_path(&to).unwrap().unwrap();
    assert_eq!((row.id, row.missing), (id, false));
    for gone in [&from, &b] {
        assert!(reader.by_path(gone).unwrap().is_none(), "{gone:?}");
    }
    indexer.stop(Duration::from_secs(20));
    drop((reader, holder));
    crate::testing::remove_dir_retry(&dir);
}

/// A delete kept out by the lock and the file put back meanwhile, and a
/// move kept out and another file made at its old path: once in, the
/// files there have rows, and the moved frame keeps its own.
#[test]
fn a_file_there_since_a_write_was_kept_out_has_its_row() {
    let dir = scratch("moves-since");
    let guard = lock_guard(Duration::from_millis(100));
    let (shoot, db, indexer, rx, holder) = locked_out(&dir, guard);
    let reader = Library::open_read_only(&db).unwrap();
    let (a, b) = (shoot.join("a.tif"), shoot.join("b.tif"));
    let id = reader.by_path(&b).unwrap().unwrap().id;
    let aside = dir.join("trash.tif");
    greycard_core::testing::rename_retry(&a, &aside);
    // Each answered as kept out, so it has been tried: a fixed sleep can
    // end before that on a slow machine.
    let kept_out = || wait_for(&rx, &|t| matches!(t, Told::NotWritten(_)));
    indexer.forget(vec![a.clone()]);
    kept_out();
    let c = shoot.join("c.tif");
    greycard_core::testing::rename_retry(&b, &c);
    indexer.moved(vec![(b.clone(), c.clone())]);
    kept_out();
    greycard_core::testing::rename_retry(&aside, &a);
    write_frame(&b, &A7, 3);
    holder.execute_batch("ROLLBACK").unwrap();
    wait_for(&rx, &|t| matches!(t, Told::FilesIndexed(..)));
    for there in [&a, &b, &c] {
        let row = reader.by_path(there).unwrap().expect("its row");
        assert!(!row.missing, "{there:?}");
        assert_eq!(row.id == id, there == &c, "{there:?}");
    }
    indexer.stop(Duration::from_secs(20));
    drop((reader, holder));
    crate::testing::remove_dir_retry(&dir);
}

/// A write answered as kept out goes before a pass in the background
/// begun after the lock is let go, however long until its next try.
#[test]
fn a_write_owed_goes_before_the_next_pass_in_the_background() {
    let dir = scratch("moves-pass");
    let guard = Guard {
        writes_again: Duration::from_secs(3600),
        ..lock_guard(Duration::from_millis(100))
    };
    let (shoot, _db, indexer, rx, holder) = locked_out(&dir, guard);
    let (a, c) = (shoot.join("a.tif"), shoot.join("c.tif"));
    greycard_core::testing::rename_retry(&a, &c);
    indexer.moved(vec![(a, c)]);
    wait_for(&rx, &|t| matches!(t, Told::NotWritten(_)));
    holder.execute_batch("ROLLBACK").unwrap();
    indexer.asker().changes(vec![Change::Folder(shoot)]);
    let first = wait_for(&rx, &|t| {
        matches!(t, Told::Moved(_) | Told::Background { .. })
    });
    assert!(matches!(first, Told::Moved(_)), "{first:?}");
    indexer.stop(Duration::from_secs(20));
    drop(holder);
    crate::testing::remove_dir_retry(&dir);
}

/// The lock let go as a walk is under way, a write still owed: the walk
/// gives way for it, and goes on to its end.
#[test]
fn a_walk_gives_way_for_a_write_owed() {
    let dir = scratch("moves-walk");
    let root = dir.join("root");
    for day in 0..6 {
        let day = root.join(format!("day{day}"));
        std::fs::create_dir_all(&day).unwrap();
        write_frame(&day.join("x.tif"), &R6, 10);
    }
    let (at_file, held) = mpsc::channel();
    let let_go = Arc::new(AtomicBool::new(false));
    let guard = {
        let (at_file, let_go) = (Mutex::new(at_file), let_go.clone());
        let walked = root.clone();
        Guard {
            each_file: Some(Arc::new(move |file: &Path| {
                if !file.starts_with(&walked) {
                    return;
                }
                let _ = at_file.lock().unwrap().send(());
                while !let_go.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                std::thread::sleep(Duration::from_millis(60));
            })),
            ..lock_guard(Duration::from_millis(100))
        }
    };
    let (shoot, _db, indexer, rx, holder) = locked_out(&dir, guard);
    let (a, c) = (shoot.join("a.tif"), shoot.join("c.tif"));
    greycard_core::testing::rename_retry(&a, &c);
    indexer.moved(vec![(a, c)]);
    wait_for(&rx, &|t| matches!(t, Told::NotWritten(_)));
    indexer.roots(vec![root]);
    held.recv_timeout(Duration::from_secs(20)).unwrap();
    holder.execute_batch("ROLLBACK").unwrap();
    let_go.store(true, Ordering::SeqCst);
    let first = wait_for(&rx, &|t| {
        matches!(t, Told::Moved(_) | Told::Background { .. })
    });
    assert!(matches!(first, Told::Moved(_)), "{first:?}");
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background { report, error, .. } => {
            assert_eq!(error, None);
            assert_eq!(report.added, 6, "{report:?}");
        }
        other => panic!("{other:?}"),
    }
    indexer.stop(Duration::from_secs(20));
    drop(holder);
    crate::testing::remove_dir_retry(&dir);
}

/// A frame with no row moved, and moved on before the lock let the second
/// move in: where it was goes along to its last place, past a read of the
/// place between, and not to another file that takes a name it had.
#[test]
fn where_a_rowless_frame_was_follows_it_past_a_lock() {
    let dir = scratch("moves-rowless");
    let db = dir.join("library.sqlite");
    let mut lib = Library::open(&db).unwrap();
    lib.set_busy_timeout(Duration::from_millis(50)).unwrap();
    let [a, mid, end, other] = ["a.tif", "mid.tif", "end.tif", "other.tif"].map(|n| dir.join(n));
    let mut writes = super::writes::Writes::default();
    let mut run = |writes: &mut super::writes::Writes| {
        writes.run(&mut lib, Duration::MAX, &mut Vec::new(), &|_| {});
    };
    writes.take(Ask::Moved(vec![(a.clone(), mid.clone())]));
    run(&mut writes);
    let holder = rusqlite::Connection::open(&db).unwrap();
    holder.execute_batch("BEGIN IMMEDIATE").unwrap();
    writes.take(Ask::Moved(vec![(mid.clone(), end.clone())]));
    run(&mut writes);
    assert!(!writes.is_empty(), "kept out");
    assert_eq!(writes.came_from(&mid), std::slice::from_ref(&a));
    holder.execute_batch("ROLLBACK").unwrap();
    run(&mut writes);
    assert!(writes.is_empty() && writes.came_from(&mid).is_empty());
    assert_eq!(writes.came_from(&end), [a.clone(), mid.clone()]);
    assert!(writes.came_from(&end).is_empty(), "read");

    // Deleted, and its name another's.
    writes.take(Ask::Moved(vec![(a, other.clone())]));
    writes.take(Ask::Forget(vec![other.clone()]));
    run(&mut writes);
    assert!(writes.came_from(&other).is_empty());
    drop((lib, holder));
    crate::testing::remove_dir_retry(&dir);
}

/// What [`serve`] is asked by, for a test that runs it on its own thread.
fn asked() -> (mpsc::Sender<Ask>, mpsc::Receiver<Ask>, Waits) {
    let (asks, waiting) = mpsc::channel();
    let waits = Waits {
        wanted: Default::default(),
        files: Default::default(),
        folders: Default::default(),
        added: Default::default(),
        held: Default::default(),
        busy: Default::default(),
        lightroom: Default::default(),
        score: mpsc::channel().0,
    };
    (asks, waiting, waits)
}

/// A move asked right before the quit is in the rows, whether the thread
/// takes the two together or finds the quit first.
#[test]
fn a_move_asked_right_before_the_quit_is_written() {
    for quit_first in [false, true] {
        let dir = scratch(&format!("moves-last-{quit_first}"));
        let (from, to) = (dir.join("a.tif"), dir.join("b.tif"));
        write_frame(&from, &R6, 1);
        let db = dir.join("data").join("library.sqlite");
        Library::open(&db)
            .unwrap()
            .index_folder(&dir, &mut |_| {})
            .unwrap();
        greycard_core::testing::rename_retry(&from, &to);
        let (asks, waiting, waits) = asked();
        waits.files.store(1, Ordering::SeqCst);
        send(&asks, &waits.busy, Ask::Moved(vec![(from, to.clone())]));
        send(&asks, &waits.busy, Ask::Leave);
        if quit_first {
            waits.wanted.store(LEAVING, Ordering::SeqCst);
        }
        serve(db.clone(), waiting, &|_| {}, &waits, &Guard::default());
        let reader = Library::open_read_only(&db).unwrap();
        assert!(reader.by_path(&to).unwrap().is_some(), "{quit_first}");
        drop(reader);
        crate::testing::remove_dir_retry(&dir);
    }
}

/// A quit while the lock keeps a move out says so in the log.
#[test]
fn a_quit_with_a_move_kept_out_says_so() {
    #[derive(Clone, Default)]
    struct Lines(Arc<Mutex<Vec<u8>>>);
    impl std::io::Write for Lines {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let dir = scratch("moves-quit");
    let db = dir.join("library.sqlite");
    drop(Library::open(&db).unwrap());
    // The keys settled first, so the lock keeps out the move alone.
    Library::open(&db).unwrap().settle_develop_keys().unwrap();
    let holder = rusqlite::Connection::open(&db).unwrap();
    holder.execute_batch("BEGIN IMMEDIATE").unwrap();
    let (asks, waiting, waits) = asked();
    let busy = waits.busy.clone();
    let guard = lock_guard(Duration::from_secs(60));
    let to = dir.join("b.tif");
    send(&asks, &busy, Ask::Moved(vec![(dir.join("a.tif"), to)]));
    let quit = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(400));
        send(&asks, &busy, Ask::Leave);
    });
    let lines = Lines::default();
    let writer = lines.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .finish();
    // On this thread, whose log is the test's.
    tracing::subscriber::with_default(subscriber, || {
        serve(db, waiting, &|_| {}, &waits, &guard);
    });
    quit.join().unwrap();
    let said = String::from_utf8(lines.0.lock().unwrap().clone()).unwrap();
    assert!(
        said.contains("left with 1 move(s) or delete(s) not in the rows"),
        "{said}"
    );
    drop(holder);
    crate::testing::remove_dir_retry(&dir);
}

/// The indexer's thread: it makes the library, indexes the folders
/// asked for, and brings a row up to date after a save, saying
/// each as it goes — on a database of the test's own.
#[test]
fn the_indexer_indexes_a_folder_and_a_saved_sidecar() {
    let dir = scratch("indexer");
    let shoot = dir.join("shoot");
    std::fs::create_dir_all(&shoot).unwrap();
    let (a, b) = (shoot.join("a.tif"), shoot.join("b.tif"));
    write_frame(&a, &R6, 1);
    write_frame(&b, &R5, 2);
    let db = dir.join("data").join("library.sqlite");
    let (tx, rx) = std::sync::mpsc::channel();
    let indexer = Indexer::start(db.clone(), move |told| {
        let _ = tx.send(told);
    })
    .expect("the indexer starts");
    let wait = |want: &dyn Fn(&Told) -> bool| loop {
        let told = rx
            .recv_timeout(Duration::from_secs(20))
            .expect("the indexer answers");
        if want(&told) {
            return told;
        }
    };
    assert!(matches!(wait(&|t| matches!(t, Told::Opened(_))), Told::Opened(p) if p == db));
    indexer.folders(folders_of(&[a.clone(), b.clone()]), 7);
    match wait(&|t| matches!(t, Told::Indexed { .. })) {
        Told::Indexed {
            generation, report, ..
        } => {
            assert_eq!(generation, 7);
            assert_eq!(report.added, 2, "{report:?}");
        }
        other => panic!("{other:?}"),
    }
    let reader = Library::open_read_only(&db).unwrap();
    assert_eq!(reader.by_path(&a).unwrap().unwrap().meta.rating, 0);
    // The pass scored nothing; the scorer behind it scores both and
    // says where.
    match wait(&|t| matches!(t, Told::Scored(_))) {
        Told::Scored(folders) => assert_eq!(folders.len(), 1, "{folders:?}"),
        other => panic!("{other:?}"),
    }
    for p in [&a, &b] {
        assert!(reader.by_path(p).unwrap().unwrap().exif.focus.is_some());
    }

    // A rating saved, and the row follows once the indexer says so.
    let mut s = Sidecar::default();
    s.meta.rating = 4;
    s.save(&a).unwrap();
    indexer.file(a.clone());
    wait(&|t| matches!(t, Told::FilesIndexed(..)));
    assert_eq!(reader.by_path(&a).unwrap().unwrap().meta.rating, 4);
    indexer.stop(Duration::from_secs(20));
    drop(reader);
    crate::testing::remove_dir_retry(&dir);
}

/// A sidecar the window's own move left behind (the rejects folder took
/// the raw and refused its edit) is followed up by the next pass: told
/// the move, the indexer looks for what stayed, of a frame it had no row
/// for too, and where the library's lock kept the move out at first.
#[test]
fn a_sidecar_the_windows_move_left_behind_follows_at_the_next_pass() {
    for (had_row, locked) in [(true, false), (false, false), (true, true), (false, true)] {
        let dir = scratch("indexer-left");
        let shoot = dir.join("shoot");
        let rejects = shoot.join("rejects");
        std::fs::create_dir_all(&rejects).unwrap();
        let (a, b) = (shoot.join("a.tif"), shoot.join("b.tif"));
        if had_row {
            write_frame(&a, &R6, 1);
        }
        write_frame(&b, &R5, 2);
        let mut s = Sidecar::default();
        s.meta.rating = 4;
        let db = dir.join("library.sqlite");
        let (tx, rx) = std::sync::mpsc::channel();
        let hear = move |told| {
            let _ = tx.send(told);
        };
        let indexer = if locked {
            Indexer::start_with(db.clone(), hear, lock_guard(Duration::from_millis(300)))
        } else {
            Indexer::start(db.clone(), hear)
        }
        .expect("the indexer starts");
        let wait = |want: &dyn Fn(&Told) -> bool| loop {
            let told = rx
                .recv_timeout(Duration::from_secs(20))
                .expect("the indexer answers");
            if want(&told) {
                return told;
            }
        };
        indexer.folders(vec![shoot.clone()], 1);
        wait(&|t| matches!(t, Told::Indexed { .. }));
        write_frame(&a, &R6, 1);
        s.save(&a).unwrap();
        // The raw went and its sidecar did not.
        let to = rejects.join("a.tif");
        greycard_core::testing::rename_retry(&a, &to);
        let holder = locked.then(|| {
            wait(&|t| matches!(t, Told::Scored(_)));
            let holder = rusqlite::Connection::open(&db).unwrap();
            holder.busy_timeout(Duration::from_secs(20)).unwrap();
            holder.execute_batch("BEGIN IMMEDIATE").unwrap();
            holder
        });
        indexer.moved(vec![(a.clone(), to.clone())]);
        if let Some(holder) = holder {
            wait(&|t| matches!(t, Told::NotWritten(_)));
            holder.execute_batch("ROLLBACK").unwrap();
        }
        wait(&|t| matches!(t, Told::FilesIndexed(..)));
        let reader = Library::open_read_only(&db).unwrap();
        assert_eq!(reader.by_path(&to).unwrap().unwrap().meta.rating, 0);

        indexer.folders(vec![rejects], 2);
        match wait(&|t| matches!(t, Told::Indexed { .. })) {
            Told::Indexed { report, error, .. } => {
                assert_eq!(error, None);
                assert_eq!(report.carried, 1, "{report:?}");
            }
            other => panic!("{other:?}"),
        }
        assert!(Sidecar::find(&to).is_some() && Sidecar::find(&a).is_none());
        assert_eq!(reader.by_path(&to).unwrap().unwrap().meta.rating, 4);
        indexer.stop(Duration::from_secs(20));
        drop(reader);
        crate::testing::remove_dir_retry(&dir);
    }
}

/// The library's lock taken by another just as a moved frame with no row
/// is read at its new place: read again once it is let go, and the
/// sidecar it left still follows.
#[test]
fn a_rowless_frame_the_lock_kept_from_being_read_is_still_owed_its_sidecar() {
    let dir = scratch("indexer-unread");
    let shoot = dir.join("shoot");
    let rejects = shoot.join("rejects");
    std::fs::create_dir_all(&rejects).unwrap();
    let (a, to) = (shoot.join("a.tif"), rejects.join("a.tif"));
    let db = dir.join("library.sqlite");
    let (tx, rx) = mpsc::channel();
    let indexer = Indexer::start_with(
        db.clone(),
        move |told| {
            let _ = tx.send(told);
        },
        lock_guard(Duration::from_secs(60)),
    )
    .expect("the indexer starts");
    indexer.folders(vec![shoot.clone()], 1);
    wait_for(&rx, &|t| matches!(t, Told::Indexed { .. }));
    write_frame(&a, &R6, 1);
    let mut s = Sidecar::default();
    s.meta.rating = 4;
    s.save(&a).unwrap();
    greycard_core::testing::rename_retry(&a, &to);
    // The old place is looked at as the move goes in, and again as the
    // file is read: the lock is another's from the second.
    let holder = Arc::new(Mutex::new((0, None)));
    let held = {
        let (holder, db, old) = (holder.clone(), db.clone(), a.clone());
        greycard_library::fixture::hold_reads(
            &shoot,
            Arc::new(move |p: &Path| {
                let mut holder = holder.lock().unwrap();
                if p.file_name() != old.file_name() || p.parent() != old.parent() {
                    return;
                }
                holder.0 += 1;
                if holder.0 == 2 {
                    let other = rusqlite::Connection::open(&db).unwrap();
                    other.busy_timeout(Duration::from_secs(20)).unwrap();
                    other.execute_batch("BEGIN IMMEDIATE").unwrap();
                    holder.1 = Some(other);
                }
            }),
        )
    };
    indexer.moved(vec![(a.clone(), to.clone())]);
    wait_for(&rx, &|t| matches!(t, Told::FilesIndexed(..)));
    let other = holder.lock().unwrap().1.take().expect("the lock taken");
    let reader = Library::open_read_only(&db).unwrap();
    assert!(reader.by_path(&to).unwrap().is_none(), "kept out");
    other.execute_batch("ROLLBACK").unwrap();
    while reader.by_path(&to).unwrap().is_none() {
        wait_for(&rx, &|t| matches!(t, Told::FilesIndexed(..)));
    }
    drop(held);
    indexer.folders(vec![rejects], 2);
    match wait_for(&rx, &|t| matches!(t, Told::Indexed { .. })) {
        Told::Indexed { report, error, .. } => {
            assert_eq!((error, report.carried), (None, 1));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(reader.by_path(&to).unwrap().unwrap().meta.rating, 4);
    indexer.stop(Duration::from_secs(20));
    drop((reader, other));
    crate::testing::remove_dir_retry(&dir);
}

/// A moved frame with no row whose read fails at its new place, the
/// failure in the report and no error of the library's: read again once
/// it can be, and the sidecar it left still follows.
#[cfg(unix)]
#[test]
fn a_rowless_frame_that_would_not_read_is_still_owed_its_sidecar() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("indexer-unreadable");
    let shoot = dir.join("shoot");
    let rejects = shoot.join("rejects");
    std::fs::create_dir_all(&rejects).unwrap();
    let (a, to) = (shoot.join("a.tif"), rejects.join("a.tif"));
    let db = dir.join("library.sqlite");
    let (tx, rx) = mpsc::channel();
    let indexer = Indexer::start_with(
        db.clone(),
        move |told| {
            let _ = tx.send(told);
        },
        lock_guard(Duration::from_secs(60)),
    )
    .expect("the indexer starts");
    indexer.folders(vec![shoot.clone()], 1);
    wait_for(&rx, &|t| matches!(t, Told::Indexed { .. }));
    write_frame(&a, &R6, 1);
    let mut s = Sidecar::default();
    s.meta.rating = 4;
    s.save(&a).unwrap();
    greycard_core::testing::rename_retry(&a, &to);
    let mode = |m| std::fs::set_permissions(&to, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o000);
    // Root reads it whatever its mode.
    let root = std::fs::File::open(&to).is_ok();
    indexer.moved(vec![(a.clone(), to.clone())]);
    wait_for(&rx, &|t| matches!(t, Told::FilesIndexed(..)));
    let reader = Library::open_read_only(&db).unwrap();
    assert!(root || reader.by_path(&to).unwrap().is_none(), "not read");
    mode(0o644);
    while reader.by_path(&to).unwrap().is_none() {
        wait_for(&rx, &|t| matches!(t, Told::FilesIndexed(..)));
    }
    indexer.folders(vec![rejects], 2);
    match wait_for(&rx, &|t| matches!(t, Told::Indexed { .. })) {
        Told::Indexed { report, error, .. } => {
            assert_eq!((error, report.carried), (None, 1));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(reader.by_path(&to).unwrap().unwrap().meta.rating, 4);
    indexer.stop(Duration::from_secs(20));
    drop(reader);
    crate::testing::remove_dir_retry(&dir);
}

/// A moved frame that never reads is not read again for good: past the
/// bound the queue lets it go, where it was still remembered for when
/// the file is next asked for. One the lock keeps out has no bound.
#[test]
fn a_moved_frame_that_never_reads_is_let_go_of() {
    let (a, to) = (PathBuf::from("/share/a.tif"), PathBuf::from("/share/b.tif"));
    let mut writes = super::writes::Writes::default();
    let was = vec![a.clone()];
    writes.not_read(&to, was.clone(), Some(Duration::from_secs(3600)));
    assert!(!writes.is_empty(), "read again");
    let mut writes = super::writes::Writes::default();
    writes.not_read(&to, was.clone(), Some(Duration::ZERO));
    assert!(writes.is_empty(), "let go of");
    assert_eq!(writes.came_from(&to), was);
    writes.not_read(&to, was, None);
    assert!(!writes.is_empty(), "the lock's");
}

/// The indexer's pass over a folder of raws, and the thumbnail and
/// the local preview the pool makes of each, read each raw in
/// its turn. The test DNGs carry no
/// preview, so the thumbnail is the quick develop, read whole; it
/// decodes, and stops at the color matrix the DNGs do not carry.
#[test]
fn the_indexers_pass_and_the_thumbnails_read_raws_in_turn() {
    let dir = scratch("unmapped");
    let shoot = dir.join("shoot");
    std::fs::create_dir_all(&shoot).unwrap();
    let (a, b) = (shoot.join("a.dng"), shoot.join("b.DNG"));
    write_mosaic_dng(&a, "RGGB");
    write_mosaic_dng(&b, "RGGB");
    greycard_core::decode::watch_direct_reads_under(&shoot);
    let db = dir.join("data").join("library.sqlite");
    let (tx, rx) = std::sync::mpsc::channel();
    let indexer = Indexer::start(db.clone(), move |told| {
        let _ = tx.send(told);
    })
    .expect("the indexer starts");
    indexer.folders(folders_of(&[a.clone(), b.clone()]), 1);
    loop {
        match rx
            .recv_timeout(Duration::from_secs(20))
            .expect("the indexer answers")
        {
            Told::Indexed { report, .. } => {
                assert_eq!(report.added, 2, "{report:?}");
                break;
            }
            _ => continue,
        }
    }
    indexer.stop(Duration::from_secs(20));
    for p in [&a, &b] {
        let made = crate::worker::thumbnail(p, crate::worker::THUMB_WIDTH);
        let e = made.expect_err("no color matrix").to_string();
        assert!(e.contains("calibration"), "{e}");
        assert!(crate::cull::camera_picture(p).is_err(), "no preview in it");
    }
    assert_eq!(
        greycard_core::decode::direct_reads_under(&shoot),
        0,
        "raws read out of turn"
    );
    crate::testing::remove_dir_retry(&dir);
}

/// Two roots of two frames each under `dir`, `a` and `b`, and an
/// indexer on a library there with `guard`; what it tells, on a
/// channel.
/// The guard's wait in the tests that hang a pass. The hang is the
/// test's own, held until it lets go, so any wait sets that pass
/// aside; the wait is for the passes meant to land, which must never
/// go this long without a word. 300 ms did on a Windows runner (a
/// fresh TIFF scanned before it is read), and a pass meant to land
/// was set aside.
const SET_ASIDE_WAIT: Duration = Duration::from_secs(2);

fn two_roots(dir: &Path, guard: Guard) -> (PathBuf, PathBuf, Indexer, mpsc::Receiver<Told>) {
    let (a, b) = (dir.join("a"), dir.join("b"));
    for (root, seed) in [(&a, 1), (&b, 3)] {
        std::fs::create_dir_all(root.join("day")).unwrap();
        write_frame(&root.join("day").join("x.tif"), &R6, seed);
        write_frame(&root.join("day").join("y.tif"), &R5, seed + 1);
    }
    let (tx, rx) = mpsc::channel();
    let indexer = Indexer::start_with(
        dir.join("data").join("library.sqlite"),
        move |told| {
            let _ = tx.send(told);
        },
        guard,
    )
    .expect("the indexer starts");
    (a, b, indexer, rx)
}

fn wait_for(rx: &mpsc::Receiver<Told>, want: &dyn Fn(&Told) -> bool) -> Told {
    loop {
        let told = rx
            .recv_timeout(Duration::from_secs(20))
            .expect("the indexer answers");
        if want(&told) {
            return told;
        }
    }
}

/// A root that does not answer the look before its pass is skipped,
/// said once, its rows left as they are, and the other root's pass
/// and report come all the same.
#[test]
fn a_pass_over_a_root_that_does_not_answer_is_skipped_and_the_next_lands() {
    let dir = scratch("skipped");
    let asked = Arc::new(AtomicUsize::new(0));
    let counted = asked.clone();
    let guard = Guard {
        answers: Box::new(move |root| {
            counted.fetch_add(1, Ordering::SeqCst);
            !root.ends_with("a")
        }),
        ..Guard::default()
    };
    let (a, b, indexer, rx) = two_roots(&dir, guard);
    wait_for(&rx, &|t| matches!(t, Told::Opened(_)));
    indexer.roots(vec![a.clone(), b.clone()]);
    match wait_for(&rx, &|t| {
        matches!(t, Told::Skipped { .. } | Told::Background { .. })
    }) {
        Told::Skipped {
            path,
            root,
            launch,
            generation,
            first,
            slow,
        } => {
            assert_eq!((path, root), (a.clone(), a.clone()));
            assert!(launch && first && !slow);
            assert_eq!(generation, None);
        }
        other => panic!("the root that did not answer comes first: {other:?}"),
    }
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background {
            path,
            report,
            error,
            ..
        } => {
            assert_eq!(path, b);
            assert_eq!(error, None);
            assert_eq!(report.added, 2, "{report:?}");
        }
        other => panic!("{other:?}"),
    }
    // Asked again: skipped again, and not said again.
    indexer.asker().poll(vec![a.clone()]);
    match wait_for(&rx, &|t| matches!(t, Told::Skipped { .. })) {
        Told::Skipped { first, launch, .. } => assert!(!first && !launch),
        other => panic!("{other:?}"),
    }
    assert_eq!(asked.load(Ordering::SeqCst), 3, "one look a pass begun");
    let reader = Library::open_read_only(&dir.join("data").join("library.sqlite")).unwrap();
    assert_eq!(
        reader.count_under(&a).unwrap(),
        0,
        "nothing indexed under a"
    );
    assert_eq!(reader.count_under(&b).unwrap(), 2);
    drop(reader);
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A root that answers the look and then hangs in the middle of its
/// walk: the pass is set aside once it has said nothing for the
/// wait, said, and the other root's pass and report come while it
/// is still stuck. The stuck root is skipped without a look while
/// its pass is out; let go, that pass finishes and its report lands
/// as any other.
#[test]
fn a_root_that_hangs_mid_walk_never_stops_the_other_roots_reports() {
    let dir = scratch("hangs");
    let released = Arc::new(AtomicBool::new(false));
    let let_go = released.clone();
    let hang_under = dir.join("a");
    let asked = Arc::new(AtomicUsize::new(0));
    let counted = asked.clone();
    let guard = Guard {
        answers: Box::new(move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
            true
        }),
        wait: SET_ASIDE_WAIT,
        local_wait: SET_ASIDE_WAIT,
        look_again: LOOK_AGAIN,
        each_file: Some(Arc::new(move |file: &Path| {
            while file.starts_with(&hang_under) && !let_go.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
        })),
        ..Guard::default()
    };
    let (a, b, indexer, rx) = two_roots(&dir, guard);
    wait_for(&rx, &|t| matches!(t, Told::Opened(_)));
    let begun = Instant::now();
    indexer.roots(vec![a.clone(), b.clone()]);
    match wait_for(&rx, &|t| {
        matches!(t, Told::Skipped { .. } | Told::Background { .. })
    }) {
        Told::Skipped {
            root,
            launch,
            first,
            ..
        } => {
            assert_eq!(root, a);
            assert!(launch && first);
        }
        other => panic!("{other:?}"),
    }
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background { path, report, .. } => {
            assert_eq!(path, b);
            assert_eq!(report.added, 2, "{report:?}");
        }
        other => panic!("{other:?}"),
    }
    assert!(
        !released.load(Ordering::SeqCst),
        "b's report came while a's walk was still stuck"
    );
    assert!(begun.elapsed() < Duration::from_secs(10));
    // While its thread is out: skipped at once, with no look.
    let looks = asked.load(Ordering::SeqCst);
    indexer.asker().poll(vec![a.clone()]);
    match wait_for(&rx, &|t| matches!(t, Told::Skipped { .. })) {
        Told::Skipped { first, .. } => assert!(!first),
        other => panic!("{other:?}"),
    }
    assert_eq!(asked.load(Ordering::SeqCst), looks);
    // Let go: the pass set aside finishes, and its report lands.
    released.store(true, Ordering::SeqCst);
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background {
            path,
            launch,
            report,
            error,
            ..
        } => {
            assert_eq!(path, a);
            assert!(!launch, "counted when it was set aside");
            assert_eq!(error, None);
            assert_eq!(report.added, 2, "{report:?}");
        }
        other => panic!("{other:?}"),
    }
    // And the root is passed over again at the next tick, looked at.
    indexer.asker().poll(vec![a.clone()]);
    match wait_for(&rx, &|t| {
        matches!(t, Told::Skipped { .. } | Told::Background { .. })
    }) {
        Told::Background { path, report, .. } => {
            assert_eq!(path, a);
            assert_eq!(report.unchanged, 2, "{report:?}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(asked.load(Ordering::SeqCst), looks + 1);
    let reader = Library::open_read_only(&dir.join("data").join("library.sqlite")).unwrap();
    assert_eq!(reader.count_under(&a).unwrap(), 2);
    drop(reader);
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A pass set aside that speaks again (a first walk on a slow disk) has
/// the window told its root answers while it is still out, and no second
/// pass begins over the root meanwhile; back, its rows land (issue 329:
/// a walk that came back 88 minutes later under words saying its root
/// was not reachable read as a scan that had stopped).
#[test]
fn a_pass_set_aside_that_speaks_again_says_its_root_answers() {
    let dir = scratch("aside-speaks");
    let stage = Arc::new(AtomicUsize::new(0));
    let at = stage.clone();
    let calls = Arc::new(AtomicUsize::new(0));
    let hang_under = dir.join("a");
    let guard = Guard {
        answers: Box::new(|_| true),
        wait: SET_ASIDE_WAIT,
        local_wait: SET_ASIDE_WAIT,
        look_again: LOOK_AGAIN,
        // a's first file held until stage 1, the files after it until
        // stage 2: each beats before it is held.
        each_file: Some(Arc::new(move |file: &Path| {
            if !file.starts_with(&hang_under) {
                return;
            }
            let until = if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                1
            } else {
                2
            };
            while at.load(Ordering::SeqCst) < until {
                std::thread::sleep(Duration::from_millis(5));
            }
        })),
        ..Guard::default()
    };
    let (a, b, indexer, rx) = two_roots(&dir, guard);
    wait_for(&rx, &|t| matches!(t, Told::Opened(_)));
    indexer.roots(vec![a.clone(), b.clone()]);
    let quiet = |t: &Told| assert!(!matches!(t, Told::Answers(_)), "{t:?}");
    wait_for(&rx, &|t| {
        quiet(t);
        matches!(t, Told::Skipped { root, first: true, .. } if *root == a)
    });
    wait_for(&rx, &|t| {
        quiet(t);
        matches!(t, Told::Background { path, .. } if *path == b)
    });
    // It speaks: its root answers, though its pass is still out.
    stage.store(1, Ordering::SeqCst);
    let not_landed = |t: &Told| {
        assert!(
            !matches!(t, Told::Background { path, .. } if *path == a),
            "{t:?}"
        )
    };
    wait_for(&rx, &|t| {
        not_landed(t);
        matches!(t, Told::Answers(r) if *r == a)
    });
    // Still out: a's tick is skipped, with nothing said, and no second
    // pass begins.
    indexer.asker().poll(vec![a.clone()]);
    match wait_for(&rx, &|t| {
        not_landed(t);
        matches!(t, Told::Skipped { .. })
    }) {
        Told::Skipped {
            root, first, slow, ..
        } => {
            assert_eq!(root, a);
            assert!(!first && slow, "skipped behind a pass that reads");
        }
        other => panic!("{other:?}"),
    }
    // Back: its rows land.
    stage.store(2, Ordering::SeqCst);
    match wait_for(
        &rx,
        &|t| matches!(t, Told::Background { path, .. } if *path == a),
    ) {
        Told::Background { report, error, .. } => {
            assert_eq!(error, None);
            assert_eq!(report.added, 2, "{report:?}");
        }
        other => panic!("{other:?}"),
    }
    let reader = Library::open_read_only(&dir.join("data").join("library.sqlite")).unwrap();
    assert_eq!(reader.count_under(&a).unwrap(), 2);
    drop(reader);
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A pass set aside whose lane died with it (no report) keeps its root
/// skipped while its thread lives; once that has left, the root has one
/// walk put by, as a walk that could not read folders has, and as
/// bounded (§787).
#[test]
fn a_lane_gone_with_its_pass_set_aside_has_its_root_walked_again() {
    let root = PathBuf::from("/usb");
    let mut walks = HashMap::new();
    let mut background = VecDeque::new();
    let mut parked = Vec::new();
    let mut stalls = Stalls::default();
    let mut hung = Hung::default();
    let mut retries = Retries::default();
    let share = PathBuf::from("/nas");
    retries.local.insert(root.clone(), true);
    retries.local.insert(share.clone(), false);
    let mut put = Put {
        walks: &mut walks,
        background: &mut background,
        parked: &mut parked,
        stalls: &mut stalls,
        hung: &mut hung,
        removed: &[],
        retries: &mut retries,
        look_again: LOOK_AGAIN,
        walked_whole: &mut Vec::new(),
    };
    let said = RefCell::new(Vec::new());
    let told = |t: Told| said.borrow_mut().push(t);
    let working = AtomicBool::new(false);
    let dead_under = |root: &Path, thread: Option<std::thread::JoinHandle<()>>| {
        let (back, answers) = mpsc::channel::<Back<Passed>>();
        drop(back);
        AsideJob {
            job: Background::Poll(root.to_path_buf()),
            tree: Some(root.to_path_buf()),
            key: root.to_path_buf(),
            started: Instant::now(),
            aside: Aside::new(answers, thread),
            last_read: None,
            wait: SET_ASIDE_WAIT,
            row: false,
        }
    };
    let dead = |thread| dead_under(&root, thread);
    // A share's lane gone: not walked again, its timer stands (§787).
    put.hung.jobs.push(dead_under(&share, None));
    put.hung.hear(&told, &working);
    land_set_aside(&mut put, &told);
    assert!(put.hung.jobs.is_empty());
    assert!(put.parked.is_empty(), "a share is not walked again");
    assert!(put.retries.walks.is_empty());
    let (go, held) = mpsc::channel::<()>();
    let thread = std::thread::spawn(move || {
        let _ = held.recv();
    });
    put.hung.first(&root);
    put.hung.jobs.push(dead(Some(thread)));
    put.hung.hear(&told, &working);
    land_set_aside(&mut put, &told);
    assert_eq!(put.hung.jobs.len(), 1, "kept while its thread lives");
    assert!(put.hung.out(&root, true, &[]), "its root still skipped");
    assert!(put.parked.is_empty(), "no second walk while it lives");
    // Its thread leaves.
    drop(go);
    while !put.hung.jobs[0]
        .aside
        .thread
        .as_ref()
        .is_none_or(|t| t.is_finished())
    {
        std::thread::yield_now();
    }
    put.hung.hear(&told, &working);
    land_set_aside(&mut put, &told);
    assert!(put.hung.jobs.is_empty());
    assert_eq!(put.parked.len(), 1, "one walk put by");
    assert_eq!(put.parked[0].job, Background::Poll(root.clone()));
    let wait = put.parked[0].not_before.unwrap();
    assert!(wait.saturating_duration_since(Instant::now()) <= LOOK_AGAIN);
    assert_eq!(put.retries.walks.get(&root), Some(&1));
    assert!(
        said.borrow().is_empty(),
        "nothing said: {:?}",
        said.borrow()
    );
    // Bounded: the walks' count gives the root up as §787's does.
    for _ in 1..=WALK_TRIES {
        put.parked.clear();
        put.hung.jobs.push(dead(None));
        put.hung.hear(&told, &working);
        land_set_aside(&mut put, &told);
    }
    assert!(put.retries.given_up.contains(&root));
    assert!(put.parked.is_empty(), "given up");
}

/// A `Put` over the given parts, for the tests that land passes by hand.
macro_rules! put_over {
    ($hung:expr, $retries:expr, $walks:ident, $background:ident, $parked:ident, $stalls:ident) => {
        Put {
            walks: &mut $walks,
            background: &mut $background,
            parked: &mut $parked,
            stalls: &mut $stalls,
            hung: $hung,
            removed: &[],
            retries: $retries,
            look_again: LOOK_AGAIN,
            walked_whole: &mut Vec::new(),
        }
    };
}

/// A pass set aside that only beats (a walk racing through a dead disk's
/// errors beats at every check) takes nothing back; one that reads a file
/// does. Back with its disk dropped, its root's words are said again.
#[test]
fn beats_alone_take_nothing_back_and_a_drop_says_the_words_again() {
    let root = PathBuf::from("/usb");
    let (mut walks, mut background, mut parked, mut stalls) = (
        HashMap::new(),
        VecDeque::new(),
        Vec::new(),
        Stalls::default(),
    );
    let mut hung = Hung::default();
    let mut retries = Retries::default();
    retries.local.insert(root.clone(), true);
    let mut put = put_over!(&mut hung, &mut retries, walks, background, parked, stalls);
    let said = RefCell::new(Vec::new());
    let told = |t: Told| said.borrow_mut().push(t);
    let working = AtomicBool::new(false);
    let (back, answers) = mpsc::channel::<Back<Passed>>();
    assert!(put.hung.first(&root));
    put.hung.jobs.push(AsideJob {
        job: Background::Poll(root.clone()),
        tree: Some(root.clone()),
        key: root.clone(),
        started: Instant::now(),
        aside: Aside::new(answers, None),
        last_read: None,
        wait: SET_ASIDE_WAIT,
        row: false,
    });
    let answers_said = |said: &RefCell<Vec<Told>>| {
        said.borrow()
            .iter()
            .filter(|t| matches!(t, Told::Answers(r) if *r == root))
            .count()
    };
    for _ in 0..10 {
        back.send(Back::Word(Word::Beat)).unwrap();
    }
    put.hung.hear(&told, &working);
    land_set_aside(&mut put, &told);
    assert_eq!(answers_said(&said), 0, "beats alone");
    back.send(Back::Word(Word::Read)).unwrap();
    put.hung.hear(&told, &working);
    assert_eq!(answers_said(&said), 1, "a file read");
    assert!(!put.hung.first(&root), "skipped behind it, nothing said");
    // Back, its disk dropped under it: said again, and not answered.
    let dropped = Report {
        unreadable: vec![root.join("day")],
        disk_dropped: true,
        ..Report::default()
    };
    back.send(Back::Done((Ok(dropped), None))).unwrap();
    said.borrow_mut().clear();
    put.hung.hear(&told, &working);
    land_set_aside(&mut put, &told);
    assert!(put.hung.jobs.is_empty());
    assert_eq!(answers_said(&said), 0, "{:?}", said.borrow());
    assert!(
        said.borrow().iter().any(|t| matches!(
            t,
            Told::Skipped { root: r, first: true, .. } if *r == root
        )),
        "{:?}",
        said.borrow()
    );
}

/// A pass set aside that read a file and then went quiet for good (a
/// flaky disk) has its root's words said again after its wait; a later
/// read takes them back again, at most once a wait.
#[test]
fn a_pass_quiet_again_for_its_wait_has_its_words_said_again() {
    let root = PathBuf::from("/usb");
    let mut hung = Hung::default();
    let said = RefCell::new(Vec::new());
    let told = |t: Told| said.borrow_mut().push(t);
    let working = AtomicBool::new(false);
    let (back, answers) = mpsc::channel::<Back<Passed>>();
    assert!(hung.first(&root));
    hung.jobs.push(AsideJob {
        job: Background::Poll(root.clone()),
        tree: Some(root.clone()),
        key: root.clone(),
        started: Instant::now(),
        aside: Aside::new(answers, None),
        last_read: None,
        wait: SET_ASIDE_WAIT,
        row: false,
    });
    let count = |said: &RefCell<Vec<Told>>| {
        let said = said.borrow();
        (
            said.iter()
                .filter(|t| matches!(t, Told::Answers(r) if *r == root))
                .count(),
            said.iter()
                .filter(|t| matches!(t, Told::Skipped { root: r, first: true, .. } if *r == root))
                .count(),
        )
    };
    let t0 = Instant::now();
    // Quiet before any read: nothing to say again.
    hung.hear_at(&told, &working, t0 + SET_ASIDE_WAIT * 3);
    assert_eq!(count(&said), (0, 0));
    back.send(Back::Word(Word::Read)).unwrap();
    hung.hear_at(&told, &working, t0);
    assert_eq!(count(&said), (1, 0), "taken back");
    back.send(Back::Word(Word::Beat)).unwrap();
    hung.hear_at(&told, &working, t0 + SET_ASIDE_WAIT / 2);
    assert_eq!(count(&said), (1, 0), "within its wait");
    hung.hear_at(&told, &working, t0 + SET_ASIDE_WAIT);
    assert_eq!(count(&said), (1, 1), "quiet for its wait: said again");
    assert!(!hung.first(&root), "said, and once");
    hung.hear_at(&told, &working, t0 + SET_ASIDE_WAIT * 4);
    assert_eq!(count(&said), (1, 1), "once a wait at most");
    // It reads again: taken back again.
    back.send(Back::Word(Word::Read)).unwrap();
    hung.hear_at(&told, &working, t0 + SET_ASIDE_WAIT * 5);
    assert_eq!(count(&said), (2, 1));
}

/// A root's own pass set aside has its row back each time it reads
/// again, and has it taken off when it goes quiet again or its lane
/// ends with no report; a pass over the root that is not its own (a
/// tick) says nothing of a row.
#[test]
fn a_root_pass_set_aside_brings_its_row_back_while_it_reads() {
    let root = PathBuf::from("/share");
    let tick = PathBuf::from("/tick");
    let mut hung = Hung::default();
    let said = RefCell::new(Vec::new());
    let told = |t: Told| said.borrow_mut().push(t);
    let working = AtomicBool::new(false);
    let aside = |key: &PathBuf, row: bool| {
        let (back, answers) = mpsc::channel::<Back<Passed>>();
        let job = AsideJob {
            job: Background::Poll(key.clone()),
            tree: Some(key.clone()),
            key: key.clone(),
            started: Instant::now(),
            aside: Aside::new(answers, None),
            last_read: None,
            wait: SET_ASIDE_WAIT,
            row,
        };
        (back, job)
    };
    let (back, job) = aside(&root, true);
    hung.jobs.push(job);
    let (tick_back, job) = aside(&tick, false);
    hung.jobs.push(job);
    let rows = |said: &RefCell<Vec<Told>>| -> Vec<(PathBuf, bool)> {
        said.borrow()
            .iter()
            .filter_map(|t| match t {
                Told::AsideRow { root, reading } => Some((root.clone(), *reading)),
                _ => None,
            })
            .collect()
    };
    let t0 = Instant::now();
    back.send(Back::Word(Word::Read)).unwrap();
    tick_back.send(Back::Word(Word::Read)).unwrap();
    hung.hear_at(&told, &working, t0);
    assert_eq!(rows(&said), [(root.clone(), true)], "back, the tick's none");
    back.send(Back::Word(Word::Read)).unwrap();
    hung.hear_at(&told, &working, t0 + SET_ASIDE_WAIT / 2);
    assert_eq!(rows(&said).len(), 1, "said once while it reads");
    hung.hear_at(&told, &working, t0 + SET_ASIDE_WAIT * 2);
    assert_eq!(
        rows(&said)[1..],
        [(root.clone(), false)],
        "quiet again: off"
    );
    back.send(Back::Word(Word::Read)).unwrap();
    hung.hear_at(&told, &working, t0 + SET_ASIDE_WAIT * 3);
    assert_eq!(
        rows(&said)[2..],
        [(root.clone(), true)],
        "reads again: back"
    );
    // Its lane gone with it: no report will end the row, so it goes.
    drop(back);
    let (mut walks, mut background, mut parked, mut stalls) = (
        HashMap::new(),
        VecDeque::new(),
        Vec::new(),
        Stalls::default(),
    );
    let mut retries = Retries::default();
    let mut put = put_over!(&mut hung, &mut retries, walks, background, parked, stalls);
    put.hung.hear(&told, &working);
    land_set_aside(&mut put, &told);
    assert_eq!(rows(&said)[3..], [(root.clone(), false)], "ended: off");
}

/// The window keeps a root's index row up while its pass set aside is
/// reading (C2 on a slow share: thousands of frames read with no row):
/// dropped when the pass is set aside, back when it reads again, kept
/// through a tick skipped behind it, and ended when the pass lands; and
/// gone when the pass ends with no report.
#[test]
fn a_root_pass_set_aside_that_reads_again_has_its_row() {
    use crate::testing::{state_for, window};
    let dir = scratch("aside-row");
    let root = dir.join("share");
    std::fs::create_dir_all(&root).unwrap();
    let app = window(0);
    let (state, _worker) = state_for(&app, Vec::new());
    let root = {
        let mut st = state.borrow_mut();
        st.views.library.roots.add(&root).unwrap();
        let root = st.views.library.roots.list()[0].clone();
        crate::jobs::index_root_begun(&mut st, &app, &root);
        root
    };
    let other = dir.join("other");
    crate::jobs::index_root_begun(&mut state.borrow_mut(), &app, &other);
    let running = |name: &str| {
        let jobs = app.get_jobs();
        (0..jobs.row_count())
            .filter_map(|i| jobs.row_data(i))
            .find(|r| r.name == name)
            .map(|r| (r.waiting, r.can_dismiss))
    };
    let name = format!("Index {}", root.file_name().unwrap().to_string_lossy());
    assert_eq!(running(&name), Some((false, false)));
    let skipped = |slow: bool| Told::Skipped {
        path: root.clone(),
        root: root.clone(),
        launch: false,
        generation: None,
        first: !slow,
        slow,
    };
    told(&app, skipped(false));
    assert_eq!(running(&name), None, "set aside: its row goes");
    let reading = |reading: bool| Told::AsideRow {
        root: root.clone(),
        reading,
    };
    told(&app, reading(true));
    assert_eq!(
        running(&name),
        Some((false, false)),
        "reads again: back, running"
    );
    assert_eq!(
        running("Index other"),
        Some((false, false)),
        "beside the line: neither waits"
    );
    told(&app, skipped(true));
    assert_eq!(
        running(&name),
        Some((false, false)),
        "a tick behind it keeps it"
    );
    told(
        &app,
        Told::Background {
            path: root.clone(),
            launch: false,
            report: Report {
                added: 3,
                ..Report::default()
            },
            seconds: 60.0,
            error: None,
        },
    );
    let key = root.display().to_string();
    let ended = || {
        state
            .borrow()
            .work
            .jobs
            .running_key(crate::jobs::Kind::Index, &key)
            .is_none()
    };
    assert!(ended(), "landed: its row ends, and goes by itself");
    // Back again, then its lane ends with no report: gone.
    told(&app, reading(true));
    assert!(!ended());
    told(&app, reading(false));
    assert!(ended());
    crate::testing::remove_scratch(state, &dir);
}

/// A root's own pass skipped behind a pass set aside that reads with no
/// row of its own (a change's, a tick's): its row goes, though the root
/// is slow. Kept, nothing would end it if the share never answers, and,
/// in turn, it would hold every root added after it as waiting.
#[test]
fn a_root_pass_skipped_behind_a_rowless_pass_reading_drops_its_row() {
    use crate::testing::{state_for, window};
    let dir = scratch("aside-rowless");
    let root = dir.join("share");
    std::fs::create_dir_all(&root).unwrap();
    let app = window(0);
    let (state, _worker) = state_for(&app, Vec::new());
    let root = {
        let mut st = state.borrow_mut();
        st.views.library.roots.add(&root).unwrap();
        let root = st.views.library.roots.list()[0].clone();
        crate::jobs::index_root_begun(&mut st, &app, &root);
        root
    };
    told(
        &app,
        Told::Skipped {
            path: root.clone(),
            root: root.clone(),
            launch: false,
            generation: None,
            first: false,
            slow: true,
        },
    );
    let key = root.display().to_string();
    assert!(
        state
            .borrow()
            .work
            .jobs
            .running_key(crate::jobs::Kind::Index, &key)
            .is_none(),
        "its row goes"
    );
    let later = dir.join("later");
    crate::jobs::index_root_begun(&mut state.borrow_mut(), &app, &later);
    let row = app.get_jobs().row_data(0).expect("a row");
    assert_eq!(row.name, "Index later");
    assert!(!row.waiting, "a root added after it does not wait");
    crate::testing::remove_scratch(state, &dir);
}

/// A pass set aside that then streams a raw read whole, slower than its
/// wait, is reading: its root's words stay taken back the whole way, not
/// said again once a file.
#[test]
fn a_pass_set_aside_streaming_a_large_raw_stays_slow() {
    let dir = scratch("aside-streams");
    let stage = Arc::new(AtomicUsize::new(0));
    let at = stage.clone();
    let calls = Arc::new(AtomicUsize::new(0));
    let hang_under = dir.join("a");
    let guard = Guard {
        answers: Box::new(|_| true),
        wait: SET_ASIDE_WAIT,
        local_wait: SET_ASIDE_WAIT,
        look_again: LOOK_AGAIN,
        // a's first file held until let go, so the pass is set aside.
        each_file: Some(Arc::new(move |file: &Path| {
            if file.starts_with(&hang_under) && calls.fetch_add(1, Ordering::SeqCst) == 0 {
                while at.load(Ordering::SeqCst) < 1 {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        })),
        ..Guard::default()
    };
    let (a, b, indexer, rx) = two_roots(&dir, guard);
    // Junk under a raw's name, after x and y: read whole, twelve quarter
    // megabytes 300 ms apart, 3.6 s against the wait's 2 s.
    std::fs::write(a.join("day").join("zz.CR3"), vec![0x5a; 3 << 20]).unwrap();
    let paced = greycard_core::decode::pace_whole_reads(&a, Duration::from_millis(300));
    wait_for(&rx, &|t| matches!(t, Told::Opened(_)));
    indexer.roots(vec![a.clone(), b.clone()]);
    wait_for(
        &rx,
        &|t| matches!(t, Told::Skipped { root, first: true, .. } if *root == a),
    );
    wait_for(
        &rx,
        &|t| matches!(t, Told::Background { path, .. } if *path == b),
    );
    stage.store(1, Ordering::SeqCst);
    wait_for(&rx, &|t| matches!(t, Told::Answers(r) if *r == a));
    // Until it lands: never said again.
    match wait_for(&rx, &|t| {
        assert!(
            !matches!(t, Told::Skipped { root, first: true, .. } if *root == a),
            "said again while streaming: {t:?}"
        );
        matches!(t, Told::Background { path, .. } if *path == a)
    }) {
        Told::Background { report, .. } => assert_eq!(report.added, 3, "{report:?}"),
        other => panic!("{other:?}"),
    }
    drop(paced);
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A folder's pass below a root that failed for an error that may pass
/// (its disk gone) does not take the root's words back.
#[test]
fn a_folder_pass_failing_as_a_disk_goes_is_not_an_answer() {
    let root = PathBuf::from("/usb");
    let (mut walks, mut background, mut parked, mut stalls) = (
        HashMap::new(),
        VecDeque::new(),
        Vec::new(),
        Stalls::default(),
    );
    let mut hung = Hung::default();
    let mut retries = Retries::default();
    retries.local.insert(root.clone(), true);
    let mut put = put_over!(&mut hung, &mut retries, walks, background, parked, stalls);
    let said = RefCell::new(Vec::new());
    let told = |t: Told| said.borrow_mut().push(t);
    put.hung.first(&root);
    let day = root.join("day");
    let handed = || Handed {
        job: Background::Change(Change::Folder(day.clone())),
        tree: None,
        key: root.clone(),
        started: Instant::now(),
    };
    // A disk gone reads as EIO on Unix and ERROR_NOT_READY on Windows,
    // where 5 is ERROR_ACCESS_DENIED.
    let code = if cfg!(windows) { 21 } else { 5 };
    let gone = greycard_library::Error::Io(std::io::Error::from_raw_os_error(code));
    assert!(gone.may_pass());
    assert!(!pass_back(handed(), (Err(gone), None), &mut put, &told));
    assert!(
        !said.borrow().iter().any(|t| matches!(t, Told::Answers(_))),
        "{:?}",
        said.borrow()
    );
    assert!(pass_back(
        handed(),
        (Ok(Report::default()), None),
        &mut put,
        &told
    ));
    assert!(said.borrow().iter().any(|t| matches!(t, Told::Answers(_))));
}

/// A pass set aside whose every file fails to read (a dead disk under a
/// folder that listed) beats but reads nothing, through the pass's own
/// progress: the root's words stay.
#[test]
fn a_folder_of_failing_reads_takes_nothing_back() {
    let dir = scratch("aside-failing");
    let stage = Arc::new(AtomicUsize::new(0));
    let reached = Arc::new(AtomicBool::new(false));
    let (at, seen) = (stage.clone(), reached.clone());
    let calls = Arc::new(AtomicUsize::new(0));
    let hang_under = dir.join("a");
    let guard = Guard {
        answers: Box::new(|_| true),
        wait: SET_ASIDE_WAIT,
        local_wait: SET_ASIDE_WAIT,
        look_again: LOOK_AGAIN,
        // Each of a's files gone before it is read; the first held until
        // stage 1 so the pass is set aside, the second until stage 2.
        each_file: Some(Arc::new(move |file: &Path| {
            if !file.starts_with(&hang_under) {
                return;
            }
            let _ = std::fs::remove_file(file);
            let until = if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                1
            } else {
                seen.store(true, Ordering::SeqCst);
                2
            };
            while at.load(Ordering::SeqCst) < until {
                std::thread::sleep(Duration::from_millis(5));
            }
        })),
        ..Guard::default()
    };
    let (a, b, indexer, rx) = two_roots(&dir, guard);
    wait_for(&rx, &|t| matches!(t, Told::Opened(_)));
    indexer.roots(vec![a.clone(), b.clone()]);
    let quiet = |t: &Told| assert!(!matches!(t, Told::Answers(_)), "{t:?}");
    wait_for(&rx, &|t| {
        quiet(t);
        matches!(t, Told::Skipped { root, first: true, .. } if *root == a)
    });
    wait_for(&rx, &|t| {
        quiet(t);
        matches!(t, Told::Background { path, .. } if *path == b)
    });
    // The first file fails; the pass beats at the second.
    stage.store(1, Ordering::SeqCst);
    let until = Instant::now() + Duration::from_secs(20);
    while !reached.load(Ordering::SeqCst) {
        assert!(Instant::now() < until, "a's second file reached");
        std::thread::yield_now();
    }
    // A pass over b after it: the indexer has heard a's beat by then.
    indexer.asker().poll(vec![b.clone()]);
    wait_for(&rx, &|t| {
        quiet(t);
        matches!(t, Told::Background { path, .. } if *path == b)
    });
    stage.store(2, Ordering::SeqCst);
    wait_for(
        &rx,
        &|t| matches!(t, Told::Background { path, .. } if *path == a),
    );
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A walk whose disk dropped under it does not take its root's words
/// back; one read to its end does.
#[test]
fn a_dropped_disk_is_not_a_root_that_answers() {
    let root = PathBuf::from("/usb");
    let (mut walks, mut background, mut parked, mut stalls) = (
        HashMap::new(),
        VecDeque::new(),
        Vec::new(),
        Stalls::default(),
    );
    let mut hung = Hung::default();
    let mut retries = Retries::default();
    retries.local.insert(root.clone(), true);
    let mut put = put_over!(&mut hung, &mut retries, walks, background, parked, stalls);
    let said = RefCell::new(Vec::new());
    let told = |t: Told| said.borrow_mut().push(t);
    put.hung.first(&root);
    let handed = || Handed {
        job: Background::Poll(root.clone()),
        tree: Some(root.clone()),
        key: root.clone(),
        started: Instant::now(),
    };
    let dropped = Report {
        unreadable: vec![root.join("day")],
        disk_dropped: true,
        ..Report::default()
    };
    assert!(!pass_back(handed(), (Ok(dropped), None), &mut put, &told));
    // Folders it could not read for errors that may pass: no answer.
    let failing = Report {
        unreadable: vec![root.join("day")],
        may_pass: vec![root.join("day")],
        ..Report::default()
    };
    assert!(!pass_back(handed(), (Ok(failing), None), &mut put, &told));
    assert!(
        !said.borrow().iter().any(|t| matches!(t, Told::Answers(_))),
        "{:?}",
        said.borrow()
    );
    assert!(pass_back(
        handed(),
        (Ok(Report::default()), None),
        &mut put,
        &told
    ));
    assert!(
        said.borrow()
            .iter()
            .any(|t| matches!(t, Told::Answers(r) if *r == root))
    );
}

/// A root said not to answer has its words taken back when it answers,
/// and only its own: other words in the status line stay.
#[test]
fn a_root_that_answers_takes_back_its_words() {
    use crate::testing::{state_for, window};
    let dir = scratch("answers-said");
    let root = dir.join("usb");
    std::fs::create_dir_all(&root).unwrap();
    let app = window(0);
    let (state, _worker) = state_for(&app, Vec::new());
    let root = {
        let mut st = state.borrow_mut();
        st.views.library.roots.add(&root).unwrap();
        let root = st.views.library.roots.list()[0].clone();
        st.views.library.roots.set_name(&root, "Usb");
        root
    };
    told(
        &app,
        Told::Skipped {
            path: root.clone(),
            root: root.clone(),
            launch: false,
            generation: None,
            first: true,
            slow: false,
        },
    );
    assert!(app.get_status().starts_with("Usb is offline"));
    told(&app, Told::Answers(dir.join("other")));
    assert!(app.get_status().starts_with("Usb is offline"));
    told(&app, Told::Answers(root.clone()));
    assert_eq!(app.get_status(), "");
    app.set_status("something else".into());
    told(&app, Told::Answers(root.clone()));
    assert_eq!(app.get_status(), "something else");
    // The window's folder pass: its filter line agrees with the status.
    let window_skipped = |first: bool, slow: bool| Told::Skipped {
        path: root.clone(),
        root: root.clone(),
        launch: false,
        generation: Some(7),
        first,
        slow,
    };
    state.borrow_mut().views.index_generation = 7;
    told(&app, window_skipped(false, false));
    assert!(state.borrow().views.index_error.is_some());
    told(&app, Told::Answers(dir.join("other")));
    assert!(state.borrow().views.index_error.is_some(), "not its words");
    told(&app, Told::Answers(root.clone()));
    assert_eq!(state.borrow().views.index_error, None, "taken back");
    told(&app, window_skipped(false, true));
    assert_eq!(state.borrow().views.index_error, None, "behind a slow pass");
    crate::testing::remove_scratch(state, &dir);
}

/// The lane's beat, sent as a pass's busy handler sends it.
fn lane_beat() {
    LANE_BEAT.with(|b| {
        if let Some(beat) = &*b.borrow() {
            beat();
        }
    });
}

/// A pass set aside that beats many times, says how far it got, and
/// ends, all while the indexer waits on another root's pass: what it
/// says is heard during that wait, so its word reaches the window while
/// the other pass is still out, and its end lands right after that pass,
/// once. Not heard during the wait, its beats piled up for as long as
/// the other pass ran (hundreds of MB over a large archive), its word
/// behind them.
#[test]
fn a_pass_set_aside_is_heard_while_the_indexer_waits_on_another() {
    let dir = scratch("aside-backlog");
    let (a_go, b_go) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let (b_in, burst) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let (a_dir, b_dir) = (dir.join("a"), dir.join("b"));
    let hook = (a_go.clone(), b_go.clone(), b_in.clone(), burst.clone());
    let guard = Guard {
        answers: Box::new(|_| true),
        wait: SET_ASIDE_WAIT,
        local_wait: SET_ASIDE_WAIT,
        look_again: LOOK_AGAIN,
        each_file: Some(Arc::new(move |file: &Path| {
            let (a_go, b_go, b_in, burst) = &hook;
            if file.starts_with(&a_dir) {
                // Quiet until let go, so it is set aside; then a burst
                // of beats, once, before it walks on and ends.
                while !a_go.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                if !burst.swap(true, Ordering::SeqCst) {
                    for _ in 0..10_000 {
                        lane_beat();
                    }
                }
            } else if file.starts_with(&b_dir) {
                // Held, beating, so it is the pass in hand meanwhile.
                b_in.store(true, Ordering::SeqCst);
                while !b_go.load(Ordering::SeqCst) {
                    lane_beat();
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        })),
        ..Guard::default()
    };
    let (a, b, indexer, rx) = two_roots(&dir, guard);
    wait_for(&rx, &|t| matches!(t, Told::Opened(_)));
    indexer.roots(vec![a.clone(), b.clone()]);
    match wait_for(&rx, &|t| {
        matches!(t, Told::Skipped { .. } | Told::Background { .. })
    }) {
        Told::Skipped { root, .. } => assert_eq!(root, a),
        other => panic!("{other:?}"),
    }
    let begun = Instant::now();
    while !b_in.load(Ordering::SeqCst) {
        assert!(begun.elapsed() < Duration::from_secs(20), "b's pass begins");
        std::thread::sleep(Duration::from_millis(5));
    }
    // a beats its burst and ends while the indexer waits on b.
    a_go.store(true, Ordering::SeqCst);
    while !burst.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(5));
    }
    // a's word of how far it got (its first file written, more than
    // BACKGROUND_EVERY in) comes behind its burst, with b still held.
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut heard_while_b = false;
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(Told::BackgroundProgress { path, .. }) if path == a => {
                heard_while_b = true;
                break;
            }
            Ok(Told::Background { path, .. }) => {
                panic!("{} landed while b was held", path.display())
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    b_go.store(true, Ordering::SeqCst);
    assert!(
        heard_while_b,
        "a's word heard while the indexer waited on b"
    );
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background { path, .. } => assert_eq!(path, b),
        other => panic!("{other:?}"),
    }
    // a's end the next report after b's; a word of its own still on its
    // way (a slow runner, its walk past BACKGROUND_EVERY again) may come
    // between.
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background {
            path,
            report,
            error,
            ..
        } => {
            assert_eq!(path, a);
            assert_eq!(error, None);
            assert_eq!(report.added, 2, "{report:?}");
        }
        other => panic!("a's end right after b's: {other:?}"),
    }
    // Once: nothing more from a.
    while let Ok(told) = rx.recv_timeout(Duration::from_secs(1)) {
        assert!(
            !matches!(told, Told::Background { .. }),
            "a second report: {told:?}"
        );
    }
    let reader = Library::open_read_only(&dir.join("data").join("library.sqlite")).unwrap();
    assert_eq!(reader.count_under(&a).unwrap(), 2);
    drop(reader);
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A raw on a local disk read whole, slowly, longer than the pass's
/// wait from its first byte to its last (a 200 MB raw off a busy USB
/// disk): the read beats as it goes, so the pass is not set aside and
/// lands. The same root stopping dead in a later pass is still set
/// aside after the wait, and the other root's pass lands meanwhile.
/// The first cut beat only between files, and three roots on one
/// spinning disk were each set aside in turn (issue 251).
#[test]
fn a_slow_read_on_a_local_disk_beats_and_a_dead_one_is_set_aside() {
    let dir = scratch("slow-local");
    let dead = Arc::new(AtomicBool::new(false));
    let released = Arc::new(AtomicBool::new(false));
    let (stops, let_go) = (dead.clone(), released.clone());
    let hang_under = dir.join("a");
    let guard = Guard {
        answers: Box::new(|_| true),
        wait: SET_ASIDE_WAIT,
        local_wait: SET_ASIDE_WAIT,
        look_again: LOOK_AGAIN,
        each_file: Some(Arc::new(move |file: &Path| {
            while stops.load(Ordering::SeqCst)
                && file.starts_with(&hang_under)
                && !let_go.load(Ordering::SeqCst)
            {
                std::thread::sleep(Duration::from_millis(5));
            }
        })),
        ..Guard::default()
    };
    let (a, b, indexer, rx) = two_roots(&dir, guard);
    // Junk under a raw's name: its pieces will not read, so it is read
    // whole, twelve quarter megabytes 300 ms apart.
    let raw = a.join("day").join("IMG_0001.CR3");
    std::fs::write(&raw, vec![0x5a; 3 << 20]).unwrap();
    let paced = greycard_core::decode::pace_whole_reads(&a, Duration::from_millis(300));
    wait_for(&rx, &|t| matches!(t, Told::Opened(_)));
    let begun = Instant::now();
    indexer.roots(vec![a.clone()]);
    match wait_for(&rx, &|t| {
        matches!(t, Told::Skipped { .. } | Told::Background { .. })
    }) {
        Told::Background { path, report, .. } => {
            assert_eq!(path, a);
            assert_eq!(report.added, 3, "{report:?}");
        }
        other => panic!("set aside while reading: {other:?}"),
    }
    assert!(
        begun.elapsed() > SET_ASIDE_WAIT,
        "the read took longer than the wait"
    );
    drop(paced);

    // Dead: a's next pass says nothing at all, and is set aside; b's
    // lands while it is out.
    dead.store(true, Ordering::SeqCst);
    indexer.asker().poll(vec![a.clone(), b.clone()]);
    match wait_for(&rx, &|t| {
        matches!(t, Told::Skipped { .. } | Told::Background { .. })
    }) {
        Told::Skipped { root, first, .. } => {
            assert_eq!(root, a);
            assert!(first);
        }
        other => panic!("{other:?}"),
    }
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background { path, .. } => assert_eq!(path, b),
        other => panic!("{other:?}"),
    }
    released.store(true, Ordering::SeqCst);
    wait_for(&rx, &|t| matches!(t, Told::Background { .. }));
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A local disk quiet for longer than a share's wait, as one spinning
/// up from sleep is, does not have its pass set aside: a local root
/// waits [`LOCAL_PASS_WAIT`].
#[test]
fn a_local_root_quiet_past_a_shares_wait_is_not_set_aside() {
    let dir = scratch("quiet-local");
    let hang_under = dir.join("a");
    let once = Arc::new(AtomicBool::new(true));
    let guard = Guard {
        answers: Box::new(|_| true),
        each_file: Some(Arc::new(move |file: &Path| {
            if file.starts_with(&hang_under) && once.swap(false, Ordering::SeqCst) {
                std::thread::sleep(PASS_WAIT + Duration::from_secs(1));
            }
        })),
        ..Guard::default()
    };
    let (a, _b, indexer, rx) = two_roots(&dir, guard);
    wait_for(&rx, &|t| matches!(t, Told::Opened(_)));
    indexer.roots(vec![a.clone()]);
    match wait_for(&rx, &|t| {
        matches!(t, Told::Skipped { .. } | Told::Background { .. })
    }) {
        Told::Background { path, report, .. } => {
            assert_eq!(path, a);
            assert_eq!(report.added, 2, "{report:?}");
        }
        other => panic!("set aside: {other:?}"),
    }
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// The window hears a skipped pass: said on the status line once, a
/// launch pass skipped counts as done for a capture waiting on the
/// roots, and its own folder's pass skipped is said in the filter's
/// line, its wait over.
#[test]
fn the_window_says_a_skipped_root_once_and_counts_its_launch_pass() {
    use crate::testing::{state_for, window};
    let dir = scratch("skipped-said");
    let root = dir.join("archive");
    std::fs::create_dir_all(&root).unwrap();
    let app = window(0);
    let (state, _worker) = state_for(&app, Vec::new());
    let root = {
        let mut st = state.borrow_mut();
        st.views.library.roots.add(&root).unwrap();
        let root = st.views.library.roots.list()[0].clone();
        st.views.library.roots.set_name(&root, "Archive");
        st.views.library.launch_left = 1;
        st.views.library.awaiting = true;
        root
    };
    let skipped = |first: bool, launch: bool, generation: Option<u64>| Told::Skipped {
        path: root.clone(),
        root: root.clone(),
        launch,
        generation,
        first,
        slow: false,
    };
    told(&app, skipped(true, true, None));
    assert!(
        app.get_status().starts_with("Archive is offline"),
        "{}",
        app.get_status()
    );
    assert_eq!(state.borrow().views.library.launch_left, 0);
    assert!(!state.borrow().views.library.awaiting);
    app.set_status("something else".into());
    told(&app, skipped(false, false, None));
    assert_eq!(app.get_status(), "something else", "said once");
    {
        let mut st = state.borrow_mut();
        st.views.index_generation = 9;
        st.launch.awaiting_index = true;
        st.views.index_progress = Some((0, 3));
    }
    told(&app, skipped(false, false, Some(9)));
    let st = state.borrow();
    assert!(!st.launch.awaiting_index);
    assert_eq!(st.views.index_progress, None);
    assert!(
        st.views
            .index_error
            .as_deref()
            .is_some_and(|e| e.starts_with("Archive is offline"))
    );
    drop(st);
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// A share mounted below a local root that hangs holds its own pass
/// and not the local root's: the local root's walk leaves it out, its
/// changes are passed over, and only the share's tick is set aside.
#[test]
fn a_hung_share_below_a_local_root_holds_only_its_own_pass() {
    let dir = scratch("below-hangs");
    let hang_under = dir.join("a").join("nas");
    let held = hang_under.clone();
    let released = Arc::new(AtomicBool::new(false));
    let let_go = released.clone();
    let guard = Guard {
        answers: Box::new(|_| true),
        wait: SET_ASIDE_WAIT,
        local_wait: SET_ASIDE_WAIT,
        look_again: LOOK_AGAIN,
        each_file: Some(Arc::new(move |file: &Path| {
            while file.starts_with(&held) && !let_go.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
        })),
        ..Guard::default()
    };
    let (a, b, indexer, rx) = two_roots(&dir, guard);
    std::fs::create_dir_all(&hang_under).unwrap();
    write_frame(&hang_under.join("n.tif"), &A7, 7);
    let nas = hang_under;
    wait_for(&rx, &|t| matches!(t, Told::Opened(_)));
    // The mounts left out come in the launch's own ask.
    indexer.launch(vec![a.clone(), b.clone()], vec![nas.clone()]);
    for root in [&a, &b] {
        match wait_for(&rx, &|t| {
            matches!(t, Told::Skipped { .. } | Told::Background { .. })
        }) {
            Told::Background { path, report, .. } => {
                assert_eq!(&path, root);
                assert_eq!(report.added, 2, "the share left out: {report:?}");
            }
            other => panic!("nothing set aside: {other:?}"),
        }
    }
    // The share's tick hangs, and is set aside alone.
    indexer.asker().poll(vec![nas.clone()]);
    match wait_for(&rx, &|t| {
        matches!(t, Told::Skipped { .. } | Told::Background { .. })
    }) {
        Told::Skipped { root, .. } => assert_eq!(root, nas),
        other => panic!("{other:?}"),
    }
    // A change in the local root, and the root's own tree, still pass.
    write_frame(&a.join("day").join("w.tif"), &R6, 8);
    indexer
        .asker()
        .changes(vec![Change::Folder(a.join("day")), Change::Tree(a.clone())]);
    for want in [a.join("day"), a.clone()] {
        match wait_for(&rx, &|t| {
            matches!(t, Told::Skipped { .. } | Told::Background { .. })
        }) {
            Told::Background { path, error, .. } => {
                assert_eq!(path, want);
                assert_eq!(error, None);
            }
            other => panic!("{other:?}"),
        }
    }
    released.store(true, Ordering::SeqCst);
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background { path, report, .. } => {
            assert_eq!(path, nas);
            assert_eq!(report.added, 1, "{report:?}");
        }
        other => panic!("{other:?}"),
    }
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A pass set aside on a tree below a root (a share's tick, the share
/// not known to be left out of the root's walk) keeps a pass over the
/// root from walking into it: that pass is skipped until the share's
/// is back, and then made.
#[test]
fn a_pass_over_a_tree_with_one_set_aside_in_it_waits() {
    let dir = scratch("tree-aside");
    let nas = dir.join("a").join("nas");
    let held = nas.clone();
    let released = Arc::new(AtomicBool::new(false));
    let let_go = released.clone();
    let guard = Guard {
        answers: Box::new(|_| true),
        wait: SET_ASIDE_WAIT,
        local_wait: SET_ASIDE_WAIT,
        look_again: LOOK_AGAIN,
        each_file: Some(Arc::new(move |file: &Path| {
            while file.starts_with(&held) && !let_go.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
        })),
        ..Guard::default()
    };
    let (a, _b, indexer, rx) = two_roots(&dir, guard);
    std::fs::create_dir_all(&nas).unwrap();
    write_frame(&nas.join("n.tif"), &A7, 7);
    wait_for(&rx, &|t| matches!(t, Told::Opened(_)));
    indexer.asker().poll(vec![nas.clone()]);
    match wait_for(&rx, &|t| {
        matches!(t, Told::Skipped { .. } | Told::Background { .. })
    }) {
        Told::Skipped { root, .. } => assert_eq!(root, nas),
        other => panic!("{other:?}"),
    }
    indexer.roots(vec![a.clone()]);
    match wait_for(&rx, &|t| {
        matches!(t, Told::Skipped { .. } | Told::Background { .. })
    }) {
        Told::Skipped { path, .. } => assert_eq!(path, a, "not walked into the share"),
        other => panic!("{other:?}"),
    }
    released.store(true, Ordering::SeqCst);
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background { path, .. } => assert_eq!(path, nas),
        other => panic!("{other:?}"),
    }
    indexer.roots(vec![a.clone()]);
    match wait_for(&rx, &|t| {
        matches!(t, Told::Skipped { .. } | Told::Background { .. })
    }) {
        Told::Background { path, report, .. } => {
            assert_eq!(path, a);
            assert_eq!(report.added, 2, "{report:?}");
        }
        other => panic!("{other:?}"),
    }
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A launch pass set aside is counted once: the word that it was set
/// aside says launch, and when it lands it does not, so three roots,
/// the first set aside, are three launch passes done and no more.
#[test]
fn a_launch_pass_set_aside_is_counted_once() {
    let dir = scratch("launch-once");
    let released = Arc::new(AtomicBool::new(false));
    let let_go = released.clone();
    let hang_under = dir.join("a");
    let guard = Guard {
        answers: Box::new(|_| true),
        wait: SET_ASIDE_WAIT,
        local_wait: SET_ASIDE_WAIT,
        look_again: LOOK_AGAIN,
        each_file: Some(Arc::new(move |file: &Path| {
            while file.starts_with(&hang_under) && !let_go.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
        })),
        ..Guard::default()
    };
    let (a, b, indexer, rx) = two_roots(&dir, guard);
    let c = dir.join("c");
    std::fs::create_dir_all(&c).unwrap();
    write_frame(&c.join("z.tif"), &R6, 9);
    wait_for(&rx, &|t| matches!(t, Told::Opened(_)));
    indexer.roots(vec![a.clone(), b.clone(), c.clone()]);
    let mut launches = Vec::new();
    let mut a_landed = None;
    while a_landed.is_none() {
        match wait_for(&rx, &|t| {
            matches!(t, Told::Skipped { .. } | Told::Background { .. })
        }) {
            Told::Skipped { path, launch, .. } => {
                if launch {
                    launches.push(path.clone());
                }
            }
            Told::Background { path, launch, .. } => {
                if launch {
                    launches.push(path.clone());
                }
                if path == a {
                    a_landed = Some(launch);
                } else if path == c {
                    // Every other root done: let a go.
                    released.store(true, Ordering::SeqCst);
                }
            }
            _ => {}
        }
    }
    assert_eq!(a_landed, Some(false), "a's pass lands as no launch pass");
    assert_eq!(launches, vec![a.clone(), b, c], "each root counted once");
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// The window's own folder pass, stuck the same way, is said to the
/// window with its generation, and the indexer goes on with the
/// passes in the background.
#[test]
fn a_folder_pass_that_hangs_is_said_and_the_indexer_goes_on() {
    let dir = scratch("folder-hangs");
    let released = Arc::new(AtomicBool::new(false));
    let let_go = released.clone();
    let hang_under = dir.join("a");
    let guard = Guard {
        answers: Box::new(|_| true),
        wait: SET_ASIDE_WAIT,
        local_wait: SET_ASIDE_WAIT,
        look_again: LOOK_AGAIN,
        each_file: Some(Arc::new(move |file: &Path| {
            while file.starts_with(&hang_under) && !let_go.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
        })),
        ..Guard::default()
    };
    let (a, b, indexer, rx) = two_roots(&dir, guard);
    wait_for(&rx, &|t| matches!(t, Told::Opened(_)));
    indexer.folders(vec![a.join("day")], 3);
    match wait_for(&rx, &|t| {
        matches!(t, Told::Skipped { .. } | Told::Indexed { .. })
    }) {
        Told::Skipped {
            path,
            generation,
            first,
            launch,
            ..
        } => {
            assert_eq!(path, a.join("day"));
            assert_eq!(generation, Some(3));
            assert!(first && !launch);
        }
        other => panic!("{other:?}"),
    }
    indexer.roots(vec![b.clone()]);
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background { path, report, .. } => {
            assert_eq!(path, b);
            assert_eq!(report.added, 2, "{report:?}");
        }
        other => panic!("{other:?}"),
    }
    assert!(!released.load(Ordering::SeqCst));
    // Let go: the folder's pass set aside finishes, and says so with
    // its own generation.
    released.store(true, Ordering::SeqCst);
    match wait_for(&rx, &|t| matches!(t, Told::Indexed { .. })) {
        Told::Indexed {
            generation,
            report,
            error,
            ..
        } => {
            assert_eq!(generation, 3);
            assert_eq!(error, None);
            assert_eq!(report.added, 2, "{report:?}");
        }
        other => panic!("{other:?}"),
    }
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

#[test]
fn a_facet_row_keeps_its_chips_on_and_caps_the_rest() {
    let n = CHIPS_A_FACET + 8;
    let counts: Vec<FacetCount> = (0..n)
        .map(|i| FacetCount {
            value: (100 * (i + 1)).to_string(),
            label: (100 * (i + 1)).to_string(),
            count: if i == 3 { 1 } else { n - i },
        })
        .collect();
    let on = vec!["400".to_string(), "99999".to_string()];
    let chips = chips_of(Facet::Iso, &counts, &on, &[], &|v| v.to_string());
    // The most counted, the one on kept past the cut, and a value
    // on that no frame holds any more, so it can be let go.
    assert_eq!(chips.len(), CHIPS_A_FACET + 2);
    assert!(chips.iter().any(|c| c.key == "400" && c.on));
    assert!(
        chips
            .iter()
            .any(|c| c.key == "99999" && c.on && c.count == 0)
    );
    // In the facet's own order, not the count's.
    let keys: Vec<i32> = chips
        .iter()
        .filter(|c| c.count > 0)
        .map(|c| c.key.parse().unwrap())
        .collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted);
    assert_eq!(
        chips_of(Facet::Focal, &counts[..1], &[], &[], &|v| v.to_string())[0].text,
        "100 mm"
    );
    // A chip held out is kept past the cut as one on is, and says
    // which it is.
    let chips = chips_of(Facet::Iso, &counts, &[], &["2000".into()], &|v| {
        v.to_string()
    });
    assert_eq!(chips.len(), CHIPS_A_FACET + 1);
    assert!(chips.iter().any(|c| c.key == "2000" && c.out && !c.on));
}

/// Ties at the cut do not push out the values held more often:
/// a day's many one-frame focal lengths, first in the facet's
/// order, leave the 2000 mm held three times on the row.
#[test]
fn a_facet_row_keeps_the_most_held_when_the_cut_is_a_tie() {
    let mut counts: Vec<FacetCount> = (1..=CHIPS_A_FACET + 4)
        .map(|mm| FacetCount {
            value: mm.to_string(),
            label: mm.to_string(),
            count: 1,
        })
        .collect();
    for (mm, n) in [(1200, 2), (2000, 3), (4000, 6)] {
        counts.push(FacetCount {
            value: mm.to_string(),
            label: mm.to_string(),
            count: n,
        });
    }
    let chips = chips_of(Facet::Focal, &counts, &[], &[], &|v| v.to_string());
    assert_eq!(chips.len(), CHIPS_A_FACET);
    for held in ["1200", "2000", "4000"] {
        assert!(chips.iter().any(|c| c.key == held), "{held} mm kept");
    }
    // The rest of the room goes to the ties, in the facet's order.
    let ones: Vec<&str> = chips
        .iter()
        .filter(|c| c.count == 1)
        .map(|c| c.key.as_str())
        .collect();
    let first: Vec<String> = (1..=CHIPS_A_FACET - 3).map(|mm| mm.to_string()).collect();
    assert_eq!(ones, first);
    // A keyword on that no frame holds is named as written.
    let chips = chips_of(Facet::Keyword, &[], &["harbor".into()], &[], &|_| {
        "Harbor".into()
    });
    assert_eq!(chips[0].text, "Harbor");
}

/// The open folder's pass dropped before its end (the list now the
/// index's rows) takes its row off the jobs list rather than leave it
/// turning; a new folder's pass is a row of its own, by its name.
#[test]
fn a_dropped_folder_pass_leaves_the_jobs_list() {
    let dir = crate::testing::scratch_dir("dropped-folder-pass");
    let app = crate::testing::window(0);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    let indexer = Indexer::start(dir.join("library.sqlite"), |_| {}).expect("the indexer starts");
    let mut st = state.borrow_mut();
    st.views.index = Some(indexer);
    st.views.index_of = "Shoot".into();
    crate::jobs::index_folder_progress(&mut st, &app, 2, 10);
    assert_eq!(app.get_jobs().row_count(), 1);
    assert_eq!(
        app.get_jobs().row_data(0).expect("a row").name,
        "Index Shoot"
    );
    drop_folder_pass(&mut st);
    assert_eq!(app.get_jobs().row_count(), 0, "no row left turning");
    assert!(!app.get_jobs_any());
    // Stopped, not dropped: the focus scorer holds a way to the
    // indexer's thread, so a dropped indexer's thread waits on for
    // asks with the library open.
    let indexer = st.views.index.take().expect("the indexer");
    drop(st);
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_scratch(state, &dir);
}

/// The timer's tick goes behind the launch pass, and is skipped for
/// a root whose whole pass is still waiting or stopped partway:
/// the launch's, or the last tick's.
#[test]
fn a_tick_waits_behind_the_launch_and_is_never_doubled() {
    let (share, local) = (PathBuf::from("/mnt/nas"), PathBuf::from("/home/p"));
    let mut q: VecDeque<Background> = VecDeque::new();
    queue(&mut q, Background::Root(share.clone()));
    queue(&mut q, Background::Root(local.clone()));
    // During the share's launch walk (in the queue, stopped or not
    // yet taken up): skipped.
    assert!(!queue_poll(&mut q, share.clone()));
    assert_eq!(q.len(), 2);
    // The launch walk done: a tick is queued, behind the local
    // root's launch pass.
    q.pop_front();
    assert!(queue_poll(&mut q, share.clone()));
    assert_eq!(
        Vec::from(q.clone()),
        vec![
            Background::Root(local.clone()),
            Background::Poll(share.clone())
        ]
    );
    // The next tick while that one is outstanding: skipped.
    assert!(!queue_poll(&mut q, share.clone()));
    assert_eq!(q.len(), 2);
    // A folder pass under the share is not a pass over the whole.
    q.clear();
    queue(
        &mut q,
        Background::Change(Change::Folder(share.join("day"))),
    );
    assert!(queue_poll(&mut q, share.clone()));
    assert_eq!(q.len(), 2);
    // A watcher's change still goes ahead of the tick.
    queue(&mut q, Background::Change(Change::Folder(local.join("x"))));
    assert_eq!(q.back(), Some(&Background::Poll(share)));
    // A share mounted below a local root: its tick is skipped while
    // the local root's launch pass, which walks it, is queued.
    q.clear();
    let below = local.join("NAS");
    queue(&mut q, Background::Root(local.clone()));
    assert!(!queue_poll(&mut q, below.clone()));
    q.clear();
    assert!(queue_poll(&mut q, below.clone()));
    assert_eq!(Vec::from(q), vec![Background::Poll(below)]);
}

/// The folders a test takes for a share: the lane reads under them as a
/// network mount's reads, each under [`NETWORK_LIMIT`].
static NETWORK: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// The clocks the tests set, by the folder their library is in: what
/// [`leave_stuck`] goes by for a library there ([`clock_for`]).
static CLOCKS: Mutex<Vec<(PathBuf, Instant)>> = Mutex::new(Vec::new());

/// The clock of the library at `path`, if its test set one.
pub(super) fn clock_of(path: &Path) -> Option<Instant> {
    CLOCKS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|(dir, _)| path.starts_with(dir))
        .map(|(_, at)| *at)
}

/// Set the clock of the libraries under `dir` to `at`.
fn set_clock(dir: &Path, at: Instant) {
    let mut clocks = CLOCKS.lock().unwrap_or_else(|e| e.into_inner());
    clocks.retain(|(d, _)| d != dir);
    clocks.push((dir.to_path_buf(), at));
}

/// The lanes' threads [`leave_stuck`] left behind, for a test to join.
pub(super) static LEFT_THREADS: Mutex<Vec<std::thread::JoinHandle<()>>> = Mutex::new(Vec::new());

/// Every lane's thread left behind joined: each pass that woke has ended.
fn join_left() {
    let threads: Vec<_> = LEFT_THREADS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .drain(..)
        .collect();
    for thread in threads {
        let _ = thread.join();
    }
}

/// Sets its flag when dropped: a stub held on it lets go when its test
/// ends, passed or failed.
struct LetGo(Arc<AtomicBool>);

impl Drop for LetGo {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// The limit a test's share reads under: past the set-aside wait, as the
/// editor's 20 s is past its 3 s, so a read asleep sets the pass aside
/// first and stops it after.
pub(super) const NETWORK_LIMIT: Duration = Duration::from_secs(4);

pub(super) fn on_network(path: &Path) -> bool {
    NETWORK
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|d| path.starts_with(d))
}

/// A root on a share for a test: `days` dated folders of three frames
/// each, read by the lane as a network mount until it is dropped.
struct Share {
    root: PathBuf,
}

impl Drop for Share {
    fn drop(&mut self) {
        NETWORK
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|d| *d != self.root);
    }
}

fn share(dir: &Path, days: u16) -> Share {
    let root = dir.join("nas");
    for d in 0..days {
        let day = root.join(format!("2024-05-{:02}", d + 1));
        std::fs::create_dir_all(&day).unwrap();
        for i in 0..3u16 {
            write_frame(&day.join(format!("f{i}.tif")), &R5, d * 10 + i);
        }
    }
    NETWORK.lock().unwrap().push(root.clone());
    Share { root }
}

/// The share's day `d` (from 0), and its frame `i` in it.
fn day_of(root: &Path, d: u16) -> PathBuf {
    root.join(format!("2024-05-{:02}", d + 1))
}

/// Reads of `file` held while the flag returned is set.
fn asleep_at(
    root: &Path,
    file: PathBuf,
) -> (Arc<AtomicBool>, greycard_library::fixture::HeldReads) {
    let asleep = Arc::new(AtomicBool::new(true));
    let a = asleep.clone();
    let held = greycard_library::fixture::hold_reads(
        root,
        Arc::new(move |p: &Path| {
            while a.load(Ordering::SeqCst) && p == file {
                std::thread::sleep(Duration::from_millis(5));
            }
        }),
    );
    (asleep, held)
}

fn indexer_in(dir: &Path, guard: Guard) -> (Indexer, mpsc::Receiver<Told>) {
    let (tx, rx) = mpsc::channel();
    let indexer = Indexer::start_with(
        dir.join("data").join("library.sqlite"),
        move |told| {
            let _ = tx.send(told);
        },
        guard,
    )
    .expect("the indexer starts");
    wait_for(&rx, &|t| matches!(t, Told::Opened(_)));
    (indexer, rx)
}

fn indexed_under(dir: &Path, root: &Path) -> usize {
    let reader = Library::open_read_only(&dir.join("data").join("library.sqlite")).unwrap();
    reader.count_under(root).unwrap()
}

/// Until a read under `root` has been given up on, every word told
/// meanwhile checked by `meanwhile`.
fn until_reads_out(rx: &mpsc::Receiver<Told>, root: &Path, meanwhile: &mut dyn FnMut(Told)) {
    let until = Instant::now() + Duration::from_secs(30);
    while !greycard_library::reads_out(root) {
        assert!(
            Instant::now() < until,
            "a read under {} given up on",
            root.display()
        );
        if let Ok(t) = rx.recv_timeout(Duration::from_millis(20)) {
            meanwhile(t);
        }
    }
}

fn network_guard(answers: Box<dyn Fn(&Path) -> bool + Send>) -> Guard {
    Guard {
        answers,
        wait: SET_ASIDE_WAIT,
        // Past every wait for a word here: a share's pass that took a
        // local disk's wait would time these tests out.
        local_wait: Duration::from_secs(60),
        look_again: LOOK_AGAIN,
        each_file: None,
        ..Guard::default()
    }
}

/// A share's pass that goes quiet is set aside after the share's short
/// wait, not a local disk's long one.
#[test]
fn a_quiet_share_takes_the_shares_wait() {
    let dir = scratch("quiet-share");
    let nas = share(&dir, 1);
    let released = Arc::new(AtomicBool::new(false));
    let let_go = released.clone();
    let under = nas.root.clone();
    let guard = Guard {
        each_file: Some(Arc::new(move |file: &Path| {
            while file.starts_with(&under) && !let_go.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
        })),
        ..network_guard(Box::new(|_| true))
    };
    let (indexer, rx) = indexer_in(&dir, guard);
    let begun = Instant::now();
    indexer.roots(vec![nas.root.clone()]);
    match wait_for(&rx, &|t| {
        matches!(t, Told::Skipped { .. } | Told::Background { .. })
    }) {
        Told::Skipped { root, .. } => assert_eq!(root, nas.root),
        other => panic!("{other:?}"),
    }
    assert!(
        begun.elapsed() < Duration::from_secs(30),
        "{:?}",
        begun.elapsed()
    );
    released.store(true, Ordering::SeqCst);
    wait_for(&rx, &|t| matches!(t, Told::Background { .. }));
    indexer.stop(Duration::from_secs(20));
    drop(nas);
    crate::testing::remove_dir_retry(&dir);
}

/// A background folder pass stopped for a save says the rows its batches
/// wrote before the stop: taken up again it starts over and finds them
/// unchanged, so its final report would leave the roots' counts and the
/// tree as they were.
#[test]
fn a_pass_stopped_for_a_save_says_the_rows_it_placed() {
    let dir = scratch("stopped-placed");
    let folder = dir.join("shoot");
    std::fs::create_dir_all(&folder).unwrap();
    for i in 0..12u16 {
        write_frame(&folder.join(format!("f{i:02}.tif")), &R5, i);
    }
    let (reached, at) = mpsc::channel();
    let reached = Mutex::new(Some(reached));
    let asked = Arc::new(AtomicBool::new(false));
    let saved = asked.clone();
    let hold = folder.join("f04.tif");
    let guard = Guard {
        answers: Box::new(|_| true),
        each_file: Some(Arc::new(move |file: &Path| {
            if file != hold {
                return;
            }
            if let Some(tx) = reached.lock().unwrap().take() {
                let _ = tx.send(());
                while !saved.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                // Past the batch's second, so the batch is written here
                // and the save is heard between it and the next.
                std::thread::sleep(Duration::from_millis(1200));
            }
        })),
        ..Guard::default()
    };
    let (indexer, rx) = indexer_in(&dir, guard);
    indexer
        .asker()
        .changes(vec![Change::Folder(folder.clone())]);
    at.recv_timeout(Duration::from_secs(20))
        .expect("the pass reaches f04");
    indexer.file(folder.join("f00.tif"));
    asked.store(true, Ordering::SeqCst);
    // Said before the save's row: the rows written before the stop, each
    // once. Words after it are the pass taken up again, whose rows its
    // final report names.
    let mut placed = 0;
    let mut saved = false;
    let added = loop {
        match rx
            .recv_timeout(Duration::from_secs(20))
            .expect("the pass lands")
        {
            Told::BackgroundProgress { placed: p, .. } if !saved => placed += p,
            Told::FilesIndexed(..) => saved = true,
            Told::Background { report, error, .. } => {
                assert_eq!(error, None);
                break report.added;
            }
            _ => {}
        }
    };
    assert!(saved);
    assert!(added < 12, "the pass stopped and was taken up: {added}");
    assert_eq!(
        placed + added,
        12,
        "every row said once: {placed} + {added}"
    );
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A root on a share, a dozen dated folders under it, one file asleep
/// past the read limit once, as a NAS whose disks spin up is. The pass is
/// set aside and then stopped where it was; with no ask from anybody, it
/// is taken up there once the read comes back, and every frame is indexed,
/// each counted once. The first cut took every folder after the stall for
/// one it could not read, landed a report of the part it had done, and
/// read the rest at no time short of the next launch where no timer
/// passes over shares (issue 231). The root is said not to answer once,
/// though the pass is set aside and stopped more than once on the way.
#[test]
fn a_share_asleep_once_mid_walk_is_indexed_whole_when_it_answers() {
    let dir = scratch("asleep-once");
    let nas = share(&dir, 12);
    let root = nas.root.clone();
    let (asleep, _held) = asleep_at(&root, day_of(&root, 4).join("f1.tif"));
    let (indexer, rx) = indexer_in(&dir, network_guard(Box::new(|_| true)));
    indexer.roots(vec![root.clone()]);
    let mut said_first = 0;
    let mut heard = |t: Told| match t {
        Told::Skipped { first, .. } => said_first += usize::from(first),
        Told::Background { .. } => panic!("landed asleep: {t:?}"),
        _ => {}
    };
    until_reads_out(&rx, &root, &mut heard);
    // Stopped where it was: nothing lands while the read is out.
    let quiet_until = Instant::now() + Duration::from_millis(500);
    while Instant::now() < quiet_until {
        if let Ok(t) = rx.recv_timeout(Duration::from_millis(20)) {
            heard(t);
        }
    }
    let partway = indexed_under(&dir, &root);
    assert!(partway < 36, "{partway} indexed while asleep");
    // Awake: nothing asked, and the rest comes.
    asleep.store(false, Ordering::SeqCst);
    let landed = loop {
        match rx
            .recv_timeout(Duration::from_secs(30))
            .expect("the pass lands")
        {
            Told::Background {
                path,
                launch,
                report,
                error,
                ..
            } => break (path, launch, report, error),
            t => heard(t),
        }
    };
    let (path, launch, report, error) = landed;
    assert_eq!(path, root);
    assert!(!launch, "counted when it was set aside");
    assert_eq!(error, None);
    assert_eq!(report.added, 36, "each frame once: {report:?}");
    assert!(report.errors.is_empty(), "{report:?}");
    assert!(report.unreadable.is_empty(), "{report:?}");
    assert_eq!(report.missing, 0, "{report:?}");
    assert_eq!(said_first, 1, "said once");
    assert_eq!(indexed_under(&dir, &root), 36);
    indexer.stop(Duration::from_secs(20));
    drop(nas);
    crate::testing::remove_dir_retry(&dir);
}

/// The share asleep at launch, its look answered from a cache, and the
/// root's own read past the limit: the launch pass is put by, not
/// dropped, and walks the root once the share answers. The first cut made
/// the walk an error, and the root went unindexed until the next launch.
#[test]
fn a_share_asleep_at_its_first_read_is_walked_when_it_answers() {
    let dir = scratch("asleep-first");
    let nas = share(&dir, 3);
    let root = nas.root.clone();
    let (asleep, _held) = asleep_at(&root, root.clone());
    let (indexer, rx) = indexer_in(&dir, network_guard(Box::new(|_| true)));
    indexer.roots(vec![root.clone()]);
    until_reads_out(&rx, &root, &mut |t| {
        assert!(
            !matches!(t, Told::Background { .. }),
            "landed asleep: {t:?}"
        );
    });
    asleep.store(false, Ordering::SeqCst);
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background { report, error, .. } => {
            assert_eq!(error, None);
            assert_eq!(report.added, 9, "{report:?}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(indexed_under(&dir, &root), 9);
    indexer.stop(Duration::from_secs(20));
    drop(nas);
    crate::testing::remove_dir_retry(&dir);
}

/// A watcher's change in a root whose pass is set aside is put by, not
/// dropped, and passed over once that pass is back.
#[test]
fn a_change_behind_a_pass_set_aside_is_passed_over_after_it() {
    let dir = scratch("behind-aside");
    let released = Arc::new(AtomicBool::new(false));
    let let_go = released.clone();
    let hang_under = dir.join("a").join("day").join("y.tif");
    let guard = Guard {
        answers: Box::new(|_| true),
        wait: SET_ASIDE_WAIT,
        local_wait: SET_ASIDE_WAIT,
        look_again: LOOK_AGAIN,
        each_file: Some(Arc::new(move |file: &Path| {
            while file == hang_under && !let_go.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
        })),
        ..Guard::default()
    };
    let (a, _b, indexer, rx) = two_roots(&dir, guard);
    wait_for(&rx, &|t| matches!(t, Told::Opened(_)));
    indexer.roots(vec![a.clone()]);
    wait_for(&rx, &|t| matches!(t, Told::Skipped { .. }));
    let day = a.join("day");
    write_frame(&day.join("z.tif"), &A7, 7);
    indexer.asker().changes(vec![Change::Folder(day.clone())]);
    match wait_for(&rx, &|t| matches!(t, Told::Skipped { .. })) {
        Told::Skipped { path, first, .. } => assert!(path == day && !first),
        other => panic!("{other:?}"),
    }
    released.store(true, Ordering::SeqCst);
    let mut landed = Vec::new();
    while landed.len() < 2 {
        if let Told::Background { path, .. } =
            wait_for(&rx, &|t| matches!(t, Told::Background { .. }))
        {
            landed.push(path);
        }
    }
    assert_eq!(landed, vec![a.clone(), day], "the change after the pass");
    assert_eq!(indexed_under(&dir, &a), 3);
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A share that did not answer its look is looked at again after a while,
/// and passed over once it answers; a local root that did not is looked
/// at again too, and walked (issue 329).
#[test]
fn a_share_that_did_not_answer_its_look_is_looked_at_again() {
    let dir = scratch("look-again");
    let nas = share(&dir, 1);
    let root = nas.root.clone();
    let local = dir.join("usb");
    std::fs::create_dir_all(&local).unwrap();
    let looks = Arc::new(Mutex::new(Vec::<PathBuf>::new()));
    let seen = looks.clone();
    let guard = Guard {
        answers: Box::new(move |r| {
            let mut seen = seen.lock().unwrap();
            seen.push(r.to_path_buf());
            // Each answers its second look.
            seen.iter().filter(|s| *s == r).count() > 1
        }),
        wait: SET_ASIDE_WAIT,
        local_wait: SET_ASIDE_WAIT,
        look_again: Duration::from_millis(300),
        each_file: None,
        ..Guard::default()
    };
    let (indexer, rx) = indexer_in(&dir, guard);
    indexer.roots(vec![root.clone(), local.clone()]);
    let mut landed = Vec::new();
    for _ in 0..2 {
        match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
            Told::Background {
                path,
                report,
                error,
                ..
            } => {
                assert_eq!(error, None);
                landed.push((path, report.added));
            }
            other => panic!("{other:?}"),
        }
    }
    landed.sort();
    let mut want = vec![(root.clone(), 3), (local.clone(), 0)];
    want.sort();
    assert_eq!(landed, want);
    let looks = looks.lock().unwrap().clone();
    assert_eq!(looks.iter().filter(|r| **r == root).count(), 2, "{looks:?}");
    assert_eq!(
        looks.iter().filter(|r| **r == local).count(),
        2,
        "{looks:?}"
    );
    indexer.stop(Duration::from_secs(20));
    drop(nas);
    crate::testing::remove_dir_retry(&dir);
}

/// The window's own folder pass stopped by a read that went unanswered
/// says what it wrote, and is taken up when the share answers while the
/// window is still there.
#[test]
fn the_windows_folder_pass_on_a_share_asleep_is_taken_up_when_it_answers() {
    let dir = scratch("window-asleep");
    let nas = share(&dir, 1);
    let root = nas.root.clone();
    let day = day_of(&root, 0);
    let (asleep, _held) = asleep_at(&root, day.join("f1.tif"));
    let (indexer, rx) = indexer_in(&dir, network_guard(Box::new(|_| true)));
    indexer.folders(vec![day.clone()], 4);
    let mut said = false;
    until_reads_out(&rx, &root, &mut |t| {
        said |= matches!(
            t,
            Told::Skipped {
                generation: Some(4),
                ..
            }
        );
    });
    assert!(indexed_under(&dir, &day) < 3);
    asleep.store(false, Ordering::SeqCst);
    let until = Instant::now() + Duration::from_secs(30);
    while indexed_under(&dir, &day) < 3 {
        assert!(Instant::now() < until, "taken up");
        if let Ok(t) = rx.recv_timeout(Duration::from_millis(50)) {
            said |= matches!(
                t,
                Told::Skipped {
                    generation: Some(4),
                    ..
                }
            );
        }
    }
    assert!(said, "the stop was said in the filter's line");
    indexer.stop(Duration::from_secs(20));
    drop(nas);
    crate::testing::remove_dir_retry(&dir);
}

/// A root taken out of the library while its pass is set aside on its
/// lane: the pass that comes back is dropped, not put by or taken up over
/// the root gone, and the root added again is looked at and walked anew.
#[test]
fn a_root_taken_out_drops_its_pass_out_and_its_walk() {
    let dir = scratch("taken-out");
    let nas = share(&dir, 4);
    let root = nas.root.clone();
    let (asleep, _held) = asleep_at(&root, day_of(&root, 2).join("f1.tif"));
    let looks = Arc::new(AtomicUsize::new(0));
    let counted = looks.clone();
    let (indexer, rx) = indexer_in(
        &dir,
        network_guard(Box::new(move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
            true
        })),
    );
    indexer.roots(vec![root.clone()]);
    // Set aside: out on its lane, as the root goes.
    wait_for(&rx, &|t| matches!(t, Told::Skipped { .. }));
    indexer.forget_pending_under(root.clone());
    until_reads_out(&rx, &root, &mut |_| {});
    asleep.store(false, Ordering::SeqCst);
    let until = Instant::now() + Duration::from_secs(30);
    while greycard_library::reads_out(&root) {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(20));
    }
    let quiet_until = Instant::now() + Duration::from_millis(1000);
    while Instant::now() < quiet_until {
        if let Ok(t) = rx.recv_timeout(Duration::from_millis(20)) {
            assert!(!matches!(t, Told::Background { .. }), "taken up: {t:?}");
        }
    }
    let partway = indexed_under(&dir, &root);
    assert!(partway < 12, "{partway}");
    let before = looks.load(Ordering::SeqCst);
    indexer.roots(vec![root.clone()]);
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background { report, .. } => {
            assert_eq!(report.seen(), 12, "walked anew: {report:?}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(looks.load(Ordering::SeqCst), before + 1, "looked at");
    assert_eq!(indexed_under(&dir, &root), 12);
    indexer.stop(Duration::from_secs(20));
    drop(nas);
    crate::testing::remove_dir_retry(&dir);
}

/// A root taken out, then a root above it added: a change under the one
/// taken out is passed over, the root above covering it now.
#[test]
fn a_root_added_above_one_taken_out_takes_its_changes() {
    let dir = scratch("readd-above");
    let nas = dir.join("nas");
    let photos = nas.join("photos");
    let day = photos.join("day");
    std::fs::create_dir_all(&day).unwrap();
    write_frame(&day.join("x.tif"), &R5, 1);
    let (indexer, rx) = indexer_in(&dir, network_guard(Box::new(|_| true)));
    indexer.forget_pending_under(photos.clone());
    indexer.roots(vec![nas.clone()]);
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background { path, .. } => assert_eq!(path, nas),
        other => panic!("{other:?}"),
    }
    write_frame(&day.join("y.tif"), &R6, 2);
    indexer.asker().changes(vec![Change::Folder(day.clone())]);
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background { path, report, .. } => {
            assert_eq!(path, day);
            assert_eq!(report.added, 1, "{report:?}");
        }
        other => panic!("{other:?}"),
    }
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A timer's tick for a root taken out passes over nothing: it is not a
/// root added again.
#[test]
fn a_tick_for_a_root_taken_out_passes_over_nothing() {
    let dir = scratch("tick-removed");
    let nas = share(&dir, 1);
    let root = nas.root.clone();
    let (indexer, rx) = indexer_in(&dir, network_guard(Box::new(|_| true)));
    indexer.forget_pending_under(root.clone());
    indexer.asker().poll(vec![root.clone()]);
    let quiet_until = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < quiet_until {
        if let Ok(t) = rx.recv_timeout(Duration::from_millis(20)) {
            assert!(
                !matches!(t, Told::Background { .. } | Told::Skipped { .. }),
                "{t:?}"
            );
        }
    }
    assert_eq!(indexed_under(&dir, &root), 0);
    indexer.stop(Duration::from_secs(20));
    drop(nas);
    crate::testing::remove_dir_retry(&dir);
}

/// A root found back by the window while the timer's walk of it was under
/// way is not walked again behind that walk: the ask is read only once
/// the walk has landed, and a second walk of a large share would follow
/// the first. One found back after the last walk landed is walked.
#[test]
fn a_root_back_is_not_walked_again_behind_the_walk_that_read_it() {
    let dir = scratch("back-walked");
    let nas = share(&dir, 1);
    let root = nas.root.clone();
    let (indexer, rx) = indexer_in(&dir, network_guard(Box::new(|_| true)));
    let found_back = Instant::now();
    indexer.asker().poll(vec![root.clone()]);
    wait_for(&rx, &|t| matches!(t, Told::Background { .. }));
    indexer.asker().back(vec![(root.clone(), found_back)]);
    let quiet_until = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < quiet_until {
        if let Ok(t) = rx.recv_timeout(Duration::from_millis(20)) {
            assert!(!matches!(t, Told::Background { .. }), "walked twice: {t:?}");
        }
    }
    indexer.asker().back(vec![(root.clone(), Instant::now())]);
    wait_for(
        &rx,
        &|t| matches!(t, Told::Background { path, .. } if *path == root),
    );
    indexer.stop(Duration::from_secs(20));
    drop(nas);
    crate::testing::remove_dir_retry(&dir);
}

/// A root found back while its walk was under way: a local root is walked
/// again, since that walk may have passed a folder written in before the
/// watch was up (issue 398); a share is not, its next tick covering it.
#[test]
fn a_local_root_back_mid_walk_is_walked_again_and_a_share_is_not() {
    let dir = scratch("back-mid-walk");
    let local = dir.join("a");
    std::fs::create_dir_all(local.join("day")).unwrap();
    write_frame(&local.join("day").join("x.tif"), &R5, 1);
    let nas = share(&dir, 1);
    // When each walk was in its first file: the root found back then.
    let found: Arc<Mutex<HashMap<PathBuf, Instant>>> = Arc::default();
    let seen = found.clone();
    let roots = [local.clone(), nas.root.clone()];
    let guard = Guard {
        each_file: Some(Arc::new(move |file: &Path| {
            if let Some(root) = roots.iter().find(|r| file.starts_with(r)) {
                let mut seen = seen.lock().unwrap();
                if !seen.contains_key(root) {
                    seen.insert(root.clone(), Instant::now());
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        })),
        ..network_guard(Box::new(|_| true))
    };
    let (indexer, rx) = indexer_in(&dir, guard);
    let mut walked = Vec::new();
    for root in [&local, &nas.root] {
        indexer.asker().poll(vec![root.clone()]);
        wait_for(
            &rx,
            &|t| matches!(t, Told::Background { path, .. } if path == root),
        );
        let at = found.lock().unwrap()[root];
        indexer.asker().back(vec![(root.clone(), at)]);
        let quiet_until = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < quiet_until {
            if let Ok(Told::Background { path, .. }) = rx.recv_timeout(Duration::from_millis(20)) {
                walked.push(path);
            }
        }
    }
    assert_eq!(walked, vec![local.clone()]);
    indexer.stop(Duration::from_secs(20));
    drop(nas);
    crate::testing::remove_dir_retry(&dir);
}

/// A guard whose walks are held at their first file: `began` says the
/// walk is there, and it goes on when the test sends on, or drops, the
/// sender handed back, pass or fail.
fn held_at_first_file() -> (Guard, mpsc::Receiver<()>, mpsc::Sender<()>) {
    let (began, begun) = mpsc::channel::<()>();
    let (go, gone) = mpsc::channel::<()>();
    let held = Mutex::new(Some((began, gone)));
    let guard = Guard {
        each_file: Some(Arc::new(move |_: &Path| {
            let first = held.lock().unwrap().take();
            if let Some((began, gone)) = first {
                let _ = began.send(());
                let _ = gone.recv();
            }
        })),
        ..network_guard(Box::new(|_| true))
    };
    (guard, begun, go)
}

/// The paths of the passes that land until `marker`'s does: a root polled
/// after the asks under test, whose walk goes behind whatever they queued.
fn landed_before(indexer: &Indexer, rx: &mpsc::Receiver<Told>, marker: &Path) -> Vec<PathBuf> {
    indexer.asker().poll(vec![marker.to_path_buf()]);
    let mut landed = Vec::new();
    loop {
        if let Told::Background { path, .. } =
            wait_for(rx, &|t| matches!(t, Told::Background { .. }))
        {
            if path == marker {
                return landed;
            }
            landed.push(path);
        }
    }
}

/// A root with a folder of one frame, and a marker root beside it.
fn root_and_marker(dir: &Path, on_share: bool) -> (PathBuf, PathBuf, PathBuf, Option<Share>) {
    let (root, nas) = if on_share {
        let nas = share(dir, 1);
        (nas.root.clone(), Some(nas))
    } else {
        let root = dir.join("a");
        std::fs::create_dir_all(day_of(&root, 0)).unwrap();
        write_frame(&day_of(&root, 0).join("x.tif"), &R5, 1);
        (root, None)
    };
    let marker = dir.join("marker");
    std::fs::create_dir_all(&marker).unwrap();
    write_frame(&marker.join("m.tif"), &R6, 2);
    (day_of(&root, 0), root, marker, nas)
}

/// A folder added again while a walk of its root is under way: on a
/// local root that walk covers it, its watch up for what it passed; on a
/// share, which has no watch, the walk may have passed it before what was
/// copied in, so it is walked again.
#[test]
fn a_folder_added_again_mid_walk_is_walked_again_on_a_share_alone() {
    for on_share in [false, true] {
        let dir = scratch(&format!("again-mid-walk-{on_share}"));
        let (day, root, marker, nas) = root_and_marker(&dir, on_share);
        let (guard, begun, go) = held_at_first_file();
        let (indexer, rx) = indexer_in(&dir, guard);
        indexer.asker().poll(vec![root.clone()]);
        begun.recv().unwrap();
        indexer.asker().rescan(vec![day.clone()]);
        drop(go);
        let landed = landed_before(&indexer, &rx, &marker);
        let want = if on_share {
            vec![root.clone(), day.clone()]
        } else {
            vec![root.clone()]
        };
        assert_eq!(landed, want, "on a share: {on_share}");
        indexer.stop(Duration::from_secs(20));
        drop(nas);
        crate::testing::remove_dir_retry(&dir);
    }
}

/// A folder added again while its root's walk is stopped for a save and
/// kept: that walk goes on past it, so it is no walk waiting for the
/// folder, which is walked.
#[test]
fn a_folder_added_again_behind_a_walk_kept_partway_is_walked() {
    let dir = scratch("again-behind-kept");
    let (day, root, marker, _) = root_and_marker(&dir, false);
    // A folder after it, so the walk stops between the two.
    std::fs::create_dir_all(day_of(&root, 1)).unwrap();
    write_frame(&day_of(&root, 1).join("y.tif"), &R6, 3);
    let (guard, begun, go) = held_at_first_file();
    let (indexer, rx) = indexer_in(&dir, guard);
    indexer.asker().poll(vec![root.clone()]);
    begun.recv().unwrap();
    // A save: the walk stops for it at its next check, and is kept.
    indexer.file(day.join("x.tif"));
    indexer.asker().rescan(vec![day.clone()]);
    drop(go);
    let landed = landed_before(&indexer, &rx, &marker);
    assert!(landed.contains(&day), "{landed:?}");
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A read on a share that never comes back, as one on macOS's SMB may
/// not: the walk stops on it and every later pass over the share would
/// wait for it until the editor started over. Other roots are walked
/// meanwhile; once the share has been held a look-again by the indexer's
/// clock and answers its look, the stuck read is left behind and the share
/// walked afresh; the stuck read coming back at last changes nothing.
#[test]
fn a_share_back_with_a_read_stuck_for_good_is_walked_afresh() {
    let dir = scratch("read-stuck-for-good");
    let start = Instant::now();
    set_clock(&dir, start);
    let nas = share(&dir, 1);
    let root = nas.root.clone();
    let other = dir.join("other");
    std::fs::create_dir_all(&other).unwrap();
    write_frame(&other.join("o.tif"), &R6, 9);
    let file = day_of(&root, 0).join("f1.tif");
    let (first, done) = (
        Arc::new(AtomicBool::new(true)),
        Arc::new(AtomicBool::new(false)),
    );
    let _let_go = LetGo(done.clone());
    let (f, d) = (first.clone(), done.clone());
    let _held = greycard_library::fixture::hold_reads(
        &root,
        Arc::new(move |p: &Path| {
            if p == file && f.swap(false, Ordering::SeqCst) {
                while !d.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }),
    );
    let (indexer, rx) = indexer_in(&dir, network_guard(Box::new(|_| true)));
    indexer.asker().poll(vec![root.clone()]);
    until_reads_out(&rx, &root, &mut |_| {});
    // Another root is walked while the share is held.
    indexer.asker().poll(vec![other.clone()]);
    wait_for(
        &rx,
        &|t| matches!(t, Told::Background { path, .. } if *path == other),
    );
    // Held a look-again by the indexer's clock: left behind, walked afresh,
    // the stuck read still out.
    set_clock(&dir, start + LOOK_AGAIN);
    wait_for(
        &rx,
        &|t| matches!(t, Told::Background { path, .. } if *path == root),
    );
    assert!(!done.load(Ordering::SeqCst));
    assert_eq!(indexed_under(&dir, &root), 3);
    assert!(!greycard_library::reads_out(&root));
    // The stuck read back at last: the share is walked as ever after it.
    done.store(true, Ordering::SeqCst);
    indexer.asker().poll(vec![root.clone()]);
    wait_for(
        &rx,
        &|t| matches!(t, Told::Background { path, .. } if *path == root),
    );
    assert_eq!(indexed_under(&dir, &root), 3);
    assert!(!greycard_library::reads_out(&root));
    indexer.stop(Duration::from_secs(20));
    drop(nas);
    crate::testing::remove_dir_retry(&dir);
}

/// A pass over a share set aside whose thread is stuck for good (a call
/// no read limit covers): every later pass over the share was skipped
/// behind it for the session. Held a look-again with the share answering,
/// it is left behind and the share walked afresh; and when its thread
/// does wake, it writes nothing more. What it read before it was stuck is
/// stale: a frame changed again since, and indexed so by the fresh walk,
/// would go back to what the stuck pass read.
#[test]
fn a_share_back_with_a_pass_stuck_for_good_is_walked_afresh_and_the_pass_writes_nothing() {
    let dir = scratch("pass-stuck-for-good");
    let start = Instant::now();
    set_clock(&dir, start);
    let nas = share(&dir, 1);
    let root = nas.root.clone();
    let day = day_of(&root, 0);
    let (armed, done) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let _let_go = LetGo(done.clone());
    let (a, d) = (armed.clone(), done.clone());
    // Stuck as it comes to f1, f0 read and not yet written.
    let guard = Guard {
        each_file: Some(Arc::new(move |p: &Path| {
            if p.ends_with("f1.tif") && a.swap(false, Ordering::SeqCst) {
                while !d.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        })),
        ..network_guard(Box::new(|_| true))
    };
    let (indexer, rx) = indexer_in(&dir, guard);
    let landed = || {
        wait_for(
            &rx,
            &|t| matches!(t, Told::Background { path, .. } if *path == root),
        );
    };
    indexer.asker().poll(vec![root.clone()]);
    landed();
    let f0 = day.join("f0.tif");
    let hash = || {
        Library::open_read_only(&dir.join("data").join("library.sqlite"))
            .unwrap()
            .by_path(&f0)
            .unwrap()
            .expect("a row")
            .hash
    };
    // Changed: the pass that gets stuck reads it so.
    write_frame(&f0, &R6, 50);
    armed.store(true, Ordering::SeqCst);
    indexer.asker().poll(vec![root.clone()]);
    // Quiet past the share's wait: set aside.
    wait_for(&rx, &|t| matches!(t, Told::Skipped { .. }));
    // Changed again while it is stuck; the fresh walk reads it so.
    write_frame(&f0, &A7, 51);
    set_clock(&dir, start + LOOK_AGAIN);
    landed();
    let fresh = hash();
    // The stuck pass wakes, and ends.
    done.store(true, Ordering::SeqCst);
    join_left();
    assert_eq!(hash(), fresh, "the stuck pass wrote nothing");
    assert_eq!(indexed_under(&dir, &root), 3, "nor marked anything missing");
    indexer.stop(Duration::from_secs(20));
    drop(nas);
    crate::testing::remove_dir_retry(&dir);
}

/// What is stuck on a share is left behind after a look-again, then after
/// twice that, then four times, and after [`MOST_LEFT`] times no more for
/// the session; each time a fresh walk of the share is put by and the
/// passes from before are marked left behind. A root on a local disk is
/// never left behind.
#[test]
fn a_share_is_left_behind_on_a_doubling_wait_up_to_a_cap() {
    let start = Instant::now();
    let guard = network_guard(Box::new(|_| true));
    let key = PathBuf::from("/leave-tests/share");
    let local = PathBuf::from("/leave-tests/disk");
    let mut retries = Retries::default();
    retries.local.insert(key.clone(), false);
    retries.local.insert(local.clone(), true);
    let mut shares = HashMap::new();
    let mut parked = Vec::new();
    let mut walks = HashMap::new();
    let mut hung = Hung::default();
    let stuck_on = |hung: &mut Hung, key: &Path| {
        let (_tx, rx) = mpsc::channel();
        hung.folders.push(AsideFolder {
            key: key.to_path_buf(),
            dirs: vec![key.to_path_buf()],
            aside: Aside::new(rx, None),
        });
    };
    let begun = left_behind_at(&key);
    stuck_on(&mut hung, &key);
    stuck_on(&mut hung, &local);
    let mut left_at = Vec::new();
    // Each wait counts from when the share is seen held again: the call
    // after the last leave.
    for secs in [0, 59, 60, 61, 180, 181, 182, 421, 422, 423, 10_000, 100_000] {
        leave_stuck(
            &mut Stuck {
                shares: &mut shares,
                parked: &mut parked,
                walks: &mut walks,
                retries: &retries,
                now: start + Duration::from_secs(secs),
            },
            &mut hung,
            &guard,
            &|_| {},
        );
        if !hung.folders.iter().any(|a| a.key == key) {
            left_at.push(secs);
            stuck_on(&mut hung, &key);
        }
    }
    assert_eq!(left_at, [60, 181, 422], "a minute, two, four, then held");
    assert!(begun.is_now(), "the passes from before are left behind");
    assert_eq!(left_count(&key) - begun.at, 3);
    assert!(
        parked
            .iter()
            .any(|p| p.job == Background::Poll(key.clone()))
    );
    assert_eq!(
        hung.folders.iter().filter(|a| a.key == local).count(),
        1,
        "a local disk's pass is never left behind"
    );
}

/// A share whose mount point goes while its walk is put by (macOS takes
/// `/Volumes/NAS` away with the share): the walk is not taken up without
/// a look, the look finds no root, and nothing under it is marked
/// missing. The root is said not to answer, as one offline is.
#[test]
fn a_share_gone_with_its_mount_point_while_put_by_marks_nothing_missing() {
    let dir = scratch("mount-gone");
    let nas = share(&dir, 3);
    let root = nas.root.clone();
    let (asleep, _held) = asleep_at(&root, root.clone());
    asleep.store(false, Ordering::SeqCst);
    let (indexer, rx) = indexer_in(&dir, network_guard(Box::new(|r: &Path| r.exists())));
    indexer.roots(vec![root.clone()]);
    wait_for(&rx, &|t| matches!(t, Told::Background { .. }));
    assert_eq!(indexed_under(&dir, &root), 9);
    // Asleep at the root's own read, then gone, mount point and all.
    asleep.store(true, Ordering::SeqCst);
    indexer.asker().poll(vec![root.clone()]);
    until_reads_out(&rx, &root, &mut |_| {});
    let away = dir.join("away");
    greycard_core::testing::rename_retry(&root, &away);
    asleep.store(false, Ordering::SeqCst);
    match wait_for(&rx, &|t| {
        matches!(t, Told::Background { .. })
            || matches!(t, Told::Skipped { launch: false, path, .. } if *path == root)
    }) {
        Told::Skipped { .. } => {}
        other => panic!("taken up without a look: {other:?}"),
    }
    let quiet_until = Instant::now() + Duration::from_millis(800);
    while Instant::now() < quiet_until {
        if let Ok(t) = rx.recv_timeout(Duration::from_millis(20)) {
            assert!(!matches!(t, Told::Background { .. }), "{t:?}");
        }
    }
    greycard_core::testing::rename_retry(&away, &root);
    assert_eq!(indexed_under(&dir, &root), 9, "nothing marked missing");
    indexer.stop(Duration::from_secs(20));
    drop(nas);
    crate::testing::remove_dir_retry(&dir);
}

/// The window's folder pass stopped once at a file, landed, and stopped
/// there once again hours later is taken up again both times: a landing
/// clears what was counted, so two spin-ups are two first stops.
#[test]
fn two_stops_at_one_file_apart_give_nothing_up() {
    let dir = scratch("two-spin-ups");
    let nas = share(&dir, 1);
    let root = nas.root.clone();
    let day = day_of(&root, 0);
    let (asleep, _held) = asleep_at(&root, day.join("f1.tif"));
    let (indexer, rx) = indexer_in(&dir, network_guard(Box::new(|_| true)));
    for generation in [4, 5] {
        asleep.store(true, Ordering::SeqCst);
        indexer.folders(vec![day.clone()], generation);
        until_reads_out(&rx, &root, &mut |_| {});
        asleep.store(false, Ordering::SeqCst);
        let until = Instant::now() + Duration::from_secs(30);
        loop {
            assert!(Instant::now() < until, "pass {generation} taken up");
            if let Ok(Told::Indexed {
                generation: g,
                report,
                ..
            }) = rx.recv_timeout(Duration::from_millis(50))
                && g == generation
                && report.seen() == 3
                && report.errors.is_empty()
                && indexed_under(&dir, &day) == 3
            {
                break;
            }
        }
    }
    indexer.stop(Duration::from_secs(20));
    drop(nas);
    crate::testing::remove_dir_retry(&dir);
}

/// A file whose read outlasts the limit every time stops the window's
/// folder pass twice and is then given up: the pass goes on past it and
/// indexes the rest of the folder, never giving up the folder.
#[test]
fn a_file_that_never_answers_gives_up_the_file_not_the_folder() {
    let dir = scratch("bad-file-window");
    let nas = share(&dir, 1);
    let root = nas.root.clone();
    let day = day_of(&root, 0);
    let bad = day.join("f1.tif");
    let _held = greycard_library::fixture::hold_reads(
        &root,
        Arc::new(move |p: &Path| {
            if p == bad {
                std::thread::sleep(NETWORK_LIMIT + Duration::from_millis(300));
            }
        }),
    );
    let (indexer, rx) = indexer_in(&dir, network_guard(Box::new(|_| true)));
    indexer.folders(vec![day.clone()], 7);
    let until = Instant::now() + Duration::from_secs(60);
    while indexed_under(&dir, &day) < 2 {
        assert!(Instant::now() < until, "the rest of the folder indexed");
        let _ = rx.recv_timeout(Duration::from_millis(50));
    }
    assert!(
        indexed_under(&dir, &day) == 2,
        "the file given up, the rest read"
    );
    let until = Instant::now() + Duration::from_secs(10);
    while greycard_library::reads_out(&root) {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(20));
    }
    indexer.stop(Duration::from_secs(20));
    drop(nas);
    crate::testing::remove_dir_retry(&dir);
}

/// The window's folder pass over a share's mount point, stopped, and the
/// mount point gone before the read comes back: the pass is not taken up
/// without a look, and the folder's frames are not marked missing.
#[test]
fn the_windows_pass_over_a_mount_point_gone_marks_nothing_missing() {
    let dir = scratch("window-mount-gone");
    let root = dir.join("nas");
    std::fs::create_dir_all(&root).unwrap();
    for i in 0..3u16 {
        write_frame(&root.join(format!("f{i}.tif")), &R5, i);
    }
    NETWORK.lock().unwrap().push(root.clone());
    let nas = Share { root: root.clone() };
    let (asleep, _held) = asleep_at(&root, root.join("f1.tif"));
    asleep.store(false, Ordering::SeqCst);
    let (indexer, rx) = indexer_in(&dir, network_guard(Box::new(|r: &Path| r.exists())));
    indexer.folders(vec![root.clone()], 3);
    wait_for(&rx, &|t| matches!(t, Told::Indexed { generation: 3, .. }));
    assert_eq!(indexed_under(&dir, &root), 3);
    // Changed, so the next pass reads them; asleep at the second.
    for i in 0..3u16 {
        write_frame(&root.join(format!("f{i}.tif")), &R5, 10 + i);
    }
    asleep.store(true, Ordering::SeqCst);
    indexer.folders(vec![root.clone()], 4);
    until_reads_out(&rx, &root, &mut |_| {});
    let away = dir.join("away");
    greycard_core::testing::rename_retry(&root, &away);
    asleep.store(false, Ordering::SeqCst);
    let until = Instant::now() + Duration::from_secs(10);
    while greycard_library::reads_out(&root) {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(20));
    }
    let quiet_until = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < quiet_until {
        if let Ok(t) = rx.recv_timeout(Duration::from_millis(20)) {
            assert!(
                !matches!(&t, Told::Indexed { report, .. } if report.missing > 0),
                "{t:?}"
            );
        }
    }
    greycard_core::testing::rename_retry(&away, &root);
    assert_eq!(indexed_under(&dir, &root), 3, "nothing marked missing");
    indexer.stop(Duration::from_secs(20));
    drop(nas);
    crate::testing::remove_dir_retry(&dir);
}

/// A share unmounted, its mount point left a bare local folder, which
/// the root's look answers on and the mount table takes for local: the
/// window's folder pass and a watcher's under it mark nothing missing.
/// The window's is told as a share that does not answer; the watcher's
/// lands as an error. Before, both marked their folder's frames missing.
#[test]
fn folder_passes_under_a_bare_mount_point_mark_nothing_missing() {
    let dir = scratch("bare-mount-passes");
    let nas = share(&dir, 2);
    let root = nas.root.clone();
    let mounted = Arc::new(AtomicBool::new(true));
    let (m, on) = (mounted.clone(), root.clone());
    let _devices = greycard_library::fixture::fake_devices(
        &dir,
        Arc::new(move |p: &Path| {
            if m.load(Ordering::SeqCst) && p.starts_with(&on) {
                2
            } else {
                1
            }
        }),
    );
    let (indexer, rx) = indexer_in(&dir, network_guard(Box::new(|r: &Path| r.exists())));
    indexer.roots(vec![root.clone()]);
    wait_for(&rx, &|t| matches!(t, Told::Background { .. }));
    assert_eq!(indexed_under(&dir, &root), 6);
    // Unmounted: no longer a share to the table, the folders away, the
    // mount point a bare folder on its parent's device.
    drop(nas);
    mounted.store(false, Ordering::SeqCst);
    let away = dir.join("away");
    greycard_core::testing::rename_retry(&root, &away);
    std::fs::create_dir_all(&root).unwrap();
    indexer.folders(vec![day_of(&root, 0)], 3);
    let window = match wait_for(&rx, &|t| matches!(t, Told::Indexed { generation: 3, .. })) {
        Told::Indexed { report, error, .. } => (report.missing, error),
        _ => unreachable!(),
    };
    // Said as a share that does not answer, right after.
    let skipped = matches!(
        rx.recv_timeout(Duration::from_secs(5)),
        Ok(Told::Skipped {
            generation: Some(3),
            ..
        })
    );
    indexer
        .asker()
        .changes(vec![Change::Folder(day_of(&root, 1))]);
    let watcher = match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background { report, error, .. } => (report.missing, error.is_some()),
        _ => unreachable!(),
    };
    assert_eq!((window, skipped, watcher), ((0, None), true, (0, true)));
    assert_eq!(indexed_under(&dir, &root), 6, "nothing marked missing");
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A root offline in the window comes back when a pass over it lands,
/// though the pass found nothing new to read the list again for.
#[test]
fn a_pass_that_lands_brings_its_root_back_online() {
    use crate::testing::{state_for, window};
    let dir = scratch("back-online");
    let root = dir.join("archive");
    std::fs::create_dir_all(root.join("day")).unwrap();
    let app = window(0);
    let (state, _worker) = state_for(&app, Vec::new());
    let root = {
        let mut st = state.borrow_mut();
        st.views.library.roots.add(&root).unwrap();
        let root = st.views.library.roots.list()[0].clone();
        st.views.library.offline.insert(root.clone());
        root
    };
    told(
        &app,
        Told::Background {
            path: root.join("day"),
            launch: false,
            report: Report {
                unchanged: 2,
                ..Report::default()
            },
            seconds: 0.1,
            error: None,
        },
    );
    assert!(state.borrow().views.library.offline.is_empty());
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// A watcher's change over the whole root, come while the root's walk is
/// put by, takes that walk up and finishes it; the tick put by for the
/// same walk then has nothing to do and does not walk the root again.
#[test]
fn a_walk_finished_by_a_change_leaves_no_second_walk_behind() {
    let dir = scratch("no-double-walk");
    let nas = share(&dir, 4);
    let root = nas.root.clone();
    let (asleep, _held) = asleep_at(&root, day_of(&root, 2).join("f1.tif"));
    let (indexer, rx) = indexer_in(&dir, network_guard(Box::new(|_| true)));
    indexer.roots(vec![root.clone()]);
    until_reads_out(&rx, &root, &mut |_| {});
    std::thread::sleep(Duration::from_millis(500));
    indexer.asker().changes(vec![Change::Tree(root.clone())]);
    std::thread::sleep(Duration::from_millis(300));
    asleep.store(false, Ordering::SeqCst);
    wait_for(&rx, &|t| matches!(t, Told::Background { .. }));
    assert_eq!(indexed_under(&dir, &root), 12);
    let quiet_until = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < quiet_until {
        if let Ok(t) = rx.recv_timeout(Duration::from_millis(20)) {
            assert!(!matches!(t, Told::Background { .. }), "walked again: {t:?}");
        }
    }
    indexer.stop(Duration::from_secs(20));
    drop(nas);
    crate::testing::remove_dir_retry(&dir);
}

/// The guard for a local root's tests: the look `answers`, and a short
/// wait before a root or a walk is tried again.
fn local_guard(answers: Box<dyn Fn(&Path) -> bool + Send>, each_file: Option<EachFile>) -> Guard {
    Guard {
        answers,
        wait: SET_ASIDE_WAIT,
        local_wait: Duration::from_secs(60),
        look_again: Duration::from_millis(300),
        each_file,
        ..Guard::default()
    }
}

/// A local root that stops answering in the session (a disk gone across
/// a sleep) is looked at again, walked once it answers, and said back so
/// its watches are asked for again. The first cut dropped its pass, and
/// nothing but a restart walked it again (issue 329).
#[test]
fn a_local_root_that_did_not_answer_is_looked_at_again_and_walked() {
    let dir = scratch("local-look-again");
    let usb = dir.join("usb");
    std::fs::create_dir_all(usb.join("day")).unwrap();
    write_frame(&usb.join("day").join("x.tif"), &R5, 1);
    write_frame(&usb.join("day").join("y.tif"), &R6, 2);
    let looks = Arc::new(AtomicUsize::new(0));
    let counted = looks.clone();
    let guard = local_guard(
        // Away for its first two looks.
        Box::new(move |_| counted.fetch_add(1, Ordering::SeqCst) >= 2),
        None,
    );
    let (indexer, rx) = indexer_in(&dir, guard);
    indexer.roots(vec![usb.clone()]);
    match wait_for(&rx, &|t| matches!(t, Told::Skipped { .. })) {
        Told::Skipped { first, launch, .. } => assert!(first && launch),
        other => panic!("{other:?}"),
    }
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background {
            path,
            report,
            error,
            launch,
            ..
        } => {
            assert_eq!((path, error, launch), (usb.clone(), None, false));
            assert_eq!(report.added, 2, "{report:?}");
        }
        other => panic!("{other:?}"),
    }
    match wait_for(&rx, &|t| matches!(t, Told::Back(_))) {
        Told::Back(root) => assert_eq!(root, usb),
        other => panic!("{other:?}"),
    }
    assert_eq!(looks.load(Ordering::SeqCst), 3, "a look a wait");
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A walk over a local root that drops mid-walk (its folders listed, then
/// gone with the root) is walked again once the root answers, indexes
/// what it missed, and is said back. The look answers only while the
/// root is there, so the walk again waits for the disk however its timer
/// falls.
#[test]
fn a_walk_that_ended_on_errors_that_may_pass_is_walked_again() {
    let dir = scratch("walk-again");
    let usb = dir.join("usb");
    let (a, b) = (usb.join("a"), usb.join("b"));
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    write_frame(&a.join("x.tif"), &R5, 1);
    write_frame(&b.join("y.tif"), &R6, 2);
    write_frame(&b.join("z.tif"), &A7, 3);
    let away = dir.join("usb-away");
    // What the hook's rename said: a refusal fails the test, not the lane.
    let renamed: Arc<Mutex<Option<std::io::Result<()>>>> = Arc::new(Mutex::new(None));
    let (said, a_files, from, to) = (renamed.clone(), a.clone(), usb.clone(), away.clone());
    let each: EachFile = Arc::new(move |p: &Path| {
        let mut said = said.lock().unwrap_or_else(|e| e.into_inner());
        if p.starts_with(&a_files) && said.is_none() {
            // rename allowed: on the lane's thread, where a retry's panic would hang the test; the refusal is kept and fails it below
            *said = Some(std::fs::rename(&from, &to));
        }
    });
    let there = usb.clone();
    let (indexer, rx) = indexer_in(
        &dir,
        local_guard(Box::new(move |_| there.exists()), Some(each)),
    );
    indexer.roots(vec![usb.clone()]);
    let first = wait_for(&rx, &|t| matches!(t, Told::Background { .. }));
    match &*renamed.lock().unwrap() {
        Some(Ok(())) => {}
        other => panic!("the root was not taken away: {other:?}"),
    }
    match first {
        Told::Background { report, error, .. } => {
            assert_eq!(error, None);
            assert!(report.may_pass.contains(&b), "{report:?}");
        }
        other => panic!("{other:?}"),
    }
    // The disk is back.
    greycard_core::testing::rename_retry(&away, &usb);
    let until = Instant::now() + Duration::from_secs(30);
    let mut back = false;
    while !(back && indexed_under(&dir, &usb) == 3) {
        assert!(Instant::now() < until, "walked again");
        if let Ok(t) = rx.recv_timeout(Duration::from_millis(50)) {
            back |= matches!(&t, Told::Back(root) if *root == usb);
        }
    }
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A folder locked (permission denied) is not a disk waking: the walk
/// that could not read it is not walked again for it.
#[cfg(unix)]
#[test]
fn a_locked_folder_is_not_walked_again() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("locked-not-again");
    let usb = dir.join("usb");
    let (locked, open) = (usb.join("a-locked"), usb.join("b-open"));
    std::fs::create_dir_all(&locked).unwrap();
    std::fs::create_dir_all(&open).unwrap();
    write_frame(&open.join("y.tif"), &R6, 2);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read_dir(&locked).is_ok() {
        // Run as root, which reads the folder anyway.
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        crate::testing::remove_dir_retry(&dir);
        return;
    }
    let (indexer, rx) = indexer_in(&dir, local_guard(Box::new(|_| true), None));
    indexer.roots(vec![usb.clone()]);
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background { report, .. } => {
            assert_eq!(
                report.unreadable,
                std::slice::from_ref(&locked),
                "{report:?}"
            );
            assert!(report.may_pass.is_empty(), "{report:?}");
        }
        other => panic!("{other:?}"),
    }
    let quiet_until = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < quiet_until {
        if let Ok(t) = rx.recv_timeout(Duration::from_millis(20)) {
            assert!(!matches!(t, Told::Background { .. }), "walked again: {t:?}");
        }
    }
    indexer.stop(Duration::from_secs(20));
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    crate::testing::remove_dir_retry(&dir);
}

/// A change's pass over a folder below a root that answers, gone before
/// its pass (made and removed at once), is not tried again: the usual
/// failure of a change, not a disk away.
#[test]
fn a_change_below_a_root_that_failed_is_not_tried_again() {
    let dir = scratch("change-gone");
    let usb = dir.join("usb");
    std::fs::create_dir_all(usb.join("day")).unwrap();
    write_frame(&usb.join("day").join("x.tif"), &R5, 1);
    let (indexer, rx) = indexer_in(&dir, local_guard(Box::new(|_| true), None));
    indexer.roots(vec![usb.clone()]);
    wait_for(&rx, &|t| matches!(t, Told::Background { .. }));
    let gone = usb.join("made-and-removed");
    indexer.asker().changes(vec![Change::Tree(gone.clone())]);
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background { path, error, .. } => {
            assert_eq!(path, gone);
            assert!(error.is_some(), "not there");
        }
        other => panic!("{other:?}"),
    }
    let quiet_until = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < quiet_until {
        if let Ok(t) = rx.recv_timeout(Duration::from_millis(20)) {
            assert!(
                !matches!(t, Told::Background { .. } | Told::Back(_)),
                "tried again: {t:?}"
            );
        }
    }
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A local root's disk unmounted reads as something else in the mount
/// list (the volume below it, or none it can name). What it was on when
/// it last answered decides: its skipped pass is looked at again as a
/// local root's, walked, and said back.
#[test]
fn a_root_is_taken_for_what_it_was_on_when_it_last_answered() {
    let dir = scratch("remembered-local");
    let usb = dir.join("usb");
    std::fs::create_dir_all(usb.join("day")).unwrap();
    write_frame(&usb.join("day").join("x.tif"), &R5, 1);
    let up = Arc::new(AtomicBool::new(true));
    let looks = up.clone();
    let (indexer, rx) = indexer_in(
        &dir,
        local_guard(Box::new(move |_| looks.load(Ordering::SeqCst)), None),
    );
    indexer.roots(vec![usb.clone()]);
    wait_for(&rx, &|t| matches!(t, Told::Background { .. }));
    // Unmounted: the mount list no longer calls it local.
    up.store(false, Ordering::SeqCst);
    NETWORK.lock().unwrap().push(usb.clone());
    let _unmounted = Share { root: usb.clone() };
    indexer.asker().changes(vec![Change::Tree(usb.clone())]);
    wait_for(&rx, &|t| matches!(t, Told::Skipped { .. }));
    up.store(true, Ordering::SeqCst);
    match wait_for(&rx, &|t| matches!(t, Told::Back(_))) {
        Told::Back(root) => assert_eq!(root, usb),
        other => panic!("{other:?}"),
    }
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A local root's walks tried again are bounded per root, wherever each
/// fails, each wait twice the last up to ten minutes; only a walk of the
/// root read whole counts again from none.
#[test]
fn walks_tried_again_are_bounded_and_back_off() {
    let mut walks = HashMap::new();
    let mut background = VecDeque::new();
    let mut parked = Vec::new();
    let mut stalls = Stalls::default();
    let mut hung = Hung::default();
    let mut retries = Retries::default();
    let root = PathBuf::from("/usb");
    let mut put = Put {
        walks: &mut walks,
        background: &mut background,
        parked: &mut parked,
        stalls: &mut stalls,
        hung: &mut hung,
        removed: &[],
        retries: &mut retries,
        look_again: LOOK_AGAIN,
        walked_whole: &mut Vec::new(),
    };
    // Each wait as the clock read just after and just before its call
    // would have it: the exact wait lies between, whatever the clock
    // did meanwhile.
    let mut waits = Vec::new();
    for _ in 0..WALK_TRIES + 3 {
        let before = Instant::now();
        walk_again(&mut put, root.clone(), true, false, None);
        let after = Instant::now();
        waits.extend(
            put.parked
                .drain(..)
                .filter_map(|p| p.not_before)
                .map(|t| (t.duration_since(after), t.duration_since(before))),
        );
    }
    let meant = [60, 120, 240, 480, 600].map(Duration::from_secs);
    assert_eq!(waits.len(), meant.len(), "bounded");
    for (&(least, most), wait) in waits.iter().zip(meant) {
        assert!(least <= wait && wait <= most, "{wait:?} in {waits:?}");
    }
    // Given up until the root reads whole; then counted from none.
    walk_again(&mut put, root.clone(), false, true, None);
    walk_again(&mut put, root.clone(), true, false, None);
    walk_again(&mut put, root.clone(), true, false, None);
    assert_eq!(put.parked.len(), 1, "counted again");
    put.parked.clear();
    // A walk below the root read whole is not the root read whole.
    walk_again(&mut put, root.clone(), false, false, None);
    walk_again(&mut put, root.clone(), true, false, None);
    let wait = put.parked[0].not_before.unwrap();
    assert!(wait.saturating_duration_since(Instant::now()) > LOOK_AGAIN * 3);
}

/// What `pass_back` tells for a walk of local root `root` that landed
/// with `report`, the root away before it when `away`; and what it put
/// by.
fn landed(root: &Path, away: bool, report: Report) -> (Vec<Told>, Vec<Parked>) {
    let mut walks = HashMap::new();
    let mut background = VecDeque::new();
    let mut parked = Vec::new();
    let mut stalls = Stalls::default();
    let mut hung = Hung::default();
    let mut retries = Retries::default();
    retries.local.insert(root.to_path_buf(), true);
    if away {
        retries.away.insert(root.to_path_buf());
    }
    let said = RefCell::new(Vec::new());
    let mut put = Put {
        walks: &mut walks,
        background: &mut background,
        parked: &mut parked,
        stalls: &mut stalls,
        hung: &mut hung,
        removed: &[],
        retries: &mut retries,
        look_again: LOOK_AGAIN,
        walked_whole: &mut Vec::new(),
    };
    pass_back(
        Handed {
            job: Background::Poll(root.to_path_buf()),
            tree: Some(root.to_path_buf()),
            key: root.to_path_buf(),
            started: Instant::now(),
        },
        (Ok(report), None),
        &mut put,
        &|t| said.borrow_mut().push(t),
    );
    (said.into_inner(), parked)
}

/// A root back whose own walk ran to its end is said back, its watches
/// asked for again, though a folder in it still cannot be read: the
/// first cut waited for a walk read whole, which such a root never had.
#[test]
fn a_root_back_with_a_folder_still_failing_is_said_back() {
    let root = PathBuf::from("/usb");
    let failing = Report {
        unreadable: vec![root.join("bad")],
        may_pass: vec![root.join("bad")],
        ..Report::default()
    };
    let (said, parked) = landed(&root, true, failing.clone());
    assert!(
        said.iter()
            .any(|t| matches!(t, Told::Back(r) if *r == root)),
        "{said:?}"
    );
    assert_eq!(parked.len(), 1, "the folder tried again");
    let (said, _) = landed(&root, false, failing);
    assert!(
        !said.iter().any(|t| matches!(t, Told::Back(_))),
        "never away"
    );
}

/// A disk that dropped and came back before the walk ended (its folders
/// indexed before went missing mid-walk, the root reading at the end) has
/// its root walked once more, and is said back then, not now.
#[test]
fn a_disk_back_before_its_walk_ended_is_walked_once_more() {
    let root = PathBuf::from("/usb");
    let dropped = Report {
        unreadable: vec![root.join("day")],
        disk_dropped: true,
        ..Report::default()
    };
    let (said, parked) = landed(&root, false, dropped);
    assert!(!said.iter().any(|t| matches!(t, Told::Back(_))), "{said:?}");
    assert_eq!(parked.len(), 1, "walked once more");
    assert_eq!(parked[0].job, Background::Poll(root.clone()));
    let wait = parked[0].not_before.unwrap();
    assert!(wait.saturating_duration_since(Instant::now()) <= LOOK_AGAIN);
    // That walk, whole: said back.
    let (said, parked) = landed(&root, true, Report::default());
    assert!(said.iter().any(|t| matches!(t, Told::Back(_))), "{said:?}");
    assert!(parked.is_empty());
}

/// A local root said back has its watches asked for again; a root no
/// longer in the library does not.
#[test]
fn a_root_back_has_its_watches_asked_for_again() {
    use crate::testing::{state_for, window};
    let dir = scratch("back-watched");
    let root = dir.join("usb");
    std::fs::create_dir_all(&root).unwrap();
    let app = window(0);
    let (state, _worker) = state_for(&app, Vec::new());
    let root = {
        let mut st = state.borrow_mut();
        st.views.library.roots.add(&root).unwrap();
        st.views.library.roots.list()[0].clone()
    };
    let token = state.borrow().views.library.watch_token;
    told(&app, Told::Back(root.clone()));
    assert_eq!(state.borrow().views.library.watch_token, token + 1);
    told(&app, Told::Back(dir.join("gone")));
    assert_eq!(state.borrow().views.library.watch_token, token + 1);
    crate::testing::remove_scratch(state, &dir);
}

/// A root taken out of the library is not tried again: a change under it
/// that comes after is looked at once, skipped, and dropped. The root's
/// first look is begun before the taking out is sent (a walk still
/// queued goes with its root unlooked at), and held until both asks are
/// sent, so the taking out comes before any look again could be due.
#[test]
fn nothing_retries_a_root_taken_out() {
    let dir = scratch("local-taken-out");
    let usb = dir.join("usb");
    std::fs::create_dir_all(usb.join("day")).unwrap();
    let looks = Arc::new(AtomicUsize::new(0));
    let asked = Arc::new(AtomicBool::new(false));
    let begun = Arc::new(AtomicBool::new(false));
    let (counted, sent, looking) = (looks.clone(), asked.clone(), begun.clone());
    let guard = local_guard(
        Box::new(move |_| {
            looking.store(true, Ordering::SeqCst);
            let until = Instant::now() + Duration::from_secs(20);
            while !sent.load(Ordering::SeqCst) && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(5));
            }
            counted.fetch_add(1, Ordering::SeqCst);
            false
        }),
        None,
    );
    let (indexer, rx) = indexer_in(&dir, guard);
    indexer.roots(vec![usb.clone()]);
    let until = Instant::now() + Duration::from_secs(20);
    while !begun.load(Ordering::SeqCst) {
        assert!(Instant::now() < until, "the root's look begun");
        std::thread::sleep(Duration::from_millis(5));
    }
    indexer.forget_pending_under(usb.clone());
    indexer
        .asker()
        .changes(vec![Change::Folder(usb.join("day"))]);
    asked.store(true, Ordering::SeqCst);
    wait_for(&rx, &|t| matches!(t, Told::Skipped { .. }));
    wait_for(&rx, &|t| matches!(t, Told::Skipped { .. }));
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(looks.load(Ordering::SeqCst), 2, "looked at once a pass");
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A folder opened before it was a root (an import's destination, the
/// grid on it when the import ended) and then added: the root's pass
/// walks the whole tree, not only the folder the window's pass read.
#[test]
fn a_folder_opened_and_then_added_has_its_subfolders_indexed() {
    let dir = scratch("opened-then-added");
    let dest = dir.join("photos");
    let day = dest.join("day");
    std::fs::create_dir_all(&day).unwrap();
    write_frame(&dest.join("a.tif"), &R5, 1);
    write_frame(&dest.join("b.tif"), &R6, 2);
    write_frame(&day.join("c.tif"), &R5, 3);
    write_frame(&day.join("d.tif"), &A7, 4);
    let (indexer, rx) = indexer_in(&dir, Guard::default());
    indexer.folders(vec![dest.clone()], 1);
    wait_for(&rx, &|t| matches!(t, Told::Indexed { .. }));
    assert_eq!(indexed_under(&dir, &dest), 2);
    indexer.roots(vec![dest.clone()]);
    wait_for(
        &rx,
        &|t| matches!(t, Told::Background { path, launch: true, .. } if *path == dest),
    );
    assert_eq!(indexed_under(&dir, &day), 2, "the subfolder's frames");
    assert_eq!(indexed_under(&dir, &dest), 4);
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// [`a_folder_opened_and_then_added_has_its_subfolders_indexed`] with the
/// passes over each other: the root added while the window's pass over
/// the folder is still reading, and the window asking for its folder
/// again while the root's walk is under way, so the walk stops and is
/// taken up where it stopped.
#[test]
fn a_root_added_under_the_windows_pass_walks_its_whole_tree() {
    let dir = scratch("added-under-pass");
    let dest = dir.join("photos");
    let days = [dest.join("day1"), dest.join("day2")];
    for (i, folder) in [&dest, &days[0], &days[1]].into_iter().enumerate() {
        std::fs::create_dir_all(folder).unwrap();
        for j in 0..6 {
            let seed = (i * 6 + j) as u16 + 1;
            write_frame(&folder.join(format!("f{j}.tif")), &R5, seed);
        }
    }
    // Two holds: the window's pass at its first file, until the root is
    // added; the root's walk at its first file in `day1`, until the
    // window asks for its folder again, which stops the walk before
    // `day2`.
    let (reached, at) = mpsc::channel::<u8>();
    let (release, released) = mpsc::channel::<()>();
    let (reached, released) = (Mutex::new(reached), Mutex::new(released));
    let held = [AtomicBool::new(false), AtomicBool::new(false)];
    let day1 = days[0].clone();
    let guard = Guard {
        each_file: Some(Arc::new(move |file: &Path| {
            let gate = if file.starts_with(&day1) { 1 } else { 0 };
            if !held[gate].swap(true, Ordering::SeqCst) {
                let _ = reached.lock().unwrap().send(gate as u8);
                let _ = released
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(20));
            }
        })),
        ..Guard::default()
    };
    let (indexer, rx) = indexer_in(&dir, guard);
    indexer.folders(vec![dest.clone()], 1);
    assert_eq!(at.recv_timeout(Duration::from_secs(20)), Ok(0));
    indexer.roots(vec![dest.clone()]);
    release.send(()).unwrap();
    assert_eq!(at.recv_timeout(Duration::from_secs(20)), Ok(1));
    indexer.folders(vec![dest.clone()], 2);
    release.send(()).unwrap();
    wait_for(
        &rx,
        &|t| matches!(t, Told::Background { path, launch: true, .. } if *path == dest),
    );
    for day in &days {
        assert_eq!(indexed_under(&dir, day), 6, "{}", day.display());
    }
    assert_eq!(indexed_under(&dir, &dest), 18);
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// The facets are counted only while the Metadata section is open in
/// Library's toolbar, and opening it counts them: shut, a filter shown
/// again leaves the columns as they were.
#[test]
fn the_columns_are_counted_only_while_a_metadata_section_is_open() {
    use slint::Model;
    let dir = scratch("columns-shut");
    let app = crate::testing::window(0);
    let st = state(&app, &dir);
    let columns = || app.global::<FilterState>().get_columns().row_count();
    crate::panel::cull::show_filter(&st, &app);
    assert_eq!(columns(), 0, "shut: nothing counted");
    assert!(!crate::panel::filter_columns::shown(&app));
    metadata_on_screen(&app);
    assert!(crate::panel::filter_columns::shown(&app));
    crate::panel::cull::show_filter(&st, &app);
    assert_eq!(
        columns(),
        st.views.filter_columns.len(),
        "Metadata section open"
    );
    drop(st);
    crate::testing::remove_dir_retry(&dir);
}

/// The window's Metadata column at `place`: its name, and each row
/// as its words, its key and whether it is on, All first.
fn column_at(app: &App, place: usize) -> (String, Vec<(String, String, bool)>) {
    use slint::Model;
    let col = app
        .global::<FilterState>()
        .get_columns()
        .row_data(place)
        .expect("a column");
    let rows = col
        .chips
        .iter()
        .map(|c| (c.text.to_string(), c.key.to_string(), c.on))
        .collect();
    (col.name.to_string(), rows)
}

/// The keys of a column's rows that are on, All's empty one aside.
fn on_keys(rows: &[(String, String, bool)]) -> Vec<String> {
    rows.iter()
        .filter(|(_, k, on)| *on && !k.is_empty())
        .map(|(_, k, _)| k.clone())
        .collect()
}

/// A state over [`folder`] on the window, the index read, the browser
/// built, with the Metadata columns `columns`.
fn columns_state(
    app: &App,
    dir: &Path,
    columns: &[Facet],
) -> (
    std::rc::Rc<crate::Shared>,
    std::rc::Rc<crate::worker::Worker>,
) {
    let (files, sidecars, reader) = folder(dir);
    let (state, worker) = crate::testing::state_for(app, files);
    {
        let mut st = state.borrow_mut();
        st.sidecars = sidecars.into();
        st.views.index_reader = Some(reader);
        st.views.filter_columns = columns.to_vec();
        refresh_ids(&mut st);
        crate::panel::browser::rebuild_browser(&mut st, app);
    }
    (state, worker)
}

/// An ISO column lists the folder's values with their counts:
/// a click picks one alone and writes its range into the text, Shift
/// stretches the range, a value typed shows on the nearest the folder
/// has, a click on the value alone takes it off, and All takes the
/// range off with every other word kept.
#[test]
fn an_iso_column_picks_a_range_and_shows_a_typed_one() {
    let dir = scratch("iso-column");
    let app = crate::testing::window(0);
    // The columns are counted while their section is open.
    metadata_on_screen(&app);
    let (state, _worker) = columns_state(&app, &dir, &[Facet::Iso, Facet::Focal]);
    let iso = slot(Facet::Iso);
    let (name, rows) = column_at(&app, 0);
    assert_eq!(name, "ISO");
    let keys: Vec<&str> = rows.iter().map(|(_, k, _)| k.as_str()).collect();
    assert_eq!(keys, ["", "100", "3200", "6400"]);
    assert!(rows[0].2, "All on with nothing chosen");
    let (_, focal) = column_at(&app, 1);
    let words: Vec<&str> = focal.iter().skip(1).map(|(w, _, _)| w.as_str()).collect();
    assert_eq!(words, ["24 mm", "35 mm", "50 mm"]);

    app.global::<FilterState>()
        .invoke_value_clicked(iso, "3200".into(), false, false, false);
    assert_eq!(
        app.global::<FilterState>().get_text(),
        "iso>=3200 iso<=3200"
    );
    let (_, rows) = column_at(&app, 0);
    assert_eq!(on_keys(&rows), ["3200"]);
    assert!(!rows[0].2, "All off");
    assert!(app.global::<FilterState>().get_metadata_in_force());
    app.global::<FilterState>()
        .invoke_value_clicked(iso, "6400".into(), false, true, false);
    assert_eq!(
        app.global::<FilterState>().get_text(),
        "iso>=3200 iso<=6400"
    );
    assert_eq!(on_keys(&column_at(&app, 0).1), ["3200", "6400"]);

    // Typed, a value the folder lacks: on the nearest it has.
    app.global::<FilterState>()
        .invoke_text_edited("harbor iso:5000".into());
    assert_eq!(on_keys(&column_at(&app, 0).1), ["6400"]);
    // All: the range off, the word kept.
    app.global::<FilterState>()
        .invoke_value_clicked(iso, "".into(), false, false, false);
    assert_eq!(app.global::<FilterState>().get_text(), "harbor");
    assert!(column_at(&app, 0).1[0].2);
    // A value on alone, clicked again, comes off.
    app.global::<FilterState>()
        .invoke_value_clicked(iso, "100".into(), false, false, false);
    app.global::<FilterState>()
        .invoke_value_clicked(iso, "100".into(), false, false, false);
    assert_eq!(app.global::<FilterState>().get_text(), "harbor");
    state.borrow_mut().views.index_reader = None;
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// The Date column nests: years, newest first, each opening to
/// its months and a month to its days. A plain click picks a row
/// alone, a year or a month holding every day under it; another
/// plain click picks that one instead, and the same one again goes
/// back to All. Ctrl adds a row to the picks.
#[test]
fn the_date_column_nests_and_a_click_picks_one_row() {
    let dir = scratch("date-column");
    let app = crate::testing::window(0);
    // The columns are counted while their section is open.
    metadata_on_screen(&app);
    let (state, _worker) = columns_state(&app, &dir, &[Facet::Date, Facet::Camera]);
    let date = slot(Facet::Date);
    let keys = |app: &App| -> Vec<String> {
        column_at(app, 0)
            .1
            .into_iter()
            .skip(1)
            .map(|(_, k, _)| k)
            .collect()
    };
    let (name, _) = column_at(&app, 0);
    assert_eq!(name, "Date");
    assert_eq!(keys(&app), ["2026", "2024"], "years, shut");
    app.global::<FilterState>()
        .invoke_value_expanded(date, "2026".into());
    assert_eq!(keys(&app), ["2026", "2026-09", "2024"]);
    app.global::<FilterState>()
        .invoke_value_expanded(date, "2026-09".into());
    assert_eq!(
        keys(&app),
        ["2026", "2026-09", "2026-09-21", "2026-09-02", "2024"]
    );
    let words: Vec<String> = column_at(&app, 0)
        .1
        .into_iter()
        .map(|(w, _, _)| w)
        .collect();
    assert_eq!(words[2], "September");
    assert_eq!(words[3], "21 · Monday");
    // A year alone, then the other alone, then back to All.
    app.global::<FilterState>()
        .invoke_value_clicked(date, "2026".into(), false, false, false);
    assert_eq!(on_keys(&column_at(&app, 0).1), ["2026"]);
    let in_2026 = app.global::<FilterState>().get_shown();
    app.global::<FilterState>()
        .invoke_value_clicked(date, "2024".into(), false, false, false);
    assert_eq!(on_keys(&column_at(&app, 0).1), ["2024"]);
    assert!(
        app.global::<FilterState>().get_shown() < in_2026 + 2,
        "one year's frames"
    );
    app.global::<FilterState>()
        .invoke_value_clicked(date, "2024".into(), false, false, false);
    assert!(on_keys(&column_at(&app, 0).1).is_empty());
    // Ctrl adds: a day and the other year.
    app.global::<FilterState>()
        .invoke_value_clicked(date, "2026-09-21".into(), true, false, false);
    app.global::<FilterState>()
        .invoke_value_clicked(date, "2024".into(), true, false, false);
    assert_eq!(on_keys(&column_at(&app, 0).1), ["2026-09-21", "2024"]);
    // A pick the folder has no frame for (a saved filter's, another
    // folder's) is a row on with none, and All is off while it filters.
    app.global::<FilterState>()
        .invoke_value_clicked(date, "2019".into(), false, false, false);
    let rows = column_at(&app, 0).1;
    assert_eq!(on_keys(&rows), ["2019"]);
    assert!(!rows[0].2, "All off while 2019 filters");
    state.borrow_mut().views.index_reader = None;
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// Ctrl (Cmd on a Mac) picks a ranged column's values one by one, as
/// many as there are, and takes one back off; a plain click after
/// picks that value alone.
#[test]
fn ctrl_picks_any_number_of_a_ranged_columns_values() {
    let dir = scratch("focal-ctrl");
    let app = crate::testing::window(0);
    // The columns are counted while their section is open.
    metadata_on_screen(&app);
    let (state, _worker) = columns_state(&app, &dir, &[Facet::Iso, Facet::Focal]);
    let focal = slot(Facet::Focal);
    let keys: Vec<String> = column_at(&app, 1)
        .1
        .iter()
        .skip(1)
        .map(|(_, k, _)| k.clone())
        .collect();
    assert_eq!(keys.len(), 3);
    for (n, k) in keys.iter().enumerate() {
        app.global::<FilterState>().invoke_value_clicked(
            focal,
            k.as_str().into(),
            true,
            false,
            false,
        );
        assert_eq!(on_keys(&column_at(&app, 1).1), keys[..=n], "after {k}");
    }
    app.global::<FilterState>().invoke_value_clicked(
        focal,
        keys[1].as_str().into(),
        true,
        false,
        false,
    );
    assert_eq!(
        on_keys(&column_at(&app, 1).1),
        [keys[0].clone(), keys[2].clone()]
    );
    app.global::<FilterState>().invoke_value_clicked(
        focal,
        keys[1].as_str().into(),
        false,
        false,
        false,
    );
    assert_eq!(on_keys(&column_at(&app, 1).1), [keys[1].clone()]);
    state.borrow_mut().views.index_reader = None;
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// ISO and focal picks kept in a filter come back as the same picks,
/// not a range over the values between them, and the columns show
/// just those on; All takes one column's off.
#[test]
fn kept_iso_chips_show_on_in_the_column() {
    use crate::filter::SavedBar;
    let dir = scratch("kept-iso");
    let app = crate::testing::window(0);
    // The columns are counted while their section is open.
    metadata_on_screen(&app);
    let (state, _worker) = columns_state(&app, &dir, &[Facet::Iso, Facet::Focal]);
    let kept: filter::Saved = serde_json::from_str(
        r#"{"stars": 0, "exact": false, "flags": [], "labels": [], "text": "",
                "facets": {"iso": ["6400", "100"], "focal": ["50"]}}"#,
    )
    .unwrap();
    let read = kept.filter();
    app.global::<FilterState>()
        .set_text(read.text.clone().into());
    state.borrow_mut().views.filter = read;
    crate::panel::browser::rebuild_browser(&mut state.borrow_mut(), &app);
    assert_eq!(app.global::<FilterState>().get_text(), "");
    assert_eq!(on_keys(&column_at(&app, 0).1), ["100", "6400"]);
    assert_eq!(on_keys(&column_at(&app, 1).1), ["50"]);
    app.global::<FilterState>().invoke_value_clicked(
        slot(Facet::Iso),
        "".into(),
        false,
        false,
        false,
    );
    assert!(on_keys(&column_at(&app, 0).1).is_empty());
    assert_eq!(on_keys(&column_at(&app, 1).1), ["50"]);
    state.borrow_mut().views.index_reader = None;
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// The columns: a column's facet chosen from its menu, one
/// added (the first facet not shown), one removed, never the last;
/// a camera's value ticked as its chip was, Ctrl picking values one
/// by one, and All taking the facet off.
#[test]
fn columns_are_chosen_added_removed_and_tick_their_values() {
    let dir = scratch("columns");
    let app = crate::testing::window(0);
    // The columns are counted while their section is open.
    metadata_on_screen(&app);
    let (state, _worker) = columns_state(&app, &dir, &crate::panel::filter_columns::FIRST);
    let names = || -> Vec<String> {
        use slint::Model;
        app.global::<FilterState>()
            .get_columns()
            .iter()
            .map(|c| c.name.to_string())
            .collect()
    };
    assert_eq!(names(), ["Date", "Camera", "Lens", "Keyword"]);
    app.global::<FilterState>()
        .invoke_column_chosen(0, slot(Facet::Iso));
    assert_eq!(names(), ["ISO", "Camera", "Lens", "Keyword"]);
    app.global::<FilterState>().invoke_column_added();
    assert_eq!(names(), ["ISO", "Camera", "Lens", "Keyword", "File type"]);
    for _ in 0..6 {
        app.global::<FilterState>().invoke_column_removed(0);
    }
    assert_eq!(names(), ["File type"], "the last stays");
    app.global::<FilterState>()
        .invoke_column_chosen(0, slot(Facet::Camera));

    let camera = slot(Facet::Camera);
    let (_, rows) = column_at(&app, 0);
    let one = rows[1].1.clone();
    let count = |key: &str| -> i32 {
        use slint::Model;
        let col = app
            .global::<FilterState>()
            .get_columns()
            .row_data(0)
            .unwrap();
        col.chips.iter().find(|c| c.key == key).unwrap().count
    };
    let want = count(&one);
    app.global::<FilterState>().invoke_value_clicked(
        camera,
        one.clone().into(),
        false,
        false,
        false,
    );
    assert_eq!(
        state.borrow().views.filter.chosen(Facet::Camera),
        std::slice::from_ref(&one)
    );
    // Its count, and the frame the index has no row for yet, which a
    // facet does not hide.
    assert!(
        app.global::<FilterState>().get_shown() >= want,
        "{} {want}",
        app.global::<FilterState>().get_shown()
    );
    app.global::<FilterState>()
        .invoke_value_clicked(camera, "".into(), false, false, false);
    assert!(state.borrow().views.filter.chosen(Facet::Camera).is_empty());
    // Ctrl (Cmd on a Mac) picks values one by one, as a list's
    // non-adjacent choice does, and takes one back off.
    app.global::<FilterState>().invoke_value_clicked(
        camera,
        one.clone().into(),
        true,
        false,
        false,
    );
    assert_eq!(
        state.borrow().views.filter.chosen(Facet::Camera),
        std::slice::from_ref(&one)
    );
    app.global::<FilterState>().invoke_value_clicked(
        camera,
        one.clone().into(),
        true,
        false,
        false,
    );
    assert!(state.borrow().views.filter.chosen(Facet::Camera).is_empty());
    assert!(
        state
            .borrow()
            .views
            .filter
            .held_out(Facet::Camera)
            .is_empty()
    );
    state.borrow_mut().views.index_reader = None;
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// A pass over the window's own folder says how far it has got at
/// every batch, and each word puts the filter on the window again: the
/// filter's columns hold still through them, their rows and each row's
/// values the same models, so a column scrolled or a value under the
/// pointer is not made again at each word.
#[test]
fn a_pass_ticking_keeps_the_filter_columns_in_place() {
    let dir = scratch("columns-still");
    let app = crate::testing::window(0);
    // The columns are counted while their section is open.
    metadata_on_screen(&app);
    let (state, _worker) = columns_state(&app, &dir, &[Facet::Iso, Facet::Focal]);
    crate::STATE.with(|s| *s.borrow_mut() = Some(state.clone()));
    let store = app.global::<FilterState>();
    let columns = store.get_columns();
    assert_eq!(columns.row_count(), 2);
    let chips: Vec<_> = (0..2)
        .map(|i| columns.row_data(i).expect("a column").chips)
        .collect();
    let generation = state.borrow().views.index_generation;
    for done in 1..=4 {
        crate::library::told(
            &app,
            Told::Progress {
                generation,
                done,
                total: 8,
            },
        );
        crate::testing::settle(&app);
        let now = store.get_columns();
        assert!(now == columns, "word {done}: the columns' model kept");
        for (i, was) in chips.iter().enumerate() {
            assert!(
                now.row_data(i).expect("a column").chips == *was,
                "word {done}: column {i}'s values kept"
            );
        }
    }
    crate::STATE.with(|s| *s.borrow_mut() = None);
    state.borrow_mut().views.index_reader = None;
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// The Attribute section's Type menu and the Metadata column's
/// File type chips are one state: a pick in the menu is the chips'
/// state, and a chip pressed in the column is the menu's words.
#[test]
fn the_type_menu_and_the_file_type_column_show_one_state() {
    use crate::testing::{state_for, window};
    let dir = scratch("typemenu");
    let files = vec![dir.join("a.dng"), dir.join("b.tif"), dir.join("c.jpg")];
    write_mosaic_dng(&files[0], "RGGB");
    write_frame(&files[1], &R6, 1);
    image::RgbImage::from_pixel(4, 3, image::Rgb([90, 120, 150]))
        .save(&files[2])
        .unwrap();
    let app = window(0);
    let (state, _worker) = state_for(&app, files);
    crate::panel::browser::rebuild_browser(&mut state.borrow_mut(), &app);
    let store = app.global::<FilterState>();
    // The Raw chip of the column: on, held out.
    let raw = |state: &std::rc::Rc<crate::Shared>| {
        let row = facet_rows(&state.borrow())
            .into_iter()
            .find(|r| r.code == slot(Facet::Kind))
            .expect("a kind row");
        (0..row.chips.row_count())
            .filter_map(|i| row.chips.row_data(i))
            .find(|c| c.key == "raw")
            .map(|c| (c.on, c.out))
            .expect("a Raw chip")
    };
    assert_eq!(store.get_kind_label(), "All");
    assert_eq!(store.get_kind_current(), "");
    store.invoke_kind_picked("raw".into());
    assert_eq!(raw(&state), (true, false));
    assert_eq!(state.borrow().views.shown, [0]);
    assert_eq!(store.get_kind_label(), "Raw");
    store.invoke_kind_picked("!raw".into());
    assert_eq!(raw(&state), (false, true));
    assert_eq!(state.borrow().views.shown, [1, 2]);
    assert_eq!(store.get_kind_label(), "Not raw");
    // The column's chips, pressed: a set the menu has no name for,
    // then one it has.
    store.invoke_facet_toggled(slot(Facet::Kind), "jpeg".into(), false);
    assert_eq!(store.get_kind_current(), "mixed");
    assert_eq!(store.get_kind_label(), "Mixed");
    store.invoke_facet_toggled(slot(Facet::Kind), "raw".into(), true);
    assert_eq!(raw(&state), (false, false));
    assert_eq!(store.get_kind_current(), "jpeg");
    assert_eq!(store.get_kind_label(), "JPEG");
    assert!(store.get_attribute_in_force(), "the Attribute tab's dot");
    store.invoke_kind_picked("".into());
    assert_eq!(state.borrow().views.shown, [0, 1, 2]);
    assert_eq!(store.get_kind_label(), "All");
    let formats: Vec<String> = (0..store.get_kind_formats().row_count())
        .filter_map(|i| store.get_kind_formats().row_data(i))
        .map(|o| o.label.to_string())
        .collect();
    assert!(formats.starts_with(&["JPEG".to_string(), "PNG".into(), "TIFF".into()]));
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// Rating `=` with no stars lit filters to unrated frames, lights the
/// Attribute tab's indicator dot, and shows the Unrated label.
#[test]
fn unrated_rating_lights_attribute_tab_and_shows_label() {
    let dir = scratch("unrated-dot");
    let app = crate::testing::window(0);
    app.set_grid_open(true);
    app.set_filter_attribute_open(true);
    let (state, _worker) = columns_state(&app, &dir, &[Facet::Camera]);
    let store = app.global::<FilterState>();
    assert!(!store.get_attribute_in_force());
    store.invoke_exact_toggled();
    crate::testing::settle(&app);
    assert!(store.get_exact());
    assert!(
        store.get_attribute_in_force(),
        "Exact(0) Unrated lights the Attribute tab dot"
    );
    assert_eq!(
        crate::testing::count_id(&app, "Attributes::unrated-label"),
        1,
        "Unrated label visible when = 0"
    );
    assert!(
        !crate::testing::spoken(&app, "Unrated").is_empty(),
        "Unrated label carries the catalog wording"
    );
    store.invoke_exact_toggled();
    crate::testing::settle(&app);
    assert!(!store.get_attribute_in_force());
    assert_eq!(
        crate::testing::count_id(&app, "Attributes::unrated-label"),
        0
    );
    state.borrow_mut().views.index_reader = None;
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// Alt+click in a Metadata column excludes that value (sets `out` and
/// hides matching frames), and Alt+clicking it again clears it.
#[test]
fn alt_click_in_a_metadata_column_excludes_that_value() {
    use slint::Model;
    let dir = scratch("alt-exclude");
    let app = crate::testing::window(0);
    metadata_on_screen(&app);
    let (state, _worker) = columns_state(&app, &dir, &[Facet::Camera]);
    let camera = slot(Facet::Camera);
    let before = state.borrow().views.shown.len();
    let (_, rows) = column_at(&app, 0);
    let target = rows[1].1.clone();
    app.global::<FilterState>().invoke_value_clicked(
        camera,
        target.clone().into(),
        false,
        false,
        true,
    );
    assert!(state.borrow().views.shown.len() < before);
    assert!(
        state
            .borrow()
            .views
            .filter
            .held_out(Facet::Camera)
            .contains(&target)
    );
    let col = app
        .global::<FilterState>()
        .get_columns()
        .row_data(0)
        .unwrap();
    let chip = col.chips.iter().find(|c| c.key == target).unwrap();
    assert!(chip.out, "excluded row marked out");
    assert!(!chip.on);
    // Alt+click again un-excludes it.
    app.global::<FilterState>()
        .invoke_value_clicked(camera, target.into(), false, false, true);
    assert_eq!(state.borrow().views.shown.len(), before);
    state.borrow_mut().views.index_reader = None;
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// Date, ISO, and Focal length column counts narrow with the rest of
/// the active filter, matching Camera and Lens.
#[test]
fn date_iso_and_focal_counts_narrow_with_the_rest_of_the_filter() {
    use slint::Model;
    let dir = scratch("narrow-date-iso-focal");
    let app = crate::testing::window(0);
    metadata_on_screen(&app);
    let (state, _worker) = columns_state(
        &app,
        &dir,
        &[Facet::Camera, Facet::Date, Facet::Iso, Facet::Focal],
    );
    let sum_counts = |col_idx: usize| -> i32 {
        let col = app
            .global::<FilterState>()
            .get_columns()
            .row_data(col_idx)
            .unwrap();
        col.chips.iter().skip(1).map(|c| c.count).sum()
    };
    let (date_all, iso_all, focal_all) = (sum_counts(1), sum_counts(2), sum_counts(3));
    assert!(date_all > 0 && iso_all > 0 && focal_all > 0);
    // Filter to a single camera: Date, ISO, and Focal counts must narrow.
    let camera = slot(Facet::Camera);
    let target = column_at(&app, 0).1[1].1.clone();
    app.global::<FilterState>()
        .invoke_value_clicked(camera, target.into(), false, false, false);
    let shown = state.borrow().views.shown.len() as i32;
    let (date_after, iso_after, focal_after) = (sum_counts(1), sum_counts(2), sum_counts(3));
    assert!(shown < iso_all, "camera filter narrows the set");
    assert!(
        date_after > 0 && date_after < date_all,
        "Date counts narrow ({date_after} < {date_all})"
    );
    assert!(
        iso_after > 0 && iso_after < iso_all,
        "ISO counts narrow ({iso_after} < {iso_all})"
    );
    assert!(
        focal_after > 0 && focal_after < focal_all,
        "Focal counts narrow ({focal_after} < {focal_all})"
    );
    assert_eq!(date_after, iso_after);
    assert_eq!(iso_after, focal_after);
    state.borrow_mut().views.index_reader = None;
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// What the narrowed counts cost the window's thread over a big
/// library: the Date, ISO, and Focal length columns' three queries over
/// 100,000 indexed frames, each the best of three after one that warms
/// the statements. Read on the window's thread, as they first were, the
/// refresh took about 225 ms and the queries alone 126 ms (2026-12-12,
/// the dev profile: SQLite optimized, our crates not), so they are read
/// off it: 129 ms there, and 31 ms left on the window's thread for the
/// pass over the frames that says which rows to count, the pass
/// `facet_rows` makes for the other facets too. Printed for the record;
/// asserted loosely, since a loaded machine moves it. Ignored, as it
/// writes 100,000 rows: run it with
/// `cargo test -p greycard-ui --bin greycard-ui -- --ignored --nocapture
/// narrowed_counts_over`. The rows go in by SQL: the library has no way
/// to add one but a pass over a file it reads.
#[test]
#[ignore = "a measurement over 100,000 rows; run by hand"]
fn narrowed_counts_over_a_hundred_thousand_frames_cost_the_refresh() {
    const N: usize = 100_000;
    let dir = scratch("narrowed-100k");
    let db = dir.join("library.sqlite");
    drop(Library::open(&db).unwrap());
    let folder = dir.join("shoot");
    let files: Vec<PathBuf> = (0..N)
        .map(|i| folder.join(format!("IMG_{i:06}.CR3")))
        .collect();
    {
        let mut conn = rusqlite::Connection::open(&db).unwrap();
        let tx = conn.transaction().unwrap();
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO files (id, path, folder, folder_text, name, size, mtime, hash, \
                     camera, lens, iso, focal, taken) VALUES (?, ?, ?, ?, ?, 0, 0, ?, ?, ?, ?, ?, ?)",
                )
                .unwrap();
            let folder_bytes = folder.as_os_str().as_encoded_bytes().to_vec();
            for (i, path) in files.iter().enumerate() {
                // Scattered over three years, a few bodies, lenses, and
                // the stops a working library has.
                let s = (i as u64).wrapping_mul(2_654_435_761) % (3 * 31_536_000);
                let taken = format!(
                    "{}-{:02}-{:02} {:02}:{:02}:00",
                    2024 + s / 31_536_000,
                    1 + s / 2_628_000 % 12,
                    1 + s / 86_400 % 28,
                    s / 3600 % 24,
                    s / 60 % 60
                );
                stmt.execute(rusqlite::params![
                    i as i64 + 1,
                    path.as_os_str().as_encoded_bytes(),
                    &folder_bytes,
                    folder.to_string_lossy(),
                    path.file_name().unwrap().to_string_lossy(),
                    format!("{i:x}"),
                    ["Canon EOS R5", "Canon EOS R6", "Sony ILCE-7M4", "Nikon Z 8"][i % 4],
                    [
                        "RF24-70mm F2.8",
                        "RF85mm F1.2",
                        "FE 35mm F1.4",
                        "Z 70-200mm f/2.8"
                    ][i % 4],
                    [100, 200, 400, 800, 1600, 3200, 6400, 12800][i * 7 % 8],
                    [24.0, 35.0, 50.0, 70.0, 85.0, 105.0, 135.0, 200.0, 23.9][i * 5 % 9],
                    taken,
                ])
                .unwrap();
            }
        }
        tx.commit().unwrap();
        conn.execute_batch("ANALYZE").unwrap();
    }
    let app = crate::testing::window(0);
    let mut st = State::empty(files, &app);
    st.sidecars = vec![Sidecar::default(); N].into();
    st.views.index_reader = Some(Library::open_read_only(&db).unwrap());
    st.views.index_ids = (1..=N as i64).map(Some).collect();
    let best = |f: &mut dyn FnMut() -> f64| {
        f();
        (0..3).map(|_| f()).fold(f64::INFINITY, f64::min)
    };
    // On the window's thread, as a window with no index path reads them.
    let here = best(&mut || {
        st.views.narrowed.borrow_mut().stale();
        let t = Instant::now();
        let n: usize = NARROWED
            .iter()
            .map(|f| narrowed_values(&st, *f).len())
            .sum();
        assert!(n > 0, "the columns have values");
        t.elapsed().as_secs_f64() * 1e3
    });
    // Off it: what the window's thread still does to ask, and the read.
    st.views.index_path = Some(db.clone());
    let sent =
        || -> Vec<NarrowedRead> { NARROWED_SENT.with(|s| s.borrow_mut().drain(..).collect()) };
    let mut off = 0.0;
    let asking = best(&mut || {
        // Past the pause after the last landing, as a pass's next word.
        st.views.narrowed.borrow().cool.stop();
        st.views.narrowed.borrow_mut().stale();
        let t = Instant::now();
        want_narrowed(&st, Some(&app));
        let asked = t.elapsed().as_secs_f64() * 1e3;
        let reads = sent();
        assert_eq!(reads.len(), 1);
        for read in reads {
            let landed = read.run();
            off = landed.seconds * 1e3;
            land_narrowed(&st, &app, landed);
        }
        asked
    });
    assert!(!narrowed_values(&st, Facet::Iso).is_empty(), "landed");
    want_narrowed(&st, Some(&app));
    assert!(sent().is_empty(), "held: nothing asked again");
    eprintln!(
        "{N} frames, the narrowed counts (Date, ISO, Focal length, Camera, Lens, \
         Style): {here:.1} ms on the window's thread; read off it, {asking:.1} ms on it \
         to ask and {off:.1} ms on the reading thread"
    );
    assert!(asking < here, "{asking} ms to ask, {here} ms to read");
    st.views.index_reader = None;
    drop(st);
    crate::testing::remove_dir_retry(&dir);
}

/// A window over [`folder`] whose narrowed counts are read off its
/// thread, as a running window's are: the index's path known, the
/// Metadata section open on `columns`, and the state the one a pause's
/// end finds. Nothing is read yet.
fn threaded_state(
    app: &App,
    dir: &Path,
    columns: &[Facet],
) -> (
    std::rc::Rc<crate::Shared>,
    std::rc::Rc<crate::worker::Worker>,
) {
    metadata_on_screen(app);
    let (files, sidecars, reader) = folder(dir);
    let (state, worker) = crate::testing::state_for(app, files);
    {
        let mut st = state.borrow_mut();
        st.sidecars = sidecars.into();
        st.views.index_reader = Some(reader);
        st.views.index_path = Some(dir.join("index").join("library.sqlite"));
        st.views.filter_columns = columns.to_vec();
        refresh_ids(&mut st);
    }
    crate::STATE.with(|s| *s.borrow_mut() = Some(state.clone()));
    (state, worker)
}

/// The window's filter shown again, as a refresh shows it.
fn show_filter_now(state: &std::rc::Rc<crate::Shared>, app: &App) {
    crate::panel::cull::show_filter(&state.borrow(), app);
}

/// The values of the column at `place`, All aside.
fn values_at(app: &App, place: usize) -> Vec<String> {
    column_at(app, place).1[1..]
        .iter()
        .map(|(_, k, _)| k.clone())
        .collect()
}

fn end_threaded(state: std::rc::Rc<crate::Shared>, dir: &Path) {
    let _ = land_narrowed_sent(&state, &crate::testing::window(0));
    crate::STATE.with(|s| *s.borrow_mut() = None);
    state.borrow_mut().views.index_reader = None;
    drop(state);
    crate::testing::remove_dir_retry(dir);
}

/// Read off the window's thread, a column has no values until its read
/// lands, and then the folder's; a refresh over the same filter and
/// index asks nothing again.
#[test]
fn narrowed_columns_are_blank_until_their_read_lands() {
    let dir = scratch("narrowed-blank");
    let app = crate::testing::window(0);
    let (state, _worker) = threaded_state(&app, &dir, &[Facet::Iso]);
    show_filter_now(&state, &app);
    assert!(values_at(&app, 0).is_empty(), "nothing before the read");
    assert_eq!(narrowed_sent(), 1);
    assert_eq!(land_narrowed_sent(&state, &app), 1);
    assert_eq!(
        values_at(&app, 0),
        ["100", "3200", "6400"],
        "the folder's, landed"
    );
    assert_eq!(narrowed_sent(), 0, "nothing more to ask");
    show_filter_now(&state, &app);
    assert_eq!(narrowed_sent(), 0, "held: nothing asked");
    end_threaded(state, &dir);
}

/// The Camera column is counted off the window's thread as Date, ISO,
/// and Focal length are: blank until the folder's read lands, and on a
/// filter changed, the counts held kept until the new read lands, with
/// no query made on the window's thread. While the first read is out
/// the note under the tabs does not say the files have no EXIF.
#[test]
fn the_camera_column_is_counted_off_the_windows_thread() {
    let dir = scratch("narrowed-camera");
    let app = crate::testing::window(0);
    let (state, _worker) = threaded_state(&app, &dir, &[Facet::Camera]);
    // No keyword row: the camera's would be the only one the note has.
    for s in &mut state.borrow_mut().sidecars {
        s.meta.set_keywords(Vec::new());
    }
    let sorted = |mut v: Vec<String>| {
        v.sort();
        v
    };
    let note = || app.global::<FilterState>().get_facet_note().to_string();
    show_filter_now(&state, &app);
    assert!(values_at(&app, 0).is_empty(), "nothing before the read");
    assert_eq!(narrowed_sent(), 1);
    assert_eq!(note(), "", "no word of missing EXIF while the read is out");
    assert_eq!(land_narrowed_sent(&state, &app), 1);
    assert_eq!(
        sorted(values_at(&app, 0)),
        ["Canon EOS R5", "Canon EOS R6 Mark II", "Sony ILCE-7M4"],
        "the folder's, landed"
    );
    assert_eq!(note(), "");
    // Three stars or more: the R6 rated 3 and the R5 rated 4.
    state.borrow_mut().views.filter.stars = filter::Stars::AtLeast(3);
    show_filter_now(&state, &app);
    assert_eq!(
        sorted(values_at(&app, 0)),
        ["Canon EOS R5", "Canon EOS R6 Mark II", "Sony ILCE-7M4"],
        "the counts held, until the new ones land"
    );
    assert_eq!(narrowed_sent(), 1);
    assert_eq!(land_narrowed_sent(&state, &app), 1);
    assert_eq!(
        sorted(values_at(&app, 0)),
        ["Canon EOS R5", "Canon EOS R6 Mark II"],
        "narrowed by the stars"
    );
    assert_eq!(narrowed_sent(), 0, "nothing more to ask");
    end_threaded(state, &dir);
}

/// With only the keyword's and the kind's columns shown the EXIF's
/// counts are not asked for, so nothing is known of the EXIF: a folder
/// of raws that have it, and no keywords, gets no word of missing EXIF.
#[test]
fn no_exif_column_shown_says_nothing_of_missing_exif() {
    let dir = scratch("narrowed-none-shown");
    let app = crate::testing::window(0);
    let (state, _worker) = threaded_state(&app, &dir, &[Facet::Keyword, Facet::Kind]);
    for s in &mut state.borrow_mut().sidecars {
        s.meta.set_keywords(Vec::new());
    }
    show_filter_now(&state, &app);
    assert_eq!(narrowed_sent(), 0, "no EXIF column: nothing asked");
    assert_eq!(app.global::<FilterState>().get_facet_note(), "");
    end_threaded(state, &dir);
}

/// An indexed folder whose files carry no EXIF still produces a
/// single-chip GPS data row ("No GPS data"), marked inert. Landing
/// that read off the window's thread leaves the missing-EXIF note in
/// place rather than hiding it behind the inert row.
#[test]
fn an_inert_gps_row_does_not_hide_the_missing_exif_note() {
    let dir = scratch("narrowed-inert-gps");
    let files = vec![dir.join("a.jpg"), dir.join("b.jpg")];
    for p in &files {
        std::fs::write(p, greycard_core::testing::exports::plain_jpeg()).unwrap();
    }
    let db = dir.join("index").join("library.sqlite");
    {
        let mut lib = Library::open(&db).unwrap();
        lib.index_folder(&dir, &mut |_| {}).unwrap();
    }
    let app = crate::testing::window(0);
    metadata_on_screen(&app);
    let (state, _worker) = crate::testing::state_for(&app, files);
    {
        let mut st = state.borrow_mut();
        st.sidecars = vec![Sidecar::default(); 2].into();
        st.views.index_reader = Some(Library::open_read_only(&db).unwrap());
        st.views.index_path = Some(db);
        st.views.filter_columns = vec![Facet::Gps];
        refresh_ids(&mut st);
    }
    crate::STATE.with(|s| *s.borrow_mut() = Some(state.clone()));
    show_filter_now(&state, &app);
    assert_eq!(narrowed_sent(), 1);
    assert_eq!(land_narrowed_sent(&state, &app), 1);
    let gps = narrowed_rows(&state.borrow())
        .into_iter()
        .find(|r| r.code == slot(Facet::Gps))
        .expect("a GPS data row");
    assert!(gps.inert, "every frame has no position");
    assert_eq!(
        app.global::<FilterState>().get_facet_note(),
        "No camera, lens, or date in these files' EXIF"
    );
    end_threaded(state, &dir);
}

/// A filter changed while a read is out sends nothing more then, and
/// exactly one read when the first lands.
#[test]
fn a_filter_changed_under_a_read_asks_once_on_its_landing() {
    let dir = scratch("narrowed-filter");
    let app = crate::testing::window(0);
    let (state, _worker) = threaded_state(&app, &dir, &[Facet::Iso]);
    show_filter_now(&state, &app);
    assert_eq!(narrowed_sent(), 1);
    state.borrow_mut().views.filter.text = "camera:R5".into();
    show_filter_now(&state, &app);
    show_filter_now(&state, &app);
    assert_eq!(narrowed_sent(), 1, "one read out at a time");
    assert_eq!(land_narrowed_sent(&state, &app), 1);
    assert_eq!(narrowed_sent(), 1, "asked again at the landing");
    assert_eq!(land_narrowed_sent(&state, &app), 1);
    assert_eq!(values_at(&app, 0), ["100"], "the R5's alone");
    assert_eq!(narrowed_sent(), 0);
    end_threaded(state, &dir);
}

/// Another folder opened: the counts held are never drawn over it, and
/// a read out for the folder before lands on nothing, one read for the
/// new folder asked in its place.
#[test]
fn another_folders_counts_are_never_shown() {
    let dir = scratch("narrowed-scope");
    let app = crate::testing::window(0);
    let (state, worker) = threaded_state(&app, &dir, &[Facet::Iso]);
    show_filter_now(&state, &app);
    land_narrowed_sent(&state, &app);
    assert_eq!(values_at(&app, 0), ["100", "3200", "6400"]);
    // A folder of one R5 beside it, in the same index.
    let other = dir.join("other");
    std::fs::create_dir_all(&other).unwrap();
    let frame = other.join("x.tif");
    write_frame(&frame, &R5, 9);
    let mut writer = Library::open(&dir.join("index").join("library.sqlite")).unwrap();
    writer.index_folder(&other, &mut |_| {}).unwrap();
    drop(writer);
    // A read out for the first folder when the other opens.
    state.borrow_mut().views.filter.text = "camera:R6".into();
    show_filter_now(&state, &app);
    assert_eq!(narrowed_sent(), 1);
    let held = vec![crate::rows::from_disk(&frame, None, &Default::default())];
    crate::panel::browser::open_loaded(&state, &app, &worker, vec![frame], held, false, 0);
    state.borrow_mut().views.filter.text = String::new();
    show_filter_now(&state, &app);
    assert!(
        values_at(&app, 0).is_empty(),
        "the first folder's not drawn"
    );
    // The first folder's read, dropped, and one for the other under
    // the filter as it was when it opened; its landing asks once more.
    assert_eq!(land_narrowed_sent(&state, &app), 2);
    assert_eq!(land_narrowed_sent(&state, &app), 1);
    assert_eq!(values_at(&app, 0), ["100"], "the other folder's alone");
    assert_eq!(narrowed_sent(), 0);
    end_threaded(state, &dir);
}

/// The ids of the open folder moving under the counts, as a first pass
/// indexes it batch by batch or a frame leaves the list, keeps the
/// counts held on screen, and the read for them waits out the pause.
#[test]
fn ids_moving_in_the_open_folder_keep_the_counts_shown() {
    let dir = scratch("narrowed-ids");
    let app = crate::testing::window(0);
    let (state, _worker) = threaded_state(&app, &dir, &[Facet::Iso]);
    show_filter_now(&state, &app);
    land_narrowed_sent(&state, &app);
    assert_eq!(values_at(&app, 0), ["100", "3200", "6400"]);
    state.borrow_mut().views.index_ids[3] = None;
    show_filter_now(&state, &app);
    assert_eq!(values_at(&app, 0), ["100", "3200", "6400"], "still shown");
    assert_eq!(narrowed_sent(), 0, "held through the pause");
    i_slint_backend_testing::mock_elapsed_time(NARROWED_COOL * 2);
    slint::platform::update_timers_and_animations();
    assert_eq!(narrowed_sent(), 1, "read at the pause's end");
    land_narrowed_sent(&state, &app);
    assert_eq!(values_at(&app, 0), ["100", "6400"], "the A7 gone");
    end_threaded(state, &dir);
}

/// The index moving under the counts (a pass's word) has them read
/// again, but not sooner than the pause after the last landing; the
/// pause's end asks for it.
#[test]
fn the_index_moving_rereads_after_the_pause() {
    let dir = scratch("narrowed-epoch");
    let app = crate::testing::window(0);
    let (state, _worker) = threaded_state(&app, &dir, &[Facet::Iso]);
    show_filter_now(&state, &app);
    land_narrowed_sent(&state, &app);
    state.borrow().views.narrowed.borrow_mut().stale();
    show_filter_now(&state, &app);
    assert_eq!(narrowed_sent(), 0, "held through the pause");
    i_slint_backend_testing::mock_elapsed_time(NARROWED_COOL / 2);
    slint::platform::update_timers_and_animations();
    assert_eq!(narrowed_sent(), 0);
    i_slint_backend_testing::mock_elapsed_time(NARROWED_COOL);
    slint::platform::update_timers_and_animations();
    assert_eq!(narrowed_sent(), 1, "asked at the pause's end");
    land_narrowed_sent(&state, &app);
    i_slint_backend_testing::mock_elapsed_time(NARROWED_COOL * 2);
    slint::platform::update_timers_and_animations();
    assert_eq!(narrowed_sent(), 0, "the index unmoved: nothing more");
    end_threaded(state, &dir);
}

/// A Date value held out with Alt is still held out, and drawn so, when
/// the read its click sent lands.
#[test]
fn a_date_held_out_stays_out_through_a_landing() {
    use slint::Model;
    let dir = scratch("narrowed-alt");
    let app = crate::testing::window(0);
    let (state, _worker) = threaded_state(&app, &dir, &[Facet::Date]);
    show_filter_now(&state, &app);
    land_narrowed_sent(&state, &app);
    let year = values_at(&app, 0)[0].clone();
    app.global::<FilterState>().invoke_value_clicked(
        slot(Facet::Date),
        year.clone().into(),
        false,
        false,
        true,
    );
    land_narrowed_sent(&state, &app);
    assert!(
        state
            .borrow()
            .views
            .filter
            .held_out(Facet::Date)
            .contains(&year)
    );
    let col = app
        .global::<FilterState>()
        .get_columns()
        .row_data(0)
        .unwrap();
    let chip = col.chips.iter().find(|c| c.key == year).expect("its row");
    assert!(chip.out && !chip.on, "held out after the landing");
    end_threaded(state, &dir);
}

/// A read that fails leaves the columns as they were and is tried once
/// more at the pause's end; a second failure waits for the next refresh.
#[test]
fn a_failed_read_is_tried_once_more() {
    let dir = scratch("narrowed-failed");
    let app = crate::testing::window(0);
    let (state, _worker) = threaded_state(&app, &dir, &[Facet::Iso]);
    state.borrow_mut().views.index_path = Some(dir.join("gone").join("library.sqlite"));
    let pause = || {
        i_slint_backend_testing::mock_elapsed_time(NARROWED_COOL * 2);
        slint::platform::update_timers_and_animations();
    };
    show_filter_now(&state, &app);
    assert_eq!(land_narrowed_sent(&state, &app), 1);
    assert!(values_at(&app, 0).is_empty());
    pause();
    assert_eq!(narrowed_sent(), 1, "tried once more");
    assert_eq!(land_narrowed_sent(&state, &app), 1);
    pause();
    assert_eq!(narrowed_sent(), 0, "then left to the next refresh");
    // A refresh's read starts again: its failure is tried once more.
    show_filter_now(&state, &app);
    assert_eq!(land_narrowed_sent(&state, &app), 1);
    pause();
    assert_eq!(narrowed_sent(), 1, "a refresh's failure tried again");
    land_narrowed_sent(&state, &app);
    state.borrow_mut().views.index_path = Some(dir.join("index").join("library.sqlite"));
    show_filter_now(&state, &app);
    assert_eq!(land_narrowed_sent(&state, &app), 1);
    assert_eq!(values_at(&app, 0), ["100", "3200", "6400"]);
    end_threaded(state, &dir);
}

/// The Metadata section on screen: the grid open, with its set's
/// Metadata open, so the columns are counted.
fn metadata_on_screen(app: &crate::App) {
    app.set_grid_open(true);
    app.set_filter_metadata_open(true);
}

/// The walks in the queue: a root no walk had reached goes ahead of the
/// re-walks of those walked before, behind those like it asked for
/// before it; roots added go ahead of all of them in the order added;
/// a root back waits behind the roots never walked (issue 389).
#[test]
fn roots_never_walked_queue_ahead_of_the_re_walks_in_their_order() {
    let root = |n: &str| PathBuf::from(format!("/r/{n}"));
    let (open, a, b, c, d, back) = (
        root("open"),
        root("a"),
        root("b"),
        root("c"),
        root("d"),
        root("back"),
    );
    let mut fresh = Vec::new();
    let mut q: VecDeque<Background> = VecDeque::new();
    // The launch's order: the open folder's root first, walked before.
    queue(&mut q, Background::Root(open.clone()));
    queue_fresh(&mut q, &mut fresh, a.clone());
    queue_fresh(&mut q, &mut fresh, b.clone());
    // Asked again: not doubled, and not moved.
    queue_fresh(&mut q, &mut fresh, a.clone());
    queue(&mut q, Background::Change(Change::Folder(open.join("x"))));
    queue_back(&mut q, &fresh, back.clone());
    queue_fresh(&mut q, &mut fresh, c.clone());
    assert_eq!(
        Vec::from(q.clone()),
        vec![
            Background::Change(Change::Folder(open.join("x"))),
            Background::Root(a.clone()),
            Background::Root(b.clone()),
            Background::Root(c.clone()),
            Background::Change(Change::Tree(back.clone())),
            Background::Root(open.clone()),
        ]
    );
    // No root waiting that no walk had reached: a root back goes where
    // the watcher's passes go.
    let mut q: VecDeque<Background> = VecDeque::new();
    queue(&mut q, Background::Root(open.clone()));
    queue_back(&mut q, &[], back.clone());
    assert_eq!(
        Vec::from(q),
        vec![
            Background::Change(Change::Tree(back)),
            Background::Root(open)
        ]
    );
    // Added in one ask: ahead in the order added.
    let mut q: VecDeque<Background> = VecDeque::new();
    queue(&mut q, Background::Root(a.clone()));
    for job in [Background::Root(c.clone()), Background::Root(d.clone())]
        .into_iter()
        .rev()
    {
        queue_ahead(&mut q, job);
    }
    assert_eq!(
        Vec::from(q),
        vec![
            Background::Root(c),
            Background::Root(d),
            Background::Root(a)
        ]
    );
}

/// Four roots and a library: `open` walked before, the others never.
/// Its rows are there either way; `marked`, its walk is marked whole as
/// a walk's landing marks it, else it is a library from before the marks.
fn roots_walked_and_not(
    what: &str,
    guard: Guard,
    marked: bool,
) -> (
    crate::testing::Scratch,
    [PathBuf; 4],
    Indexer,
    mpsc::Receiver<Told>,
) {
    let dir = scratch(what);
    let at = dunce::canonicalize(&*dir).unwrap();
    let roots = ["open", "first", "far", "next"].map(|n| at.join(n));
    for (i, root) in roots.iter().enumerate() {
        for (j, folder) in ["day", "more"].into_iter().enumerate() {
            std::fs::create_dir_all(root.join(folder)).unwrap();
            write_frame(
                &root.join(folder).join("x.tif"),
                &R6,
                (2 * i + j) as u16 + 1,
            );
        }
    }
    let path = dir.join("data").join("library.sqlite");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut lib = Library::open(&path).unwrap();
    lib.index_tree(&roots[0], &mut |_| {}).unwrap();
    if marked {
        lib.mark_walked_whole(&roots[0]).unwrap();
    }
    drop(lib);
    let (tx, rx) = mpsc::channel();
    let indexer = Indexer::start_with(
        path,
        move |told| {
            let _ = tx.send(told);
        },
        guard,
    )
    .expect("the indexer starts");
    wait_for(&rx, &|t| matches!(t, Told::Opened(_)));
    (dir, roots, indexer, rx)
}

/// The launch's walks in the order they land, the skipped among them.
fn walks_landed(rx: &mpsc::Receiver<Told>, n: usize) -> Vec<(PathBuf, bool)> {
    (0..n)
        .map(|_| {
            match wait_for(rx, &|t| {
                matches!(t, Told::Skipped { .. } | Told::Background { .. })
            }) {
                Told::Skipped { root, .. } => (root, false),
                Told::Background { path, error, .. } => {
                    assert_eq!(error, None);
                    (path, true)
                }
                _ => unreachable!(),
            }
        })
        .collect()
}

/// The open folder under a root walked before (a large share): its
/// folder pass still first, then the roots no walk had reached, in the
/// launch's order, one that does not answer skipped and the next walked
/// all the same, and the open folder's root's re-walk last (issue 389).
#[test]
fn the_launch_walks_roots_never_walked_before_the_open_folders_root() {
    let guard = Guard {
        answers: Box::new(|root| !root.ends_with("far")),
        ..Guard::default()
    };
    let (dir, [open, first, far, next], indexer, rx) =
        roots_walked_and_not("never-walked-first", guard, true);
    indexer.folders(vec![open.join("day")], 1);
    indexer.launch(
        vec![open.clone(), first.clone(), far.clone(), next.clone()],
        Vec::new(),
    );
    let told = wait_for(&rx, &|t| {
        matches!(
            t,
            Told::Indexed { .. } | Told::Skipped { .. } | Told::Background { .. }
        )
    });
    assert!(
        matches!(told, Told::Indexed { .. }),
        "the open folder first: {told:?}"
    );
    assert_eq!(
        walks_landed(&rx, 4),
        [(first, true), (far, false), (next, true), (open, true)]
    );
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// The open folder under a root no walk had reached: listed first, and
/// the rows its pass wrote do not put its root behind the others never
/// walked; it is walked first of them, as the launch asks.
#[test]
fn the_open_folders_root_never_walked_stays_first() {
    let (dir, [walked, opened, _, next], indexer, rx) =
        roots_walked_and_not("open-never-walked", Guard::default(), true);
    indexer.folders(vec![opened.join("day")], 1);
    let told = wait_for(&rx, &|t| matches!(t, Told::Indexed { .. }));
    assert!(matches!(told, Told::Indexed { .. }));
    indexer.launch(
        vec![opened.clone(), walked.clone(), next.clone()],
        Vec::new(),
    );
    assert_eq!(
        walks_landed(&rx, 3),
        [(opened, true), (next, true), (walked, true)]
    );
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// The library's path in [`roots_walked_and_not`]'s scratch folder.
fn library_in(dir: &Path) -> PathBuf {
    dir.join("data").join("library.sqlite")
}

/// The reporter's case: folders under a root browsed in a session that
/// ended before its walk landed wrote rows, and no mark. At the next
/// launch the root is still walked ahead of the re-walk (issue 389).
#[test]
fn a_root_with_rows_from_folder_passes_alone_is_still_walked_first() {
    let (dir, [open, first, _, next], indexer, rx) =
        roots_walked_and_not("rows-not-walked", Guard::default(), true);
    indexer.stop(Duration::from_secs(20));
    {
        let mut lib = Library::open(&library_in(&dir)).unwrap();
        for folder in ["day", "more"] {
            lib.index_folder(&first.join(folder), &mut |_| {}).unwrap();
        }
    }
    let (tx, rx2) = mpsc::channel();
    drop(rx);
    let indexer = Indexer::start_with(
        library_in(&dir),
        move |told| {
            let _ = tx.send(told);
        },
        Guard::default(),
    )
    .expect("the indexer starts");
    wait_for(&rx2, &|t| matches!(t, Told::Opened(_)));
    indexer.launch(vec![open.clone(), first.clone(), next.clone()], Vec::new());
    assert_eq!(
        walks_landed(&rx2, 3),
        [
            (first.clone(), true),
            (next.clone(), true),
            (open.clone(), true)
        ]
    );
    indexer.stop(Duration::from_secs(20));
    let mut lib = Library::open(&library_in(&dir)).unwrap();
    for root in [&open, &first, &next] {
        assert!(lib.walked_whole(root).unwrap(), "{}", root.display());
    }
    drop(lib);
    crate::testing::remove_dir_retry(&dir);
}

/// A walk cut short (the editor quit while it ran) leaves no mark; one
/// that landed whole before it does.
#[test]
fn a_walk_cut_short_leaves_no_mark() {
    let released = Arc::new(AtomicBool::new(false));
    let let_go = released.clone();
    let entered = Arc::new(AtomicBool::new(false));
    let reached = entered.clone();
    let guard = Guard {
        answers: Box::new(|_| true),
        each_file: Some(Arc::new(move |file: &Path| {
            let held = file.components().any(|c| c.as_os_str() == "next");
            if held {
                reached.store(true, Ordering::SeqCst);
            }
            while held && !let_go.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
        })),
        ..Guard::default()
    };
    let (dir, [_, first, _, next], indexer, rx) = roots_walked_and_not("cut-short", guard, true);
    indexer.launch(vec![first.clone(), next.clone()], Vec::new());
    assert_eq!(walks_landed(&rx, 1), [(first.clone(), true)]);
    // Quit once `next`'s walk is held at its first file, so it is cut.
    let until = Instant::now() + Duration::from_secs(20);
    while !entered.load(Ordering::SeqCst) {
        assert!(Instant::now() < until, "next's walk never began");
        std::thread::sleep(Duration::from_millis(5));
    }
    indexer.stop(Duration::from_secs(20));
    released.store(true, Ordering::SeqCst);
    let mut lib = Library::open(&library_in(&dir)).unwrap();
    assert!(lib.walked_whole(&first).unwrap());
    assert!(!lib.walked_whole(&next).unwrap());
    drop(lib);
    crate::testing::remove_dir_retry(&dir);
}

/// A library from before the marks: at its first launch its roots with
/// rows are marked walked, so the one walked before keeps its place
/// behind those never walked; the seeding is not done again.
#[test]
fn a_library_from_before_the_marks_is_seeded_from_its_rows() {
    let (dir, roots, indexer, rx) = roots_walked_and_not("seeded", Guard::default(), false);
    let [open, first, far, next] = roots.clone();
    indexer.seed_walked(roots.to_vec());
    indexer.launch(
        vec![open.clone(), first.clone(), far.clone(), next.clone()],
        Vec::new(),
    );
    assert_eq!(
        walks_landed(&rx, 4),
        [
            (first.clone(), true),
            (far.clone(), true),
            (next.clone(), true),
            (open.clone(), true)
        ]
    );
    indexer.stop(Duration::from_secs(20));
    let mut lib = Library::open(&library_in(&dir)).unwrap();
    lib.forget_walked_whole(&open).unwrap();
    assert_eq!(
        lib.seed_walked_whole(&roots).unwrap(),
        None,
        "once a library"
    );
    assert!(!lib.walked_whole(&open).unwrap());
    drop(lib);
    crate::testing::remove_dir_retry(&dir);
}

/// A root taken out of the library and added again is walked as one never
/// walked: its mark goes with it, and the launch's order puts it first.
#[test]
fn a_root_taken_out_loses_its_mark() {
    let (dir, [open, first, _, _], indexer, rx) =
        roots_walked_and_not("taken-out", Guard::default(), true);
    indexer.forget_pending_under(open.clone());
    indexer.launch(vec![open.clone(), first.clone()], Vec::new());
    assert_eq!(
        walks_landed(&rx, 2),
        [(open.clone(), true), (first.clone(), true)]
    );
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A root added in the first session of a build with the marks, before
/// the launch's seed comes: the rows its folders' passes wrote do not get
/// it marked walked; the root with rows from before is.
#[test]
fn a_root_added_before_the_seed_is_not_marked_from_its_rows() {
    let (dir, [open, first, _, _], indexer, rx) =
        roots_walked_and_not("added-before-seed", Guard::default(), false);
    // Held: the added root's walk does not land and mark it.
    indexer.hold(true);
    indexer.added(vec![first.clone()]);
    indexer.folders(vec![first.join("day")], 1);
    let told = wait_for(&rx, &|t| matches!(t, Told::Indexed { .. }));
    assert!(matches!(told, Told::Indexed { .. }));
    indexer.seed_walked(vec![open.clone(), first.clone()]);
    // A folder's pass asked after it, and landed: the seed, taken in the
    // order asked, is done before the stop, which drops what waits.
    indexer.folders(vec![open.join("day")], 2);
    wait_for(&rx, &|t| matches!(t, Told::Indexed { .. }));
    indexer.stop(Duration::from_secs(20));
    let mut lib = Library::open(&library_in(&dir)).unwrap();
    assert!(lib.walked_whole(&open).unwrap());
    assert!(!lib.walked_whole(&first).unwrap());
    drop(lib);
    crate::testing::remove_dir_retry(&dir);
}
