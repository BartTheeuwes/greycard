//! Remove a look: the LOOK section's Remove button, a sheet that names
//! the look and every file of it that will go, and says how many
//! pictures in the open folder name it. A look is a name with up to one
//! table per display curve (§235), so the files are the look's own
//! `<name>.cube` and every `<name>.<curve>.cube` that declares its
//! curve, and nothing else: a film preset called `Neon.agx` is a look
//! of its own and stays when `Neon` goes.
//!
//! The files go to the system trash through `crate::delete`, which
//! hands the trash in as a function so no test ever touches the user's
//! trash; where there is none the sheet says so and deletes only on an
//! explicit click, as the delete sheet does. No sidecar is rewritten:
//! a picture that names a removed look shows it as "(missing)" and is
//! rendered without it, as one naming a look from another machine is.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use greycard_edit::look::{self, Entry, Place};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::delete::{self, Deleted, Doomed, How, Offer, TRASH_SUPPORTED};
use crate::panel::assets::{LookSheet, look_sheet, looks_changed};
use crate::{App, Shared, State, tr};

/// The sheet's question while it is up.
#[derive(Debug, Clone)]
pub(crate) struct Asked {
    pub(crate) name: String,
    /// The files to remove, the look's own first.
    pub(crate) files: Vec<PathBuf>,
    /// The names of its files that are links, and stay.
    links: Vec<String>,
    /// The look folder.
    pub(crate) store: PathBuf,
    /// What the sheet offered; an answer it did not offer is a no.
    pub(crate) offer: Offer,
    /// Counts the questions, so a count of pictures that lands after
    /// the sheet moved on is dropped.
    #[cfg_attr(test, allow(dead_code))]
    generation: u64,
}

/// A removal handed to its thread.
pub(crate) struct Job {
    name: String,
    files: Vec<PathBuf>,
    how: How,
    /// The look folder: the look's own in it is the only place a file
    /// may go from.
    store: PathBuf,
}

/// What came back from the thread.
pub(crate) struct Done {
    name: String,
    how: How,
    store: PathBuf,
    /// How many of the files the sheet named were there to delete: none
    /// for a look someone else took away meanwhile.
    total: usize,
    /// How many of those are no longer in the folder.
    gone: usize,
    /// Every file the sheet named that is not there now.
    absent: Vec<PathBuf>,
    /// The folder the trash refused files from, as the disk spells it.
    refused_in: Option<PathBuf>,
    deleted: Deleted,
    panicked: Option<String>,
}

/// Where the looks are kept, which the tests point at a scratch folder
/// of their own.
pub(crate) fn store() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(dir) = crate::testing::LOOK_STORE.with(|s| s.borrow().clone()) {
        return Some(dir);
    }
    greycard_edit_io::looks::store_dir()
}

/// The folder the look named is kept in: `store`, or the folder under
/// it its name says. None when a link is on the way, so what is there
/// is not the look folder's to rename or remove; the refit asks the
/// same ([`greycard_edit_io::looks::folder_of`]).
pub(crate) fn folder_of(name: &str, store: &Path) -> Option<PathBuf> {
    greycard_edit_io::looks::folder_of(name, store)
}

/// The tables of the look named, as `looks` lists them: its own file and
/// each curve's, those in its folder of `store` and nothing else. By the
/// listing's word ([`Place`]), so nothing is looked at on disk: what
/// acts on the files asks the disk itself, off the window's thread.
pub(crate) fn tables_in<'a>(looks: &'a [Entry], name: &str, store: &Path) -> Vec<&'a Entry> {
    let folder = match look::folder_part(name) {
        Some(folder) => greycard_core::profile_folder::join(store, folder),
        None => Some(store.to_path_buf()),
    };
    look::tables_of(looks, name)
        .into_iter()
        .filter(|e| e.place != Place::Elsewhere && e.path.parent() == folder.as_deref())
        .collect()
}

/// The files of [`tables_in`].
pub(crate) fn files_of(looks: &[Entry], name: &str, store: &Path) -> Vec<PathBuf> {
    tables_in(looks, name, store)
        .into_iter()
        .map(|e| e.path.clone())
        .collect()
}

/// Whether the listing on show has a file of the look, a link included.
pub(crate) fn has_files(st: &State, name: &str) -> bool {
    store().is_some_and(|dir| !tables_in(&st.develop.looks, name, &dir).is_empty())
}

/// Whether the look the panel has chosen has files to remove: a link is
/// not one.
pub(crate) fn removable(looks: &[Entry], name: &str) -> bool {
    name != "none"
        && store().is_some_and(|dir| {
            tables_in(looks, name, &dir)
                .iter()
                .any(|e| e.place == Place::Own)
        })
}

/// How many pictures of the list name a look: those whose edit is in
/// memory, counted now, and the paths whose edit still stands in from
/// the index's row, which says nothing of the look and is read off the
/// window's thread.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Uses {
    pub(crate) named: usize,
    pub(crate) unread: Vec<PathBuf>,
}

/// The pictures of the open list that name `name`. The open picture is
/// asked of the panel's edit, which may be ahead of its sidecar.
pub(crate) fn uses(st: &State, name: &str) -> Uses {
    let mut out = Uses::default();
    let open = st
        .current
        .map(|c| (st.file_of(c), st.version_of(c).map(str::to_string)));
    for (i, file) in st.files.iter().enumerate() {
        if !crate::rows::file_is_loaded(st, i) {
            out.unread.push(file.clone());
            continue;
        }
        let Some(s) = st.sidecars.get(i) else {
            continue;
        };
        // Any line of the file, the panel's edit standing for the open
        // cell's: a file counts once however many of its versions name
        // the look.
        let names = std::iter::once((None, &s.line))
            .chain(s.versions.iter().map(|v| (Some(v.id.as_str()), &v.line)))
            .any(|(version, line)| {
                let edit = match &open {
                    Some((f, v)) if *f == i && v.as_deref() == version => &st.develop.edit,
                    _ => line.current(),
                };
                edit.look_lut.lut.name() == name
            });
        if names {
            out.named += 1;
        }
    }
    out
}

/// How many of the sidecars beside `paths` name the look, read from
/// disk: the pictures whose edits were not in memory.
pub(crate) fn named_on_disk(paths: &[PathBuf], name: &str) -> usize {
    paths
        .iter()
        .filter(|p| {
            matches!(
                greycard_edit::Sidecar::load_as_file(p),
                Ok(Some(s)) if s.current().look_lut.lut.name() == name
            )
        })
        .count()
}

/// The sheet's line on the pictures that name the look. `pending` is
/// how many are still being read; `place` is where the pictures are,
/// "in this folder" or "in the library".
pub(crate) fn uses_line(named: usize, pending: usize, place: &str) -> String {
    let mut out = match (named, pending) {
        (0, 0) => tr!("No frame {place} uses it.", place = place),
        (0, _) => String::new(),
        (n, _) => tr!(
            "{n} frame {place} uses it; it will show the look as missing and render \
             without it."
                | "{n} frames {place} use it; they will show the look as missing and render \
                   without it."
                    % n,
            place = place
        ),
    };
    if pending > 0 {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&tr!("Reading the edits of {n} more frame to count them..."
            | "Reading the edits of {n} more frames to count them..." % pending));
    }
    out
}

/// What the sheet says will happen, by what it offers.
fn offer_note(offer: Offer, files: usize) -> String {
    let one = files == 1;
    match (offer.trash, offer.permanent) {
        (true, false) if one => {
            tr!("The file goes to the system trash, where it can be restored from.")
        }
        (true, false) => tr!("The files go to the system trash, where they can be restored from."),
        (true, true) => tr!(
            "The trash refused files from the look folder earlier. Try the trash again, or \
             delete them permanently. A permanent delete cannot be undone."
        ),
        _ if one => tr!(
            "There is no system trash here, so the file will be deleted permanently. This \
             cannot be undone."
        ),
        _ => tr!(
            "There is no system trash here, so the files will be deleted permanently. This \
             cannot be undone."
        ),
    }
}

/// The sheet asked for on the look the panel has chosen
/// ([`look_sheet`]), or the status line's word on why there is nothing
/// to ask.
pub(crate) fn ask(st: &mut State, app: &App) {
    if st.sheets.look_removing {
        app.set_status(tr!("a look is still being deleted").into());
        return;
    }
    let name = app.get_look_name().to_string();
    if name == "none" {
        app.set_status(tr!("no look is chosen to delete").into());
        return;
    }
    if store().is_none() {
        app.set_status(tr!("there is no look folder on this machine").into());
        return;
    }
    look_sheet(st, app, LookSheet::Remove, &name);
}

/// The look's files as the listing has them: those to delete, and the
/// names of its links. A link is never removed (the move refuses one,
/// and a link's target is not the look folder's): said, and left out.
fn listed_files(st: &State, name: &str, store: &Path) -> (Vec<PathBuf>, Vec<String>) {
    let (links, files): (Vec<&Entry>, Vec<&Entry>) = tables_in(&st.develop.looks, name, store)
        .into_iter()
        .partition(|e| e.place == Place::Link);
    let links = links
        .iter()
        .filter_map(|e| e.path.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .collect();
    (files.iter().map(|e| e.path.clone()).collect(), links)
}

/// Another listing is on show: the sheet, when it is up, is of the files
/// it has now, a table added since among them; it goes when the look has
/// none left, and the status line says so.
pub(crate) fn listed(st: &mut State, app: &App) {
    let Some(asked) = &st.sheets.look_remove else {
        return;
    };
    let name = asked.name.clone();
    let (files, links) = listed_files(st, &name, &asked.store);
    if (&files, &links) == (&asked.files, &asked.links) {
        return;
    }
    if files.is_empty() {
        st.sheets.look_remove = None;
        app.set_look_remove_open(false);
    }
    open(st, app, &name);
}

/// What the status line says of a look with no file to delete.
fn none_to_delete(name: &str) -> String {
    tr!(
        "{name} has no file in the look folder to delete",
        name = name
    )
}

/// The sheet up over the look's files as the listing has them, or the
/// status line's word on why there is nothing to ask.
pub(crate) fn open(st: &mut State, app: &App, name: &str) {
    let Some(dir) = store() else {
        return;
    };
    let name = name.to_string();
    let (files, link_names) = listed_files(st, &name, &dir);
    if files.is_empty() && link_names.is_empty() {
        app.set_status(none_to_delete(&name).into());
        return;
    }
    if files.is_empty() {
        app.set_status(
            tr!(
                "{names} is a link and stays; nothing is deleted through one"
                    | "{names} are links and stay; nothing is deleted through one"
                        % link_names.len(),
                names = link_names.join(", ")
            )
            .into(),
        );
        return;
    }
    // By the folder as the listing spells it, which [`land`] keeps
    // beside the disk's own spelling.
    let refused = files[0]
        .parent()
        .is_some_and(|folder| st.sheets.trash_refused.contains(folder));
    let offer = delete::offer(TRASH_SUPPORTED, refused);
    let counted = uses(st, &name);
    // The files that go, by name, always: one file alone as well, so
    // what reaches the trash is read before it is sent. The folder
    // they are in is the editor's own.
    let names: Vec<slint::SharedString> = files
        .iter()
        .filter_map(|f| f.file_name())
        .map(|n| n.to_string_lossy().as_ref().into())
        .collect();
    let shown = look::tables_of(&st.develop.looks, &name)
        .first()
        .map(|e| e.label().to_string())
        .unwrap_or_else(|| name.clone());
    let place = match st.views.view {
        crate::roots::View::Roots(_) => tr!("in the library"),
        _ => tr!("in this folder"),
    };
    let mut note = offer_note(offer, files.len());
    let stays = !link_names.is_empty();
    let (title, uses) = if stays {
        // Something of the look stays, so pictures keep it: the sheet
        // removes some of its tables, not the look.
        note = tr!(
            "{names} is a link and stays. {note}"
                | "{names} are links and stay. {note}" % link_names.len(),
            names = link_names.join(", "),
            note = note
        );
        (
            tr!(
                "Delete {} of {shown}'s {} tables?",
                files.len(),
                files.len() + link_names.len(),
                shown = shown
            ),
            tr!(
                "The look stays for frames through {}, so none of them shows it as missing.",
                link_names.join(", ")
            ),
        )
    } else {
        (
            tr!(
                "Delete the look {shown}?",
                shown = crate::panel::name_mark(&shown)
            ),
            uses_line(counted.named, counted.unread.len(), &place),
        )
    };
    app.set_look_remove_title(title.into());
    app.set_look_remove_files(ModelRc::new(VecModel::from(names)));
    app.set_look_remove_uses(uses.into());
    app.set_look_remove_note(note.into());
    app.set_look_remove_trash(offer.trash);
    app.set_look_remove_permanent(offer.permanent);
    st.sheets.look_remove_generation += 1;
    let generation = st.sheets.look_remove_generation;
    st.sheets.look_remove = Some(Asked {
        name: name.clone(),
        files,
        links: link_names,
        store: dir,
        offer,
        generation,
    });
    app.set_look_remove_open(true);
    if !counted.unread.is_empty() && !stays {
        count_unread(app, generation, counted, name, place);
    }
}

/// Read the edits that stood in from the index on a thread of their
/// own, and put the count on the sheet when it is done.
#[cfg(not(test))]
fn count_unread(app: &App, generation: u64, counted: Uses, name: String, place: String) {
    let app_weak = app.as_weak();
    let spawned = std::thread::Builder::new()
        .name("greycard look uses".into())
        .spawn(move || {
            let on_disk = named_on_disk(&counted.unread, &name);
            let _ = slint::invoke_from_event_loop(move || {
                let (Some(app), Some(state)) = (
                    app_weak.upgrade(),
                    crate::STATE.with(|s| s.borrow().clone()),
                ) else {
                    return;
                };
                let st = state.borrow();
                if st.sheets.look_remove.as_ref().map(|a| a.generation) == Some(generation) {
                    app.set_look_remove_uses(uses_line(counted.named + on_disk, 0, &place).into());
                }
            });
        });
    if let Err(e) = spawned {
        tracing::warn!("look uses: {e}");
    }
}

/// A test counts them itself, through [`named_on_disk`].
#[cfg(test)]
fn count_unread(_app: &App, _generation: u64, _counted: Uses, _name: String, _place: String) {}

impl Job {
    /// The removal, `trash` the system trash for [`How::Trash`]: every
    /// file of the look in one call, as the delete does a frame's.
    ///
    /// The sheet's files are a listing's, which may be behind the folder:
    /// one taken away meanwhile is not counted as deleted, and what the
    /// files are now, a link among them, is asked of the disk here.
    pub(crate) fn run_with(self, trash: impl Fn(&[PathBuf]) -> Result<(), String>) -> Done {
        greycard_edit_io::disk::touched();
        let there: Vec<PathBuf> = self.files.iter().filter(|f| !absent(f)).cloned().collect();
        let allowed = delete::allowed(folder_of(&self.name, &self.store).as_slice());
        let plan = delete::Plan {
            frames: there
                .first()
                .map(|first| Doomed {
                    frame: first.clone(),
                    companions: Vec::new(),
                    sidecars: there[1..].to_vec(),
                })
                .into_iter()
                .collect(),
            refused: Vec::new(),
        };
        let deleted = delete::delete(&plan, self.how, &allowed, trash);
        let refused_in = deleted
            .trash_refused
            .as_ref()
            .and_then(|r| dunce::canonicalize(r.frame.parent()?).ok());
        greycard_edit_io::looks::forget();
        Done {
            name: self.name,
            how: self.how,
            store: self.store,
            total: there.len(),
            gone: there.iter().filter(|f| absent(f)).count(),
            absent: self.files.into_iter().filter(|f| absent(f)).collect(),
            refused_in,
            deleted,
            panicked: None,
        }
    }

    #[cfg_attr(test, allow(dead_code))]
    /// [`Job::run_with`] the system trash, a panic caught: the trash
    /// crate panics when it cannot set up COM on Windows.
    pub(crate) fn run_guarded(self) -> Done {
        let (name, how, files) = (self.name.clone(), self.how, self.files.clone());
        let store = self.store.clone();
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.run_with(crate::panel::delete::system_trash)
        })) {
            Ok(done) => done,
            Err(payload) => Done {
                name,
                how,
                store,
                total: files.len(),
                gone: files.iter().filter(|f| absent(f)).count(),
                absent: files.into_iter().filter(|f| absent(f)).collect(),
                refused_in: None,
                deleted: Deleted::default(),
                panicked: Some(crate::worker::panic_message(payload.as_ref())),
            },
        }
    }
}

/// Whether nothing is at `path`. A file the disk will not say of is not
/// known to be gone.
fn absent(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

/// The sheet's answer: 0 no, 1 the trash, 2 permanently. An answer the
/// sheet did not offer is a no. A yes goes to a thread of its own, and
/// [`land`] finishes it.
pub(crate) fn answered(st: &mut State, app: &App, answer: i32) {
    app.set_look_remove_open(false);
    let Some(asked) = st.sheets.look_remove.take() else {
        return;
    };
    let how = match answer {
        1 if asked.offer.trash => How::Trash,
        2 if asked.offer.permanent => How::Permanent,
        _ => return,
    };
    if !st.window.deletes_allowed {
        tracing::info!("not removed: a capture, an export or a timing run never deletes");
        app.set_status(
            tr!("not deleted: a capture, an export, or a timing run never deletes").into(),
        );
        return;
    }
    if st.sheets.look_removing {
        app.set_status(tr!("a look is still being deleted").into());
        return;
    }
    st.sheets.look_removing = true;
    app.set_status(tr!("deleting {}...", asked.name).into());
    let job = Job {
        name: asked.name,
        files: asked.files,
        how,
        store: asked.store,
    };
    if !send_off(app, job) {
        st.sheets.look_removing = false;
        app.set_status(tr!("the delete could not be started; nothing was deleted").into());
    }
}

/// Run a removal on a thread of its own (the delete's reason: the
/// trash crate wants a thread with no COM set up before it). False
/// when it could not start.
#[cfg(not(test))]
fn send_off(app: &App, job: Job) -> bool {
    let app_weak = app.as_weak();
    let spawned = std::thread::Builder::new()
        .name("greycard remove look".into())
        .spawn(move || {
            let done = job.run_guarded();
            let _ = slint::invoke_from_event_loop(move || {
                let (Some(app), Some(state)) = (
                    app_weak.upgrade(),
                    crate::STATE.with(|s| s.borrow().clone()),
                ) else {
                    return;
                };
                land(&mut state.borrow_mut(), &app, done);
            });
        });
    match spawned {
        Ok(_) => true,
        Err(e) => {
            tracing::warn!("remove look: {e}");
            false
        }
    }
}

/// In a test the job is queued, and the test runs it through a fake
/// trash and lands it.
#[cfg(test)]
fn send_off(_app: &App, job: Job) -> bool {
    tests::SENT.with(|s| s.borrow_mut().push(job));
    true
}

/// What a removal did, in the status line's words.
fn summary(done: &Done) -> String {
    if let Some(why) = &done.panicked {
        return tr!(
            "the delete of {} failed ({why}); {} of {} went before it did",
            done.name,
            done.gone,
            files(done.total),
            why = why
        );
    }
    if done.total == 0 {
        return none_to_delete(&done.name);
    }
    let how = match done.how {
        How::Trash => tr!("moved to the trash"),
        How::Permanent => tr!("deleted permanently"),
    };
    let mut out = if done.gone == done.total {
        tr!(
            "deleted {}: {} {how}",
            done.name,
            files(done.total),
            how = how
        )
    } else {
        tr!(
            "{}: {} of {} {how}",
            done.name,
            done.gone,
            files(done.total),
            how = how
        )
    };
    if let Some(r) = &done.deleted.trash_refused {
        out.push_str(&tr!(
            "; the trash refused {}: {}; ask again to delete permanently",
            // The own table when it is what was refused; else the
            // table that was left after it went.
            (if r.frame_gone { r.left.first() } else { None })
                .unwrap_or(&r.frame)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            r.why
        ));
    }
    if let Some((f, why)) = done.deleted.failed.first() {
        out.push_str(&tr!(
            "; {} not deleted: {why}",
            f.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            why = why
        ));
    }
    out
}

/// "1 file", "3 files".
fn files(n: usize) -> String {
    tr!("{n} file" | "{n} files" % n)
}

/// A removal is done: the files gone are off the look list, the
/// viewport's cached look is dropped, the status said. The open picture
/// that named the look shows it as "(missing)" and renders without it,
/// as it would one already missing; no sidecar is touched.
pub(crate) fn land(st: &mut State, app: &App, done: Done) {
    st.sheets.look_removing = false;
    if let Some(r) = &done.deleted.trash_refused {
        let listed = r.frame.parent().map(Path::to_path_buf);
        st.sheets
            .trash_refused
            .extend(listed.into_iter().chain(done.refused_in.clone()));
    }
    let status = summary(&done);
    tracing::info!("remove look: {status}");
    app.set_status(status.into());
    looks_changed(st, app, &done.store, &[], &done.absent);
}

/// The look list, from the store the sheet works on.
#[cfg(test)]
pub(crate) fn list_in(dir: Option<PathBuf>) -> Vec<Entry> {
    let Some(dir) = dir else {
        return Vec::new();
    };
    greycard_edit_io::looks::list_in(&dir)
}

pub(crate) fn install(app: &App, state: &Rc<Shared>) {
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_look_remove_asked(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            ask(&mut state.borrow_mut(), &app);
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_look_remove_answered(move |answer| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            answered(&mut state.borrow_mut(), &app, answer);
        });
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::panel::assets::show_looks;
    use crate::testing::{LOOK_STORE, LooksHere, click, press, state_for, window};
    use slint::Model;
    use slint::platform::Key;

    thread_local! {
        pub(super) static SENT: RefCell<Vec<Job>> = const { RefCell::new(Vec::new()) };
    }

    fn scratch(what: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "greycard-ui-look-remove-{what}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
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

    /// The look chosen as a pick has it, on the panel and in the edit.
    fn choose(state: &Rc<Shared>, app: &App, name: &str) {
        app.set_look_name(name.into());
        state.borrow_mut().develop.edit.look_lut.lut =
            greycard_edit::look::LutChoice::Named(name.into());
    }

    /// A store holding Neon (per channel and AgX), a look of its own
    /// called `Neon.agx` that is no variant, and Mono.
    fn store_of(dir: &Path) -> PathBuf {
        let store = dir.join("looks");
        std::fs::create_dir_all(&store).unwrap();
        table(&store, "Neon.cube", &[]);
        table(&store, "Neon.agx.cube", &["display_curve: agx"]);
        table(&store, "Neon.agx.cube.keep", &[]);
        table(&store, "Mono.cube", &[]);
        store
    }

    /// The files a name's removal takes, as the sheet lists them.
    fn names_of(store: &Path, name: &str) -> Vec<String> {
        files_of(&list_in(Some(store.to_path_buf())), name, store)
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    }

    fn there(store: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(store)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    /// Every table of the look, and nothing else: the `.agx.cube` that
    /// declares its curve goes with `Neon`; one that does not is a look
    /// of its own and stays.
    #[test]
    fn the_sheets_files_are_every_table_of_the_look_and_nothing_else() {
        let dir = scratch("files");
        let store = store_of(&dir);
        assert_eq!(names_of(&store, "Neon"), ["Neon.cube", "Neon.agx.cube"]);
        assert_eq!(names_of(&store, "Mono"), ["Mono.cube"]);
        assert!(names_of(&store, "Absent").is_empty());
        // A film preset that is only called Neon.agx, with no
        // declaration in its header, is a look of its own.
        table(&store, "Neon.agx.cube", &[]);
        assert_eq!(names_of(&store, "Neon"), ["Neon.cube"]);
        assert_eq!(names_of(&store, "Neon.agx"), ["Neon.agx.cube"]);
        // A file whose folder is not the store is never listed.
        let elsewhere = dir.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let stray = table(&elsewhere, "Stray.cube", &[]);
        let looks = list_in(Some(elsewhere.clone()));
        assert!(files_of(&looks, "Stray", &store).is_empty());
        assert_eq!(files_of(&looks, "Stray", &elsewhere), [stray]);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A look in a folder goes from its folder: its tables there, not
    /// those of a look of the same file name elsewhere, and the list
    /// read again still has the other folders' looks.
    #[test]
    fn a_look_in_a_folder_is_removed_from_it() {
        let dir = scratch("folder");
        let store = store_of(&dir);
        let film = store.join("Film").join("Kodak");
        std::fs::create_dir_all(&film).unwrap();
        table(&film, "Neon.cube", &[]);
        table(&film, "Neon.agx.cube", &["display_curve: agx"]);
        table(&film, "Gold.cube", &[]);
        LOOK_STORE.with(|s| *s.borrow_mut() = Some(store.clone()));
        let app = window(2);
        let (state, _worker) = state_for(&app, crate::testing::folder(2));
        state.borrow_mut().window.deletes_allowed = true;
        choose(&state, &app, "Film/Kodak/Neon");
        ask(&mut state.borrow_mut(), &app);
        assert!(app.get_look_remove_open());
        assert_eq!(
            crate::panel::unmarked(app.get_look_remove_title()),
            "Delete the look Neon?"
        );
        answered(&mut state.borrow_mut(), &app, 1);
        let job = SENT.with(|s| s.borrow_mut().pop()).unwrap();
        let done = job.run_with(|paths| {
            for p in paths {
                std::fs::remove_file(p).map_err(|e| e.to_string())?;
            }
            Ok(())
        });
        land(&mut state.borrow_mut(), &app, done);
        assert_eq!(there(&film), ["Gold.cube"]);
        assert!(there(&store).contains(&"Neon.cube".to_string()));
        let left: Vec<String> = state
            .borrow()
            .develop
            .looks
            .iter()
            .map(|e| e.name.clone())
            .collect();
        assert!(left.contains(&"Film/Kodak/Gold".to_string()), "{left:?}");
        LOOK_STORE.with(|s| *s.borrow_mut() = None);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A look of one file names it all the same: what goes to the
    /// trash is listed before it goes.
    #[test]
    fn one_file_alone_is_listed() {
        let dir = scratch("one");
        let store = store_of(&dir);
        table(&store, "Gold.cube", &[]);
        LOOK_STORE.with(|s| *s.borrow_mut() = Some(store.clone()));
        let app = window(2);
        let (state, _worker) = state_for(&app, crate::testing::folder(2));
        state.borrow_mut().window.deletes_allowed = true;
        choose(&state, &app, "Gold");
        ask(&mut state.borrow_mut(), &app);
        assert!(app.get_look_remove_open());
        let listed: Vec<String> = app
            .get_look_remove_files()
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(listed, ["Gold.cube"]);
        answered(&mut state.borrow_mut(), &app, 0);
        LOOK_STORE.with(|s| *s.borrow_mut() = None);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A folder linked into the look folder is listed and is not the
    /// look folder's: nothing in it can be removed or renamed, however
    /// deep the link is.
    #[cfg(unix)]
    #[test]
    fn a_look_behind_a_linked_folder_is_left_alone() {
        let dir = scratch("linked");
        let store = store_of(&dir);
        let elsewhere = dir.join("elsewhere");
        std::fs::create_dir_all(elsewhere.join("Sub")).unwrap();
        table(&elsewhere, "Far.cube", &[]);
        table(&elsewhere.join("Sub"), "Deep.cube", &[]);
        std::fs::create_dir_all(store.join("Film")).unwrap();
        table(&store.join("Film"), "Near.cube", &[]);
        std::os::unix::fs::symlink(&elsewhere, store.join("Film").join("Linked")).unwrap();
        let looks = list_in(Some(store.clone()));
        for name in ["Film/Linked/Far", "Film/Linked/Sub/Deep"] {
            assert!(looks.iter().any(|e| e.name == name), "{name}");
            assert!(files_of(&looks, name, &store).is_empty(), "{name}");
            assert_eq!(folder_of(name, &store), None);
        }
        assert_eq!(names_of(&store, "Film/Near"), ["Near.cube"]);
        for climbs in ["../x", "Film/../../x", "/etc/x", "Film//x"] {
            assert_eq!(folder_of(climbs, &store), None, "{climbs}");
        }
        // The look folder itself may be a link: it is the user's.
        let link = dir.join("looks-link");
        std::os::unix::fs::symlink(&store, &link).unwrap();
        assert_eq!(names_of(&link, "Film/Near"), ["Near.cube"]);
        crate::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn the_line_counts_the_pictures_that_name_the_look() {
        assert_eq!(
            uses_line(0, 0, "in this folder"),
            "No frame in this folder uses it."
        );
        assert!(
            uses_line(1, 0, "in this folder")
                .starts_with("1 frame in this folder uses it; it will show")
        );
        assert!(
            uses_line(3, 0, "in this folder")
                .starts_with("3 frames in this folder use it; they will show the look as missing")
        );
        let pending = uses_line(2, 4, "in this folder");
        assert!(
            pending.contains("2 frames") && pending.contains("4 more"),
            "{pending}"
        );
        assert!(
            uses_line(0, 4, "in this folder").starts_with("Reading the edits of 4 more frames")
        );
    }

    /// The count, from the edits in memory: the open picture by the
    /// panel's edit, the others by their sidecars, and a frame whose
    /// edit stands in from its row apart, to be read.
    #[test]
    fn the_count_reads_the_edits_in_memory_and_sets_the_rest_apart() {
        let app = window(5);
        let (state, _worker) = state_for(&app, crate::testing::folder(5));
        let mut st = state.borrow_mut();
        let named = |n: &str| greycard_edit::look::LookLut {
            enabled: true,
            lut: greycard_edit::look::LutChoice::Named(n.into()),
            strength: 1.0,
        };
        {
            let mut e = st.sidecars[1].current().clone();
            e.look_lut = named("Neon");
            st.sidecars[1].record(e);
        }
        {
            let mut e = st.sidecars[2].current().clone();
            e.look_lut = named("Neon");
            st.sidecars[2].record(e);
        }
        {
            let mut e = st.sidecars[3].current().clone();
            e.look_lut = named("Mono");
            st.sidecars[3].record(e);
        }
        st.current = Some(0);
        st.develop.edit.look_lut = named("Neon");
        // Frame 4's edit stands in from its row.
        st.from_row[4].read = false;
        let counted = uses(&st, "Neon");
        assert_eq!(counted.named, 3);
        assert_eq!(counted.unread, [st.files[4].clone()]);
        assert_eq!(uses(&st, "Mono").named, 1);
        assert_eq!(uses(&st, "Absent").named, 0);
    }

    /// The pictures whose edit was not in memory are read from their
    /// sidecars, off the window's thread.
    #[test]
    fn the_unread_pictures_are_counted_from_their_sidecars() {
        let dir = scratch("unread");
        let frames: Vec<PathBuf> = (0..3).map(|i| dir.join(format!("f{i}.tif"))).collect();
        for (i, f) in frames.iter().enumerate() {
            std::fs::write(f, b"x").unwrap();
            let mut sidecar = greycard_edit::Sidecar::default();
            {
                let mut e = sidecar.current().clone();
                {
                    e.look_lut = greycard_edit::look::LookLut {
                        enabled: true,
                        lut: greycard_edit::look::LutChoice::Named(
                            if i == 1 { "Mono" } else { "Neon" }.into(),
                        ),
                        strength: 1.0,
                    }
                }
                sidecar.record(e);
            }
            sidecar.save(f).unwrap();
        }
        assert_eq!(named_on_disk(&frames, "Neon"), 2);
        assert_eq!(named_on_disk(&frames, "Mono"), 1);
        assert_eq!(named_on_disk(&frames, "Absent"), 0);
        crate::testing::remove_dir_retry(&dir);
    }

    /// The move, through a fake trash that takes the files and records
    /// the call: one call with the look's every file, the others left.
    #[test]
    fn the_move_hands_every_table_to_the_trash_in_one_call() {
        let dir = scratch("move");
        let store = store_of(&dir);
        let files = files_of(&list_in(Some(store.clone())), "Neon", &store);
        let taken = RefCell::new(Vec::new());
        let fake = |paths: &[PathBuf]| {
            for p in paths {
                std::fs::remove_file(p).map_err(|e| e.to_string())?;
            }
            taken.borrow_mut().push(paths.to_vec());
            Ok(())
        };
        let done = Job {
            name: "Neon".into(),
            files: files.clone(),
            how: How::Trash,
            store: store.clone(),
        }
        .run_with(fake);
        assert_eq!(taken.borrow().len(), 1);
        let mut called = taken.borrow()[0].clone();
        called.sort();
        let mut want = files;
        want.sort();
        assert_eq!(called, want);
        assert_eq!((done.gone, done.total), (2, 2));
        assert_eq!(summary(&done), "deleted Neon: 2 files moved to the trash");
        assert_eq!(there(&store), ["Mono.cube", "Neon.agx.cube.keep"]);

        // A trash that refuses leaves the files where they were, and the
        // permanent delete is not taken in its place.
        let dir2 = scratch("refused");
        let store = store_of(&dir2);
        let files = files_of(&list_in(Some(store.clone())), "Neon", &store);
        let done = Job {
            name: "Neon".into(),
            files,
            how: How::Trash,
            store: store.clone(),
        }
        .run_with(|_| Err("no trash on this disk".into()));
        assert_eq!(done.gone, 0);
        assert!(
            summary(&done).contains("the trash refused"),
            "{}",
            summary(&done)
        );
        assert_eq!(names_of(&store, "Neon").len(), 2);
        crate::testing::remove_dir_retry(&dir2);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A file that has become a link, or is not in the store, is left
    /// where it is.
    #[test]
    fn a_file_outside_the_store_is_never_removed() {
        let dir = scratch("outside");
        let store = store_of(&dir);
        let elsewhere = dir.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let stray = table(&elsewhere, "Stray.cube", &[]);
        let done = Job {
            name: "Stray".into(),
            files: vec![stray.clone()],
            how: How::Permanent,
            store: store.clone(),
        }
        .run_with(|_| Ok(()));
        assert!(stray.exists());
        assert_eq!(done.gone, 0);
        assert!(!done.deleted.failed.is_empty());
        crate::testing::remove_dir_retry(&dir);
    }

    /// The window: the Remove button is there for a look with files and
    /// not for None; the sheet lists the files and counts; Return asks
    /// for the trash once, the files go through the fake, the list
    /// reads again and the open picture shows the look missing; Escape
    /// closes the sheet and the window has its keys after.
    #[test]
    fn the_sheet_removes_a_look_and_takes_the_keys() {
        let dir = scratch("window");
        let store = store_of(&dir);
        LOOK_STORE.with(|s| *s.borrow_mut() = Some(store.clone()));
        let app = window(3);
        let (state, _worker) = state_for(&app, crate::testing::folder(3));
        {
            let mut st = state.borrow_mut();
            st.window.deletes_allowed = true;
            crate::panel::assets::looks_now(&mut st);
            st.current = Some(0);
            st.develop.edit.look_lut = greycard_edit::look::LookLut {
                enabled: true,
                lut: greycard_edit::look::LutChoice::Named("Neon".into()),
                strength: 1.0,
            };
            let look = st.develop.edit.look_lut.clone();
            {
                let mut e = st.sidecars[1].current().clone();
                e.look_lut = look;
                st.sidecars[1].record(e);
            }
            show_looks(&st, &st.develop.edit.look_lut, &app);
        }
        assert!(app.get_look_removable());
        assert_eq!(app.get_look_name(), "Neon");
        // The section's body grows to its rows over a moment.
        for _ in 0..4 {
            crate::testing::count_id(&app, "x");
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(300));
            slint::platform::update_timers_and_animations();
        }
        let remove = |app: &App| {
            let (at, size) = crate::testing::by_id(app, "LookSection::remove-look-button");
            click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
            slint::platform::update_timers_and_animations();
            assert!(app.get_look_remove_open());
        };
        remove(&app);
        assert_eq!(
            crate::panel::unmarked(app.get_look_remove_title()),
            "Delete the look Neon?"
        );
        assert!(app.get_look_remove_uses().contains("in this folder"));
        let listed: Vec<String> = app
            .get_look_remove_files()
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(listed, ["Neon.cube", "Neon.agx.cube"]);
        let uses = app.get_look_remove_uses();
        assert!(
            uses.starts_with("2 frames in this folder use it; they will show"),
            "{uses}"
        );

        // Escape: no, nothing sent, and the window has its keys back.
        press(&app, Key::Escape);
        assert!(!app.get_look_remove_open());
        assert!(SENT.with(|s| s.borrow().is_empty()));
        let was_grid = app.get_grid_open();
        press(&app, "g");
        assert_ne!(app.get_grid_open(), was_grid);
        press(&app, "d");

        // Return: yes, once; a second Return reaches nothing.
        remove(&app);
        press(&app, Key::Return);
        assert!(!app.get_look_remove_open());
        press(&app, Key::Return);
        let jobs: Vec<Job> = SENT.with(|s| s.borrow_mut().drain(..).collect());
        assert_eq!(jobs.len(), 1);
        for job in jobs {
            let done = job.run_with(|paths| {
                for p in paths {
                    std::fs::remove_file(p).map_err(|e| e.to_string())?;
                }
                Ok(())
            });
            land(&mut state.borrow_mut(), &app, done);
        }
        assert_eq!(there(&store), ["Mono.cube", "Neon.agx.cube.keep"]);
        assert!(
            app.get_status()
                .starts_with("deleted Neon: 2 files moved to the trash"),
            "{}",
            app.get_status()
        );
        // The list reads again; the open picture still names Neon, which
        // the list shows as missing, and no sidecar was touched.
        let labels: Vec<String> = app
            .get_look_rows()
            .iter()
            .map(|r| r.label.to_string())
            .collect();
        assert!(labels.iter().any(|l| l == "Neon (missing)"), "{labels:?}");
        assert!(!app.get_look_removable());
        assert!(state.borrow().develop.look_for.is_none());
        assert_eq!(state.borrow().develop.edit.look_lut.lut.name(), "Neon");
        LOOK_STORE.with(|s| *s.borrow_mut() = None);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A table added since the section was opened is listed and goes with
    /// the look: the sheet reads the folder again rather than trust the
    /// list it was handed.
    #[test]
    fn the_sheet_reads_the_folder_again() {
        let dir = scratch("stale");
        let store = store_of(&dir);
        LOOK_STORE.with(|s| *s.borrow_mut() = Some(store.clone()));
        let app = window(2);
        let (state, _worker) = state_for(&app, crate::testing::folder(2));
        // The list the panel holds is from before the AgX table.
        let before = store.join("Neon.agx.cube");
        let held = std::fs::read(&before).unwrap();
        std::fs::remove_file(&before).unwrap();
        state.borrow_mut().develop.looks = list_in(Some(store.clone()));
        std::fs::write(&before, held).unwrap();
        choose(&state, &app, "Neon");
        ask(&mut state.borrow_mut(), &app);
        let listed: Vec<String> = app
            .get_look_remove_files()
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(listed, ["Neon.cube", "Neon.agx.cube"]);
        LOOK_STORE.with(|s| *s.borrow_mut() = None);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A table that is a link is not offered and is said to stay; a look
    /// of nothing but links has no sheet.
    #[cfg(unix)]
    #[test]
    fn a_link_is_said_to_stay_and_is_never_offered() {
        let dir = scratch("links");
        let store = store_of(&dir);
        let elsewhere = dir.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let target = table(&elsewhere, "Target.cube", &[]);
        std::os::unix::fs::symlink(&target, store.join("Linky.cube")).unwrap();
        std::fs::remove_file(store.join("Neon.cube")).unwrap();
        std::os::unix::fs::symlink(&target, store.join("Neon.cube")).unwrap();
        LOOK_STORE.with(|s| *s.borrow_mut() = Some(store.clone()));
        let app = window(2);
        let (state, _worker) = state_for(&app, crate::testing::folder(2));
        choose(&state, &app, "Linky");
        ask(&mut state.borrow_mut(), &app);
        assert!(!app.get_look_remove_open());
        assert!(
            app.get_status().contains("Linky.cube is a link and stays"),
            "{}",
            app.get_status()
        );
        // Neon has a link and a real AgX table: the sheet offers the
        // one and says the other stays.
        choose(&state, &app, "Neon");
        ask(&mut state.borrow_mut(), &app);
        assert!(app.get_look_remove_open());
        let listed: Vec<String> = app
            .get_look_remove_files()
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(listed, ["Neon.agx.cube"]);
        assert_eq!(app.get_look_remove_title(), "Delete 1 of Neon's 2 tables?");
        assert!(
            app.get_look_remove_uses()
                .starts_with("The look stays for frames through Neon.cube"),
            "{}",
            app.get_look_remove_uses()
        );
        assert!(
            app.get_look_remove_note()
                .contains("The file goes to the system")
        );
        // A look of nothing but links has no button.
        let looks = list_in(Some(store.clone()));
        assert!(!removable(&looks, "Linky"));
        assert!(removable(&looks, "Neon"));
        assert!(
            app.get_look_remove_note()
                .starts_with("Neon.cube is a link and stays."),
            "{}",
            app.get_look_remove_note()
        );
        LOOK_STORE.with(|s| *s.borrow_mut() = None);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A refused trash names the table that was refused: the variant when
    /// the look's own file went.
    #[test]
    fn a_refusal_names_the_table_refused() {
        let refusal = |frame_gone, left: Vec<PathBuf>| Done {
            name: "Neon".into(),
            how: How::Trash,
            store: PathBuf::from("/looks"),
            total: 2,
            gone: 1,
            absent: Vec::new(),
            refused_in: None,
            deleted: Deleted {
                trash_refused: Some(delete::Refusal {
                    frame: PathBuf::from("/looks/Neon.cube"),
                    why: "no trash".into(),
                    frame_gone,
                    was_gone: false,
                    left,
                    sidecars_gone: 0,
                }),
                ..Deleted::default()
            },
            panicked: None,
        };
        let own = summary(&refusal(false, Vec::new()));
        assert!(own.contains("the trash refused Neon.cube:"), "{own}");
        let variant = summary(&refusal(true, vec![PathBuf::from("/looks/Neon.agx.cube")]));
        assert!(
            variant.contains("the trash refused Neon.agx.cube:"),
            "{variant}"
        );
    }

    /// None has nothing to remove, and says so.
    #[test]
    fn none_cannot_be_removed() {
        let dir = scratch("none");
        let store = store_of(&dir);
        LOOK_STORE.with(|s| *s.borrow_mut() = Some(store));
        let app = window(2);
        let (state, _worker) = state_for(&app, crate::testing::folder(2));
        show_looks(&state.borrow(), &Default::default(), &app);
        assert!(!app.get_look_removable());
        ask(&mut state.borrow_mut(), &app);
        assert!(!app.get_look_remove_open());
        assert!(app.get_status().contains("no look is chosen"));
        LOOK_STORE.with(|s| *s.borrow_mut() = None);
        crate::testing::remove_dir_retry(&dir);
    }

    /// The look folder off the window's thread, "One" and "Two" in it
    /// and listed, "One" chosen; and the disk touches made here so far.
    fn on_one(here: &LooksHere) -> (App, Rc<Shared>, usize) {
        here.put("One");
        here.put("Two");
        let app = window(2);
        let (state, _worker) = state_for(&app, crate::testing::folder(2));
        let asked = std::time::Instant::now();
        {
            let mut st = state.borrow_mut();
            st.window.deletes_allowed = true;
            st.develop.edit.look_lut.lut = greycard_edit::look::LutChoice::Named("One".into());
            crate::panel::assets::looks_wanted(&mut st, &app);
        }
        here.come(&state, &app, asked);
        (app, state, greycard_edit_io::disk::touches_here())
    }

    /// The job sent, run on a thread as the window has it, its files
    /// deleted, and landed.
    fn run_sent(state: &Rc<Shared>, app: &App) {
        let job = SENT.with(|s| s.borrow_mut().pop()).expect("a job");
        let done = std::thread::spawn(move || job.run_with(|_| Err("no trash".into())))
            .join()
            .unwrap();
        land(&mut state.borrow_mut(), app, done);
    }

    fn listed_names(state: &Rc<Shared>) -> Vec<String> {
        let st = state.borrow();
        st.develop.looks.iter().map(|e| e.name.clone()).collect()
    }

    /// A delete from the button to its end while a walk of the folder is
    /// out that does not return: nothing is walked or looked at on the
    /// window's thread, the list has the look off it at once, and the
    /// walk that was out does not bring it back.
    #[test]
    fn a_delete_waits_for_no_walk_and_touches_nothing_here() {
        let here = LooksHere::new("delete-off");
        let (app, state, touches) = on_one(&here);
        let stall = greycard_edit_io::looks::stall::walks_of(&here.dir());
        crate::panel::assets::looks_wanted(&mut state.borrow_mut(), &app);
        let asked = std::time::Instant::now();
        // The trash refuses it once, so the next sheet offers more.
        app.invoke_look_remove_asked();
        assert!(app.get_look_remove_open() && !app.get_look_remove_permanent());
        app.invoke_look_remove_answered(1);
        run_sent(&state, &app);
        assert!(app.get_status().contains("the trash refused One.cube"));
        assert_eq!(listed_names(&state), ["One", "Two"]);
        app.invoke_look_remove_asked();
        assert!(app.get_look_remove_permanent());
        app.invoke_look_remove_answered(2);
        run_sent(&state, &app);
        assert_eq!(app.get_status(), "deleted One: 1 file deleted permanently",);
        assert_eq!(listed_names(&state), ["Two"]);
        assert_eq!(there(&here.dir()), ["Two.cube"]);
        assert!(!app.get_look_removable());
        assert_eq!(greycard_edit_io::disk::touches_here(), touches);
        drop(stall);
        here.come(&state, &app, asked);
        assert_eq!(listed_names(&state), ["Two"]);
    }

    /// The look taken away outside the app since it was listed: the
    /// delete says it was not there, not that it deleted it. Found by a
    /// walk with the sheet up, the sheet goes.
    #[test]
    fn a_look_gone_a_moment_ago_is_not_called_deleted() {
        let here = LooksHere::new("delete-gone");
        let (app, state, touches) = on_one(&here);
        let none = "One has no file in the look folder to delete";
        let stall = greycard_edit_io::looks::stall::walks_of(&here.dir());
        app.invoke_look_remove_asked();
        std::fs::remove_file(here.dir().join("One.cube")).unwrap();
        app.invoke_look_remove_answered(1);
        run_sent(&state, &app);
        assert_eq!(app.get_status(), none);
        assert_eq!(listed_names(&state), ["Two"]);
        drop(stall);

        here.put("One");
        let asked = std::time::Instant::now();
        crate::panel::assets::looks_wanted(&mut state.borrow_mut(), &app);
        here.come(&state, &app, asked);
        app.set_status("".into());
        app.invoke_look_remove_asked();
        assert!(app.get_look_remove_open());
        // A walk finds the folder half gone: Two not there, One still.
        std::fs::remove_file(here.dir().join("Two.cube")).unwrap();
        here.walk_out();
        greycard_core::testing::rename_retry(here.dir(), here.0.join("away"));
        let asked = std::time::Instant::now();
        crate::panel::assets::looks_wanted(&mut state.borrow_mut(), &app);
        here.come(&state, &app, asked);
        assert!(!app.get_look_remove_open());
        assert_eq!(app.get_status(), none);
        assert_eq!(greycard_edit_io::disk::touches_here(), touches);
    }
}
