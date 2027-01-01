use std::cell::RefCell;

use super::*;
use crate::panel::assets::land_next;
use crate::panel::assets::show_looks;
use crate::panel::look_remove::list_in;
use crate::testing::LooksHere;
use crate::testing::{LOOK_STORE as STORE, click, press, state_for, type_text, window};
use greycard_core::testing::rename_retry;
use greycard_edit::look::{LookLut, LutChoice};
use greycard_edit::{DisplayCurve, Edit, Preset, Section};
use slint::Model;
use slint::platform::Key;

/// A newer greycard's sidecar (§724) is never written by the rename's
/// thread: the frame fails, and the file is as it was.
#[test]
fn a_rename_writes_no_newer_build_s_sidecar() {
    let dir = std::env::temp_dir().join(format!("greycard-rename-newer-{}", std::process::id()));
    crate::testing::remove_dir_retry(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let raw = dir.join("IMG_0001.CR3");
    let path = greycard_edit::Sidecar::path_for(&raw);
    let newer = r#"{"floors": {"read": 10, "write": NEWER}, "current": {"version": NEWER, "look_lut": {"lut": "Neon", "strength": 1.0}}}"#
        .replace("NEWER", &(greycard_edit::Floors::KNOWN + 1).to_string());
    std::fs::write(&path, &newer).unwrap();
    let frame = JobFrame {
        path: raw,
        memory: None,
        unsaved: false,
    };
    let stop = AtomicBool::new(false);
    assert!(matches!(
        one(
            frame,
            "Neon",
            "Glow",
            greycard_edit::Placement::Beside,
            &stop
        ),
        Outcome::Failed(_)
    ));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
    crate::testing::remove_dir_retry(&dir);
}

thread_local! {
    pub(super) static SENT: RefCell<Vec<(u64, Job)>> = const { RefCell::new(Vec::new()) };
}

/// The job the sheet sent, taken.
fn sent() -> (u64, Job) {
    let mut jobs: Vec<(u64, Job)> = SENT.with(|s| s.borrow_mut().drain(..).collect());
    assert_eq!(jobs.len(), 1, "one job sent");
    jobs.remove(0)
}

/// The rename's thread, run here: the job the sheet sent, run and
/// landed.
fn run_sent(state: &Rc<Shared>, app: &App) {
    let (generation, job) = sent();
    job.run(&|| {});
    heard(&mut state.borrow_mut(), app, generation, true);
}

fn scratch(what: &str) -> crate::testing::Scratch {
    let dir = crate::testing::scratch_dir(&format!("look-rename-{what}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A one-node table, with the comment lines given above it.
fn table(dir: &Path, file: &str, comments: &[&str]) -> PathBuf {
    let mut text = String::new();
    for c in comments {
        text.push_str(&format!("# {c}\n"));
    }
    text.push_str("LUT_3D_SIZE 2\n");
    for b in 0..2 {
        for g in 0..2 {
            for r in 0..2 {
                text.push_str(&format!("{r} {g} {b}\n"));
            }
        }
    }
    let path = dir.join(file);
    std::fs::write(&path, text).unwrap();
    path
}

/// A store holding Neon (its own table and an AgX one), Neon Film
/// (a look whose name starts with Neon's) and Mono.
fn store_of(dir: &Path) -> PathBuf {
    let store = dir.join("looks");
    std::fs::create_dir_all(&store).unwrap();
    table(&store, "Neon.cube", &[]);
    table(&store, "Neon.agx.cube", &["display_curve: agx"]);
    table(&store, "Neon Film.cube", &[]);
    table(&store, "Mono.cube", &[]);
    store
}

fn there(store: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(store)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

fn named(name: &str) -> LookLut {
    LookLut {
        enabled: true,
        lut: LutChoice::Named(name.into()),
        strength: 0.8,
    }
}

fn neon_files(store: &Path) -> Vec<PathBuf> {
    files_of(&list_in(Some(store.to_path_buf())), "Neon", store)
}

/// Each file keeps its ending under the new name; a look whose name
/// only starts with this one's is not among them.
#[test]
fn every_table_of_the_look_takes_the_new_name_and_its_own_ending() {
    let dir = scratch("pairs");
    let store = store_of(&dir);
    let names: Vec<(String, String)> = pairs(&neon_files(&store), "Neon", "Glow")
        .iter()
        .map(|(a, b)| {
            (
                a.file_name().unwrap().to_string_lossy().into_owned(),
                b.file_name().unwrap().to_string_lossy().into_owned(),
            )
        })
        .collect();
    assert_eq!(
        names,
        [
            ("Neon.cube".into(), "Glow.cube".into()),
            ("Neon.agx.cube".into(), "Glow.agx.cube".into())
        ]
    );
    crate::testing::remove_dir_retry(&dir);
}

/// A name the folder has already, as a look or as a file, is
/// refused case aside; a change of case alone is refused with why;
/// the platform's rules come through; the look's own name is no
/// refusal, only nothing to do.
#[test]
fn a_name_the_folder_has_already_is_refused() {
    let dir = scratch("refused");
    let store = store_of(&dir);
    // A film preset that is only called Glow.agx: a look of its own,
    // whose file a rename to Glow would need for its AgX table.
    table(&store, "Glow.agx.cube", &[]);
    let looks = list_in(Some(store.clone()));
    let folder = Folder::read(&store, &looks, "Neon");
    let files = files_of(&looks, "Neon", &store);
    let why = |new: &str| refusal(&folder, "Neon", &files, new);
    assert_eq!(
        why("Mono").as_deref(),
        Some("There is a look called \"Mono\" already.")
    );
    assert_eq!(
        why("neon film").as_deref(),
        Some("There is a look called \"neon film\" already.")
    );
    assert!(why("NEON").unwrap().starts_with("Only the case differs"));
    assert_eq!(
        why("Glow").as_deref(),
        Some("\"Glow.agx.cube\" is in the look folder already.")
    );
    assert!(why("a:b").unwrap().contains("Windows or macOS"));
    assert!(why("Neon.agx").unwrap().contains("AgX table"));
    assert!(why("").unwrap().contains("needs a name"));
    assert_eq!(why("Neon"), None);
    assert_eq!(why("Neon Glow"), None);
    crate::testing::remove_dir_retry(&dir);
}

/// In a folder of the look directory: only that folder's names are in
/// the way, the sheet's name is the file's, and the rename keeps the
/// folder in the files and in every edit.
#[test]
fn a_look_in_a_folder_is_renamed_within_it() {
    let dir = scratch("in-folder");
    let store = store_of(&dir);
    let film = store.join("Film");
    std::fs::create_dir_all(&film).unwrap();
    table(&film, "Neon.cube", &[]);
    table(&film, "Neon.agx.cube", &["display_curve: agx"]);
    table(&film, "Gold.cube", &[]);
    let app = window(1);
    let (state, _worker, files) = renaming(&app, &dir, &store, 1);
    {
        let mut st = state.borrow_mut();
        st.current = Some(0);
        st.develop.edit.look_lut = named("Film/Neon");
        let open = st.develop.edit.clone();
        st.sidecars[0].record(open);
        st.sidecars[0].save(&files[0]).unwrap();
        show_looks(&st, &st.develop.edit.look_lut, &app);
        let looks = &st.develop.looks;
        let folder = Folder::read(&store, looks, "Film/Neon");
        let of = files_of(looks, "Film/Neon", &store);
        let why = |new: &str| refusal(&folder, "Neon", &of, new);
        assert!(why("gold").unwrap().contains("already"));
        // Mono is at the top, not in this folder; a path is no name.
        assert_eq!(why("Mono"), None);
        assert!(why("Other/Mono").is_some());
    }
    assert!(app.get_look_renamable());
    ask(&mut state.borrow_mut(), &app);
    assert!(app.get_look_rename_open());
    assert_eq!(app.get_look_rename_name(), "Neon");
    app.set_look_rename_name("Mono".into());
    let asked = state.borrow_mut().sheets.look_rename.take().unwrap();
    start(&mut state.borrow_mut(), &app, &asked, "Mono");
    {
        let st = state.borrow();
        assert_eq!(st.develop.edit.look_lut.lut.name(), "Film/Mono");
        assert_eq!(st.sidecars[0].current().look_lut.lut.name(), "Film/Mono");
        let pairs = &st.sheets.look_renaming.as_ref().unwrap().pairs;
        let to: Vec<PathBuf> = pairs.iter().map(|(_, to)| to.clone()).collect();
        assert_eq!(to, [film.join("Mono.cube"), film.join("Mono.agx.cube")]);
        assert!(to.iter().all(|p| p.is_file()));
    }
    // The top's Mono is untouched.
    assert!(store.join("Mono.cube").is_file());
    crate::testing::remove_dir_retry(&dir);
}

/// A table the match fitted on the R6 Mark II, as it writes one: its
/// title, its mark, and its header.
fn fitted_table(store: &Path, name: &str) -> PathBuf {
    let camera = greycard_core::raw::camera_name("Canon", "EOS R6m2");
    let mut comments = vec![look::FITTED.to_string()];
    comments.extend(
        look::fitted_declarations(
            DisplayCurve::Channels,
            "Canon",
            "EOS R6m2",
            "Canon Faithful",
            &camera,
            40,
            2,
        )
        .into_iter()
        .map(|(k, v)| format!("{k}: {v}")),
    );
    let comments: Vec<&str> = comments.iter().map(String::as_str).collect();
    let path = table(store, &format!("{name}.cube"), &comments);
    let text = std::fs::read_to_string(&path).unwrap();
    let title = look::fitted_title(name, &camera, Some(40));
    std::fs::write(&path, format!("TITLE \"{title}\"\n{text}")).unwrap();
    path
}

/// A fitted look renamed shows its new name in the list at once and
/// once the folder is read again, though its file's title still
/// names the old; the sheet has no title to warn of. A film's own
/// title is what the list shows before and after its rename.
#[test]
fn a_renamed_fitted_look_is_listed_by_its_new_name() {
    let dir = scratch("fitted");
    let store = dir.join("looks");
    std::fs::create_dir_all(&store).unwrap();
    let old = "Canon EOS R6m2 Faithful";
    fitted_table(&store, old);
    let plain = table(&store, "Plain.cube", &[]);
    std::fs::write(
        store.join("Film.cube"),
        format!(
            "TITLE \"Kodak Portra\"\n{}",
            std::fs::read_to_string(&plain).unwrap()
        ),
    )
    .unwrap();
    let app = window(1);
    let (state, _worker, _files) = renaming(&app, &dir, &store, 1);
    let rows = |app: &App| -> Vec<String> {
        app.get_look_rows()
            .iter()
            .map(|r| r.label.to_string())
            .collect()
    };
    let rename = |look: &str, new: &str| {
        {
            let mut st = state.borrow_mut();
            st.current = Some(0);
            st.develop.edit.look_lut = named(look);
            show_looks(&st, &st.develop.edit.look_lut, &app);
        }
        ask(&mut state.borrow_mut(), &app);
        let asked = state.borrow_mut().sheets.look_rename.take().unwrap();
        let said = note(look, new, asked.own.as_ref());
        start(&mut state.borrow_mut(), &app, &asked, new);
        run_sent(&state, &app);
        said
    };
    // Never renamed: listed by its name, as the match wrote it (its
    // body's heading open, the look being the chosen one).
    {
        let mut st = state.borrow_mut();
        st.develop.edit.look_lut = named(old);
        show_looks(&st, &st.develop.edit.look_lut, &app);
    }
    assert!(rows(&app).iter().any(|l| l == old), "{:?}", rows(&app));

    let said = rename(old, "My Faithful");
    assert!(!said.contains("title"), "{said}");
    assert!(!store.join(format!("{old}.cube")).exists());
    let labels = rows(&app);
    assert!(labels.iter().any(|l| l == "My Faithful"), "{labels:?}");
    assert!(!labels.iter().any(|l| l.contains(old)), "{labels:?}");
    // The file's title is as the match wrote it, and a new start
    // reads the folder to the same list.
    let fresh = list_in(Some(store.clone()));
    let mine = &look::tables_of(&fresh, "My Faithful")[0];
    assert!(mine.title.as_deref().unwrap().starts_with(old));
    assert_eq!(mine.label(), "My Faithful");

    // A film's own title stays the list's, renamed or not.
    assert!(rows(&app).iter().any(|l| l == "Kodak Portra"));
    let said = rename("Film", "Portra");
    assert!(said.contains("\"Kodak Portra\""), "{said}");
    let labels = rows(&app);
    assert!(labels.iter().any(|l| l == "Kodak Portra"), "{labels:?}");
    assert!(!labels.iter().any(|l| l == "Portra"), "{labels:?}");
    STORE.with(|s| *s.borrow_mut() = None);
    crate::testing::remove_scratch(state, &dir);
}

/// The note says what the list will show the look by when its file's
/// title, not its new name, is what the list shows: a film's own
/// title, or a fitted look's title once its name no longer starts
/// with the body.
#[test]
fn the_note_says_when_the_list_shows_the_title_instead() {
    let dir = scratch("note");
    let store = dir.join("looks");
    std::fs::create_dir_all(&store).unwrap();
    let plain = table(&store, "Plain.cube", &[]);
    let film = dir.join("looks/Film.cube");
    std::fs::write(
        &film,
        format!(
            "TITLE \"Kodak Portra\"\n{}",
            std::fs::read_to_string(&plain).unwrap()
        ),
    )
    .unwrap();
    let fitted = store.join("Canon EOS R6 Mark II Faithful.cube");
    std::fs::write(
        &fitted,
        format!(
            "TITLE \"{}\"\n{}",
            look::fitted_title(
                "Canon EOS R6 Mark II Faithful",
                "Canon EOS R6 Mark II",
                Some(40)
            ),
            std::fs::read_to_string(&plain).unwrap()
        ),
    )
    .unwrap();
    let looks = list_in(Some(store.clone()));
    let own = |name: &str| look::tables_of(&looks, name)[0].clone();
    assert!(!note("Plain", "Flat", Some(&own("Plain"))).contains("title"));
    assert!(
        note("Film", "Portra", Some(&own("Film")))
            .ends_with("by the title inside its file, \"Kodak Portra\", which stays.")
    );
    let r6 = "Canon EOS R6 Mark II Faithful";
    assert!(!note(r6, r6, Some(&own(r6))).contains("title"));
    assert!(note(r6, "My R6", Some(&own(r6))).contains("(fitted on Canon EOS R6 Mark II"));
    crate::testing::remove_dir_retry(&dir);
}

/// The first stage makes every new name beside the old; when one
/// cannot be made the ones made go again and nothing else moved.
#[test]
fn a_link_that_fails_takes_back_what_it_made() {
    let dir = scratch("link");
    let store = store_of(&dir);
    let files = neon_files(&store);
    // Something is in the way of the second.
    table(&store, "Glow.agx.cube", &["display_curve: channels"]);
    let before = there(&store);
    let why = link_all(&pairs(&files, "Neon", "Glow")).unwrap_err();
    assert!(why.starts_with("Glow.agx.cube could not be made"), "{why}");
    assert_eq!(there(&store), before);

    // Without it both are made, and the old stay until the last
    // stage, which takes them only while the new are whole.
    std::fs::remove_file(store.join("Glow.agx.cube")).unwrap();
    let pairs = pairs(&files, "Neon", "Glow");
    link_all(&pairs).unwrap();
    assert_eq!(
        there(&store),
        [
            "Glow.agx.cube",
            "Glow.cube",
            "Mono.cube",
            "Neon Film.cube",
            "Neon.agx.cube",
            "Neon.cube"
        ]
    );
    std::fs::remove_file(store.join("Glow.cube")).unwrap();
    let failed = unlink_old(&pairs);
    assert_eq!(failed.len(), 1);
    assert!(store.join("Neon.cube").exists());
    assert!(!store.join("Neon.agx.cube").exists());
    crate::testing::remove_dir_retry(&dir);
}

/// A rename that stops between its stages leaves no edit naming a
/// look that is not there: after the first stage, or partway into
/// it, every edit names the old name, whose files are all there;
/// partway through the rewrite each names one or the other, and
/// both are there under every curve.
#[test]
fn a_rename_stopped_midway_leaves_nothing_missing() {
    let dir = scratch("midway");
    let store = store_of(&dir);
    let frames: Vec<PathBuf> = (0..4).map(|i| dir.join(format!("f{i}.tif"))).collect();
    for f in &frames {
        std::fs::write(f, b"x").unwrap();
        let mut sidecar = Sidecar::default();
        sidecar.record(Edit {
            look_lut: named("Neon"),
            ..Edit::default()
        });
        sidecar.save(f).unwrap();
    }
    let every_look_is_there = || {
        for f in &frames {
            let s = Sidecar::load_as_file(f).unwrap().unwrap();
            assert!(
                greycard_edit_io::looks::is_there_in(&store, &s.current().look_lut),
                "{}",
                f.display()
            );
            for curve in DisplayCurve::ALL {
                assert!(
                    greycard_edit_io::looks::look_under_in(&store, &s.current().look_lut, curve)
                        .is_some(),
                    "{} under {curve:?}",
                    f.display()
                );
            }
        }
    };
    let pairs = pairs(&neon_files(&store), "Neon", "Glow");
    // Stopped partway into the first stage: one new name made.
    link_one(&pairs[0].0, &pairs[0].1).unwrap();
    every_look_is_there();
    std::fs::remove_file(&pairs[0].1).unwrap();
    // Stopped after it, and then halfway through the rewrite.
    link_all(&pairs).unwrap();
    every_look_is_there();
    for f in &frames[..2] {
        let mut s = Sidecar::load_as_file(f).unwrap().unwrap();
        assert!(s.rename_look("Neon", "Glow"));
        s.save(f).unwrap();
    }
    every_look_is_there();
    // The rest, then the last stage: every edit names Glow, and Neon
    // is gone.
    for f in &frames[2..] {
        let mut s = Sidecar::load_as_file(f).unwrap().unwrap();
        s.rename_look("Neon", "Glow");
        s.save(f).unwrap();
    }
    assert!(unlink_old(&pairs).is_empty());
    every_look_is_there();
    assert!(!greycard_edit_io::looks::is_there_in(
        &store,
        &named("Neon")
    ));
    crate::testing::remove_dir_retry(&dir);
}

/// A state over real frames in `dir`, sidecars on, the store the
/// rename's, deletes (and so renames) allowed.
fn renaming(
    app: &App,
    dir: &Path,
    store: &Path,
    frames: usize,
) -> (Rc<Shared>, Rc<crate::worker::Worker>, Vec<PathBuf>) {
    STORE.with(|s| *s.borrow_mut() = Some(store.to_path_buf()));
    let files: Vec<PathBuf> = (0..frames).map(|i| dir.join(format!("f{i}.tif"))).collect();
    for f in &files {
        std::fs::write(f, b"x").unwrap();
    }
    let (state, worker) = state_for(app, files.clone());
    {
        let mut st = state.borrow_mut();
        st.window.write_sidecars = true;
        st.window.deletes_allowed = true;
        crate::panel::assets::looks_now(&mut st);
    }
    (state, worker, files)
}

/// The window, from the button to the files: the sheet names the
/// look and its pictures, waits for the edits it is reading, takes
/// a new name on Return, and the look's two tables, the open
/// picture, a snapshot, a picture whose sidecar was only on disk,
/// a preset, the clipboard and the export queue all name it after;
/// a look whose name starts with the old one's, another look's
/// preset and pictures naming another look are left as they were,
/// and nothing shows "(missing)".
#[test]
fn the_sheet_renames_a_look_and_everything_of_the_folder_that_names_it() {
    let dir = scratch("window");
    let store = store_of(&dir);
    let presets = dir.join("presets");
    let queue_file = dir.join("export-queue.json");
    let app = window(5);
    let (state, _worker, files) = renaming(&app, &dir, &store, 5);
    {
        let mut st = state.borrow_mut();
        // Frame 0 is open on Neon; frame 1 keeps a snapshot on Neon
        // and has moved to Mono; frame 2 is on Neon Film; frame 3's
        // sidecar is on disk only, Neon in its history; frame 4 has
        // no look.
        st.current = Some(0);
        st.develop.edit.look_lut = named("Neon");
        let open = st.develop.edit.clone();
        st.sidecars[0].record(open);
        st.sidecars[0].save(&files[0]).unwrap();
        let mut e = Edit {
            look_lut: named("Neon"),
            ..Edit::default()
        };
        st.sidecars[1].record(e.clone());
        st.sidecars[1].take_snapshot("Night", 1_700_000_000);
        e.look_lut = named("Mono");
        st.sidecars[1].record(e.clone());
        st.sidecars[1].save(&files[1]).unwrap();
        // Frame 2 once had Ghost, a look no longer in the folder.
        e.look_lut = named("Ghost");
        st.sidecars[2].record(e.clone());
        e.look_lut = named("Neon Film");
        st.sidecars[2].record(e.clone());
        st.sidecars[2].save(&files[2]).unwrap();
        // Frame 3's sidecar is in the hidden folder, though sidecars
        // go beside the frames.
        let mut on_disk = Sidecar::default();
        e.look_lut = named("Neon");
        on_disk.record(e.clone());
        e.look_lut = named("Mono");
        on_disk.record(e.clone());
        on_disk
            .save_unchecked(&files[3], greycard_edit::Placement::Folder)
            .unwrap();
        assert_eq!(st.window.placement, greycard_edit::Placement::Beside);
        st.from_row[3].read = false;
        st.from_row[4].read = false;
        let store_p = greycard_edit::preset::Store::at(presets.clone());
        let mut look = Edit {
            look_lut: named("Neon"),
            ..Edit::default()
        };
        store_p
            .save(&Preset::from_edit("Neon Warm", &look, &[Section::Look]))
            .unwrap();
        look.look_lut = named("Mono");
        store_p
            .save(&Preset::from_edit("Mono Cold", &look, &[Section::Look]))
            .unwrap();
        look.look_lut = named("Ghost");
        store_p
            .save(&Preset::from_edit("Ghost Warm", &look, &[Section::Look]))
            .unwrap();
        st.develop.preset_store = Some(store_p);
        crate::panel::assets::refresh_presets(&mut st, &app);
        st.sheets.clipboard = Some(crate::clipboard::Clipboard::copy_file(
            st.develop.edit.clone(),
            &files[0],
        ));
        st.work.export_queue_file = Some(queue_file.clone());
        st.work.export_queue = vec![crate::export_queue::Entry {
            queued: 0,
            folder: None,
            preset: None,
            sheet: Default::default(),
            frames: vec![crate::export_queue::QueuedFrame {
                source: files[0].clone(),
                edit: st.develop.edit.clone(),
                turn: 0,
                seed_blend: false,
                version: None,
                id: crate::export_queue::fresh_id(),
            }],
        }];
        show_looks(&st, &st.develop.edit.look_lut, &app);
    }
    let mono_preset = std::fs::read(presets.join("mono-cold.gcp")).unwrap();
    let before_2 = std::fs::read(Sidecar::path_for(&files[2])).unwrap();
    assert!(app.get_look_renamable());
    // The section's body grows to its rows over a moment.
    for _ in 0..4 {
        crate::testing::count_id(&app, "x");
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(300));
        slint::platform::update_timers_and_animations();
    }
    let (at, size) = crate::testing::by_id(&app, "LookSection::rename-look-button");
    click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    slint::platform::update_timers_and_animations();
    assert!(app.get_look_rename_open());
    assert_eq!(
        crate::panel::unmarked(app.get_look_rename_title()),
        "Rename look Neon"
    );
    assert_eq!(app.get_look_rename_name(), "Neon");
    assert!(!app.get_look_rename_ready());
    let uses = app.get_look_rename_uses();
    assert!(
        uses.starts_with("2 frames in this folder use it;")
            && uses.contains("Reading the edits of 2 more frames")
            && uses.contains("1 preset uses it"),
        "{uses}"
    );
    assert!(
        app.get_look_rename_note()
            .starts_with("Edits in other folders that use Neon will show it as missing")
    );

    // A name taken is refused and Return does nothing.
    type_text(&app, "Mono");
    assert_eq!(app.get_look_rename_name(), "Mono");
    assert_eq!(
        app.get_look_rename_refusal(),
        "There is a look called \"Mono\" already."
    );
    press(&app, Key::Return);
    assert!(app.get_look_rename_open());

    // The edits read from disk land; frame 4's sidecar was never
    // written, so only frame 3 names it, and Ghost besides.
    let generation = state.borrow().sheets.look_rename_generation;
    let unread: Vec<PathBuf> = vec![files[3].clone(), files[4].clone()];
    let found = looks_on_disk(&unread);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].0, files[3]);
    counted(&mut state.borrow_mut(), &app, generation, found);
    assert!(
        app.get_look_rename_uses()
            .starts_with("3 frames in this folder use it;")
    );
    for _ in 0.."Mono".len() {
        press(&app, Key::Backspace);
    }
    // A name edits and presets already have for a look that is not
    // there: said, and not refused.
    type_text(&app, "Ghost");
    assert_eq!(app.get_look_rename_refusal(), "");
    assert_eq!(
        app.get_look_rename_warning(),
        "1 frame in this folder and 1 preset already name \"Ghost\", a look that is \
         not in the folder, and will use this look."
    );
    assert!(app.get_look_rename_ready());
    for _ in 0.."Ghost".len() {
        press(&app, Key::Backspace);
    }
    type_text(&app, "Glow");
    assert_eq!(app.get_look_rename_warning(), "");
    assert_eq!(app.get_look_rename_refusal(), "");
    assert!(app.get_look_rename_ready());
    let lines: Vec<String> = app
        .get_look_rename_files()
        .iter()
        .map(|s| s.to_string())
        .collect();
    assert_eq!(
        lines,
        ["Neon.cube → Glow.cube", "Neon.agx.cube → Glow.agx.cube"]
    );
    // Frame 1's sidecar is turned elsewhere after the window read it.
    {
        let mut outside = Sidecar::load_as_file(&files[1]).unwrap().unwrap();
        outside.turn = 1;
        outside.save(&files[1]).unwrap();
    }
    press(&app, Key::Return);
    // The sidecars go to their thread; the sheet stays, working, and
    // takes no answer meanwhile.
    assert!(app.get_look_rename_open());
    assert!(app.get_look_rename_working());
    press(&app, Key::Escape);
    assert!(app.get_look_rename_open());
    // The open picture's is written already.
    assert_eq!(
        Sidecar::load_as_file(&files[0])
            .unwrap()
            .unwrap()
            .current()
            .look_lut,
        named("Glow")
    );
    run_sent(&state, &app);
    assert!(!app.get_look_rename_open());
    assert!(
        app.get_status()
            .starts_with("renamed Neon to Glow: 2 files, 3 frames, 1 preset"),
        "{}",
        app.get_status()
    );

    // The folder.
    assert_eq!(
        there(&store),
        ["Glow.agx.cube", "Glow.cube", "Mono.cube", "Neon Film.cube"]
    );
    // The sidecars on disk.
    let read = |i: usize| Sidecar::load_as_file(&files[i]).unwrap().unwrap();
    assert_eq!(read(0).current().look_lut, named("Glow"));
    assert_eq!(read(1).current().look_lut, named("Mono"));
    assert_eq!(read(1).snapshots[0].edit.look_lut, named("Glow"));
    assert_eq!(read(2).current().look_lut, named("Neon Film"));
    assert_eq!(read(3).current().look_lut, named("Mono"));
    assert_eq!(read(3).history[1].edit().look_lut, named("Glow"));
    assert!(!(0..4).any(|i| read(i).names_look("Neon")));
    // The turn made elsewhere is kept, on disk and in the window: the
    // file was renamed, not the window's copy written over it.
    assert_eq!(read(1).turn, 1);
    assert_eq!(state.borrow().sidecars[1].turn, 1);
    // Frame 3's sidecar was in the hidden folder and stays there.
    let found = Sidecar::find(&files[3]).unwrap();
    assert_eq!(greycard_edit::Placement::at(&found), Placement::Folder);
    assert!(!Sidecar::path_for(&files[3]).exists());
    // Frame 2 names another look and was not written.
    assert_eq!(
        std::fs::read(Sidecar::path_for(&files[2])).unwrap(),
        before_2
    );
    // The presets, the clipboard, the queue, the panel.
    let st = state.borrow();
    let warm = Preset::load(&presets.join("neon-warm.gcp")).unwrap();
    assert_eq!(warm.edit.look_lut, named("Glow"));
    assert_eq!(
        std::fs::read(presets.join("mono-cold.gcp")).unwrap(),
        mono_preset
    );
    assert_eq!(
        st.sheets.clipboard.as_ref().unwrap().edit.look_lut,
        named("Glow")
    );
    let queued = crate::export_queue::load(&queue_file);
    assert_eq!(queued[0].frames[0].edit.look_lut, named("Glow"));
    assert_eq!(st.develop.edit.look_lut, named("Glow"));
    assert_eq!(app.get_look_name(), "Glow");
    let labels: Vec<String> = app
        .get_look_rows()
        .iter()
        .map(|r| r.label.to_string())
        .collect();
    assert!(labels.iter().any(|l| l == "Glow"), "{labels:?}");
    assert!(!labels.iter().any(|l| l.contains("missing")), "{labels:?}");
    // Outside the history: the open frame's states are as many as
    // before, and none of them names Neon.
    assert_eq!(st.sidecars[0].history.len(), 1);
    assert!(!st.sidecars[0].names_look("Neon"));
    drop(st);
    STORE.with(|s| *s.borrow_mut() = None);
    crate::testing::remove_scratch(state, &dir);
}

/// A picture whose sidecar cannot be written keeps the old name, so
/// the old files stay beside the new and the status line says why.
#[test]
fn a_sidecar_that_cannot_be_written_keeps_the_old_files() {
    let dir = scratch("stale");
    let store = store_of(&dir);
    let app = window(2);
    let (state, _worker, files) = renaming(&app, &dir, &store, 2);
    // Frame 1's sidecar cannot be written: a folder is in its place.
    std::fs::create_dir_all(Sidecar::path_for(&files[1])).unwrap();
    {
        let mut st = state.borrow_mut();
        st.current = Some(0);
        st.develop.edit.look_lut = named("Neon");
        let open = st.develop.edit.clone();
        st.sidecars[0].record(open.clone());
        st.sidecars[1].record(open);
        show_looks(&st, &st.develop.edit.look_lut, &app);
    }
    ask(&mut state.borrow_mut(), &app);
    assert!(app.get_look_rename_open());
    app.set_look_rename_name("Glow".into());
    app.invoke_look_rename_edited();
    assert!(app.get_look_rename_ready());
    app.invoke_look_rename_answered(true);
    run_sent(&state, &app);
    let status = app.get_status().to_string();
    assert!(
        status.contains("1 frame's edit could not be read or written and still name Neon"),
        "{status}"
    );
    assert_eq!(
        there(&store),
        [
            "Glow.agx.cube",
            "Glow.cube",
            "Mono.cube",
            "Neon Film.cube",
            "Neon.agx.cube",
            "Neon.cube"
        ]
    );
    assert_eq!(
        Sidecar::load_as_file(&files[0])
            .unwrap()
            .unwrap()
            .current()
            .look_lut,
        named("Glow")
    );
    STORE.with(|s| *s.borrow_mut() = None);
    crate::testing::remove_scratch(state, &dir);
}

/// A picture the window follows on an archive's copy has its edit
/// written there later, so until then it names the old name: the
/// old files stay, and the status line says why.
#[test]
fn a_picture_followed_to_an_archive_keeps_the_old_files() {
    let dir = scratch("followed");
    let store = store_of(&dir);
    let app = window(2);
    let (state, _worker, files) = renaming(&app, &dir, &store, 2);
    {
        let mut st = state.borrow_mut();
        st.current = Some(0);
        let neon = Edit {
            look_lut: named("Neon"),
            ..Edit::default()
        };
        st.sidecars[1].record(neon);
        crate::sync::follow_for_test(
            &mut st,
            files[1].clone(),
            dir.join("local").join("f1.tif"),
            dir.to_path_buf(),
        );
        show_looks(&st, &st.develop.edit.look_lut, &app);
    }
    app.set_look_name("Neon".into());
    ask(&mut state.borrow_mut(), &app);
    app.set_look_rename_name("Glow".into());
    app.invoke_look_rename_edited();
    app.invoke_look_rename_answered(true);
    run_sent(&state, &app);
    let status = app.get_status().to_string();
    assert!(
        status.contains("1 frame's edit goes to an archive's copy"),
        "{status}"
    );
    assert!(store.join("Neon.cube").exists() && store.join("Glow.cube").exists());
    assert!(!state.borrow().sidecars[1].names_look("Neon"));
    STORE.with(|s| *s.borrow_mut() = None);
    crate::testing::remove_scratch(state, &dir);
}

/// No sheet, or no rename, where one would be wrong: None, a look
/// that is a link, a removal under way, a capture run; and Escape
/// changes nothing and gives the window its keys back.
#[test]
fn a_rename_is_refused_where_it_cannot_be_made() {
    let dir = scratch("refusals");
    let store = store_of(&dir);
    let app = window(2);
    let (state, _worker, _files) = renaming(&app, &dir, &store, 2);
    let before = there(&store);
    show_looks(&state.borrow(), &Default::default(), &app);
    assert!(!app.get_look_renamable());
    ask(&mut state.borrow_mut(), &app);
    assert!(!app.get_look_rename_open());
    assert!(app.get_status().contains("no look is chosen"));

    // Chosen as a pick has it, in the edit too.
    state.borrow_mut().develop.edit.look_lut.lut =
        greycard_edit::look::LutChoice::Named("Neon".into());
    app.set_look_name("Neon".into());
    state.borrow_mut().sheets.look_removing = true;
    ask(&mut state.borrow_mut(), &app);
    assert!(!app.get_look_rename_open());
    assert!(app.get_status().contains("still being deleted"));
    state.borrow_mut().sheets.look_removing = false;

    // Escape: no, and the window has its keys.
    ask(&mut state.borrow_mut(), &app);
    assert!(app.get_look_rename_open());
    type_text(&app, "Glow");
    press(&app, Key::Escape);
    assert!(!app.get_look_rename_open());
    assert_eq!(there(&store), before);
    let was_grid = app.get_grid_open();
    press(&app, "g");
    assert_ne!(app.get_grid_open(), was_grid);
    press(&app, "g");

    // A capture never renames, whatever its keys answer.
    state.borrow_mut().window.deletes_allowed = false;
    ask(&mut state.borrow_mut(), &app);
    app.set_look_rename_name("Glow".into());
    app.invoke_look_rename_edited();
    app.invoke_look_rename_answered(true);
    assert!(app.get_status().contains("never renames"));
    assert_eq!(there(&store), before);

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(store.join("Mono.cube"), store.join("Linky.cube")).unwrap();
        let looks = list_in(Some(store.clone()));
        assert!(!renamable(&looks, "Linky"));
        assert!(renamable(&looks, "Neon"));
        state.borrow_mut().develop.edit.look_lut = named("Linky");
        app.set_look_name("Linky".into());
        ask(&mut state.borrow_mut(), &app);
        assert!(!app.get_look_rename_open());
        assert!(
            app.get_status().contains("Linky.cube is a link"),
            "{}",
            app.get_status()
        );
    }
    // Pictures being deleted: no rename until that is done.
    app.set_look_name("Neon".into());
    state.borrow_mut().sheets.deleting = Some(Default::default());
    ask(&mut state.borrow_mut(), &app);
    assert!(!app.get_look_rename_open());
    assert!(app.get_status().contains("being deleted"));
    STORE.with(|s| *s.borrow_mut() = None);
    crate::testing::remove_scratch(state, &dir);
}

/// The sheet asked and answered with `new` over the look the panel
/// has chosen; the job sent, not run.
fn answer(state: &Rc<Shared>, app: &App, new: &str) {
    ask(&mut state.borrow_mut(), app);
    assert!(app.get_look_rename_open(), "{}", app.get_status());
    let generation = state.borrow().sheets.look_rename_generation;
    let unread: Vec<PathBuf> = {
        let st = state.borrow();
        (0..st.files.len())
            .filter(|&i| !crate::rows::is_loaded(&st, i))
            .map(|i| st.files[i].clone())
            .collect()
    };
    counted(
        &mut state.borrow_mut(),
        app,
        generation,
        looks_on_disk(&unread),
    );
    app.set_look_rename_name(new.into());
    app.invoke_look_rename_edited();
    assert!(
        app.get_look_rename_ready(),
        "{}",
        app.get_look_rename_refusal()
    );
    app.invoke_look_rename_answered(true);
    assert!(app.get_look_rename_working(), "{}", app.get_status());
}

/// Frames 0 and 1 with sidecars on disk naming Neon, frame 0 open
/// on it, frame 1 loaded.
fn two_on_neon(dir: &Path, store: &Path) -> (App, Rc<Shared>, Vec<PathBuf>) {
    let app = window(2);
    let (state, _worker, files) = renaming(&app, dir, store, 2);
    {
        let mut st = state.borrow_mut();
        st.current = Some(0);
        st.develop.edit.look_lut = named("Neon");
        for (i, f) in files.iter().enumerate() {
            let edit = st.develop.edit.clone();
            st.sidecars[i].record(edit);
            st.sidecars[i].save(f).unwrap();
        }
        show_looks(&st, &st.develop.edit.look_lut, &app);
    }
    (app, state, files)
}

/// A read that was out when the rename began, landing with the
/// sidecar as it was before: during the thread, the open frame's
/// (whose panel was its row's) takes the new name, and the thread's
/// copy as it lands; after the thread, another frame's takes the
/// copy the thread wrote. The rename waits for it: the sheet stays
/// and the old files with it until it is in.
#[test]
fn a_read_out_when_the_rename_began_is_caught_up() {
    let dir = scratch("late");
    let store = store_of(&dir);
    let (app, state, files) = two_on_neon(&dir, &store);
    let before: Vec<Sidecar> = files
        .iter()
        .map(|f| Sidecar::load_as_file(f).unwrap().unwrap())
        .collect();
    // Both frames' reads are out; frame 0's panel stands in.
    {
        let mut st = state.borrow_mut();
        st.from_row[0].read = false;
        st.from_row[1].read = false;
        st.views.panel_stand_in = Some(files[0].clone());
        st.views.loads.in_flight.insert(70, vec![files[0].clone()]);
        st.views.loads.in_flight.insert(71, vec![files[1].clone()]);
    }
    answer(&state, &app, "Glow");
    let (generation, job) = sent();
    // Frame 0's read lands while the thread has the files.
    {
        let mut st = state.borrow_mut();
        assert!(crate::rows::land_read(&mut st, &app, 0, before[0].clone()));
        assert!(st.sidecars[0].names_look("Glow"));
        read_landed(&mut st, &app, 70);
    }
    job.run(&|| {});
    heard(&mut state.borrow_mut(), &app, generation, true);
    // Frame 1's read is still out: the rename waits, the old files
    // with it.
    assert!(app.get_look_rename_open());
    assert!(state.borrow().sheets.look_renaming.is_some());
    assert!(store.join("Neon.cube").exists());
    {
        let mut st = state.borrow_mut();
        assert!(crate::rows::land_read(&mut st, &app, 1, before[1].clone()));
        read_landed(&mut st, &app, 71);
    }
    assert!(!app.get_look_rename_open());
    assert!(state.borrow().sheets.look_renaming.is_none());
    assert!(app.get_status().starts_with("renamed Neon to Glow"));
    assert!(!store.join("Neon.cube").exists());
    let st = state.borrow();
    for (i, f) in files.iter().enumerate() {
        assert!(!st.sidecars[i].names_look("Neon"), "{i}");
        let disk = Sidecar::load_as_file(f).unwrap().unwrap();
        assert!(!disk.names_look("Neon"), "{i}");
        // The window holds what the file holds.
        assert_eq!(st.sidecars[i].revisions, disk.revisions, "{i}");
    }
    drop(st);
    STORE.with(|s| *s.borrow_mut() = None);
    crate::testing::remove_scratch(state, &dir);
}

/// A read that was not out when a rename began is never rewritten by
/// it: after Neon is renamed Glow and a new look called Neon is made
/// and used, a sidecar naming it reads in as Neon and is not
/// written; and a rename and back writes nothing to a sidecar read
/// in later.
#[test]
fn a_read_not_out_when_the_rename_began_is_left_alone() {
    for back in [false, true] {
        let dir = scratch(if back { "back" } else { "new-neon" });
        let store = store_of(&dir);
        let (app, state, files) = two_on_neon(&dir, &store);
        answer(&state, &app, "Glow");
        run_sent(&state, &app);
        if back {
            app.set_look_name("Glow".into());
            answer(&state, &app, "Neon");
            run_sent(&state, &app);
            assert!(store.join("Neon.cube").exists() && !store.join("Glow.cube").exists());
        } else {
            // A new Neon, used on frame 1 (a sidecar written by hand, as
            // another folder's would be).
            table(&store, "Neon.cube", &[]);
            let mut s = Sidecar::load_as_file(&files[1]).unwrap().unwrap();
            s.record(Edit {
                look_lut: named("Neon"),
                ..exposed(1.0)
            });
            s.save(&files[1]).unwrap();
        }
        let bytes = std::fs::read(Sidecar::path_for(&files[1])).unwrap();
        {
            let mut st = state.borrow_mut();
            st.from_row[1].read = false;
            let read = Sidecar::load_as_file(&files[1]).unwrap().unwrap();
            assert!(crate::rows::land_read(&mut st, &app, 1, read));
            assert!(st.sidecars[1].current().look_lut.names("Neon"));
        }
        assert_eq!(std::fs::read(Sidecar::path_for(&files[1])).unwrap(), bytes);
        STORE.with(|s| *s.borrow_mut() = None);
        crate::testing::remove_scratch(state, &dir);
    }
}

/// After a Stop the rename's thread may still be on a sidecar: it
/// checks again before writing it, and a write that was past that
/// check is taken when the thread says it is done, so the window and
/// the file agree. Until then no other rename begins.
#[test]
fn a_late_write_after_a_stop_is_taken_and_holds_the_next_rename() {
    let dir = scratch("late-write");
    let store = store_of(&dir);
    let (app, state, files) = two_on_neon(&dir, &store);
    answer(&state, &app, "Glow");
    let (generation, _job) = sent();
    app.invoke_look_rename_answered(false);
    assert!(!app.get_look_rename_open());
    assert!(app.get_status().contains("could not be read or written"));
    // A sidecar not yet written when the stop came is not written.
    let frame = |st: &State| JobFrame {
        path: files[1].clone(),
        memory: Some(st.sidecars[1].clone()),
        unsaved: false,
    };
    let stopped = one(
        frame(&state.borrow()),
        "Neon",
        "Glow",
        Placement::Beside,
        &AtomicBool::new(true),
    );
    assert!(matches!(stopped, Outcome::Failed(_)));
    assert!(
        Sidecar::load_as_file(&files[1])
            .unwrap()
            .unwrap()
            .names_look("Neon")
    );
    // The thread is out: no other rename begins.
    app.set_look_name("Neon".into());
    ask(&mut state.borrow_mut(), &app);
    assert!(app.get_status().contains("still being renamed"));
    // One that was past the check is written, and taken when the
    // thread is done.
    let (sent_hash, late) = {
        let st = state.borrow();
        let f = frame(&st);
        let hash = f
            .memory
            .as_ref()
            .map(|m| m.revisions.last().map(|r| r.hash.clone()));
        (
            hash,
            one(
                f,
                "Neon",
                "Glow",
                Placement::Beside,
                &AtomicBool::new(false),
            ),
        )
    };
    assert!(matches!(late, Outcome::Written(_)));
    {
        let st = state.borrow();
        let r = st.sheets.look_renaming.as_ref().unwrap();
        r.reached
            .lock()
            .unwrap()
            .push((files[1].clone(), sent_hash, late));
    }
    heard(&mut state.borrow_mut(), &app, generation, true);
    let st = state.borrow();
    assert!(st.sheets.look_renaming.is_none());
    assert!(!st.sidecars[1].names_look("Neon"));
    assert_eq!(
        st.sidecars[1].revisions,
        Sidecar::load_as_file(&files[1]).unwrap().unwrap().revisions
    );
    // The old files stay: the outcome said was that it was stopped.
    assert!(store.join("Neon.cube").exists());
    drop(st);
    STORE.with(|s| *s.borrow_mut() = None);
    crate::testing::remove_scratch(state, &dir);
}

/// A sync that lands on frame 1 while the thread has its file (the
/// archive's copy newer, Behind(Local); or the two joined,
/// Diverged) leaves the window a copy other than the one sent: that
/// copy is the one kept, renamed and saved, so the other machine's
/// states are not lost to the thread's.
#[test]
fn a_copy_moved_by_a_sync_during_the_rename_is_kept_and_renamed() {
    for diverged in [false, true] {
        let dir = scratch(if diverged { "diverged" } else { "behind" });
        let store = store_of(&dir);
        let (app, state, files) = two_on_neon(&dir, &store);
        answer(&state, &app, "Glow");
        let (generation, job) = sent();
        // What the sync brings: a state from the other machine.
        {
            let mut st = state.borrow_mut();
            let mut theirs = st.sidecars[1].clone();
            theirs.record(Edit {
                look_lut: named("Neon"),
                ..exposed(2.0)
            });
            theirs.advance(&greycard_edit::sync::Stamp {
                at: 4_000_000_000,
                host: "laptop".into(),
            });
            st.sidecars[1] = if diverged {
                let mut ours = st.sidecars[1].clone();
                ours.record(Edit {
                    look_lut: named("Neon"),
                    ..exposed(-1.0)
                });
                ours.advance(&greycard_edit::sync::Stamp {
                    at: 3_000_000_000,
                    host: "desk".into(),
                });
                greycard_edit::sync::join(&ours, &theirs)
            } else {
                theirs
            };
        }
        job.run(&|| {});
        heard(&mut state.borrow_mut(), &app, generation, true);
        let status = app.get_status().to_string();
        assert!(status.starts_with("renamed Neon to Glow"), "{status}");
        let st = state.borrow();
        let disk = Sidecar::load_as_file(&files[1]).unwrap().unwrap();
        for s in [&st.sidecars[1], &disk] {
            assert!(!s.names_look("Neon"), "diverged {diverged}");
            let exposures: Vec<f32> = s
                .history
                .iter()
                .map(|h| h.edit().light.exposure)
                .chain(std::iter::once(s.current().light.exposure))
                .collect();
            assert!(exposures.contains(&2.0), "{exposures:?}");
            if diverged {
                assert!(exposures.contains(&-1.0), "{exposures:?}");
            }
        }
        drop(st);
        STORE.with(|s| *s.borrow_mut() = None);
        crate::testing::remove_scratch(state, &dir);
    }
}

fn exposed(stops: f32) -> Edit {
    let mut e = Edit::default();
    e.light.exposure = stops;
    e
}

/// A thread that went quiet, or a Stop, lands what was done: the
/// sidecars reached take the new name, the rest are counted, and
/// the old files stay.
#[test]
fn a_stall_or_a_stop_lands_what_was_done_and_keeps_the_old_files() {
    for stop_pressed in [false, true] {
        let dir = scratch(if stop_pressed { "stop" } else { "stall" });
        let store = store_of(&dir);
        let app = window(4);
        let (state, _worker, files) = renaming(&app, &dir, &store, 4);
        {
            let mut st = state.borrow_mut();
            st.current = Some(0);
            st.develop.edit.look_lut = named("Neon");
            for (i, f) in files.iter().enumerate() {
                let edit = st.develop.edit.clone();
                st.sidecars[i].record(edit);
                st.sidecars[i].save(f).unwrap();
            }
            show_looks(&st, &st.develop.edit.look_lut, &app);
        }
        answer(&state, &app, "Glow");
        let (generation, job) = sent();
        if stop_pressed {
            // Stop, before the thread has done anything.
            app.invoke_look_rename_answered(false);
            assert!(!app.get_look_rename_open());
            job.run(&|| {});
        } else {
            // The thread does one sidecar and goes quiet on the next:
            // the watch lands it.
            let stop = state
                .borrow()
                .sheets
                .look_renaming
                .as_ref()
                .unwrap()
                .stop
                .clone();
            job.run(&|| stop.store(true, Ordering::Relaxed));
            heard(&mut state.borrow_mut(), &app, generation, false);
        }
        // Over only when the thread says it is done.
        assert!(state.borrow().sheets.look_renaming.is_some());
        heard(&mut state.borrow_mut(), &app, generation, true);
        assert!(state.borrow().sheets.look_renaming.is_none());
        let status = app.get_status().to_string();
        let left = if stop_pressed { 3 } else { 2 };
        assert!(
            status.contains(&format!(
                "{left} frames' edits could not be read or written and still name Neon"
            )),
            "{status}"
        );
        assert!(store.join("Neon.cube").exists() && store.join("Glow.cube").exists());
        let renamed = (1..4)
            .filter(|&i| {
                !Sidecar::load_as_file(&files[i])
                    .unwrap()
                    .unwrap()
                    .names_look("Neon")
            })
            .count();
        assert_eq!(renamed, if stop_pressed { 0 } else { 1 });
        STORE.with(|s| *s.borrow_mut() = None);
        crate::testing::remove_scratch(state, &dir);
    }
}

/// Sidecars the rename cannot reach keep the old files: a frame
/// under a root that is offline, a frame followed to an archive and
/// not read yet, and every frame when sidecars are off.
#[test]
fn sidecars_out_of_reach_keep_the_old_files() {
    for case in ["offline", "followed", "off"] {
        let dir = scratch(case);
        let store = store_of(&dir);
        let (app, state, files) = two_on_neon(&dir, &store);
        {
            let mut st = state.borrow_mut();
            match case {
                "offline" => {
                    st.from_row[1].read = false;
                    st.views.library.offline.insert(dir.to_path_buf());
                }
                "followed" => {
                    st.from_row[1].read = false;
                    crate::sync::follow_for_test(
                        &mut st,
                        files[1].clone(),
                        dir.join("local").join("f1.tif"),
                        dir.to_path_buf(),
                    );
                }
                _ => st.window.write_sidecars = false,
            }
        }
        answer(&state, &app, "Glow");
        run_sent(&state, &app);
        let status = app.get_status().to_string();
        assert!(status.contains("could not be reached"), "{case}: {status}");
        assert!(
            store.join("Neon.cube").exists() && store.join("Glow.cube").exists(),
            "{case}"
        );
        STORE.with(|s| *s.borrow_mut() = None);
        crate::testing::remove_scratch(state, &dir);
    }
}

/// The landing on the window's thread at ten thousand frames: one
/// pass over the list, not one a sidecar. Timed at two sizes and held
/// to the growth of a pass: four times the frames take about four times
/// as long, where a scan per sidecar takes sixteen. A bound in growth,
/// not in time, holds on a runner of any speed. The bound sits well
/// above four because a shared runner has given eleven.
#[test]
fn landing_ten_thousand_sidecars_is_one_pass() {
    // The best of a few runs, so a stall on a busy machine counts for
    // none of them, and a floor under the small one, so a landing too
    // quick to time cannot make the ratio.
    let best = |n: usize, runs: usize| (0..runs).map(|run| land_sidecars(n, run)).min().unwrap();
    let small = best(2_500, 5).max(std::time::Duration::from_millis(2));
    let large = best(10_000, 5);
    let ratio = large.as_secs_f64() / small.as_secs_f64();
    eprintln!(
        "landing 2,500 sidecars: {:.4} s, 10,000: {:.4} s, ratio {ratio:.1}",
        small.as_secs_f64(),
        large.as_secs_f64()
    );
    assert!(ratio < 12.0, "{small:?} then {large:?}: {ratio:.1}x");
}

/// One landing of `n` written sidecars, checked, and its time.
fn land_sidecars(n: usize, run: usize) -> std::time::Duration {
    let dir = scratch(&format!("landing-{n}-{run}"));
    let store = store_of(&dir);
    STORE.with(|s| *s.borrow_mut() = Some(store.clone()));
    let app = window(0);
    let files: Vec<PathBuf> = (0..n)
        .map(|i| PathBuf::from("/nowhere").join(format!("IMG_{i:05}.CR3")))
        .collect();
    let (state, _worker) = state_for(&app, files.clone());
    let mut written = Sidecar::default();
    written.record(Edit {
        look_lut: named("Glow"),
        ..Edit::default()
    });
    let reached: Reached = files
        .iter()
        .map(|f| (f.clone(), Some(None), Outcome::Written(written.clone())))
        .collect();
    {
        let mut st = state.borrow_mut();
        st.window.write_sidecars = true;
        st.sheets.look_rename_generation = 7;
        st.sheets.look_renaming = Some(Renaming {
            store: PathBuf::new(),
            linked: true,
            unlinking: false,
            generation: 7,
            old: "Neon".into(),
            new: "Glow".into(),
            pairs: Vec::new(),
            frames: files.len(),
            done: Rewritten::default(),
            started: std::time::Instant::now(),
            reached: Arc::new(Mutex::new(reached)),
            stop: Arc::new(AtomicBool::new(false)),
            taken: 0,
            landed: false,
            thread_out: true,
            catch: HashMap::new(),
            catch_paths: BTreeSet::new(),
            written: HashMap::new(),
            gave_up: false,
            reported: false,
        });
    }
    let clock = std::time::Instant::now();
    heard(&mut state.borrow_mut(), &app, 7, true);
    let took = clock.elapsed();
    let status = app.get_status().to_string();
    assert!(
        status.starts_with(&format!("renamed Neon to Glow: 0 files, {n} frames")),
        "{status}"
    );
    assert!(state.borrow().sidecars[n - 1].names_look("Glow"));
    STORE.with(|s| *s.borrow_mut() = None);
    crate::testing::remove_scratch(state, &dir);
    took
}

/// A frame given the look by an edit that would not save, its file
/// still the one from before: the rename keeps the edit, under the new
/// name, and does not read the old file over it.
#[test]
fn a_rename_keeps_an_edit_that_failed_to_save() {
    let dir = scratch("unsaved");
    let store = store_of(&dir);
    let (app, state, files) = two_on_neon(&dir, &store);
    {
        let mut st = state.borrow_mut();
        // On disk, frame 1 is as it was before the look.
        let mut before = Sidecar::default();
        before.record(exposed(0.25));
        before.save(&files[1]).unwrap();
        st.sidecars[1] = Sidecar::load_as_file(&files[1]).unwrap().unwrap();
        let mut edit = exposed(1.5);
        edit.look_lut = named("Neon");
        st.sidecars[1].record(edit);
        // A rating's save, with its XMP still to write.
        st.window.xmp_sidecars = true;
        st.sidecars[1].meta.rating = 3;
        crate::panel::saves::xmp_not_written(&mut st, 1);
        crate::sidecars::failed(&mut st, &files[1], crate::sidecars::Why::Other);
    }
    answer(&state, &app, "Glow");
    run_sent(&state, &app);
    let xmp = std::fs::read_to_string(files[1].with_extension("xmp")).unwrap();
    assert!(xmp.contains("<xmp:Rating>3</xmp:Rating>"), "{xmp}");
    let st = state.borrow();
    let edit = st.sidecars[1].current();
    assert_eq!(edit.light.exposure, 1.5, "the edit in the window");
    assert_eq!(edit.look_lut, named("Glow"));
    drop(st);
    let on_disk = Sidecar::load_as_file(&files[1]).unwrap().unwrap();
    assert_eq!(on_disk.current().light.exposure, 1.5, "and on disk");
    assert_eq!(on_disk.current().look_lut, named("Glow"));
    assert!(state.borrow().work.unsaved.edits.is_empty());
    STORE.with(|s| *s.borrow_mut() = None);
    crate::testing::remove_scratch(state, &dir);
}

/// The same where the save fails again (a folder has the sidecar's
/// name): the window keeps its edit under the old name, still not
/// saved, and the old name's files stay for it.
#[test]
fn a_rename_that_cannot_save_an_unsaved_edit_leaves_it_in_the_window() {
    let dir = scratch("unsaved-still");
    let store = store_of(&dir);
    let (app, state, files) = two_on_neon(&dir, &store);
    {
        let mut st = state.borrow_mut();
        let gcd = Sidecar::path_for(&files[1]);
        std::fs::remove_file(&gcd).unwrap();
        std::fs::create_dir(&gcd).unwrap();
        std::fs::write(gcd.join("held"), b"").unwrap();
        let mut edit = exposed(1.5);
        edit.look_lut = named("Neon");
        st.sidecars[1].record(edit);
        crate::sidecars::failed(&mut st, &files[1], crate::sidecars::Why::Other);
    }
    answer(&state, &app, "Glow");
    run_sent(&state, &app);
    let st = state.borrow();
    let edit = st.sidecars[1].current();
    assert_eq!(edit.light.exposure, 1.5);
    assert_eq!(edit.look_lut, named("Neon"));
    assert!(st.work.unsaved.edits.contains(&files[1]));
    assert!(store.join("Neon.cube").exists(), "{}", app.get_status());
    drop(st);
    STORE.with(|s| *s.borrow_mut() = None);
    crate::testing::remove_scratch(state, &dir);
}

/// The window with two frames, frame 0 open on "One" of `here`'s
/// looks, which the listing held has; and the disk touches made on this
/// thread so far.
fn on_one(here: &LooksHere) -> (App, Rc<Shared>, Vec<PathBuf>, usize) {
    here.put("Film/One");
    here.put("Film/Two");
    let app = window(2);
    let (state, worker) = state_for(&app, {
        (0..2)
            .map(|i| {
                let f = here.0.join(format!("f{i}.tif"));
                std::fs::write(&f, b"x").unwrap();
                f
            })
            .collect()
    });
    drop(worker);
    let files = state.borrow().files.clone();
    let asked = std::time::Instant::now();
    {
        let mut st = state.borrow_mut();
        st.window.write_sidecars = true;
        st.window.deletes_allowed = true;
        st.current = Some(0);
        st.develop.edit.look_lut = named("Film/One");
        for (i, f) in files.iter().enumerate() {
            let edit = st.develop.edit.clone();
            st.sidecars[i].record(edit);
            st.sidecars[i].save(f).unwrap();
        }
        looks_wanted(&mut st, &app);
    }
    here.come(&state, &app, asked);
    (app, state, files, greycard_edit_io::disk::touches_here())
}

fn listed_names(state: &Rc<Shared>) -> Vec<String> {
    let st = state.borrow();
    st.develop.looks.iter().map(|e| e.name.clone()).collect()
}

fn in_film(here: &LooksHere) -> Vec<String> {
    there(&here.dir().join("Film"))
}

fn looks_named(files: &[PathBuf]) -> Vec<String> {
    let look = |f: &PathBuf| {
        let s = Sidecar::load_as_file(f).unwrap().unwrap();
        s.current().look_lut.lut.name().to_string()
    };
    files.iter().map(look).collect()
}

/// A rename from the button to its end while a walk of the looks folder
/// is out that does not return: the sheet is up at once, the files and
/// the edits are renamed, the list shows it, and nothing of the looks
/// is walked, looked at, or removed on the window's thread. The walk
/// that was out does not bring the old name back.
#[test]
fn a_rename_waits_for_no_walk_and_touches_nothing_here() {
    let here = LooksHere::new("rename-off");
    let (app, state, files, touches) = on_one(&here);
    let stall = greycard_edit_io::looks::stall::walks_of(&here.dir());
    looks_wanted(&mut state.borrow_mut(), &app);
    let asked = std::time::Instant::now();

    answer(&state, &app, "Glow");
    assert_eq!(app.get_status(), "renaming Film/One to Film/Glow...");
    assert_eq!(looks_named(&files), ["Film/One", "Film/One"]);
    // The files made under the new name.
    land_next(&state, &app);
    assert_eq!(in_film(&here), ["Glow.cube", "One.cube", "Two.cube"]);
    let (generation, job) = sent();
    job.run(&|| {});
    heard(&mut state.borrow_mut(), &app, generation, true);
    assert_eq!(looks_named(&files), ["Film/Glow", "Film/Glow"]);
    // The sheet is gone and the new name shown before the old file is:
    // its removal may hang too.
    assert!(!app.get_look_rename_open());
    assert_eq!(app.get_look_name(), "Film/Glow");
    assert_eq!(app.get_look_warning(), "");
    assert!(app.get_look_renamable());
    assert!(state.borrow().sheets.look_renaming.is_some());
    land_next(&state, &app);
    assert!(state.borrow().sheets.look_renaming.is_none());
    assert_eq!(in_film(&here), ["Glow.cube", "Two.cube"]);
    assert_eq!(listed_names(&state), ["Film/Glow", "Film/Two"]);
    assert!(
        app.get_status()
            .starts_with("renamed Film/One to Film/Glow: 1 file, 2 frames"),
        "{}",
        app.get_status()
    );
    assert_eq!(greycard_edit_io::disk::touches_here(), touches);
    drop(stall);
    here.come(&state, &app, asked);
    assert_eq!(listed_names(&state), ["Film/Glow", "Film/Two"]);
}

/// A name taken outside the app since the folder was listed: the sheet
/// cannot know, and the rename itself refuses it, with the file there,
/// the look, and every edit as they were.
#[test]
fn a_name_taken_a_moment_ago_is_refused_by_the_rename_itself() {
    let here = LooksHere::new("rename-clash");
    let (app, state, files, touches) = on_one(&here);
    let theirs = here.dir().join("Film").join("glow.cube");
    std::fs::write(&theirs, "theirs").unwrap();
    let asked = std::time::Instant::now();
    let stall = greycard_edit_io::looks::stall::walks_of(&here.dir());
    answer(&state, &app, "Glow");
    land_next(&state, &app);
    assert!(!app.get_look_rename_open() && !app.get_look_rename_working());
    assert!(state.borrow().sheets.look_renaming.is_none());
    assert_eq!(
        app.get_status(),
        "Film/One was not renamed: \"Glow.cube\" is in the look folder already."
    );
    assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "theirs");
    assert_eq!(in_film(&here), ["One.cube", "Two.cube", "glow.cube"]);
    assert_eq!(looks_named(&files), ["Film/One", "Film/One"]);
    drop(stall);
    // The walk asked then has the sheet know it.
    here.come(&state, &app, asked);
    ask(&mut state.borrow_mut(), &app);
    app.set_look_rename_name("Glow".into());
    app.invoke_look_rename_edited();
    assert_ne!(app.get_look_rename_refusal(), "");
    assert_eq!(greycard_edit_io::disk::touches_here(), touches);
}

/// The name typed is refused as soon as a walk finds it taken, with the
/// sheet up; and the sheet goes when the look itself is gone.
#[test]
fn an_open_sheet_takes_in_what_a_walk_finds() {
    let here = LooksHere::new("rename-listed");
    let (app, state, _files, touches) = on_one(&here);
    ask(&mut state.borrow_mut(), &app);
    app.set_look_rename_name("Glow".into());
    app.invoke_look_rename_edited();
    assert!(app.get_look_rename_ready());
    // A walk finds the file made and not yet written, no look so far.
    std::fs::write(here.dir().join("Film").join("Glow.cube"), "").unwrap();
    here.walk_out();
    here.put("Film/Glow");
    let asked = std::time::Instant::now();
    looks_wanted(&mut state.borrow_mut(), &app);
    here.come(&state, &app, asked);
    assert_eq!(app.get_look_rename_name(), "Glow", "as typed");
    assert_eq!(
        app.get_look_rename_refusal(),
        "There is a look called \"Glow\" already."
    );
    assert!(!app.get_look_rename_ready());
    rename_retry(here.dir(), here.0.join("away"));
    let asked = std::time::Instant::now();
    looks_wanted(&mut state.borrow_mut(), &app);
    here.come(&state, &app, asked);
    assert!(!app.get_look_rename_open());
    assert_eq!(
        app.get_status(),
        "Film/One has no file in the look folder to rename"
    );
    assert_eq!(greycard_edit_io::disk::touches_here(), touches);
}

/// The look folder gone since it was listed, as Rename is pressed: said,
/// and nothing changed.
#[test]
fn a_folder_gone_at_the_rename_changes_nothing() {
    let here = LooksHere::new("rename-gone");
    let (app, state, files, _) = on_one(&here);
    let stall = greycard_edit_io::looks::stall::walks_of(&here.dir());
    ask(&mut state.borrow_mut(), &app);
    let away = here.0.join("away");
    rename_retry(here.dir(), &away);
    app.set_look_rename_name("Glow".into());
    app.invoke_look_rename_edited();
    app.invoke_look_rename_answered(true);
    land_next(&state, &app);
    assert_eq!(
        app.get_status(),
        "Film/One has no file in the look folder now; nothing was renamed"
    );
    assert_eq!(there(&away.join("Film")), ["One.cube", "Two.cube"]);
    assert_eq!(looks_named(&files), ["Film/One", "Film/One"]);
    drop(stall);
}

/// Stop while the folder has not answered: the window is let go at once,
/// and the files made after are taken away as they land.
#[test]
fn a_stop_before_the_files_are_made_leaves_the_look_as_it_was() {
    let here = LooksHere::new("rename-stop");
    let (app, state, files, touches) = on_one(&here);
    answer(&state, &app, "Glow");
    app.invoke_look_rename_answered(false);
    assert!(!app.get_look_rename_open() && !app.get_look_rename_working());
    assert!(state.borrow().sheets.look_renaming.is_none());
    assert_eq!(app.get_status(), "Film/One was not renamed: stopped");
    let made = here.dir().join("Film").join("Glow.cube");
    land_next(&state, &app);
    // The thread may have made them before it was stopped: they go on a
    // thread of their own.
    let since = std::time::Instant::now();
    while made.exists() {
        assert!(since.elapsed().as_secs() < 60, "the new name stays");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_eq!(in_film(&here), ["One.cube", "Two.cube"]);
    assert_eq!(looks_named(&files), ["Film/One", "Film/One"]);
    assert_eq!(app.get_status(), "Film/One was not renamed: stopped");
    assert_eq!(greycard_edit_io::disk::touches_here(), touches);
}

/// Where the folder takes no hard link the file is a copy, and that too
/// is never put over one that is there.
#[test]
fn a_copy_never_goes_over_a_file() {
    let dir = scratch("copy");
    let from = table(&dir, "One.cube", &[]);
    let to = dir.join("Glow.cube");
    std::fs::write(&to, "theirs").unwrap();
    let e = copy_one(&from, &to).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read_to_string(&to).unwrap(), "theirs");
    assert_eq!(there(&dir), ["Glow.cube", "One.cube"]);
    std::fs::remove_file(&to).unwrap();
    copy_one(&from, &to).unwrap();
    assert_eq!(std::fs::read(&to).unwrap(), std::fs::read(&from).unwrap());
    assert_eq!(there(&dir), ["Glow.cube", "One.cube"]);
}

/// What a stopped rename takes away is only what it made: a table since
/// put under the new name stays, and so does the last one of the look.
#[test]
fn a_stop_takes_back_only_its_own() {
    let dir = scratch("take-back");
    let from = table(&dir, "One.cube", &[]);
    let to = dir.join("Glow.cube");
    let pair = [(from.clone(), to.clone())];
    link_all(&pair).unwrap();
    take_back(&pair);
    assert_eq!(there(&dir), ["One.cube"]);
    link_all(&pair).unwrap();
    std::fs::remove_file(&to).unwrap();
    std::fs::write(&to, "theirs").unwrap();
    take_back(&pair);
    assert_eq!(std::fs::read_to_string(&to).unwrap(), "theirs");
    std::fs::remove_file(&to).unwrap();
    link_all(&pair).unwrap();
    std::fs::remove_file(&from).unwrap();
    take_back(&pair);
    assert_eq!(there(&dir), ["Glow.cube"]);
    crate::testing::remove_dir_retry(&dir);
}

/// A table put under the old name while the edits were written, as long
/// as the one renamed, is not removed with it.
#[test]
fn a_table_replaced_during_a_rename_is_not_removed() {
    let dir = scratch("replaced");
    let from = table(&dir, "One.cube", &[]);
    let pair = [(from.clone(), dir.join("Glow.cube"))];
    link_all(&pair).unwrap();
    let was = std::fs::read_to_string(&from).unwrap();
    let theirs = was.replacen('0', "1", 1);
    assert_eq!(theirs.len(), was.len());
    std::fs::remove_file(&from).unwrap();
    std::fs::write(&from, &theirs).unwrap();
    assert_eq!(unlink_old(&pair).len(), 1);
    assert_eq!(std::fs::read_to_string(&from).unwrap(), theirs);
    crate::testing::remove_dir_retry(&dir);
}

/// A copy that cannot be made leaves nothing beside the look.
#[test]
fn a_copy_that_fails_leaves_nothing() {
    let dir = scratch("copy-fails");
    // Opens, and will not read.
    let from = dir.join("One.cube");
    std::fs::create_dir(&from).unwrap();
    assert!(copy_one(&from, &dir.join("Glow.cube")).is_err());
    assert_eq!(there(&dir), ["One.cube"]);
    crate::testing::remove_dir_retry(&dir);
}
