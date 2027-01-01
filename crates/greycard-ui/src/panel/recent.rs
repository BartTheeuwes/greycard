//! The folder open, named under the left pane's Open folder button,
//! and Recently opened: the last ten folders, offered from that name.
//!
//! Every list the browser takes passes through `open_loaded`, and the
//! launch's own list is set up before the window runs; both end here,
//! in [`opened`], which works out what the list is a folder of and
//! records it. Nothing else records a folder, so a way to open one
//! added later is in the list without being told.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::files::tilde;
use crate::panel::browser::open_folder;
use crate::settings::{self, push_recent};
use crate::worker::Worker;
use crate::{App, RecentFolder, Shared, State, tr};

/// What the window knows of the folders: the one open, if the list is
/// a single folder's, and the ones opened, most recent first.
#[derive(Default)]
pub(crate) struct Recent {
    /// The folder open, canonical; none for the roots' view, files
    /// from several folders, or nothing open.
    pub(crate) open: Option<PathBuf>,
    /// As the settings file keeps them, canonical paths.
    pub(crate) folders: Vec<String>,
    /// The list as the window shows it: one model for the session,
    /// its rows replaced only when they change, so a watcher's or the
    /// index's report redrawing the roots leaves an open menu be.
    pub(crate) rows: Rc<VecModel<RecentFolder>>,
    /// The menu bar's own copy of `rows`, caught up only while no popup
    /// is up (`bar-sync`): an open drawn menu loses a click to any row
    /// of it changing, and `rows` changes in place.
    pub(crate) bar_rows: Rc<VecModel<RecentFolder>>,
}

/// The one folder `files` are all in: a folder opened, or a file
/// opened on its own, which is its folder's. Canonical as the read that
/// brought the list made it (`canonical`, off the window's thread), or
/// as it is when no read has: the disk is not asked here, on the
/// window's thread.
fn folder_of(files: &[PathBuf], canonical: &HashMap<PathBuf, PathBuf>) -> Option<PathBuf> {
    let first = files.first()?.parent()?;
    if first.as_os_str().is_empty() || !files.iter().all(|f| f.parent() == Some(first)) {
        return None;
    }
    Some(
        canonical
            .get(first)
            .cloned()
            .unwrap_or_else(|| first.to_path_buf()),
    )
}

/// The list the browser now holds is open: the folder it is, if it is
/// one, recorded at the front of Recently opened and named in the
/// pane. A run with no settings file to write (a capture, an export,
/// a test) keeps the list in the window only. `left` is the frame
/// current on the list before, for the history.
pub(crate) fn opened(st: &mut State, app: &App, left: Option<PathBuf>) {
    st.views.recent.open = match &st.views.view {
        crate::roots::View::Folder => folder_of(&st.files, &st.views.library.canonical),
        // A folder of a root's tree is a folder opened, with or without
        // the folders under it; the index's spelling is canonical, and
        // an offline root's folder is recorded without a look at it.
        crate::roots::View::Branch { folder, .. } => Some(folder.clone()),
        crate::roots::View::Roots(_)
        | crate::roots::View::Collection { .. }
        | crate::roots::View::Queue => None,
    };
    // A folder under no root opened again has its own folders read
    // again for its tiles: nothing watches it.
    crate::tree::loose_changed(st, app);
    // Kept for the next launch, which opens it again with the folders
    // under it when the switch is left on. Not by a run the command
    // line owns (a timing run, a script of keys), whose folder is not
    // one the user left open.
    let kept = (!st.launch.owned).then(|| {
        match &st.views.view {
            crate::roots::View::Roots(Some(root)) => Some(root),
            _ => st.views.recent.open.as_ref(),
        }
        .map(|dir| dir.to_string_lossy().into_owned())
        .unwrap_or_default()
    });
    if let Some(dir) = st.views.recent.open.clone() {
        let dir = dir.to_string_lossy().into_owned();
        match &st.window.settings_file {
            // Through the file as it is now, so a second window's
            // folders are kept too.
            Some(path) => {
                st.views.recent.folders = settings::Settings::change_at(path, |s| {
                    push_recent(&mut s.recent_folders, &dir);
                    if let Some(kept) = kept {
                        s.open_folder = kept;
                    }
                })
                .recent_folders;
            }
            None => push_recent(&mut st.views.recent.folders, &dir),
        }
    } else if let (Some(path), Some(kept)) = (&st.window.settings_file, kept) {
        settings::Settings::change_at(path, |s| s.open_folder = kept);
    }
    app.set_open_folder_note("".into());
    let here = crate::panel::visited::place_of(st);
    st.views.visited.landed(here, left);
    crate::panel::visited::heard(app);
    show(st, app);
    // RawTherapee's profiles beside its frames, offered once.
    crate::panel::rawtherapee::folder_opened(st, app);
}

/// A folder as the pane and the list name it: its own name, and the
/// root it is under (the root's name alone when it is the root).
/// `place` is empty for a folder under no root.
fn named(roots: &greycard_library::Roots, dir: &Path) -> (String, String) {
    match roots.root_of(dir) {
        Some(root) if root == dir => (roots.label(root), String::new()),
        Some(root) => (own_name(dir), roots.label(root)),
        None => (own_name(dir), String::new()),
    }
}

/// The folder's own name, or the whole path for a disk's root.
fn own_name(dir: &Path) -> String {
    dir.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| dir.display().to_string())
}

/// The name under the Open folder button, its hover text, and the
/// list, the one open marked. Called as a list opens and as the roots
/// change, since a root's name is part of what is shown.
pub(crate) fn show(st: &State, app: &App) {
    let roots = &st.views.library.roots;
    let (name, root, path) = match (&st.views.view, &st.views.recent.open) {
        (crate::roots::View::Folder | crate::roots::View::Branch { .. }, Some(dir)) => {
            let (name, root) = named(roots, dir);
            (name, root, dir.display().to_string())
        }
        (crate::roots::View::Roots(Some(r)), _) => {
            (roots.label(r), String::new(), r.display().to_string())
        }
        (crate::roots::View::Roots(None), _) => (tr!("All roots"), String::new(), String::new()),
        (crate::roots::View::Collection { id, .. }, _) => (
            crate::panel::collections::name_of(st, id),
            String::new(),
            String::new(),
        ),
        (crate::roots::View::Queue, _) => (tr!("Export queue"), String::new(), String::new()),
        (crate::roots::View::Folder | crate::roots::View::Branch { .. }, None) => {
            Default::default()
        }
    };
    app.set_open_folder_name(name.into());
    app.set_open_folder_root(root.into());
    app.set_open_folder_path(path.into());
    let open = st
        .views
        .recent
        .open
        .as_ref()
        .map(|d| d.to_string_lossy().into_owned());
    let rows: Vec<RecentFolder> = st
        .views
        .recent
        .folders
        .iter()
        .map(|f| {
            let dir = Path::new(f);
            let (name, root) = named(roots, dir);
            // Where it is: the root it is under, else the folder it is
            // in, so two shoots both called "raw" are told apart.
            let place = if !root.is_empty() {
                root
            } else {
                dir.parent().map(tilde).unwrap_or_default()
            };
            RecentFolder {
                title: if place.is_empty() {
                    name
                } else {
                    format!("{name}  \u{2014}  {place}")
                }
                .into(),
                path: f.as_str().into(),
                open: open.as_deref() == Some(f.as_str()),
            }
        })
        .collect();
    let model = &st.views.recent.rows;
    if !model.iter().eq(rows.iter().cloned()) {
        model.set_vec(rows);
        app.invoke_bar_sync();
    }
}

/// A folder chosen from the list, looked at off the window's thread:
/// a share that has stopped answering holds a look at it for as long
/// as it likes, and a dead share is one click away in this list. It
/// is opened, or said to be gone, back on the window's thread, unless
/// another list has opened since it was chosen.
#[cfg(not(test))]
fn chosen(state: &Rc<Shared>, app: &App, _worker: &Rc<Worker>, path: &str) {
    let dir = PathBuf::from(path);
    let app_weak = app.as_weak();
    let generation = state.borrow().views.view_generation;
    let opening = tr!("opening {}...", tilde(&dir));
    app.set_status(opening.as_str().into());
    let spawned = std::thread::Builder::new()
        .name("greycard recent check".into())
        .spawn(move || {
            // The roots' look, with its wait: a share gone away does
            // not answer, and is said to after 3 s rather than never.
            let there = crate::roots::answer_of(&dir, crate::roots::ROOT_WAIT);
            let _ = slint::invoke_from_event_loop(move || {
                let (Some(app), Some(state), Some(worker)) = (
                    app_weak.upgrade(),
                    crate::STATE.with(|s| s.borrow().clone()),
                    crate::WORKER.with(|w| w.borrow().clone()),
                ) else {
                    return;
                };
                if !still_wanted(&state.borrow(), generation) {
                    tracing::info!(
                        "recently opened: {} came back after another list opened; dropped",
                        dir.display()
                    );
                    if app.get_status() == opening.as_str() {
                        app.set_status("".into());
                    }
                    return;
                }
                checked(&state, &app, &worker, &dir, there);
            });
        });
    if let Err(e) = spawned {
        tracing::warn!("recently opened: {e}");
        app.set_status(tr!("not opened: {e}", e = e).into());
    }
}

/// Whether a folder chosen when the browser's list was `generation`
/// is still the next thing to open: every list opened since (a folder,
/// a view of the roots, this folder itself chosen twice) moves the
/// generation on, and a look that comes back after it is dropped
/// rather than opened over what the user went to meanwhile.
fn still_wanted(st: &State, generation: u64) -> bool {
    st.views.view_generation == generation
}

/// In a test the folder is looked at in place: there is no event loop
/// to land it on.
#[cfg(test)]
fn chosen(state: &Rc<Shared>, app: &App, worker: &Rc<Worker>, path: &str) {
    let dir = Path::new(path);
    checked(
        state,
        app,
        worker,
        dir,
        crate::roots::answer_of(dir, crate::roots::ROOT_WAIT),
    );
}

/// A folder chosen from the list, for another module's test.
#[cfg(test)]
pub(crate) fn choose_for_test(state: &Rc<Shared>, app: &App, worker: &Rc<Worker>, dir: &Path) {
    chosen(state, app, worker, &dir.to_string_lossy());
}

/// A folder chosen, looked at: opened, or, no longer on the disk (a
/// card taken out, a drive unplugged, a folder moved), said to be
/// gone. It stays listed either way: it may be back when the drive is.
fn checked(state: &Rc<Shared>, app: &App, worker: &Rc<Worker>, dir: &Path, there: Option<bool>) {
    let Some(there) = there else {
        tracing::warn!("recently opened: {} is not answering", dir.display());
        // Not "in 3 s": a look still out from before answers no at once.
        let said = tr!("{} is offline; is its drive connected?", tilde(dir));
        app.set_status(said.as_str().into());
        app.set_open_folder_note(said.into());
        return;
    };
    if !there {
        tracing::warn!("recently opened: {} is not there", dir.display());
        let said = tr!("{} no longer exists", tilde(dir));
        app.set_status(said.as_str().into());
        app.set_open_folder_note(said.into());
        return;
    }
    open_folder(state, app, worker, dir);
}

pub(crate) fn install(app: &App, state: &Rc<Shared>, worker: &Rc<Worker>) {
    let (rows, bar_rows) = {
        let st = state.borrow();
        (
            st.views.recent.rows.clone(),
            st.views.recent.bar_rows.clone(),
        )
    };
    app.set_recent_folders(ModelRc::from(rows.clone()));
    app.set_bar_recent(ModelRc::from(bar_rows.clone()));
    // Asked only with no popup up; the models alone, no state borrowed,
    // since `show` asks with the state held.
    app.on_bar_recent_asked(move || {
        if !bar_rows.iter().eq(rows.iter()) {
            bar_rows.set_vec(rows.iter().collect::<Vec<_>>());
        }
    });
    app.invoke_bar_sync();
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_recent_chosen(move |path| {
            if let Some(app) = app_weak.upgrade() {
                chosen(&state, &app, &worker, &path);
            }
        });
    }
    let (state, app_weak) = (state.clone(), app.as_weak());
    app.on_recent_cleared(move || {
        let Some(app) = app_weak.upgrade() else {
            return;
        };
        let mut st = state.borrow_mut();
        cleared(&mut st);
        show(&st, &app);
    });
}

/// Clears the recent-folders list and persists the change when a settings
/// file is configured.
pub(crate) fn cleared(st: &mut State) {
    match &st.window.settings_file {
        Some(path) => {
            st.views.recent.folders =
                settings::Settings::change_at(path, |s| s.recent_folders.clear()).recent_folders;
        }
        None => st.views.recent.folders.clear(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{count_id, settle, state_for, window};

    fn scratch(what: &str) -> crate::testing::Scratch {
        crate::testing::scratch_dir(&format!("ui-recent-{what}"))
    }

    /// A folder of one frame, which the browser lists by its name.
    fn shoot(dir: &Path) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("x.tif"), b"").unwrap();
        dir.to_path_buf()
    }

    /// A folder's open, its list landed: it is read off the window's
    /// thread (`roots::open_listing`), and a test lands it.
    fn open_folder(state: &Rc<Shared>, app: &App, worker: &Rc<Worker>, dir: &Path) {
        crate::panel::browser::open_folder(state, app, worker, dir);
        crate::roots::land_sent(state, app, worker);
    }

    fn chosen(state: &Rc<Shared>, app: &App, worker: &Rc<Worker>, dir: &str) {
        app.invoke_recent_chosen(dir.into());
        crate::roots::land_sent(state, app, worker);
    }

    fn listed(app: &App) -> Vec<(String, bool)> {
        app.get_recent_folders()
            .iter()
            .map(|r| (r.path.to_string(), r.open))
            .collect()
    }

    /// The strip bar shows the active source and Clear recent folders empties
    /// the list without closing the open folder.
    #[test]
    fn the_strips_bar_names_the_source_and_clear_empties_the_list() {
        let dir = scratch("bar");
        let (a, b) = (shoot(&dir.join("a")), shoot(&dir.join("b")));
        let app = window(0);
        let (state, worker) = state_for(&app, Vec::new());
        open_folder(&state, &app, &worker, &a);
        open_folder(&state, &app, &worker, &b);
        settle(&app);
        assert_eq!(count_id(&app, "StripBar::strip-source"), 1);
        assert!(
            crate::testing::spoken(&app, &format!("Source: {}", app.get_open_folder_name())).len()
                == 1,
            "the source named to a screen reader"
        );
        assert_eq!(listed(&app).len(), 2);
        app.invoke_recent_cleared();
        assert!(listed(&app).is_empty(), "the list emptied");
        assert_eq!(app.get_open_folder_name(), "b", "the folder still open");
    }

    #[test]
    fn a_folder_opened_is_named_and_goes_to_the_front_of_the_list() {
        let dir = scratch("front");
        let (a, b) = (shoot(&dir.join("a")), shoot(&dir.join("b")));
        let app = window(0);
        let (state, worker) = state_for(&app, Vec::new());
        // Nothing open: nothing named, and nothing to offer.
        assert_eq!(app.get_open_folder_name(), "");
        assert_eq!(count_id(&app, "App::folder-name"), 0);

        open_folder(&state, &app, &worker, &a);
        open_folder(&state, &app, &worker, &b);
        assert_eq!(app.get_open_folder_name(), "b");
        assert_eq!(app.get_open_folder_path(), b.to_str().unwrap());
        assert_eq!(app.get_open_folder_root(), "");
        let (a_s, b_s) = (a.to_string_lossy(), b.to_string_lossy());
        assert_eq!(
            listed(&app),
            [(b_s.to_string(), true), (a_s.to_string(), false)]
        );
        // No name under the button: the filmstrip's source menu has
        // the recent folders.
        assert_eq!(count_id(&app, "App::folder-name"), 0);

        // Chosen from the list: open, and at the front again.
        chosen(&state, &app, &worker, a_s.as_ref());
        assert_eq!(app.get_open_folder_name(), "a");
        assert_eq!(
            listed(&app),
            [(a_s.to_string(), true), (b_s.to_string(), false)]
        );
        drop(state);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A settings file to write: the folder goes through it as it is on
    /// disk, so a folder another window recorded meanwhile is kept.
    #[test]
    fn a_folder_opened_is_written_through_the_file_as_it_is_now() {
        let dir = scratch("file");
        let (a, b) = (shoot(&dir.join("a")), shoot(&dir.join("b")));
        let file = dir.join("greycard").join("settings.json");
        settings::Settings {
            scope: "Parade".into(),
            ..settings::Settings::default()
        }
        .save_to(&file);
        let app = window(0);
        let (state, worker) = state_for(&app, Vec::new());
        state.borrow_mut().window.settings_file = Some(file.clone());
        open_folder(&state, &app, &worker, &a);
        // Another window opens b meanwhile.
        let mut other = settings::Settings::load_from(&file);
        push_recent(&mut other.recent_folders, "/elsewhere/b");
        other.save_to(&file);
        open_folder(&state, &app, &worker, &b);
        let read = settings::Settings::load_from(&file);
        let (a_s, b_s) = (a.to_string_lossy(), b.to_string_lossy());
        assert_eq!(
            read.recent_folders,
            [b_s.as_ref(), "/elsewhere/b", a_s.as_ref()]
        );
        assert_eq!(read.scope, "Parade", "the rest of the file kept");
        assert_eq!(state.borrow().views.recent.folders, read.recent_folders);
        assert_eq!(app.get_recent_folders().row_count(), 3);
        drop(state);
        crate::testing::remove_dir_retry(&dir);
    }

    /// The folder open is kept for the next start; by a run the command
    /// line owns it is not, and the one the user left stands.
    #[test]
    fn a_run_the_command_line_owns_leaves_the_folder_kept_open() {
        let dir = scratch("owned");
        let (a, b) = (shoot(&dir.join("a")), shoot(&dir.join("b")));
        let file = dir.join("greycard").join("settings.json");
        let app = window(0);
        let (state, worker) = state_for(&app, Vec::new());
        state.borrow_mut().window.settings_file = Some(file.clone());
        let kept = || PathBuf::from(settings::Settings::load_from(&file).open_folder);
        open_folder(&state, &app, &worker, &a);
        assert_eq!(kept(), a);
        state.borrow_mut().launch.owned = true;
        open_folder(&state, &app, &worker, &b);
        assert_eq!(app.get_open_folder_name(), "b");
        assert_eq!(kept(), a);
        drop(state);
        crate::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_folder_under_a_root_is_named_with_the_root() {
        let dir = scratch("root");
        let root = shoot(&dir.join("archive"));
        let under = shoot(&root.join("2026").join("harbor"));
        let app = window(0);
        let (state, worker) = state_for(&app, Vec::new());
        {
            let mut st = state.borrow_mut();
            st.views.library.roots.add(&root).unwrap();
            st.views.library.roots.set_name(&root, "Archive");
            // A `--roots` launch whose index then failed: no view will
            // come, and a folder opened by hand is recorded.
            st.views.library.wanted = Some(crate::roots::View::Roots(None));
        }
        crate::library::told(&app, crate::library::Told::failed("no index".into()));
        open_folder(&state, &app, &worker, &under);
        assert_eq!(app.get_open_folder_name(), "harbor");
        assert_eq!(app.get_open_folder_root(), "Archive");
        assert_eq!(
            app.get_recent_folders().row_data(0).unwrap().title,
            "harbor  \u{2014}  Archive"
        );
        // The root itself goes by the root's name, and nothing after.
        open_folder(&state, &app, &worker, &root);
        assert_eq!(app.get_open_folder_name(), "Archive");
        assert_eq!(app.get_open_folder_root(), "");
        drop(state);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A launch waiting for its start folder's view in the library: a
    /// folder opened by hand meanwhile wins over the view, and an index
    /// that fails to open gives way to the last folder.
    #[test]
    fn a_launch_waiting_on_its_start_view_gives_way_to_a_folder_opened_or_the_last() {
        let dir = scratch("start-view");
        let (a, b) = (shoot(&dir.join("a")), shoot(&dir.join("b")));
        let view = crate::roots::View::Branch {
            root: dir.to_path_buf(),
            folder: dir.to_path_buf(),
            deep: false,
        };
        let app = window(0);
        let (state, worker) = state_for(&app, Vec::new());
        state.borrow_mut().views.library.wanted = Some(view.clone());
        open_folder(&state, &app, &worker, &b);
        assert_eq!(state.borrow().views.library.wanted, None);
        assert_eq!(app.get_open_folder_name(), "b");
        drop(state);

        let app = window(0);
        let (state, worker) = state_for(&app, Vec::new());
        {
            let mut st = state.borrow_mut();
            st.views.library.wanted = Some(view);
            st.views.library.awaiting = true;
            st.launch.last_folder = Some(a.clone());
        }
        crate::library::told(&app, crate::library::Told::failed("no index".into()));
        crate::roots::land_sent(&state, &app, &worker);
        assert!(!state.borrow().views.library.awaiting, "a capture ends");
        assert_eq!(app.get_open_folder_name(), "a");
        crate::STATE.with(|s| *s.borrow_mut() = None);
        crate::WORKER.with(|w| *w.borrow_mut() = None);
        drop(state);
        crate::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_folder_gone_from_the_disk_says_so_and_stays_listed() {
        let dir = scratch("gone");
        let (a, b) = (shoot(&dir.join("a")), shoot(&dir.join("b")));
        let app = window(0);
        let (state, worker) = state_for(&app, Vec::new());
        open_folder(&state, &app, &worker, &a);
        open_folder(&state, &app, &worker, &b);
        crate::testing::remove_dir_retry(&a);
        let before = listed(&app);

        chosen(&state, &app, &worker, a.to_string_lossy().as_ref());
        assert!(
            app.get_status().contains("no longer exists"),
            "{}",
            app.get_status()
        );
        assert_eq!(app.get_open_folder_note(), app.get_status());
        // The list as it was, the folder open still b's.
        assert_eq!(listed(&app), before);
        assert_eq!(app.get_open_folder_name(), "b");
        assert_eq!(state.borrow().files, [b.join("x.tif")]);
        // The next folder opened takes the note away.
        open_folder(&state, &app, &worker, &b);
        assert_eq!(app.get_open_folder_note(), "");
        drop(state);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A look at a folder that comes back after another list opened is
    /// not wanted any more: it would open over the newer one.
    #[test]
    fn a_late_look_at_a_folder_is_dropped_once_another_opens() {
        let dir = scratch("late");
        let (x, y) = (shoot(&dir.join("x")), shoot(&dir.join("y")));
        let app = window(0);
        let (state, worker) = state_for(&app, Vec::new());
        open_folder(&state, &app, &worker, &x);
        // X chosen again, its look out on a share that hangs.
        let chosen_at = state.borrow().views.view_generation;
        assert!(still_wanted(&state.borrow(), chosen_at));
        // Y opened meanwhile.
        open_folder(&state, &app, &worker, &y);
        assert!(!still_wanted(&state.borrow(), chosen_at));
        // The generation Y opened at is wanted until the next.
        let now = state.borrow().views.view_generation;
        assert!(still_wanted(&state.borrow(), now));
        drop(state);
        crate::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn files_from_several_folders_are_no_folder() {
        let dir = scratch("several");
        let (a, b) = (shoot(&dir.join("a")), shoot(&dir.join("b")));
        let none = HashMap::new();
        assert_eq!(folder_of(&[a.join("x.tif")], &none), Some(a.clone()));
        assert_eq!(folder_of(&[a.join("x.tif"), b.join("x.tif")], &none), None);
        assert_eq!(folder_of(&[], &none), None);
        // As a read made it canonical: through a link, the target.
        let link = dir.join("link");
        let known: HashMap<PathBuf, PathBuf> = [(link.clone(), a.clone())].into_iter().collect();
        assert_eq!(folder_of(&[link.join("x.tif")], &known), Some(a.clone()));
        crate::testing::remove_dir_retry(&dir);
    }
}
