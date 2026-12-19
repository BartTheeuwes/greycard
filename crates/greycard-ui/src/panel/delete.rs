//! The delete sheet: the selection, or the rejects folder's frames,
//! deleted from disk with their sidecars once the sheet is answered.
//! What goes and how is `crate::delete`'s; this puts the question on
//! the window, runs the delete on a thread of its own, and when it is
//! done takes the frames out of the list, their rows out of the index
//! and their pictures out of the cache.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use slint::ComponentHandle;

use crate::delete::{self, Deleted, How, Offer, Plan, TRASH_SUPPORTED};
use crate::panel::browser::chosen_frames;
use crate::panel::cull::{drop_files, shoot_rejects_dir};
use crate::panel::edit::{read_edit, save_edit};
use crate::roots::View;
use crate::worker::Worker;
use crate::{App, Shared, State, cull, tr};

/// What the sheet was opened for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Which {
    /// The frames chosen: the set, or the frame on screen alone.
    Selection,
    /// The frames in the rejects folder beside the open folder, or
    /// in every rejects folder a view over many folders lists.
    Rejects,
}

impl Which {
    /// The callback's names for the two.
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        match name {
            "selection" => Some(Self::Selection),
            "rejects" => Some(Self::Rejects),
            _ => None,
        }
    }
}

/// The sheet's question while it is up.
#[derive(Debug, Clone)]
pub(crate) struct Asked {
    pub(crate) which: Which,
    /// The frames to delete, as they were planned when the sheet
    /// opened; planned again at the confirm.
    pub(crate) frames: Vec<PathBuf>,
    /// The folders the delete may reach, canonical.
    pub(crate) allowed: Vec<PathBuf>,
    /// What the sheet offered; an answer it did not offer is none.
    pub(crate) offer: Offer,
    /// Each raw's companions as the sheet found them, with their sizes
    /// and times then, and whether the JPEGs were apart then: the
    /// confirm takes them again rather than asking the folders on the
    /// window's thread twice, and asks again of any that changed
    /// ([`delete::still_companions`]).
    pub(crate) companions: (HashMap<PathBuf, Vec<(PathBuf, delete::Stamp)>>, bool),
}

/// A delete handed to its thread: everything it needs, read on the
/// window's thread, and nothing of the window's.
pub(crate) struct Job {
    which: Which,
    plan: Plan,
    how: How,
    allowed: Vec<PathBuf>,
}

/// What comes back from the thread.
pub(crate) struct Done {
    which: Which,
    how: How,
    /// The thread panicked, with this message; `deleted` is then what
    /// the disk says went before it did.
    panicked: Option<String>,
    /// The frames the confirm's check left alone, and why.
    refused: Vec<(PathBuf, String)>,
    deleted: Deleted,
    /// Each planned frame's thumbnail key, read before it went.
    keys: Vec<(PathBuf, Option<(String, u64)>)>,
}

/// The system trash: the `trash` crate's. Here on the window's side
/// and not in `crate::delete`, which is in the library: a library's
/// `cfg(test)` is not set when the binary's tests build it, so a
/// stand-in there would not stand in for them. Called only on the
/// delete's own thread, never the window's: the crate may copy a file
/// into the home trash, and on Windows it sets up COM for the thread it
/// is first called on.
#[cfg(not(test))]
pub(crate) fn system_trash(paths: &[PathBuf]) -> Result<(), String> {
    trash::delete_all(paths).map_err(|e| e.to_string())
}

/// A test build has no way to the real trash: whatever calls this
/// in a test is a bug, and fails the test rather than putting a file
/// in the user's trash.
#[cfg(test)]
pub(crate) fn system_trash(paths: &[PathBuf]) -> Result<(), String> {
    panic!("a test reached the system trash with {paths:?}");
}

impl Job {
    /// The delete itself, off the window's thread: the thumbnails'
    /// keys first (a hash of each frame's head), then the files, then
    /// each rejects folder left empty.
    pub(crate) fn run(self) -> Done {
        let keys = self
            .plan
            .frames
            .iter()
            .map(|d| (d.frame.clone(), crate::worker::thumb_key(&d.frame)))
            .collect();
        let deleted = delete::delete(&self.plan, self.how, &self.allowed, system_trash);
        if self.which == Which::Rejects {
            for dir in &self.allowed {
                delete::remove_if_empty(dir);
            }
        }
        Done {
            which: self.which,
            how: self.how,
            panicked: None,
            refused: self.plan.refused,
            deleted,
            keys,
        }
    }

    /// [`Job::run`], a panic caught: the trash crate panics when it
    /// cannot set up COM on Windows, and a delete that never landed
    /// would leave the window refusing deletes for the session. What
    /// went before the panic is read back from the disk, and its
    /// thumbnails stay in the cache for the eviction to take.
    pub(crate) fn run_guarded(self) -> Done {
        let (which, how) = (self.which, self.how);
        let planned: Vec<PathBuf> = self.plan.frames.iter().map(|d| d.frame.clone()).collect();
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.run())) {
            Ok(done) => done,
            Err(payload) => {
                let message = crate::worker::panic_message(payload.as_ref());
                let frames = planned
                    .into_iter()
                    .filter(|f| std::fs::symlink_metadata(f).is_err())
                    .collect();
                Done {
                    which,
                    how,
                    panicked: Some(message),
                    refused: Vec::new(),
                    deleted: Deleted {
                        frames,
                        ..Deleted::default()
                    },
                    keys: Vec::new(),
                }
            }
        }
    }
}

/// Whether file `c`'s sidecar is held: a delete out on its thread has
/// it planned, and a write now would put a `.gcd` back beside a frame
/// just trashed, or under one being trashed. The change stays in
/// memory; the frame is going.
pub(crate) fn held(st: &State, c: usize) -> bool {
    st.file_at(c).is_some_and(|file| held_file(st, file))
}

/// [`held`] by the file.
pub(crate) fn held_file(st: &State, file: usize) -> bool {
    st.sheets
        .deleting
        .as_ref()
        .is_some_and(|planned| st.files.get(file).is_some_and(|f| planned.contains(f)))
}

/// A path as the sheet shows it: without the `\\?\` Windows puts on a
/// canonical one.
fn shown(path: &Path) -> String {
    dunce::simplified(path).display().to_string()
}

/// The folder each frame is in, canonical, each once.
fn folders_of(frames: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for f in frames {
        let Some(dir) = f.parent() else {
            continue;
        };
        let dir = dunce::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        if !out.contains(&dir) {
            out.push(dir);
        }
    }
    out
}

/// What the sheet says will happen, by what it offers.
pub(crate) fn offer_note(offer: Offer) -> String {
    match (offer.trash, offer.permanent) {
        // Always "files": a frame goes with its sidecar.
        (true, false) => tr!("The files go to the system trash, where they can be restored from."),
        (true, true) => tr!("The trash failed here earlier; a permanent delete cannot be undone."),
        _ => tr!("No trash here: this is permanent."),
    }
}

/// Open the delete sheet for `which`, or say in the status line why
/// there is nothing to ask.
pub(crate) fn ask_delete(st: &mut State, app: &App, which: Which) {
    if st.sheets.deleting.is_some() {
        app.set_status(tr!("a delete is still under way").into());
        return;
    }
    if st.sheets.moving.is_some() {
        app.set_status(tr!("a move is still under way").into());
        return;
    }
    // In the export queue's view, Delete takes the chosen frames out of
    // the queue, never their files.
    if st.views.view == crate::roots::View::Queue {
        // Rejects folders are a folder's, and the queue's view is none.
        if matches!(which, Which::Selection) {
            crate::panel::queue_view::ask_out(st, app);
        } else {
            tracing::debug!("the export queue's view has no rejects folder to delete");
        }
        return;
    }
    let over = match which {
        Which::Selection => {
            let chosen = chosen_frames(st);
            // Versions alone: their own sheet, in their words; among
            // files, the files go and the versions are left out (a
            // file's delete takes its versions with it).
            if !chosen.is_empty() && chosen.iter().all(|&c| st.version_of(c).is_some()) {
                crate::panel::versions::ask_delete(st, app, &chosen);
                return;
            }
            let versions = chosen
                .iter()
                .filter(|&&c| st.version_of(c).is_some())
                .count();
            let chosen: Vec<usize> = chosen
                .into_iter()
                .filter(|&c| st.version_of(c).is_none())
                .collect();
            if versions > 0 {
                let said = tr!(
                    "{n} version left out: a file's delete takes its versions with it; \
                     a version is deleted from its own cell"
                        | "{n} versions left out: a file's delete takes its versions with it; \
                           a version is deleted from its own cell"
                            % versions
                );
                tracing::info!("{said}");
                app.set_status(said.into());
            }
            // A frame under a root that is offline is not there to
            // delete, and nothing is written where its root was.
            let (offline, here): (Vec<usize>, Vec<usize>) = chosen
                .into_iter()
                .partition(|&i| crate::rows::is_offline(st, i));
            let mut frames: Vec<PathBuf> = here
                .into_iter()
                .filter_map(|c| st.path_at(c).cloned())
                .collect();
            frames.dedup();
            if let Some(&i) = offline.first() {
                let what = if frames.is_empty() {
                    tr!(": nothing to delete")
                } else {
                    tr!(": its frames are left out")
                };
                crate::rows::say_offline_for(st, app, i, &what);
                if frames.is_empty() {
                    return;
                }
            } else if frames.is_empty() {
                app.set_status(tr!("nothing is selected to delete").into());
                return;
            }
            // The chosen frames' own folders, and the rejects folders
            // beside them (the all-roots view lists those too): only
            // these are canonicalized, not every folder of the list.
            let mut dirs = crate::library::folders_of(&frames);
            let rejects: Vec<PathBuf> = dirs.iter().map(|d| cull::rejects_dir(d)).collect();
            dirs.extend(rejects);
            Over {
                frames,
                allowed: delete::allowed(&dirs),
                links: 0,
                archived: 0,
            }
        }
        Which::Rejects => {
            // A view of one folder takes the rejects folder beside it,
            // read from the disk; a view over many folders takes every
            // rejects folder it lists frames in.
            let one = match &st.views.view {
                // Beside the first frame's folder, which is the open
                // folder; the sheet names it whatever else is open.
                // With every frame moved out there is no first frame,
                // and Recently opened still has the folder.
                View::Folder => shoot_rejects_dir(st).or_else(|| {
                    let dir = st.views.recent.open.as_deref()?;
                    let dir = dunce::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
                    Some(cull::rejects_dir(&dir))
                }),
                View::Branch {
                    folder,
                    deep: false,
                    ..
                } => {
                    if let Some(root) = st
                        .views
                        .library
                        .offline
                        .iter()
                        .find(|r| folder.starts_with(r))
                    {
                        let name = crate::roots::root_name(&st.views.library.roots, root);
                        app.set_status(
                            tr!("{name} is offline: nothing to delete", name = name).into(),
                        );
                        return;
                    }
                    let folder =
                        dunce::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
                    Some(cull::rejects_dir(&folder))
                }
                _ => {
                    let Some(over) = rejects_listed(st, app) else {
                        return;
                    };
                    ask_sheet(st, app, which, over);
                    return;
                }
            };
            let Some(dir) = one else {
                app.set_status(tr!("nothing is open").into());
                return;
            };
            match std::fs::symlink_metadata(&dir) {
                Ok(m) if m.file_type().is_symlink() => {
                    app.set_status(
                        tr!("{} is a link; nothing is deleted through one", shown(&dir)).into(),
                    );
                    return;
                }
                Ok(m) if m.is_dir() => {}
                gone => {
                    if gone.is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
                        forget_rejects(st, &dir);
                    }
                    app.set_status(tr!("there is no rejects folder at {}", shown(&dir)).into());
                    return;
                }
            }
            let frames = match crate::files::list_files(&dir, st.views.jpegs_apart) {
                Ok(f) => f,
                Err(e) => {
                    app.set_status(
                        tr!(
                            "the rejects folder cannot be read: {e}",
                            e = format!("{e:#}")
                        )
                        .into(),
                    );
                    return;
                }
            };
            if frames.is_empty() {
                forget_rejects(st, &dir);
                app.set_status(tr!("{} has no frames in it", shown(&dir)).into());
                return;
            }
            Over {
                frames,
                allowed: delete::allowed(&[dir]),
                links: 0,
                archived: 0,
            }
        }
    };
    ask_sheet(st, app, which, over);
}

/// A rejects folder with no frames, or none on disk at all, leaves the
/// index as a folder truly gone does: an empty one is taken away if
/// nothing at all is in it, then the indexer's pass over a folder gone
/// marks its rows missing, so its row and its count leave the tree. The
/// index takes an empty folder with rows for a drive that is away and
/// leaves it (§160), so the folder is removed first. Never a root or a
/// mount point, never a folder with anything left in it.
fn forget_rejects(st: &State, dir: &Path) {
    if st.views.library.roots.list().iter().any(|r| r == dir) {
        return;
    }
    if dir.exists() {
        if crate::import::is_mount_point(dir) {
            return;
        }
        delete::remove_if_empty(dir);
        if dir.exists() {
            return;
        }
    }
    if let Some(indexer) = &st.views.index {
        indexer
            .asker()
            .changes(vec![greycard_library::Change::Tree(dir.to_path_buf())]);
    }
}

/// What a delete is over: the frames, the folders it may reach, how
/// many rejects folders were left out for being links, and how many
/// frames for being on an archive the view is not of.
struct Over {
    frames: Vec<PathBuf>,
    allowed: Vec<PathBuf>,
    links: usize,
    archived: usize,
}

/// Every rejects folder a view over many folders lists frames in, and
/// those frames: from the list, not the disk, so nothing goes that the
/// view has not counted, and no folder is read on the window's thread
/// but each rejects folder looked at once. Frames under a root that is
/// offline are left out, and a rejects folder that is a link with its
/// frames. So are frames on an archive, unless the view is of that
/// archive: Remove rejects puts an archive's copies of the rejects in
/// its own rejects folders, and one delete over every root would take
/// a reject and its copy together. None, said, when nothing is left.
fn rejects_listed(st: &State, app: &App) -> Option<Over> {
    let of_view = match &st.views.view {
        View::Roots(Some(root)) | View::Branch { root, .. } => Some(root.as_path()),
        _ => None,
    };
    let roots = &st.views.library.roots;
    let elsewhere = |f: &Path| {
        roots
            .archive_of(f)
            .is_some_and(|a| of_view.is_none_or(|v| !v.starts_with(a)))
    };
    let (archived, in_rejects): (Vec<usize>, Vec<usize>) = (0..st.files.len())
        .filter(|&i| {
            st.files[i].parent().and_then(Path::file_name)
                == Some(std::ffi::OsStr::new(cull::REJECTS))
        })
        .partition(|&i| elsewhere(&st.files[i]));
    let (offline, here): (Vec<usize>, Vec<usize>) = in_rejects
        .into_iter()
        .partition(|&i| crate::rows::file_is_offline(st, i));
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut links: Vec<PathBuf> = Vec::new();
    let mut frames: Vec<PathBuf> = Vec::new();
    for i in here {
        let file = &st.files[i];
        let Some(dir) = file.parent() else {
            continue;
        };
        if links.iter().any(|l| l == dir) {
            continue;
        }
        if !dirs.iter().any(|d| d == dir) {
            if std::fs::symlink_metadata(dir).is_ok_and(|m| m.file_type().is_symlink()) {
                links.push(dir.to_path_buf());
                continue;
            }
            dirs.push(dir.to_path_buf());
        }
        frames.push(file.clone());
    }
    if frames.is_empty() {
        if let Some(&i) = offline.first() {
            crate::rows::say_offline_for_file(st, app, i, &tr!(": nothing to delete"));
        } else if let Some(link) = links.first() {
            app.set_status(tr!("{} is a link; nothing is deleted through one", shown(link)).into());
        } else if !archived.is_empty() {
            app.set_status(
                tr!("the rejects here are all on an archive: delete them from the archive's own view")
                    .into(),
            );
        } else {
            app.set_status(tr!("no frame here is in a rejects folder").into());
        }
        return None;
    }
    Some(Over {
        frames,
        allowed: delete::allowed(&dirs),
        links: links.len(),
        archived: archived.len(),
    })
}

/// The sheet over `over`'s frames, or the status line's word for why
/// none of them can go.
fn ask_sheet(st: &mut State, app: &App, which: Which, over: Over) {
    let Over {
        frames,
        allowed,
        links,
        archived,
    } = over;
    // What the index knows of the frames' folders, so the JPEGs beside
    // the raws are told from exports of ours by their rows rather than
    // by a read of each on this thread.
    let marks = delete::marks_of(st.views.index_reader.as_ref(), &frames);
    let companions =
        delete::companions_known(&frames, &st.files, st.views.jpegs_apart, marks.as_ref());
    let plan = delete::plan_with(&frames, companions.clone(), &allowed);
    if plan.frames.is_empty() {
        let why = plan
            .refused
            .first()
            .map(|(_, why)| why.clone())
            .unwrap_or_default();
        app.set_status(tr!("nothing can be deleted: {why}", why = why).into());
        return;
    }
    let planned: Vec<PathBuf> = plan.frames.iter().map(|d| d.frame.clone()).collect();
    let folders = folders_of(&planned);
    let refused_here = folders.iter().any(|f| st.sheets.trash_refused.contains(f));
    let offer = delete::offer(TRASH_SUPPORTED, refused_here);
    let n = planned.len();
    let title = match which {
        Which::Selection if n == 1 => {
            // The frame by its whole path, which says where it is too.
            tr!(
                "Delete {}?",
                super::name_mark(super::path_end(&shown(&planned[0]), 56))
            )
        }
        Which::Selection => tr!("Delete {n} frame?" | "Delete {n} frames?" % n),
        Which::Rejects if folders.len() == 1 => tr!("Delete the rejects folder's {n} frame?"
            | "Delete the rejects folder's {n} frames?" % n),
        Which::Rejects => tr!(
            "Delete {n} frame from {folders} rejects folders?"
                | "Delete {n} frames from {folders} rejects folders?" % n,
            folders = folders.len()
        ),
    };
    let place = match folders.as_slice() {
        [one] => shown(one),
        many if which == Which::Rejects => {
            tr!("{n} rejects folder" | "{n} rejects folders" % many.len())
        }
        many => tr!("{n} folder" | "{n} folders" % many.len()),
    };
    // What goes, in figures; where from, as a path when it is one
    // folder and a figure when it is several.
    let mut facts = vec![super::fact(n, tr!("Frame" | "Frames" % n), false)];
    if plan.companions() > 0 {
        facts.push(super::fact(
            plan.companions(),
            tr!("count" => "Camera JPEG" | "Camera JPEGs" % plan.companions()),
            false,
        ));
    }
    facts.push(super::fact(
        plan.sidecars(),
        tr!("Sidecar" | "Sidecars" % plan.sidecars()),
        plan.sidecars() == 0,
    ));
    if folders.len() > 1 {
        facts.push(super::fact(
            folders.len(),
            if which == Which::Rejects {
                tr!("Rejects folders")
            } else {
                tr!("Folders")
            },
            false,
        ));
    }
    app.set_delete_facts(super::tally(facts));
    app.set_delete_place(
        if folders.len() == 1 && n > 1 {
            place
        } else {
            String::new()
        }
        .into(),
    );
    let mut text = String::new();
    if let Some((_, why)) = plan.refused.first() {
        text.push_str(&tr!(
            "{n} left where it is ({why})."
                | "{n} left where they are ({why})." % plan.refused.len(),
            why = why
        ));
    }
    if links > 0 {
        text.push_str(&tr!(" {n} rejects folder left alone: it is a link."
            | " {n} rejects folders left alone: they are links." % links));
    }
    if archived > 0 {
        text.push_str(&tr!(
            " {n} frame on an archive left alone: delete it from the archive's own view."
                | " {n} frames on an archive left alone: delete them from the archive's own view."
                    % archived
        ));
    }
    app.set_delete_title(title.into());
    app.set_delete_text(text.trim_start().into());
    app.set_delete_confirm("".into());
    st.sheets.version_delete = None;
    app.set_delete_note(offer_note(offer).into());
    app.set_delete_trash(offer.trash);
    app.set_delete_permanent(offer.permanent);
    // Whether they are safe somewhere: a line, filled in when the look
    // at the archives lands.
    crate::panel::archive::delete_line(st, app, &planned);
    st.sheets.delete_asked = Some(Asked {
        which,
        frames: planned,
        allowed,
        offer,
        companions: (delete::stamped(companions), st.views.jpegs_apart),
    });
    app.set_delete_open(true);
}

/// The sheet's answer: 0 no, 1 the trash, 2 permanently. An answer
/// the sheet did not offer is a no. A yes plans the delete again here
/// and hands it to its own thread; [`land`] finishes it.
pub(crate) fn answered(st: &mut State, app: &App, answer: i32) {
    app.set_delete_open(false);
    let Some(asked) = st.sheets.delete_asked.take() else {
        return;
    };
    let how = match answer {
        1 if asked.offer.trash => How::Trash,
        2 if asked.offer.permanent => How::Permanent,
        _ => return,
    };
    if !st.window.deletes_allowed {
        tracing::info!("not deleted: a capture, an export or a timing run never deletes");
        app.set_status(
            tr!("not deleted: a capture, an export, or a timing run never deletes").into(),
        );
        return;
    }
    if st.sheets.deleting.is_some() {
        app.set_status(tr!("a delete is still under way").into());
        return;
    }
    if st.sheets.moving.is_some() {
        app.set_status(tr!("a move is still under way").into());
        return;
    }
    // An edit of the frame on screen still to be written goes to disk
    // first, so it goes with the frame (to the trash, to be restored
    // with it) or stays with it if the delete is refused.
    if st.develop.save_timer.running()
        && st
            .current
            .and_then(|c| st.path_at(c))
            .is_some_and(|f| asked.frames.contains(f))
    {
        st.develop.save_timer.stop();
        let edit = read_edit(app, &st.develop.edit, st.develop.target);
        save_edit(st, edit);
    }
    // A batch of sidecars still out lands first: renamed after the
    // delete, a sidecar would be put back beside a frame that is gone.
    crate::panel::saves::finish(st, None);
    // The sheet's companions, but for a JPEG listed as a frame of its
    // own since or changed since and now ours; all asked again if the
    // JPEGs' setting moved.
    let (companions, apart) = asked.companions;
    let plan = if apart == st.views.jpegs_apart {
        let companions = delete::still_companions(companions, &st.files);
        delete::plan_with(&asked.frames, companions, &asked.allowed)
    } else {
        delete::plan(
            &asked.frames,
            &st.files,
            &asked.allowed,
            st.views.jpegs_apart,
        )
    };
    let n = plan.frames.len();
    st.sheets.deleting = Some(plan.frames.iter().map(|d| d.frame.clone()).collect());
    app.set_status(tr!("deleting {n} frame..." | "deleting {n} frames..." % n).into());
    let job = Job {
        which: asked.which,
        plan,
        how,
        allowed: asked.allowed,
    };
    if !send_off(app, job) {
        st.sheets.deleting = None;
        app.set_status(tr!("the delete could not be started; nothing was deleted").into());
    }
}

/// Run a delete on a thread of its own; what it did is landed on the
/// window's thread when it is done. False when it could not start.
///
/// A fresh thread, not a pool's: on Windows the `trash` crate
/// initializes COM (apartment-threaded) on the first thread that calls
/// it, and must not be called from a thread that initialized COM the
/// other way. winit's main thread is an STA of its own; this thread
/// has no COM set up before the crate's.
#[cfg(not(test))]
fn send_off(app: &App, job: Job) -> bool {
    let app_weak = app.as_weak();
    let spawned = std::thread::Builder::new()
        .name("greycard delete".into())
        .spawn(move || {
            let done = job.run_guarded();
            let _ = slint::invoke_from_event_loop(move || {
                let (Some(app), Some(state), Some(worker)) = (
                    app_weak.upgrade(),
                    crate::STATE.with(|s| s.borrow().clone()),
                    crate::WORKER.with(|w| w.borrow().clone()),
                ) else {
                    return;
                };
                land(&mut state.borrow_mut(), &app, &worker, done);
            });
        });
    match spawned {
        Ok(_) => true,
        Err(e) => {
            tracing::warn!("delete: {e}");
            false
        }
    }
}

/// In a test the job is queued, and the test runs and lands it
/// (`tests::land_all`): there is no event loop to land it on.
#[cfg(test)]
fn send_off(_app: &App, job: Job) -> bool {
    tests::SENT.with(|s| s.borrow_mut().push(job));
    true
}

/// A delete is done: the rows forgotten, the cache's pictures of the
/// frames that went dropped, a refusal of the trash remembered for
/// the folder, the status said, and the frames out of the list.
pub(crate) fn land(st: &mut State, app: &App, worker: &Worker, done: Done) {
    st.sheets.deleting = None;
    let gone = &done.deleted.frames;
    for frame in gone {
        crate::panel::saves::forget_path(st, frame);
    }
    // The camera's JPEGs that went with their raws are forgotten with
    // them: a row left standing would be a frame of every listing of
    // the index until a pass found the file gone.
    if let Some(indexer) = &st.views.index {
        indexer.forget(
            gone.iter()
                .chain(&done.deleted.companions)
                .cloned()
                .collect(),
        );
    }
    {
        let cache = worker.thumb_cache();
        let mut cache = cache.lock().expect("thumbnail cache");
        if let Some(cache) = cache.as_mut() {
            for (frame, key) in &done.keys {
                if let Some((hash, stamp)) = key
                    && gone.contains(frame)
                {
                    cache.remove(hash, *stamp);
                }
            }
        }
    }
    if let Some(r) = &done.deleted.trash_refused
        && let Some(dir) = r.frame.parent()
    {
        let dir = dunce::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        st.sheets.trash_refused.insert(dir);
    }
    for (f, why) in done.refused.iter().chain(&done.deleted.failed) {
        tracing::warn!("{}: not deleted: {why}", f.display());
    }
    let status = match &done.panicked {
        Some(message) => {
            tracing::error!("the delete failed: {message}");
            tr!(
                "the delete failed, and nothing more was deleted ({n} frame went before it did; \
                 see the log)"
                    | "the delete failed, and nothing more was deleted ({n} frames went before it did; \
                       see the log)"
                        % done.deleted.frames.len()
            )
        }
        None => delete::summary(&done.deleted, done.how, &done.refused),
    };
    tracing::info!("delete ({:?}): {status}", done.which);
    let gone: Vec<usize> = st
        .files
        .iter()
        .enumerate()
        .filter(|(_, f)| gone.contains(f))
        .map(|(i, _)| i)
        .collect();
    drop_files(st, app, worker, &gone, status);
}

pub(crate) fn install(app: &App, state: &Rc<Shared>, worker: &Rc<Worker>) {
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_delete_asked(move |which| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let Some(which) = Which::from_name(&which) else {
                return;
            };
            ask_delete(&mut state.borrow_mut(), &app, which);
        });
    }
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_delete_answered(move |answer| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            if st.sheets.version_delete.is_some() {
                crate::panel::versions::answered(&mut st, &app, &worker, answer);
            } else {
                answered(&mut st, &app, answer);
            }
        });
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::library::{Indexer, Told};
    use crate::testing::{press, state_for, window};
    use greycard_edit::{Sidecar, meta};
    use greycard_library::Library;
    use greycard_library::fixture::{A7, R5, R6, write_frame};
    use slint::platform::Key;
    use std::cell::RefCell;
    use std::time::Duration;

    thread_local! {
        pub(super) static SENT: RefCell<Vec<Job>> = const { RefCell::new(Vec::new()) };
    }

    /// Run the deletes sent off and land them, as the thread and the
    /// event loop would; how many there were.
    pub(crate) fn land_all(state: &Rc<Shared>, app: &App, worker: &Rc<Worker>) -> usize {
        let jobs: Vec<Job> = SENT.with(|s| s.borrow_mut().drain(..).collect());
        let n = jobs.len();
        for job in jobs {
            let done = std::thread::spawn(move || job.run_guarded())
                .join()
                .unwrap();
            land(&mut state.borrow_mut(), app, worker, done);
        }
        n
    }

    fn scratch(what: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "greycard-ui-delete-{what}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Five frames: b and d with a `.gcd`, b with an XMP as well, and
    /// a note beside them that is no frame's.
    fn shoot(dir: &Path) -> Vec<PathBuf> {
        let files: Vec<PathBuf> = ["a.tif", "b.tif", "c.tif", "d.tif", "e.tif"]
            .iter()
            .map(|n| dir.join(n))
            .collect();
        for (i, (f, camera)) in files.iter().zip([&R6, &R5, &A7, &R6, &R5]).enumerate() {
            write_frame(f, camera, i as u16 + 1);
        }
        let mut s = Sidecar::default();
        s.meta.rating = 3;
        s.save(&files[1]).unwrap();
        s.save(&files[3]).unwrap();
        greycard_edit_io::xmp::save(&files[1], &s.meta, None).unwrap();
        std::fs::write(dir.join("notes.txt"), b"mine").unwrap();
        files
    }

    /// The files at the top of `dir`, sorted.
    fn names(dir: &Path) -> Vec<String> {
        let mut out: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_type().unwrap().is_file())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        out.sort();
        out
    }

    /// `files` open on `app` in a session someone is at, the first
    /// frame on screen.
    fn opened(app: &App, files: Vec<PathBuf>) -> (Rc<Shared>, Rc<Worker>) {
        let (state, worker) = state_for(app, files);
        {
            let mut st = state.borrow_mut();
            st.window.deletes_allowed = true;
            st.current = Some(0);
            crate::panel::browser::rebuild_browser(&mut st, app);
        }
        (state, worker)
    }

    /// The trash refused this folder earlier, so the sheet offers the
    /// permanent delete: the one path a test may take.
    fn refused(state: &Rc<Shared>, dir: &Path) {
        state
            .borrow_mut()
            .sheets
            .trash_refused
            .insert(dunce::canonicalize(dir).unwrap());
    }

    #[test]
    fn deleting_the_selection_takes_its_frames_sidecars_and_rows_and_leaves_the_neighbors() {
        let dir = scratch("selection");
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let files = shoot(&shoot_dir);
        // The index, on a library of the test's own.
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
        wait(&|t| matches!(t, Told::Opened(_)));
        indexer.folders(vec![shoot_dir.clone()], 1);
        wait(&|t| matches!(t, Told::Indexed { .. }));

        let app = window(files.len());
        let (state, worker) = opened(&app, files.clone());
        refused(&state, &shoot_dir);
        {
            let mut st = state.borrow_mut();
            st.views.index = Some(indexer);
            st.current = Some(1);
            st.views.picked = vec![1, 3];
        }
        app.invoke_delete_asked("selection".into());
        assert!(app.get_delete_open());
        assert!(app.get_delete_trash() && app.get_delete_permanent());
        assert_eq!(app.get_delete_title(), "Delete 2 frames?");
        assert_eq!(
            crate::panel::told(&app.get_delete_facts()),
            "2 Frames, 3 Sidecars"
        );
        assert!(app.get_delete_place().ends_with("shoot"));
        assert!(app.get_delete_note().contains("cannot be undone"));

        app.invoke_delete_answered(2);
        land_all(&state, &app, &worker);
        assert!(!app.get_delete_open());
        assert_eq!(names(&shoot_dir), ["a.tif", "c.tif", "e.tif", "notes.txt"]);
        let status = app.get_status();
        assert!(
            status.starts_with("deleted permanently: 2 frames and 3 sidecars"),
            "{status}"
        );
        {
            let st = state.borrow();
            assert_eq!(
                st.files,
                [files[0].clone(), files[2].clone(), files[4].clone()]
            );
            assert_eq!(st.sidecars.len(), 3);
            assert_eq!(st.views.shown, [0, 1, 2]);
            assert!(st.views.picked.is_empty());
        }
        // The rows went with the files, and the neighbors' stayed.
        match wait(&|t| matches!(t, Told::Forgotten(..))) {
            Told::Forgotten(n, folders) => {
                assert_eq!(n, 2);
                assert_eq!(folders, std::slice::from_ref(&shoot_dir));
            }
            other => panic!("{other:?}"),
        }
        let reader = Library::open_read_only(&db).unwrap();
        assert!(reader.by_path(&files[1]).unwrap().is_none());
        assert!(reader.by_path(&files[3]).unwrap().is_none());
        for kept in [0, 2, 4] {
            assert!(reader.by_path(&files[kept]).unwrap().is_some());
        }
        let indexer = state.borrow_mut().views.index.take().unwrap();
        indexer.stop(Duration::from_secs(20));
        drop(reader);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A raw deleted takes the camera's JPEG beside it, both said on the
    /// sheet and in the status, and both rows are forgotten: the JPEG's
    /// left standing would be a frame of every listing of the index
    /// until a pass found it gone.
    #[test]
    fn deleting_a_raw_forgets_its_jpegs_row_with_its_own() {
        let dir = dunce::canonicalize(scratch("pair")).unwrap();
        let shoot_dir = dir.join("shoot");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let (raw, jpeg, other) = (
            shoot_dir.join("P.dng"),
            shoot_dir.join("P.JPG"),
            shoot_dir.join("q.tif"),
        );
        greycard_library::fixture::write_mosaic_dng(&raw, "RGGB");
        image::RgbImage::from_pixel(4, 3, image::Rgb([90, 120, 150]))
            .save(&jpeg)
            .unwrap();
        write_frame(&other, &R5, 1);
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
        wait(&|t| matches!(t, Told::Opened(_)));
        indexer.folders(vec![shoot_dir.clone()], 1);
        wait(&|t| matches!(t, Told::Indexed { .. }));

        let files = vec![raw.clone(), other.clone()];
        let app = window(files.len());
        let (state, worker) = opened(&app, files);
        refused(&state, &shoot_dir);
        state.borrow_mut().views.index = Some(indexer);
        app.invoke_delete_asked("selection".into());
        assert_eq!(
            crate::panel::told(&app.get_delete_facts()),
            "1 Frame, 1 Camera JPEG, 0 Sidecars"
        );
        app.invoke_delete_answered(2);
        land_all(&state, &app, &worker);
        assert_eq!(names(&shoot_dir), ["q.tif"]);
        let status = app.get_status();
        assert!(
            status.starts_with("deleted permanently: 1 frame, 1 camera JPEG and 0 sidecars"),
            "{status}"
        );
        match wait(&|t| matches!(t, Told::Forgotten(..))) {
            Told::Forgotten(n, _) => assert_eq!(n, 2),
            other => panic!("{other:?}"),
        }
        let reader = Library::open_read_only(&db).unwrap();
        assert_eq!(
            reader
                .paths_under(std::slice::from_ref(&shoot_dir))
                .unwrap(),
            std::slice::from_ref(&other)
        );
        let indexer = state.borrow_mut().views.index.take().unwrap();
        indexer.stop(Duration::from_secs(20));
        drop(reader);
        crate::testing::remove_dir_retry(&dir);
    }

    /// Where the platform has a trash the sheet offers it alone, and an
    /// answer it did not offer deletes nothing. The trash itself is
    /// never taken here: a test does not put files in the user's.
    #[test]
    fn the_sheet_offers_the_trash_and_an_answer_it_did_not_offer_deletes_nothing() {
        let dir = scratch("offer");
        let files = shoot(&dir);
        let app = window(files.len());
        let (state, worker) = opened(&app, files.clone());
        // No rejects folder: said, and no sheet.
        app.invoke_delete_asked("rejects".into());
        assert!(!app.get_delete_open());
        assert!(app.get_status().contains("there is no rejects folder"));
        app.invoke_delete_asked("selection".into());
        assert!(app.get_delete_open());
        // The one frame by its path, which says where it is too.
        let title = crate::panel::unmarked(app.get_delete_title());
        assert!(
            title.starts_with("Delete ") && title.ends_with("a.tif?"),
            "{title}"
        );
        assert_eq!(
            crate::panel::told(&app.get_delete_facts()),
            "1 Frame, 0 Sidecars"
        );
        assert_eq!(app.get_delete_place(), "");
        assert_eq!(app.get_delete_trash(), TRASH_SUPPORTED);
        assert!(!app.get_delete_permanent());
        assert!(app.get_delete_note().contains("trash"));
        app.invoke_delete_answered(2);
        land_all(&state, &app, &worker);
        assert!(!app.get_delete_open());
        assert!(state.borrow().sheets.delete_asked.is_none());
        // Cancelled: nothing either.
        app.invoke_delete_asked("selection".into());
        app.invoke_delete_answered(0);
        for f in &files {
            assert!(f.exists(), "{}", f.display());
        }
        assert_eq!(state.borrow().files.len(), files.len());
        crate::testing::remove_dir_retry(&dir);
    }

    /// Delete... in the frame menu, over the picture in the loupe: the
    /// menu's last entry, and the sheet the Delete key opens, over the
    /// same frames; not in the export queue's view, whose Remove from
    /// queue... is what the key does there.
    #[test]
    fn the_frame_menus_delete_opens_the_sheet_the_key_opens() {
        use slint::platform::{PointerEventButton, WindowEvent};
        let dir = scratch("menu");
        let files = shoot(&dir);
        let app = window(files.len());
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 950.0));
        let (_state, _worker) = opened(&app, files.clone());
        app.invoke_select(1);
        // The middle of the picture, clear of the panels and the strip.
        let right_click = || {
            let position = slint::LogicalPosition::new(700.0, 400.0);
            for event in [
                WindowEvent::PointerMoved { position },
                WindowEvent::PointerPressed {
                    position,
                    button: PointerEventButton::Right,
                },
                WindowEvent::PointerReleased {
                    position,
                    button: PointerEventButton::Right,
                },
            ] {
                app.window().dispatch_event(event);
            }
        };
        right_click();
        assert!(app.get_menu_up());
        let title = crate::i18n::text("Delete...");
        let entries = crate::testing::menu_entries(&app);
        let last = entries.last().expect("the menu's entries");
        assert_eq!(last.accessible_label().as_deref(), Some(title.as_str()));
        last.mock_single_click(PointerEventButton::Left);
        assert!(app.get_delete_open());
        assert!(
            crate::panel::unmarked(app.get_delete_title()).ends_with("b.tif?"),
            "{}",
            app.get_delete_title()
        );
        app.invoke_delete_answered(0);
        // The same, by the key.
        press(&app, Key::Delete);
        assert!(app.get_delete_open());
        assert!(
            crate::panel::unmarked(app.get_delete_title()).ends_with("b.tif?"),
            "{}",
            app.get_delete_title()
        );
        app.invoke_delete_answered(0);
        assert!(files.iter().all(|f| f.exists()));

        // In the queue's view: not offered.
        app.set_frozen(true);
        right_click();
        assert!(app.get_menu_up());
        assert_eq!(crate::testing::count_menu_entries(&app, "Delete..."), 0);
        press(&app, Key::Escape);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A capture, an export or a timing run never deletes, even
    /// answered.
    #[test]
    fn a_run_nobody_is_at_never_deletes() {
        let dir = scratch("batch");
        let files = shoot(&dir);
        let app = window(files.len());
        let (state, worker) = opened(&app, files.clone());
        refused(&state, &dir);
        state.borrow_mut().window.deletes_allowed = false;
        app.invoke_delete_asked("selection".into());
        assert!(app.get_delete_permanent());
        app.invoke_delete_answered(2);
        land_all(&state, &app, &worker);
        assert!(files.iter().all(|f| f.exists()));
        assert!(app.get_status().contains("never deletes"));
        assert_eq!(state.borrow().files.len(), files.len());
        crate::testing::remove_dir_retry(&dir);
    }

    /// A folder swapped for a link to another between the sheet and
    /// the confirm: refused at the confirm, said, and nothing touched
    /// on either side of the link.
    #[cfg(unix)]
    #[test]
    fn a_folder_swapped_for_a_link_after_the_sheet_is_refused_at_the_confirm() {
        let dir = scratch("swapped");
        let shoot_dir = dir.join("shoot");
        let elsewhere = dir.join("elsewhere");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        let files = shoot(&shoot_dir);
        let app = window(files.len());
        let (state, worker) = opened(&app, files.clone());
        refused(&state, &shoot_dir);
        app.invoke_delete_asked("selection".into());
        assert!(app.get_delete_open());
        std::fs::write(elsewhere.join("a.tif"), b"not this one").unwrap();
        greycard_core::testing::rename_retry(&shoot_dir, dir.join("moved"));
        std::os::unix::fs::symlink(&elsewhere, &shoot_dir).unwrap();
        app.invoke_delete_answered(2);
        land_all(&state, &app, &worker);
        assert!(elsewhere.join("a.tif").exists());
        assert!(dir.join("moved").join("a.tif").exists());
        assert_eq!(
            app.get_status(),
            "nothing was deleted; 1 frame not deleted (a.tif: a.tif is not in the folder open)"
        );
        assert_eq!(state.borrow().files.len(), files.len());
        crate::testing::remove_dir_retry(&dir);
    }

    /// One delete at a time, and none on the window's thread: while one
    /// is out, the sheet does not open for another.
    #[test]
    fn a_second_delete_waits_for_the_first() {
        let dir = scratch("second");
        let files = shoot(&dir);
        let app = window(files.len());
        let (state, worker) = opened(&app, files.clone());
        refused(&state, &dir);
        app.invoke_delete_asked("selection".into());
        app.invoke_delete_answered(2);
        assert!(state.borrow().sheets.deleting.is_some());
        assert_eq!(app.get_status(), "deleting 1 frame...");
        assert!(
            files[0].exists(),
            "nothing is deleted on the window's thread"
        );
        app.invoke_delete_asked("selection".into());
        assert!(!app.get_delete_open());
        assert_eq!(app.get_status(), "a delete is still under way");
        assert_eq!(land_all(&state, &app, &worker), 1);
        assert!(state.borrow().sheets.deleting.is_none() && !files[0].exists());
        crate::testing::remove_dir_retry(&dir);
    }

    /// A thread that panics still lands: the window takes deletes
    /// again, and says the delete failed. Here the panic is the test
    /// build's trash, which the sheet's default reaches.
    #[test]
    fn a_delete_whose_thread_panics_still_lands_and_says_so() {
        let dir = scratch("panic");
        let files = shoot(&dir);
        let app = window(files.len());
        let (state, worker) = opened(&app, files.clone());
        app.invoke_delete_asked("selection".into());
        assert!(app.get_delete_trash());
        app.invoke_delete_answered(1);
        assert!(state.borrow().sheets.deleting.is_some());
        assert_eq!(land_all(&state, &app, &worker), 1);
        assert!(state.borrow().sheets.deleting.is_none());
        assert_eq!(
            app.get_status(),
            "the delete failed, and nothing more was deleted (0 frames went before it \
             did; see the log)"
        );
        assert!(files.iter().all(|f| f.exists()));
        assert_eq!(state.borrow().files.len(), files.len());
        // And the next delete is taken.
        app.invoke_delete_asked("selection".into());
        assert!(app.get_delete_open());
        crate::testing::remove_dir_retry(&dir);
    }

    /// While a delete is out, the frames it has planned keep their
    /// sidecars as they are on disk: a rating pressed on one is not
    /// written beside a frame being trashed. Other frames write as
    /// ever, and Move rejects waits.
    #[test]
    fn a_frame_being_deleted_is_not_written_and_move_rejects_waits() {
        let dir = scratch("held");
        let files = shoot(&dir);
        let app = window(files.len());
        let (state, worker) = opened(&app, files.clone());
        refused(&state, &dir);
        {
            let mut st = state.borrow_mut();
            st.window.write_sidecars = true;
            st.views.picked = vec![0, 2];
        }
        app.invoke_delete_asked("selection".into());
        app.invoke_delete_answered(2);
        {
            let mut st = state.borrow_mut();
            assert!(held(&st, 0) && held(&st, 2) && !held(&st, 1));
            st.sidecars[0].meta.rating = 5;
            crate::sidecars::write_sidecar(&mut st, 0);
            st.sidecars[4].meta.rating = 5;
            crate::sidecars::write_sidecar(&mut st, 4);
        }
        assert!(!Sidecar::path_for(&files[0]).exists());
        assert!(Sidecar::path_for(&files[4]).exists());
        app.invoke_rejects_asked();
        assert_eq!(app.get_status(), "a delete is still under way");
        assert!(!app.get_rejects_open());
        land_all(&state, &app, &worker);
        assert!(!files[0].exists() && !Sidecar::path_for(&files[0]).exists());
        crate::testing::remove_dir_retry(&dir);
    }

    /// A frame deleted by another hand between the sheet and the
    /// confirm: counted gone, out of the list, and no panic.
    #[test]
    fn a_frame_gone_before_the_confirm_leaves_the_list_without_a_panic() {
        let dir = scratch("vanished");
        let files = shoot(&dir);
        let app = window(files.len());
        let (state, worker) = opened(&app, files.clone());
        refused(&state, &dir);
        state.borrow_mut().views.picked = vec![0, 2];
        app.invoke_delete_asked("selection".into());
        std::fs::remove_file(&files[2]).unwrap();
        app.invoke_delete_answered(2);
        land_all(&state, &app, &worker);
        let status = app.get_status();
        assert!(
            status.starts_with("deleted permanently: 2 frames and 0 sidecars (1 gone already)"),
            "{status}"
        );
        assert_eq!(
            state.borrow().files,
            [files[1].clone(), files[3].clone(), files[4].clone()]
        );
        assert_eq!(
            names(&dir),
            [
                "b.tif",
                "b.tif.gcd",
                "b.xmp",
                "d.tif",
                "d.tif.gcd",
                "e.tif",
                "notes.txt"
            ]
        );
        crate::testing::remove_dir_retry(&dir);
    }

    /// The rejects folder's frames go with their sidecars, the folder
    /// with them once it is empty, and the open folder is untouched.
    #[test]
    fn the_rejects_folder_is_emptied_and_taken_away() {
        let dir = scratch("rejects");
        let files = shoot(&dir);
        let rejects = cull::rejects_dir(&dir);
        std::fs::create_dir_all(&rejects).unwrap();
        let (x, y) = (rejects.join("x.tif"), rejects.join("y.tif"));
        write_frame(&x, &R6, 9);
        write_frame(&y, &A7, 10);
        let mut s = Sidecar::default();
        s.meta.flag = meta::Flag::Reject;
        s.save_unchecked(&x, greycard_edit::Placement::Folder)
            .unwrap();
        s.save(&y).unwrap();
        let app = window(files.len());
        let (state, worker) = opened(&app, files.clone());
        refused(&state, &rejects);
        app.invoke_delete_asked("rejects".into());
        assert_eq!(
            app.get_delete_title(),
            "Delete the rejects folder's 2 frames?"
        );
        assert_eq!(
            crate::panel::told(&app.get_delete_facts()),
            "2 Frames, 2 Sidecars"
        );
        let place = app.get_delete_place().to_string();
        assert_eq!(Path::new(&place).file_name(), rejects.file_name());
        app.invoke_delete_answered(2);
        land_all(&state, &app, &worker);
        assert!(!rejects.exists());
        assert!(files.iter().all(|f| f.exists()));
        assert_eq!(state.borrow().files, files);
        assert!(
            app.get_status()
                .starts_with("deleted permanently: 2 frames and 2 sidecars")
        );
        crate::testing::remove_dir_retry(&dir);
    }

    /// A view over many folders deletes every rejects folder it lists
    /// frames in, the sheet counting them; a rejects folder that is a
    /// link is left alone and said, and the frames out of the rejects
    /// folders are untouched. With no frame in a rejects folder it says
    /// so.
    #[test]
    fn a_view_over_many_folders_deletes_each_rejects_folder_it_lists() {
        let dir = scratch("many");
        let (one, two) = (dir.join("one"), dir.join("two"));
        std::fs::create_dir_all(&one).unwrap();
        let mut listed = shoot(&one);
        std::fs::create_dir_all(&two).unwrap();
        let kept = two.join("k.tif");
        write_frame(&kept, &R5, 20);
        listed.push(kept.clone());
        let mut rejected = Vec::new();
        for (shoot, names) in [(&one, &["x.tif", "y.tif"][..]), (&two, &["z.tif"][..])] {
            let rejects = cull::rejects_dir(shoot);
            std::fs::create_dir_all(&rejects).unwrap();
            for (i, n) in names.iter().enumerate() {
                let f = rejects.join(n);
                write_frame(&f, &A7, 30 + i as u16);
                Sidecar::default().save(&f).unwrap();
                rejected.push(f);
            }
        }
        listed.extend(rejected.iter().cloned());
        // A third folder whose rejects folder is a link to elsewhere.
        #[cfg(unix)]
        let target = {
            let target = dir.join("elsewhere");
            std::fs::create_dir_all(&target).unwrap();
            write_frame(&target.join("w.tif"), &R6, 40);
            let three = dir.join("three");
            std::fs::create_dir_all(&three).unwrap();
            std::os::unix::fs::symlink(&target, cull::rejects_dir(&three)).unwrap();
            listed.push(cull::rejects_dir(&three).join("w.tif"));
            target
        };
        let app = window(listed.len());
        let (state, worker) = opened(&app, listed.clone());
        state.borrow_mut().views.view = View::Roots(None);
        refused(&state, &cull::rejects_dir(&one));
        refused(&state, &cull::rejects_dir(&two));
        app.invoke_delete_asked("rejects".into());
        assert_eq!(
            app.get_delete_title(),
            "Delete 3 frames from 2 rejects folders?",
            "{}",
            app.get_status()
        );
        let text = app.get_delete_text().to_string();
        assert_eq!(
            crate::panel::told(&app.get_delete_facts()),
            "3 Frames, 3 Sidecars, 2 Rejects folders"
        );
        #[cfg(unix)]
        assert_eq!(text, "1 rejects folder left alone: it is a link.");
        #[cfg(not(unix))]
        assert_eq!(text, "");
        app.invoke_delete_answered(2);
        land_all(&state, &app, &worker);
        assert!(!cull::rejects_dir(&one).exists());
        assert!(!cull::rejects_dir(&two).exists());
        #[cfg(unix)]
        assert!(target.join("w.tif").exists(), "nothing through the link");
        assert!(listed[..6].iter().all(|f| f.exists()));
        assert!(
            app.get_status()
                .starts_with("deleted permanently: 3 frames and 3 sidecars"),
            "{}",
            app.get_status()
        );
        assert!(rejected.iter().all(|f| !state.borrow().files.contains(f)));

        // Nothing left in a rejects folder but the link's.
        #[cfg(unix)]
        {
            app.invoke_delete_asked("rejects".into());
            assert!(!app.get_delete_open());
            assert!(
                app.get_status()
                    .ends_with("is a link; nothing is deleted through one"),
                "{}",
                app.get_status()
            );
        }
        drop(state);
        drop(worker);
        crate::testing::remove_dir_retry(&dir);
    }

    /// Over every root, a reject on an archive is left out and said:
    /// it may be the archive's copy of a reject here, and one delete
    /// would take both. The archive's own view takes it; with nothing
    /// but the archive's left, the status line says where to go.
    #[test]
    fn over_every_root_an_archives_rejects_are_left_to_its_own_view() {
        // Canonical, as the roots hold theirs: the archive is found by
        // the frames' paths starting with it, and Windows' temporary
        // folder is not spelled canonically.
        let dir = dunce::canonicalize(scratch("archived")).unwrap();
        let (local, nas) = (dir.join("local"), dir.join("nas"));
        let (here, there) = (
            cull::rejects_dir(&local.join("shoot")).join("x.tif"),
            cull::rejects_dir(&nas.join("shoot")).join("x.tif"),
        );
        for f in [&here, &there] {
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            write_frame(f, &R5, 3);
        }
        let ask = |files: Vec<PathBuf>, view: View| {
            let app = window(files.len());
            let (state, worker) = opened(&app, files);
            {
                let mut st = state.borrow_mut();
                st.views.library.roots.add(&local).unwrap();
                st.views.library.roots.add(&nas).unwrap();
                st.views.library.roots.set_archive(&nas, true);
                st.views.view = view;
            }
            app.invoke_delete_asked("rejects".into());
            (app, state, worker)
        };
        let (app, ..) = ask(vec![here.clone(), there.clone()], View::Roots(None));
        assert_eq!(
            app.get_delete_title(),
            "Delete the rejects folder's 1 frame?"
        );
        let text = app.get_delete_text().to_string();
        assert!(
            text.ends_with(
                "1 frame on an archive left alone: delete it from the archive's own view."
            ),
            "{text}"
        );
        let (app, state, _) = ask(vec![there.clone()], View::Roots(None));
        assert!(!app.get_delete_open());
        assert_eq!(
            app.get_status(),
            "the rejects here are all on an archive: delete them from the archive's own view"
        );
        drop(state);
        let (app, ..) = ask(vec![there.clone()], View::Roots(Some(nas.clone())));
        assert_eq!(
            app.get_delete_title(),
            "Delete the rejects folder's 1 frame?"
        );
        assert!(
            !app.get_delete_text().contains("left alone"),
            "{}",
            app.get_delete_text()
        );
        crate::testing::remove_dir_retry(&dir);
    }

    /// A folder of a root's tree shown alone takes the rejects folder
    /// beside it, as the folder's own view does, though the list holds
    /// only the folder's own frames.
    #[test]
    fn a_folder_of_the_tree_shown_alone_takes_its_rejects_folder() {
        let dir = scratch("branch");
        let shoot_dir = dir.join("day");
        std::fs::create_dir_all(&shoot_dir).unwrap();
        let files = shoot(&shoot_dir);
        let rejects = cull::rejects_dir(&shoot_dir);
        std::fs::create_dir_all(&rejects).unwrap();
        write_frame(&rejects.join("x.tif"), &A7, 9);
        let app = window(files.len());
        let (state, worker) = opened(&app, files.clone());
        state.borrow_mut().views.view = View::Branch {
            root: dir.clone(),
            folder: shoot_dir.clone(),
            deep: false,
        };
        refused(&state, &rejects);
        app.invoke_delete_asked("rejects".into());
        assert_eq!(
            app.get_delete_title(),
            "Delete the rejects folder's 1 frame?"
        );
        app.invoke_delete_answered(2);
        land_all(&state, &app, &worker);
        assert!(!rejects.exists());
        assert!(files.iter().all(|f| f.exists()));
        drop(state);
        drop(worker);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A view over many folders with no frame in a rejects folder
    /// says so, and opens no sheet.
    #[test]
    fn a_view_over_many_folders_with_no_rejects_says_so() {
        let dir = scratch("none");
        let files = shoot(&dir);
        let app = window(files.len());
        let (state, _worker) = opened(&app, files);
        state.borrow_mut().views.view = View::Roots(None);
        app.invoke_delete_asked("rejects".into());
        assert!(!app.get_delete_open());
        assert_eq!(app.get_status(), "no frame here is in a rejects folder");
        drop(state);
        crate::testing::remove_dir_retry(&dir);
    }

    /// Delete opens the sheet over the selection in the loupe, the
    /// grid and culling; Backspace does only on a Mac. The
    /// sheet takes the keys: Escape is its no, Enter its trash, and
    /// Enter is never the permanent delete.
    #[test]
    fn delete_opens_the_sheet_and_enter_is_only_ever_the_trash() {
        let app = window(11);
        let asked = Rc::new(RefCell::new(Vec::<String>::new()));
        let seen = asked.clone();
        app.on_delete_asked(move |w| seen.borrow_mut().push(w.to_string()));
        let answers = Rc::new(RefCell::new(Vec::new()));
        let seen = answers.clone();
        app.on_delete_answered(move |a| seen.borrow_mut().push(a));
        // The loupe, the grid, and culling.
        press(&app, Key::Delete);
        app.set_grid_open(true);
        press(&app, Key::Delete);
        app.set_grid_open(false);
        app.set_culling(true);
        press(&app, Key::Delete);
        assert_eq!(*asked.borrow(), ["selection", "selection", "selection"]);
        // Backspace is the Mac's delete key, and nobody's elsewhere.
        press(&app, Key::Backspace);
        let mac = cfg!(target_os = "macos");
        assert_eq!(asked.borrow().len(), if mac { 4 } else { 3 });
        let before = asked.borrow().len();
        // The sheet up: Delete again does nothing, Enter is the trash.
        app.set_delete_trash(true);
        app.set_delete_permanent(true);
        app.set_delete_open(true);
        press(&app, Key::Delete);
        assert_eq!(asked.borrow().len(), before);
        press(&app, Key::Return);
        assert_eq!(*answers.borrow(), [1]);
        // With no trash to offer, Enter is nothing at all.
        app.set_delete_trash(false);
        press(&app, Key::Return);
        assert_eq!(*answers.borrow(), [1]);
        press(&app, Key::Escape);
        assert_eq!(*answers.borrow(), [1, 0]);
    }

    /// No test can reach the real trash: the test build's is a panic.
    #[test]
    #[should_panic(expected = "a test reached the system trash")]
    fn a_test_build_has_no_way_to_the_system_trash() {
        let _ = system_trash(&[PathBuf::from("/nowhere/at/all")]);
    }

    /// The next word the indexer says that `want` takes.
    fn heard(rx: &std::sync::mpsc::Receiver<Told>, want: impl Fn(&Told) -> bool) -> Told {
        loop {
            let told = rx
                .recv_timeout(Duration::from_secs(20))
                .expect("the indexer answers");
            if want(&told) {
                return told;
            }
        }
    }

    /// An open folder with a rejects folder beside it holding two
    /// frames, both indexed, the window over the open folder with the
    /// indexer in it. The rejects folder is canonical.
    fn indexed_rejects(
        what: &str,
    ) -> (
        PathBuf,
        PathBuf,
        PathBuf,
        Rc<Shared>,
        Rc<Worker>,
        App,
        std::sync::mpsc::Receiver<Told>,
    ) {
        let dir = scratch(what);
        let files = shoot(&dir);
        let rejects = cull::rejects_dir(&dir);
        std::fs::create_dir_all(&rejects).unwrap();
        write_frame(&rejects.join("x.tif"), &R6, 9);
        write_frame(&rejects.join("y.tif"), &A7, 10);
        let rejects = dunce::canonicalize(&rejects).unwrap();
        let db = dir.join("data").join("library.sqlite");
        let (tx, rx) = std::sync::mpsc::channel();
        let indexer = Indexer::start(db.clone(), move |told| {
            let _ = tx.send(told);
        })
        .expect("the indexer starts");
        heard(&rx, |t| matches!(t, Told::Opened(_)));
        indexer.folders(vec![dir.clone(), rejects.clone()], 1);
        heard(&rx, |t| matches!(t, Told::Indexed { .. }));
        let app = window(files.len());
        let (state, worker) = opened(&app, files);
        state.borrow_mut().views.index = Some(indexer);
        (dir, rejects, db, state, worker, app, rx)
    }

    /// Whether the index's counts for the root list `folder`, asked by
    /// its canonical name as the index keys it; a folder that is gone
    /// is asked by the name given.
    fn counted(db: &Path, root: &Path, folder: &Path) -> bool {
        let root = dunce::canonicalize(root).unwrap();
        let folder = dunce::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
        Library::open_read_only(db)
            .unwrap()
            .folder_counts_under_canonical(&root)
            .unwrap()
            .iter()
            .any(|(f, _)| *f == folder)
    }

    /// The indexer put down, so the scratch folder can go.
    fn put_down(state: &Rc<Shared>, worker: Rc<Worker>, dir: &Path) {
        let indexer = state.borrow_mut().views.index.take().unwrap();
        indexer.stop(Duration::from_secs(20));
        drop(worker);
        crate::testing::remove_dir_retry(dir);
    }

    /// Issue 430: a rejects folder whose frames went from the disk but
    /// not the index is an empty folder with rows, which the index takes
    /// for a drive that is away and leaves. Delete rejects folder takes
    /// the empty folder away and its rows out of the counts.
    #[test]
    fn an_emptied_rejects_folder_is_taken_away_with_its_rows() {
        let (dir, rejects, db, state, worker, app, rx) = indexed_rejects("emptied");
        assert!(counted(&db, &dir, &rejects));
        for name in ["x.tif", "y.tif"] {
            std::fs::remove_file(rejects.join(name)).unwrap();
        }
        assert!(rejects.is_dir());
        app.invoke_delete_asked("rejects".into());
        assert!(!rejects.exists(), "{}", app.get_status());
        heard(
            &rx,
            |t| matches!(t, Told::Background { path, .. } if *path == rejects),
        );
        assert!(!counted(&db, &dir, &rejects));
        assert!(counted(&db, &dir, &dir), "the open folder keeps its rows");
        put_down(&state, worker, &dir);
    }

    /// The rejects folder already gone from the disk: its rows are
    /// cleared the same way, and there is no error.
    #[test]
    fn a_rejects_folder_gone_from_the_disk_loses_its_rows() {
        let (dir, rejects, db, state, worker, app, rx) = indexed_rejects("gone");
        assert!(counted(&db, &dir, &rejects));
        crate::testing::remove_dir_retry(&rejects);
        app.invoke_delete_asked("rejects".into());
        assert!(
            app.get_status()
                .starts_with("there is no rejects folder at")
        );
        heard(
            &rx,
            |t| matches!(t, Told::Background { path, .. } if *path == rejects),
        );
        assert!(!counted(&db, &dir, &rejects));
        assert!(counted(&db, &dir, &dir));
        put_down(&state, worker, &dir);
    }

    /// A rejects folder with something in it that is no frame is left as
    /// it was: the folder stays, its rows stay, and it is said empty of
    /// frames.
    #[test]
    fn a_rejects_folder_that_still_holds_a_file_is_left_alone() {
        let (dir, rejects, db, state, worker, app, _rx) = indexed_rejects("holding");
        for name in ["x.tif", "y.tif"] {
            std::fs::remove_file(rejects.join(name)).unwrap();
        }
        std::fs::write(rejects.join("notes.txt"), b"mine").unwrap();
        app.invoke_delete_asked("rejects".into());
        assert!(rejects.join("notes.txt").exists());
        assert!(app.get_status().ends_with("has no frames in it"));
        assert!(counted(&db, &dir, &rejects));
        put_down(&state, worker, &dir);
    }
}
