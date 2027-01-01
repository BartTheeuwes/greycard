//! A read landed on the window's thread.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

use super::align::{Was, align};
use super::{
    Bringing, Brought, Found, Purpose, View, empty_view, let_go, loading_done, merge, read_order,
    refresh_view, show,
};
use crate::panel::browser::{open_loaded, rebuild_browser};
use crate::worker::Worker;
use crate::{App, Shared, rows, tr};

/// A read done, on the window's thread: what it saw of the roots and
/// the folders kept, and the list opened or merged. Nothing here asks
/// the disk.
pub(super) fn land(state: &Rc<Shared>, app: &App, worker: &Rc<Worker>, found: Found) {
    let Found {
        purpose,
        generation,
        token,
        epoch,
        files,
        said,
        fresh,
        held,
        under,
        from_disk,
        rows,
        cameras,
        select,
        offline,
        readable,
        unreadable,
        canonical,
        on_screen,
        seconds,
        collection,
        frames,
        queue,
        companions,
        order,
    } = found;
    {
        let st = state.borrow();
        // A read given up on brings nothing: another is out for it.
        let given_up = match purpose {
            Purpose::Merge => token != st.views.library.merge_token,
            Purpose::Open { .. } => st.views.view_generation != generation,
        };
        if given_up {
            tracing::debug!("library: a read given up on, or overtaken, came in; dropped");
            return;
        }
    }
    // The frames a collection's read shows, for the cells: each file's
    // versions that are in it, in its order. None for any other list,
    // whose cells are each file's own and all its versions.
    {
        let mut st = state.borrow_mut();
        if st.views.view_generation == generation && files.is_some() {
            st.views.collection_frames = frames;
            st.views.queue_listed = queue;
        }
    }
    // The camera's JPEGs beside the list's raws, as the same read found
    // them: a JPEG come or gone beside a raw changes no frame, and the
    // tiles are made again for its mark all the same.
    let paired = {
        let mut st = state.borrow_mut();
        if st.views.view_generation == generation && files.is_some() {
            let changed = st.views.companions != companions;
            let count = companions.len();
            let_go(
                std::mem::replace(&mut st.views.companions, companions),
                count,
            );
            changed
        } else {
            false
        }
    };
    // A collection's references found moved or rewritten: its file
    // takes their new hashes and hints, whatever the list does next.
    let mut missing = 0;
    if let Some((id, lost, gone, changes)) = collection {
        missing = lost;
        let mut st = state.borrow_mut();
        // What it found missing is kept for the menu's Forget missing
        // only from a read of the view the window holds now: an older
        // one landing after a forget would bring the old count back.
        if st.views.view_generation == generation {
            // Those under a network mount are kept by a forget, so not
            // offered.
            let far = &st.views.library.remote;
            let gone = gone
                .iter()
                .filter(|h| !far.iter().any(|(m, _)| Path::new(h).starts_with(m)))
                .count();
            st.views.collections.missing = Some((id.clone(), lost, gone));
        }
        // Into the collection the read was of, by its id: a merge read
        // of one that lands after another was opened is still its own.
        if st.views.collections.apply(&id, &changes) {
            crate::panel::collections::members_changed(&mut st, app);
        }
    }
    // What the read saw is kept only from a read of the list the window
    // holds now; a merge read overtaken by a view opened since still
    // clears `merging` below.
    let mut dimmed = false;
    if state.borrow().views.view_generation == generation {
        let mut st = state.borrow_mut();
        st.views.library.canonical.extend(canonical);
        for dir in &readable {
            st.views.library.unreadable.remove(dir);
        }
        st.views.library.unreadable.extend(unreadable);
        // What the read saw of a folder is kept unless a pass has gone
        // over the folder since the read was asked for, or the window
        // no longer remembers the passes back that far.
        if epoch >= st.views.library.passes_from {
            let lib = &mut st.views.library;
            for dir in readable {
                let passed = lib
                    .passes
                    .iter()
                    .any(|(e, p)| *e > epoch && dir.starts_with(p));
                if !passed {
                    lib.readable.insert(dir);
                }
            }
        }
        // An archive that answered this look runs its queued moves.
        if let Some(offline) = &offline {
            crate::panel::archive::rejects::heard_over(&mut st, app, offline);
            crate::sync::heard_over(&mut st, app, offline);
        }
        if let Some(offline) = offline
            && st.views.library.offline != offline
        {
            // The tiles' dimming follows, and a root back online has
            // its frames' pictures asked for again.
            let was = std::mem::replace(&mut st.views.library.offline, offline);
            super::look_while_offline(&mut st);
            let now = st.views.library.offline.clone();
            rows::roots_changed(&mut st, worker, &was, &now);
            // The frame on screen follows to the archive's copy when
            // its own root went (§233).
            crate::sync::follow_offline(&mut st, app);
            dimmed = true;
            show(&st, app);
            // Back: watched or on the timer as what it is on now, and
            // walked, for what changed while it was away.
            let back: Vec<PathBuf> = st
                .views
                .library
                .roots
                .list()
                .iter()
                .filter(|r| was.contains(*r) && !now.contains(*r))
                .cloned()
                .collect();
            super::came_back(&mut st, app, &back, true);
        }
    }
    match purpose {
        Purpose::Open { view, asked, .. } => {
            // A later list owns `loading`, and clears it itself.
            if state.borrow().views.view_generation != generation {
                return;
            }
            // The folder the launch restored, with nothing under it in the
            // index (one made again, or a folder not indexed yet), or no
            // index to read: the last photo's folder, from the disk.
            let last = {
                let mut st = state.borrow_mut();
                let restored = st.launch.restored.take();
                let last = st.launch.last_folder.take();
                last.filter(|_| {
                    restored.as_ref() == Some(&view) && files.as_ref().is_none_or(|f| f.is_empty())
                })
            };
            if let Some(dir) = last {
                tracing::info!(
                    "library: nothing under the folder restored; opening the last folder {}",
                    dir.display()
                );
                state.borrow_mut().views.library.awaiting = false;
                crate::panel::browser::open_folder(state, app, worker, &dir);
                return;
            }
            // No list to be had (a folder with nothing in it, or not a
            // folder; the index unreadable): said, and the list left as
            // it was.
            let Some(files) = files.filter(|f| view != View::Folder || !f.is_empty()) else {
                let mut st = state.borrow_mut();
                loading_done(&mut st.views.library, app);
                st.views.library.awaiting = false;
                st.views.visited.read_ended();
                let why = said.unwrap_or_else(|| tr!("nothing to open"));
                tracing::warn!("{why}");
                app.set_status(why.into());
                return;
            };
            tracing::info!(
                "library: {} frames listed in {:.2} s off the window's thread, {} of them new, \
                 {} sidecar(s) read from disk",
                files.len(),
                seconds,
                fresh.len(),
                from_disk
            );
            // A folder of a root's tree with no frame of its own (the
            // year above the days) is open, empty, and says where its
            // frames are: the tree marks it, and the switch is a press
            // away. With the switch on, that there is nothing under it.
            let bare = match (&view, files.is_empty()) {
                (View::Branch { folder, deep, .. }, true) => Some((folder.clone(), *deep)),
                _ => None,
            };
            if files.is_empty() && bare.is_none() {
                take_empty(state, app, worker, view, asked, missing);
                crate::panel::queue_view::landed(state, app, generation);
                return;
            }
            {
                let mut st = state.borrow_mut();
                // The frame on screen is saved under the view it was on,
                // before the view changes: whether its edit may be
                // written is that view's question, not the new one's.
                crate::panel::browser::save_leaving(&mut st, app);
                st.views.view = view;
                loading_done(&mut st.views.library, app);
            }
            let known = rows.is_some();
            let_go(rows, files.len());
            let_go(fresh, files.len());
            let held = match held {
                Bringing::List(held) => held,
                Bringing::New(_) => unreachable!("an open's read brings its list"),
            };
            open_loaded(state, app, worker, files, held, known, select);
            crate::panel::queue_view::landed(state, app, generation);
            let mut st = state.borrow_mut();
            st.views.library.awaiting = false;
            st.views.library.painted = Some((asked, "the list asked for"));
            tracing::info!(
                "library: the list in the browser {:.0} ms after it was asked for",
                asked.elapsed().as_secs_f64() * 1e3
            );
            crate::tree::want(&mut st, app);
            show(&st, app);
            if let Some((folder, deep)) = bare {
                app.set_status(crate::tree::nothing_in(&folder, deep).into());
            }
            if let Some(words) = crate::panel::collections::opened_words(&st, missing) {
                app.set_status(words.into());
            }
            // A sort chosen while this read was out (it could not be
            // read again then, the view still opening): read again in
            // it now, the frame on screen kept and brought into view.
            let stale = read_order(&st, &st.views.view) != order;
            drop(st);
            if stale {
                state.borrow_mut().views.sort_reveal = true;
                if !refresh_view(state, app, worker) {
                    state.borrow_mut().views.sort_reveal = false;
                }
            }
        }
        Purpose::Merge => {
            let mut again = {
                let mut st = state.borrow_mut();
                st.views.library.merging = false;
                st.views.library.merge_since = None;
                std::mem::take(&mut st.views.library.stale)
            };
            let ours = state.borrow().views.view_generation == generation;
            let mut rebuilt = false;
            if let (true, Some(files)) = (ours, files) {
                let read = match held {
                    Bringing::New(read) => read,
                    Bringing::List(_) => unreachable!("a merge's read brings what is new"),
                };
                // A file new to the list since the read was asked for
                // has no sidecar here: read again, rather than merged
                // with a blank one a save would write over its own.
                let was = align(&files, &state.borrow().files);
                let whole = (files.iter().zip(&was))
                    .all(|(f, was)| *was != Was::New || read.contains_key(f));
                if whole {
                    let brought = Brought {
                        read,
                        seen: on_screen,
                        rows,
                        was: Some(was),
                        under: Some(under),
                        cameras: Some(cameras),
                    };
                    let (next, changed) =
                        merge(&mut state.borrow_mut(), app, worker, files, brought);
                    // A collection's frames may have moved where its
                    // files did not (a version added to it, or taken
                    // out): the cells follow, the frame on screen with
                    // them.
                    let settled = crate::versions::settle(&mut state.borrow_mut(), app, worker);
                    rebuilt = changed || settled;
                    if let Some(row) = next.filter(|_| !settled) {
                        app.invoke_select(row as i32);
                    }
                } else {
                    again = true;
                }
            }
            if (dimmed || paired) && ours && !rebuilt {
                rebuild_browser(&mut state.borrow_mut(), app);
            }
            if paired && ours {
                let st = state.borrow();
                let on_screen = st.current.and_then(|c| st.path_at(c)).cloned();
                crate::panel::browser::show_file_name(&st, app, on_screen.as_deref());
            }
            // A sort's read in: the frame on screen where it went.
            if ours && !again {
                crate::panel::sort::landed(state, app);
            }
            if again {
                refresh_view(state, app, worker);
                return;
            }
            // The launch pass done and nothing came of it: said, and a
            // capture waiting on the view ends.
            let empty = {
                let st = state.borrow();
                matches!(st.views.view, View::Roots(_))
                    && st.files.is_empty()
                    && st.views.library.launch_left == 0
                    && !st.views.library.starting
                    && !st.views.library.loading
            };
            if empty {
                empty_view(&mut state.borrow_mut(), app);
            }
        }
    }
}

/// An empty view taken: nothing indexed yet, most likely, or nothing
/// there that can be read. It fills in as the launch pass reaches the
/// roots. A capture of it waits for that pass when there is one to
/// wait for, and ends when there is none.
fn take_empty(
    state: &Rc<Shared>,
    app: &App,
    worker: &Rc<Worker>,
    view: View,
    asked: Instant,
    missing: usize,
) {
    let collection = view.collection().is_some();
    let queue = view == View::Queue;
    let passing = {
        let mut st = state.borrow_mut();
        crate::panel::browser::save_leaving(&mut st, app);
        st.views.view = view;
        st.views.library.launch_left > 0 || st.views.library.starting
    };
    open_loaded(state, app, worker, Vec::new(), Vec::new(), true, 0);
    let mut st = state.borrow_mut();
    loading_done(&mut st.views.library, app);
    st.views.library.painted = Some((asked, "the view asked for"));
    crate::tree::want(&mut st, app);
    show(&st, app);
    if queue {
        // Nothing queued: said as the export sheet says it.
        app.set_status(tr!("nothing queued").into());
        st.views.library.awaiting = false;
    } else if collection {
        // Nothing in it, or nothing of it to be found: said, and a
        // capture waiting on it ends as an empty folder's would.
        let words = crate::panel::collections::opened_words(&st, missing).unwrap_or_default();
        app.set_status(words.into());
        st.views.library.awaiting = false;
    } else if passing {
        app.set_status(tr!("Nothing indexed under the roots yet; the pass is running").into());
    } else {
        empty_view(&mut st, app);
    }
}
