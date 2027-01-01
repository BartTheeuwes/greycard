//! A frame's position (jessolmstead/greycard#318): the frame menu's
//! Copy position, Paste position and Clear position, over the selection
//! as a rating is and taken back by culling's undo, and the METADATA
//! section's read-only lines, the author and the copyright (issue 892)
//! among them.
//!
//! A frame's position as the window shows it is the one set here (the
//! sidecar's meta), else the one another tool's XMP beside it gives,
//! else the one its camera wrote, as the index read it. Clear position
//! withholds all three: the frame shows none and exports none, the
//! camera's GPS staying in the raw and another tool's in its XMP, and
//! undo or Paste gives it one again. Copy takes whichever the frame
//! shows; Paste sets it on every frame chosen, over what each had.
//!
//! The XMP's and the camera's are kept once read, for the session. The
//! XMP's is read again for a frame whose position moved here, since
//! the write of the XMP that follows moves its GPS with it. The METADATA
//! line reads the XMP of the frame on screen alone and takes the rest
//! of the selection as far as it is kept, so a click over a large
//! selection on a share reads no file for it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use greycard_edit::meta::{Change, Place, Position, Text};
use greycard_library::Exif;
use slint::ComponentHandle;

use crate::panel::browser::{chosen_frames, chosen_keys, file_name, meta_on_selection};
use crate::worker::Worker;
use crate::{App, Shared, State, tr};

/// What the window keeps for the positions: the one copied, and the
/// XMPs' and the cameras' read so far.
#[derive(Debug, Default)]
pub(crate) struct Positions {
    /// The position Copy position took, and the name of the frame it
    /// came from.
    pub(crate) copied: Option<(Position, String)>,
    kept: RefCell<Kept>,
    /// The Geotag from GPX sheet's question while it is up.
    pub(crate) geotag: Option<crate::panel::geotag::Asked>,
    /// How many times the sheet was asked for: a read for it that lands
    /// after it was asked for again is let go.
    pub(crate) geotag_asks: u64,
}

/// Each file's XMP's position and what its row says, once read, by path.
#[derive(Debug, Default)]
struct Kept {
    beside: HashMap<PathBuf, Option<Position>>,
    camera: HashMap<PathBuf, Rc<Exif>>,
}

/// How far a position for file `file` is looked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Look {
    /// The sidecar's and what is kept, and nothing read.
    Kept,
    /// The XMP beside it read, when it is not kept and the file is not
    /// under a root that is offline.
    Read,
}

/// Where file `file` was taken as the window shows it: the position set
/// here, else the XMP's, else the camera's; none when it is withheld
/// here.
pub(crate) fn shown(st: &State, file: usize, look: Look) -> Option<Position> {
    match st.sidecars.get(file)?.meta.position {
        Some(Place::At(p)) => Some(p),
        Some(Place::Withheld) => None,
        None => beside(st, file, look).or_else(|| camera(st, file)?.gps),
    }
}

/// Another tool's position in the XMP beside file `file`
/// (`xmp::gps_beside`), kept once read.
fn beside(st: &State, file: usize, look: Look) -> Option<Position> {
    let path = st.files.get(file)?;
    if let Some(p) = st.sheets.position.kept.borrow().beside.get(path) {
        return *p;
    }
    let offline = st.views.library.offline.iter().any(|r| path.starts_with(r));
    if look == Look::Kept || offline {
        return None;
    }
    let p = greycard_edit_io::xmp::gps_beside(path);
    st.sheets
        .position
        .kept
        .borrow_mut()
        .beside
        .insert(path.clone(), p);
    p
}

/// Whether `path`'s XMP position is kept already, so no file need be
/// read for it.
pub(crate) fn beside_kept(st: &State, path: &std::path::Path) -> bool {
    st.sheets.position.kept.borrow().beside.contains_key(path)
}

/// Another tool's position in the XMP beside `path`, as a read off the
/// window's thread found it (`xmp::gps_beside`), kept as [`beside`]
/// keeps one it reads.
pub(crate) fn keep_beside(st: &State, path: PathBuf, p: Option<Position>) {
    st.sheets.position.kept.borrow_mut().beside.insert(path, p);
}

/// What file `file`'s row says of its head, kept once found until the
/// index reads files again ([`reindexed`]); the file itself is never
/// opened. None for a file the index has no row for: the index
/// is asked again later, as the time shift's camera time is.
pub(crate) fn camera(st: &State, file: usize) -> Option<Rc<Exif>> {
    let path = st.files.get(file)?;
    if let Some(c) = st.sheets.position.kept.borrow().camera.get(path) {
        return Some(c.clone());
    }
    let id = st.views.index_ids.get(file).copied().flatten()?;
    let exif = st
        .views
        .index_reader
        .as_ref()?
        .by_id(id)
        .ok()
        .flatten()?
        .exif;
    let said = Rc::new(exif);
    st.sheets
        .position
        .kept
        .borrow_mut()
        .camera
        .insert(path.clone(), said.clone());
    Some(said)
}

/// The index has read files again: every row is asked of
/// it again when next shown. A file rewritten in place, an export over
/// an earlier one above all, can say a place its old row did not, and
/// the window would otherwise keep the old row's word for the session.
pub(crate) fn reindexed(st: &State) {
    st.sheets.position.kept.borrow_mut().camera.clear();
}

/// The positions of `files` moved here: their XMPs are read again when
/// next asked, the write that follows having moved their GPS.
pub(crate) fn moved(st: &mut State, files: &[usize]) {
    let mut kept = st.sheets.position.kept.borrow_mut();
    for path in files.iter().filter_map(|&f| st.files.get(f)) {
        kept.beside.remove(path);
    }
}

/// The selection's position in words, as the METADATA line says it:
/// the one every frame chosen shows, nothing when none shows one, and
/// Mixed when two differ.
pub(crate) fn words(st: &State) -> String {
    let cells = chosen_frames(st);
    let on_screen = st.current.and_then(|c| st.file_at(c));
    let mut each = st.files_of(&cells).into_iter().map(|f| {
        let look = if Some(f) == on_screen {
            Look::Read
        } else {
            Look::Kept
        };
        shown(st, f, look)
    });
    let Some(first) = each.next() else {
        return String::new();
    };
    if each.all(|p| p == first) {
        first.map(|p| p.to_string()).unwrap_or_default()
    } else {
        // Metadata: the Position line when the chosen frames' differ
        tr!("Mixed")
    }
}

/// The selection's author and copyright: each the one every frame
/// chosen has, nothing when none has one, and Mixed when two differ. A
/// frame's own ([`Credit`]) stands before what its file's EXIF has, each
/// of the two by itself, as in its exports. The file's is from the
/// index's rows, no file read, and no further than the frame that makes
/// both Mixed. A frame standing in from its row has no credit yet, so
/// the file's stands until its sidecar is read.
///
/// [`Credit`]: greycard_edit::meta::Credit
fn rights(st: &State) -> (String, String) {
    let cells = chosen_frames(st);
    let mut each = st.files_of(&cells).into_iter().map(|f| {
        let own = |field| {
            st.sidecars
                .get(f)
                .map(|s| s.meta.text(field).into_owned())
                .filter(|t| !t.is_empty())
        };
        let (by, notice) = (own(Text::Author), own(Text::Copyright));
        if by.is_some() && notice.is_some() {
            return (by, notice);
        }
        let file = camera(st, f);
        let file = file.as_deref();
        (
            by.or_else(|| file?.artist.clone()),
            notice.or_else(|| file?.copyright.clone()),
        )
    });
    let Some((by, notice)) = each.next() else {
        return Default::default();
    };
    let (mut one_by, mut one_notice) = (true, true);
    for (b, n) in each {
        one_by = one_by && b == by;
        one_notice = one_notice && n == notice;
        if !one_by && !one_notice {
            break;
        }
    }
    let said = |one: bool, text: Option<String>| {
        if one {
            text.unwrap_or_default()
        } else {
            // Metadata: the Author or Copyright line when the chosen frames' differ
            tr!("Mixed")
        }
    };
    (said(one_by, by), said(one_notice, notice))
}

/// Put the selection's position, its author and copyright, and its
/// files' EXIF on the METADATA section.
pub(crate) fn show(st: &State, app: &App) {
    let words = words(st);
    if app.get_frame_position() != words.as_str() {
        app.set_frame_position(words.into());
    }
    let (author, copyright) = rights(st);
    if app.get_frame_author() != author.as_str() {
        app.set_frame_author(author.into());
    }
    if app.get_frame_copyright() != copyright.as_str() {
        app.set_frame_copyright(copyright.into());
    }
    crate::panel::fields::show(st, app);
}

/// The frame menu's items for a right-click on cell `cell`, over the
/// cells `frames`: Copy when the frame shows a position, Paste when one
/// is copied, Clear when the frame shows one (its camera's or an XMP's
/// included) or a frame chosen has one set here. The rest of the
/// selection is asked of the sidecars alone, so a menu over thousands
/// reads no file.
pub(crate) fn menu_asked(st: &State, app: &App, cell: usize, frames: &[usize]) {
    let copy = st
        .file_at(cell)
        .is_some_and(|f| shown(st, f, Look::Read).is_some());
    let clear = copy
        || st
            .files_of(frames)
            .iter()
            .any(|&f| matches!(st.sidecars[f].meta.position, Some(Place::At(_))));
    app.set_menu_position_copy(copy);
    app.set_menu_position_paste(st.sheets.position.copied.is_some());
    app.set_menu_position_clear(clear);
}

/// Copy position from the frame menu: the position the frame
/// right-clicked shows, for Paste position to set.
pub(crate) fn copy(st: &mut State, app: &App) {
    let cell = st.views.menu_file.or(st.current);
    copy_of(st, app, cell);
}

/// The position cell `cell`'s frame shows, copied for Paste position,
/// and said as a toast either way.
fn copy_of(st: &mut State, app: &App, cell: Option<usize>) {
    let Some(file) = cell.and_then(|c| st.file_at(c)) else {
        return;
    };
    let name = file_name(&st.files[file]);
    let said = match shown(st, file, Look::Read) {
        Some(p) => {
            st.sheets.position.copied = Some((p, name.clone()));
            // After the frame menu's Copy position
            tr!("copied the position of {name}", name = name)
        }
        // Copy position on a frame that has none
        None => tr!("nothing copied: {name} has no position", name = name),
    };
    crate::panel::plate::say_done(st, app, said);
}

/// Paste position: the position copied, on every frame chosen, over
/// whatever each had, said as a toast as Copy position is; false
/// when none is copied.
pub(crate) fn paste(state: &Rc<Shared>, app: &App, worker: &Rc<Worker>) -> bool {
    let (copied, chosen) = {
        let st = state.borrow();
        let copied = st.sheets.position.copied.clone();
        (copied, chosen_keys(&st).len())
    };
    let Some((p, from)) = copied.filter(|_| chosen > 0) else {
        return false;
    };
    // Said first: a frame the paste takes out of the filtered list is
    // said after it, and that word is the one to read.
    crate::panel::plate::say_done(&mut state.borrow_mut(), app, pasted_words(&from, chosen));
    meta_on_selection(state, app, worker, Change::Position(Some(p)))
}

/// The words for a paste of the position copied from `from` on `n`
/// frames.
fn pasted_words(from: &str, n: usize) -> String {
    tr!(
        // After the frame menu's Paste position
        "pasted the position of {name} onto {n} frame"
            | "pasted the position of {name} onto {n} frames" % n,
        name = from
    )
}

/// Clear position: every frame chosen withheld, so none shows or
/// exports a position, the camera's and an XMP's included.
pub(crate) fn clear(state: &Rc<Shared>, app: &App, worker: &Rc<Worker>) -> bool {
    let change = Change::Position(None);
    {
        let mut st = state.borrow_mut();
        if chosen_keys(&st).is_empty() {
            return false;
        }
        // Said first, as a paste is.
        let word = crate::tags::notice(&change);
        crate::panel::plate::say_done(&mut st, app, word);
    }
    meta_on_selection(state, app, worker, change)
}

pub(crate) fn install(app: &App, state: &Rc<Shared>, worker: &Rc<Worker>) {
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_menu_copy_position(move || {
            if let Some(app) = app_weak.upgrade() {
                copy(&mut state.borrow_mut(), &app);
            }
        });
    }
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_menu_paste_position(move || {
            if let Some(app) = app_weak.upgrade() {
                paste(&state, &app, &worker);
            }
        });
    }
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_menu_clear_position(move || {
            if let Some(app) = app_weak.upgrade() {
                clear(&state, &app, &worker);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panel::cull::enter_cull;
    use crate::testing::{folder, state_for, window};

    fn positions(st: &State) -> Vec<Option<Place>> {
        st.sidecars.iter().map(|s| s.meta.position).collect()
    }

    /// Copy takes the frame's position, Paste sets it on the whole
    /// selection and culling's undo takes it back, Clear withholds it on
    /// each; the METADATA line follows, Mixed between.
    #[test]
    fn copy_paste_and_clear_go_over_the_selection_and_undo_takes_them_back() {
        let app = window(3);
        let (state, worker) = state_for(&app, folder(3));
        app.invoke_select(0);
        let here = Position::new(50.829612, -0.857104, Some(3.2));
        let at = here.map(Place::At);
        state.borrow_mut().sidecars[0].meta.position = at;
        enter_cull(&mut state.borrow_mut(), &app, 0);
        copy(&mut state.borrow_mut(), &app);
        assert_eq!(
            state.borrow().sheets.position.copied.as_ref().map(|c| c.0),
            here
        );
        let said = crate::testing::toast(&app);
        assert!(said.starts_with("copied the position of"), "{said}");

        // The three chosen, the copy pasted over them.
        state.borrow_mut().views.picked = vec![0, 1, 2];
        assert!(paste(&state, &app, &worker));
        assert_eq!(positions(&state.borrow()), [at, at, at]);
        let from = state.borrow().sheets.position.copied.clone().unwrap().1;
        assert_eq!(crate::testing::toast(&app), pasted_words(&from, 3));
        let said = here.unwrap().to_string();
        assert_eq!(words(&state.borrow()), said);
        assert_eq!(app.get_frame_position(), said.as_str());

        // Clear withholds all three; culling's undo puts them back.
        assert!(clear(&state, &app, &worker));
        let withheld = Some(Place::Withheld);
        assert_eq!(positions(&state.borrow()), [withheld; 3]);
        assert_eq!(crate::testing::toast(&app), "No position");
        assert_eq!(words(&state.borrow()), "");
        app.invoke_undo();
        assert_eq!(positions(&state.borrow()), [at, at, at]);

        // Frames that differ are Mixed.
        state.borrow_mut().sidecars[1].meta.position = None;
        assert_eq!(words(&state.borrow()), "Mixed");
    }

    /// Copy is said as a toast in every view, and so is a frame with
    /// nothing to copy.
    #[test]
    fn copy_is_said_as_a_toast_in_every_view() {
        let app = window(2);
        let (state, _worker) = state_for(&app, folder(2));
        app.invoke_select(0);
        state.borrow_mut().sidecars[0].meta.position =
            Position::new(50.8, -0.86, None).map(Place::At);
        copy(&mut state.borrow_mut(), &app);
        let said = crate::testing::toast(&app);
        assert!(said.starts_with("copied the position of"), "{said}");

        enter_cull(&mut state.borrow_mut(), &app, 0);
        state.borrow_mut().sidecars[0].meta.position = None;
        copy(&mut state.borrow_mut(), &app);
        let said = crate::testing::toast(&app);
        assert!(said.ends_with("has no position"), "{said}");
    }

    /// A frame showing its camera's position offers Clear, and a clear
    /// withholds it: the frame shows none, has none to copy, and undo
    /// gives the camera's back.
    #[test]
    fn a_clear_withholds_the_cameras_position_too() {
        let app = window(1);
        let (state, worker) = state_for(&app, folder(1));
        app.invoke_select(0);
        let path = state.borrow().files[0].clone();
        let camera = Position::new(10.0, 20.0, None);
        state
            .borrow()
            .sheets
            .position
            .kept
            .borrow_mut()
            .camera
            .insert(
                path,
                Rc::new(Exif {
                    gps: camera,
                    ..Default::default()
                }),
            );
        enter_cull(&mut state.borrow_mut(), &app, 0);
        assert_eq!(shown(&state.borrow(), 0, Look::Kept), camera);
        menu_asked(&state.borrow(), &app, 0, &[0]);
        assert!(app.get_menu_position_clear(), "offered on the camera's");

        assert!(clear(&state, &app, &worker));
        assert_eq!(positions(&state.borrow()), [Some(Place::Withheld)]);
        assert_eq!(shown(&state.borrow(), 0, Look::Kept), None);
        assert_eq!(words(&state.borrow()), "");
        menu_asked(&state.borrow(), &app, 0, &[0]);
        assert!(!app.get_menu_position_copy(), "nothing to copy");
        assert!(!app.get_menu_position_clear(), "nothing to clear");

        app.invoke_undo();
        assert_eq!(positions(&state.borrow()), [None]);
        assert_eq!(shown(&state.borrow(), 0, Look::Kept), camera);
    }

    /// METADATA says the artist and the copyright the files hold, from
    /// the index: Mixed over frames that differ, one of them with none
    /// included, and nothing for a frame with none. The files are not
    /// opened: they are gone by the time the lines are asked for.
    #[test]
    fn the_files_author_and_copyright_follow_the_selection() {
        use greycard_library::fixture::{R5, write_frame, write_frame_by};
        let dir = crate::testing::scratch_dir("meta-rights");
        std::fs::create_dir_all(&dir).unwrap();
        let dir = dunce::canonicalize(&dir).unwrap();
        let files: Vec<PathBuf> = ["a.tif", "b.tif", "c.tif", "d.tif"]
            .iter()
            .map(|n| dir.join(n))
            .collect();
        write_frame_by(&files[0], &R5, 1, "Zoë", "© Zoë");
        write_frame_by(&files[1], &R5, 2, "Zoë", "© Jo");
        write_frame(&files[2], &R5, 3);
        write_frame(&files[3], &R5, 4);
        let db = dir.join("index").join("library.sqlite");
        let mut writer = greycard_library::Library::open(&db).unwrap();
        writer.index_folder(&dir, &mut |_| {}).unwrap();
        drop(writer);
        let app = window(files.len());
        let (state, _worker) = state_for(&app, files.clone());
        state.borrow_mut().views.index_reader =
            Some(greycard_library::Library::open_read_only(&db).unwrap());
        app.invoke_select(0);
        crate::library::refresh_ids(&mut state.borrow_mut());
        enter_cull(&mut state.borrow_mut(), &app, 0);
        for f in &files {
            std::fs::remove_file(f).unwrap();
        }
        // The first is the frame on screen.
        let said = |picked: &[usize]| {
            crate::panel::cull::cull_select(&mut state.borrow_mut(), &app, picked[0]);
            state.borrow_mut().views.picked = picked.to_vec();
            show(&state.borrow(), &app);
            (
                app.get_frame_author().to_string(),
                app.get_frame_copyright().to_string(),
            )
        };
        let pair = |a: &str, c: &str| (a.to_string(), c.to_string());
        assert_eq!(said(&[0]), pair("Zoë", "© Zoë"));
        assert_eq!(said(&[0, 1]), pair("Zoë", "Mixed"));
        assert_eq!(said(&[0, 1, 2]), pair("Mixed", "Mixed"));
        assert_eq!(said(&[2, 3]), pair("", ""));

        state.borrow_mut().views.index_reader = None;
        drop(state);
        crate::testing::remove_dir_retry(&dir);
    }

    /// Each of the two lines is there only with something to say.
    #[test]
    fn the_author_and_copyright_lines_are_there_only_with_words() {
        let app = window(1);
        let (_state, _worker) = state_for(&app, Vec::new());
        app.set_culling(false);
        app.set_panel_tab("Info".into());
        for (author, copyright) in [("", ""), ("Zoë", ""), ("", "© Zoë"), ("Zoë", "Mixed")] {
            app.set_frame_author(author.into());
            app.set_frame_copyright(copyright.into());
            crate::testing::settle(&app);
            for (id, words) in [
                ("MetaSection::author-text", author),
                ("MetaSection::copyright-text", copyright),
            ] {
                let there = usize::from(!words.is_empty());
                assert_eq!(crate::testing::count_id(&app, id), there, "{id} {words:?}");
                if there == 1 {
                    assert_eq!(crate::testing::label_of(&app, id), words);
                }
            }
        }
    }

    /// A paste says where the position came from and how many frames
    /// took it.
    #[test]
    fn a_paste_says_where_from_and_on_how_many() {
        assert_eq!(
            pasted_words("a.ORF", 1),
            "pasted the position of a.ORF onto 1 frame"
        );
        assert_eq!(
            pasted_words("a.ORF", 3),
            "pasted the position of a.ORF onto 3 frames"
        );
    }

    /// A camera's position kept from an old row is let go once the
    /// index reads files again, so an export written over an earlier
    /// one shows the place its new head says.
    #[test]
    fn a_camera_s_position_is_asked_again_after_the_index_reads_again() {
        let app = window(1);
        let (state, _worker) = state_for(&app, folder(1));
        let path = state.borrow().files[0].clone();
        let st = state.borrow();
        st.sheets
            .position
            .kept
            .borrow_mut()
            .camera
            .insert(path.clone(), Default::default());
        reindexed(&st);
        assert!(!st.sheets.position.kept.borrow().camera.contains_key(&path));
    }
}
