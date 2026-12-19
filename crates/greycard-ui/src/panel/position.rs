//! A frame's position (jessolmstead/greycard#318): the frame menu's
//! Copy position, Paste position and Clear position, over the selection
//! as a rating is and taken back by culling's undo, and the METADATA
//! section's read-only line.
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

use greycard_edit::meta::{Change, Place, Position};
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

/// Each file's XMP's position and its camera's, once read, by path.
#[derive(Debug, Default)]
struct Kept {
    beside: HashMap<PathBuf, Option<Position>>,
    camera: HashMap<PathBuf, Option<Position>>,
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
        None => beside(st, file, look).or_else(|| camera(st, file)),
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

/// File `file`'s camera's position, as the index read it from the
/// file's head, kept once found until the index reads files again
/// ([`reindexed`]). None for a file the index has no row for: the index
/// is asked again later, as the time shift's camera time is.
fn camera(st: &State, file: usize) -> Option<Position> {
    let path = st.files.get(file)?;
    if let Some(p) = st.sheets.position.kept.borrow().camera.get(path) {
        return *p;
    }
    let id = st.views.index_ids.get(file).copied().flatten()?;
    let entry = st.views.index_reader.as_ref()?.by_id(id).ok().flatten()?;
    st.sheets
        .position
        .kept
        .borrow_mut()
        .camera
        .insert(path.clone(), entry.exif.gps);
    entry.exif.gps
}

/// The index has read files again: every camera's position is asked of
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

/// Put the selection's position on the METADATA section.
pub(crate) fn show(st: &State, app: &App) {
    let words = words(st);
    if app.get_frame_position() != words.as_str() {
        app.set_frame_position(words.into());
    }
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

/// The position cell `cell`'s frame shows, copied for Paste position;
/// said on the status line either way, and in Cull over the picture
/// too, as a paste and a culling key are.
fn copy_of(st: &mut State, app: &App, cell: Option<usize>) {
    let Some(file) = cell.and_then(|c| st.file_at(c)) else {
        return;
    };
    let name = file_name(&st.files[file]);
    let copied = shown(st, file, Look::Read);
    let (line, word) = match copied {
        Some(p) => {
            st.sheets.position.copied = Some((p, name.clone()));
            (
                // Status line, after the frame menu's Copy position
                tr!("copied the position of {name}", name = name),
                // Cull: the word over the picture after Copy position
                tr!("Position copied"),
            )
        }
        None => (
            // Status line: Copy position on a frame that has none
            tr!("nothing copied: {name} has no position", name = name),
            // Cull: the word over the picture after Copy position on a
            // frame that has none
            tr!("No position to copy"),
        ),
    };
    app.set_status(line.into());
    if crate::panel::cull::cull_mode(st) {
        crate::panel::browser::say_notice(st, app, word);
    }
}

/// Paste position: the position copied, on every frame chosen, over
/// whatever each had, said on the status line as Copy position is;
/// false when none is copied.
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
    app.set_status(pasted_words(&from, chosen).into());
    meta_on_selection(state, app, worker, Change::Position(Some(p)))
}

/// What the status line says of a paste of the position copied from
/// `from` on `n` frames.
fn pasted_words(from: &str, n: usize) -> String {
    tr!(
        // Status line, after the frame menu's Paste position
        "pasted the position of {name} onto {n} frame"
            | "pasted the position of {name} onto {n} frames" % n,
        name = from
    )
}

/// Clear position: every frame chosen withheld, so none shows or
/// exports a position, the camera's and an XMP's included.
pub(crate) fn clear(state: &Rc<Shared>, app: &App, worker: &Rc<Worker>) -> bool {
    meta_on_selection(state, app, worker, Change::Position(None))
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
        assert!(app.get_status().contains("copied"), "{}", app.get_status());
        // In Cull, over the picture too.
        assert_eq!(app.get_notice(), "Position copied");
        assert!(app.get_notice_on());

        // The three chosen, the copy pasted over them.
        state.borrow_mut().views.picked = vec![0, 1, 2];
        assert!(paste(&state, &app, &worker));
        assert_eq!(positions(&state.borrow()), [at, at, at]);
        assert_eq!(app.get_notice(), "Position set");
        let from = state.borrow().sheets.position.copied.clone().unwrap().1;
        assert_eq!(app.get_status().as_str(), pasted_words(&from, 3));
        let said = here.unwrap().to_string();
        assert_eq!(words(&state.borrow()), said);
        assert_eq!(app.get_frame_position(), said.as_str());

        // Clear withholds all three; culling's undo puts them back.
        assert!(clear(&state, &app, &worker));
        let withheld = Some(Place::Withheld);
        assert_eq!(positions(&state.borrow()), [withheld; 3]);
        assert_eq!(app.get_notice(), "No position");
        assert_eq!(words(&state.borrow()), "");
        app.invoke_undo();
        assert_eq!(positions(&state.borrow()), [at, at, at]);

        // Frames that differ are Mixed.
        state.borrow_mut().sidecars[1].meta.position = None;
        assert_eq!(words(&state.borrow()), "Mixed");
    }

    /// Copy is said over the picture in Cull alone; elsewhere the status
    /// line says it, as every other word there. A frame with nothing to
    /// copy says so the same ways.
    #[test]
    fn copy_is_said_over_the_picture_in_cull_alone() {
        let app = window(2);
        let (state, _worker) = state_for(&app, folder(2));
        app.invoke_select(0);
        state.borrow_mut().sidecars[0].meta.position =
            Position::new(50.8, -0.86, None).map(Place::At);
        copy(&mut state.borrow_mut(), &app);
        assert!(app.get_status().contains("copied"), "{}", app.get_status());
        assert!(!app.get_notice_on(), "not over the picture outside Cull");

        enter_cull(&mut state.borrow_mut(), &app, 0);
        state.borrow_mut().sidecars[0].meta.position = None;
        copy(&mut state.borrow_mut(), &app);
        assert!(
            app.get_status().contains("no position"),
            "{}",
            app.get_status()
        );
        assert_eq!(app.get_notice(), "No position to copy");
        assert!(app.get_notice_on());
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
            .insert(path, camera);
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
            .insert(path.clone(), None);
        reindexed(&st);
        assert!(!st.sheets.position.kept.borrow().camera.contains_key(&path));
    }
}
