//! Merge to HDR over several brackets at once: a merge a bracket, in the
//! order the list shows them, each the merge its frames alone would be.
//!
//! A closed stack selected stands for its frames, and so do the frames
//! selected of an open one when more than one stack is; a stack is merged
//! only when `greycard_library::brackets` finds every frame of it to be of
//! a bracket. Other frames are looked at together, folder by folder, and
//! the brackets among them merged. What is of no bracket is skipped and
//! counted, and so is a bracket merged already, as the merge beside it
//! says in its own tag, so a run stopped or failed in part is asked again
//! as it was. A selection with no bracket's stack in it and fewer than two
//! brackets among its other frames is one merge of the frames selected, as
//! asked: a bracket the finder does not know is merged by selecting it.
//!
//! What the menus say ([`offer`]) is found the same way before the ask:
//! over several brackets the item names how many, and a second one merges
//! the selection as one picture, every frame of it.
//!
//! The finding reads the index and the heads of the frames that might be
//! of a bracket, so it runs on a thread of its own. The merges go into the
//! merges' own queue, so never two at once, as one row on the jobs list:
//! it counts them, keeps each one that failed and why, and its Stop ends
//! the run after the merge in hand.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use greycard_core::merge::Tag;
use greycard_library::brackets::{MOST, Shots};
use greycard_library::collections::{Reference, hint_of};
#[cfg(not(test))]
use slint::ComponentHandle;

use super::{Asked, HeldEdit, Job, Kind, Merge, begin, merge_of, queue, read_sidecar, with_queue};
use crate::panel::browser::file_name;
use crate::stacks::{Listed, folder_of, hint_of_file, listed};
use crate::worker::Worker;
use crate::{App, State, i18n, tr};

/// The threads the frames' heads are read on, as Stack brackets reads
/// them.
const THREADS: usize = 4;

/// The fewest frames two brackets can be.
const FEWEST: usize = 4;

/// Frames looked at together for brackets: a stack's, or one folder's of
/// no stack.
struct Group {
    folder: PathBuf,
    frames: Vec<Frame>,
    of: Origin,
}

enum Origin {
    /// A closed stack, by its top: all its members as it keeps them.
    Closed(Vec<Reference>),
    /// The frames selected of an open stack.
    Open,
    /// Frames of no stack, or not asked by their stacks.
    Loose,
}

/// A frame as its merge takes it.
struct Frame {
    /// Its cell, or its closed stack's top's: the list's order.
    at: usize,
    path: PathBuf,
    /// Its path as the index keys it.
    hint: String,
    edit: Option<HeldEdit>,
    waiting: bool,
}

/// What the finding's thread is asked.
struct Search {
    db: PathBuf,
    groups: Vec<Group>,
    /// Whether it is of several stacks, or a closed one.
    by_stack: bool,
    /// Set once nobody waits for it: it reads no more.
    gone: Arc<AtomicBool>,
}

/// What a merge asked waits on the finding with.
struct Wanted {
    /// The one merge the selection is when it holds no bracket's stack and
    /// no two brackets.
    whole: Merge,
    /// Whether one merge was asked, whatever brackets are found.
    one: bool,
    /// Whether the results are stacked: not from a collection's list.
    stacks: bool,
}

/// What a group holds.
struct Found {
    /// Each bracket, and whether it is merged already.
    brackets: Vec<(Shots, bool)>,
    /// Its frames in none, as the index keys them: no raw's own JPEG, and
    /// of a stack no merge of ours and no file gone from the disk.
    rest: Vec<PathBuf>,
}

/// Merge to HDR asked of the frames at `cells`, two or more, a cell a
/// file, as `one` picture or as the brackets among them: true when it was
/// taken up here, false for a selection that can only be one merge.
pub(super) fn ask(st: &mut State, app: &App, worker: &Worker, cells: &[usize], one: bool) -> bool {
    let by_stack = by_stack(st, cells);
    if !by_stack && cells.len() < FEWEST {
        return false;
    }
    let Some(db) = crate::panel::bursts::index_file(st) else {
        if by_stack {
            app.set_status(i18n::text(crate::library::READER_UNAVAILABLE).into());
        }
        return by_stack;
    };
    // First: it settles the edits every merge takes.
    let whole = merge_of(st, app, Kind::Hdr, cells);
    let search = Search {
        db,
        groups: groups_of(st, cells, by_stack, true),
        by_stack,
        gone: Arc::default(),
    };
    let wanted = Wanted {
        whole,
        one,
        stacks: st.views.collection_frames.is_none(),
    };
    send_off(st, app, worker, search, wanted);
    true
}

/// Whether the frames at `cells` are taken by their stacks: of more than
/// one, or of a closed one.
fn by_stack(st: &State, cells: &[usize]) -> bool {
    let chosen: HashSet<_> = cells.iter().filter_map(|&c| st.cell(c)).collect();
    let all = listed(st);
    let mut touched = all
        .iter()
        .filter(|l| l.members.iter().any(|m| chosen.contains(m)));
    touched
        .next()
        .is_some_and(|l| !l.open || touched.next().is_some())
}

/// The frames at `cells` in the groups they are looked at in, with their
/// edits when a merge is to take them.
fn groups_of(st: &State, cells: &[usize], by_stack: bool, edits: bool) -> Vec<Group> {
    let all = listed(st);
    let of_cell: HashMap<_, usize> = all
        .iter()
        .enumerate()
        .flat_map(|(i, l)| l.members.iter().map(move |m| (m, i)))
        .collect();
    let stack_of = |c: usize| -> Option<usize> { of_cell.get(st.cell(c)?).copied() };
    let mut groups: Vec<Group> = Vec::new();
    // Each open stack's group, and each folder's of no stack, once met.
    let mut open: HashMap<usize, usize> = HashMap::new();
    let mut loose: HashMap<PathBuf, usize> = HashMap::new();
    for &c in cells {
        let f = st.file_of(c);
        let Some(folder) = folder_of(st, f) else {
            continue;
        };
        let stack = stack_of(c).filter(|_| by_stack);
        let new = |of| Group {
            folder: folder.clone(),
            frames: Vec::new(),
            of,
        };
        let at = match stack {
            Some(i) if !all[i].open => {
                groups.push(closed(st, &all[i], c, edits));
                continue;
            }
            Some(i) => *open.entry(i).or_insert_with(|| {
                groups.push(new(Origin::Open));
                groups.len() - 1
            }),
            None => *loose.entry(folder.clone()).or_insert_with(|| {
                groups.push(new(Origin::Loose));
                groups.len() - 1
            }),
        };
        groups[at].frames.extend(frame_of(st, f, c, edits));
    }
    groups
}

/// A closed stack's group: every frame it keeps, each file once, in its
/// order, those a search's list does not show too. `c` is its top's cell.
fn closed(st: &State, l: &Listed, c: usize, edits: bool) -> Group {
    let refs = st.views.stacks.stack(&l.id).map(|s| s.refs.clone());
    let refs = refs.unwrap_or_default();
    let shown: HashMap<usize, usize> = l
        .refs
        .iter()
        .copied()
        .zip(l.members.iter().map(|m| m.file))
        .collect();
    let mut seen = HashSet::new();
    let mut frames = Vec::new();
    for (i, r) in refs.iter().enumerate() {
        if !seen.insert(r.hint.as_str()) {
            continue;
        }
        let file = shown.get(&i).copied();
        frames.extend(match file {
            Some(f) => frame_of(st, f, c, edits),
            None => Some(Frame {
                at: c,
                path: PathBuf::from(&r.hint),
                hint: r.hint.clone(),
                edit: None,
                waiting: false,
            }),
        });
    }
    let top = l.members.first().and_then(|m| folder_of(st, m.file));
    Group {
        folder: top.unwrap_or_default(),
        frames,
        of: Origin::Closed(refs),
    }
}

/// File `f` as a merge takes it, its edit as the window holds it. One
/// whose masks wait on the frame's shape (§724) is left to the merge's
/// thread, which can ask the file; in a session that writes no sidecars
/// there is none on disk to read, and it waits. Without `edits`, only
/// which file it is.
fn frame_of(st: &State, f: usize, at: usize, edits: bool) -> Option<Frame> {
    let sidecar = read_sidecar(st, f).filter(|_| edits);
    let waits = sidecar.is_some_and(|s| s.current_waits());
    Some(Frame {
        at,
        path: st.files.get(f)?.clone(),
        hint: hint_of_file(st, f)?,
        edit: sidecar.and_then(HeldEdit::of),
        waiting: waits && !st.window.write_sidecars,
    })
}

impl Search {
    /// What each group holds, in the groups' order; of no use once it is
    /// `gone`.
    fn run(&self) -> greycard_library::Result<Vec<Found>> {
        let lib = greycard_library::Library::open_read_only(&self.db)?;
        let mut by_folder: Vec<(&Path, Vec<usize>)> = Vec::new();
        for (i, g) in self.groups.iter().enumerate() {
            match by_folder.iter_mut().find(|(f, _)| *f == g.folder) {
                Some((_, at)) => at.push(i),
                None => by_folder.push((&g.folder, vec![i])),
            }
        }
        let go_on = || !self.gone.load(Ordering::Relaxed);
        let mut found: Vec<Option<Found>> = self.groups.iter().map(|_| None).collect();
        for (folder, at) in by_folder {
            let sets: Vec<HashSet<PathBuf>> = at
                .iter()
                .map(|&i| {
                    let frames = &self.groups[i].frames;
                    frames.iter().map(|f| PathBuf::from(&f.hint)).collect()
                })
                .collect();
            let of = greycard_library::brackets::brackets_of(&lib, folder, &sets, &go_on, THREADS)?;
            for (i, of) in at.into_iter().zip(of) {
                if !go_on() {
                    return Ok(Vec::new());
                }
                let mut tags: Vec<Tag> = of.merged.iter().filter_map(|p| tag_of(p)).collect();
                let mut rest = of.rest;
                if !matches!(self.groups[i].of, Origin::Loose) {
                    // A merge the index does not hold yet, or under a name
                    // of its own, and a member gone from the disk.
                    rest.retain(|p| match tag_of(p) {
                        Some(tag) => {
                            tags.push(tag);
                            false
                        }
                        None => p.exists(),
                    });
                }
                let brackets = of.brackets.into_iter().map(|b| {
                    let made = tags.iter().any(|t| merged_from(t, &b));
                    (b, made)
                });
                found[i] = Some(Found {
                    brackets: brackets.collect(),
                    rest,
                });
            }
        }
        Ok(found.into_iter().flatten().collect())
    }
}

/// What the file at `path` says it was merged from, when it is a merge of
/// ours.
fn tag_of(path: &Path) -> Option<Tag> {
    let dng = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("dng"));
    dng.then(|| greycard_core::decode::merge_tag_path(path).ok())
        .flatten()
        .flatten()
}

/// Whether a merge that says `tag` is an HDR of `bracket`'s frames and no
/// others: each by its content hash, or by its name.
fn merged_from(tag: &Tag, bracket: &Shots) -> bool {
    tag.kind == "hdr"
        && tag.frames.len() == bracket.rows.len()
        && bracket.rows.iter().all(|r| {
            tag.heads.iter().flatten().any(|h| *h == r.hash)
                || tag.frames.contains(&file_name(&r.path))
        })
}

/// The finding on a thread of its own, landed on the window's.
#[cfg(not(test))]
fn send_off(_st: &mut State, app: &App, _worker: &Worker, search: Search, wanted: Wanted) {
    let app_weak = app.as_weak();
    let spawned = std::thread::Builder::new()
        .name("greycard brackets".into())
        .spawn(move || {
            let found = search.run();
            let _ = slint::invoke_from_event_loop(move || {
                let (Some(app), Some(state), Some(worker)) = (
                    app_weak.upgrade(),
                    crate::STATE.with(|s| s.borrow().clone()),
                    crate::WORKER.with(|w| w.borrow().clone()),
                ) else {
                    return;
                };
                land(
                    &mut state.borrow_mut(),
                    &app,
                    &worker,
                    search,
                    wanted,
                    found,
                );
            });
        });
    if let Err(e) = spawned {
        tracing::warn!("merge: {e}");
        app.set_status(tr!("not merged: {why}", why = e.to_string()).into());
    }
}

/// In a test the finding runs where it is asked: there is no event loop
/// to land it on.
#[cfg(test)]
fn send_off(st: &mut State, app: &App, worker: &Worker, search: Search, wanted: Wanted) {
    let found = search.run();
    land(st, app, worker, search, wanted, found);
}

/// How many brackets' merges the frames of `groups` are, merged already or
/// not; none for a selection that is one merge, with no stack in it that is
/// a bracket's and fewer than two brackets among its other frames. One is a
/// bracket's stack beside what is skipped.
fn brackets_in(groups: &[Group], found: &[Found]) -> usize {
    let (mut stacked, mut loose) = (0, 0);
    for (group, of) in groups.iter().zip(found) {
        match group.of {
            Origin::Loose => loose += of.brackets.len(),
            _ if of.rest.is_empty() => stacked += of.brackets.len(),
            _ => (),
        }
    }
    if stacked == 0 && loose < 2 {
        0
    } else {
        stacked + loose
    }
}

/// The brackets found: a merge each into the queue, or the one merge the
/// selection is or was asked as.
fn land(
    st: &mut State,
    app: &App,
    worker: &Worker,
    search: Search,
    wanted: Wanted,
    found: greycard_library::Result<Vec<Found>>,
) {
    let found = match found {
        Ok(found) => found,
        Err(e) => {
            tracing::warn!("merge: the brackets: {e}");
            if search.by_stack {
                app.set_status(i18n::text(crate::library::READER_UNAVAILABLE).into());
            } else {
                queue(st, app, worker, Job::Merge(wanted.whole));
            }
            return;
        }
    };
    if wanted.one {
        let merge = one_of(st, wanted, search.groups, &found);
        if merge.files.len() < 2 {
            app.set_status(super::too_few().into());
        } else {
            queue(st, app, worker, Job::Merge(merge));
        }
        return;
    }
    // Frames each on top of a stack of its own, its copies under it, are
    // merged by their tops. No bracket is of more than [`MOST`], and a
    // card's stacks all selected with none among them are not one merge.
    if brackets_in(&search.groups, &found) == 0
        && (!search.by_stack || wanted.whole.files.len() <= MOST)
    {
        queue(st, app, worker, Job::Merge(wanted.whole));
        return;
    }
    let (mut merges, skipped) = merges_of(st, search.groups, found, wanted.stacks);
    tracing::info!(
        "merge: {} brackets to merge, {skipped} frames skipped",
        merges.len()
    );
    if merges.is_empty() {
        app.set_status(tr!("not merged: no bracket to merge among the selected frames").into());
        return;
    }
    if skipped > 0 {
        let said = tr!(
            // Merge to HDR over many frames: the brackets found, and the frames of none
            "{n} bracket to merge; {skipped} of the selected frames skipped"
                | "{n} brackets to merge; {skipped} of the selected frames skipped" % merges.len(),
            skipped = skipped
        );
        crate::panel::plate::say_done(st, app, said);
    }
    if merges.len() == 1 {
        queue(st, app, worker, Job::Merge(merges.remove(0)));
    } else {
        start(st, app, worker, merges);
    }
}

/// The selection as one merge: every frame of its closed stacks and the
/// frames selected of the rest, in the list's order, whether a bracket was
/// found of them or not. A raw's own JPEG and a merge standing in a stack
/// are no frames of it, and stay with theirs in the stack it makes.
fn one_of(st: &State, wanted: Wanted, groups: Vec<Group>, found: &[Found]) -> Merge {
    let one_folder = groups.windows(2).all(|g| g[0].folder == g[1].folder);
    let stacked = wanted.whole.stack.filter(|_| one_folder);
    let hashes: Option<HashMap<String, String>> =
        stacked.map(|refs| refs.into_iter().map(|r| (r.hint, r.hash)).collect());
    let mut frames: Vec<Frame> = Vec::new();
    let mut refs: Vec<(usize, Reference)> = Vec::new();
    for (group, of) in groups.into_iter().zip(found) {
        let taken: HashSet<String> = of
            .brackets
            .iter()
            .flat_map(|(b, _)| b.rows.iter().map(|r| &r.path))
            .chain(&of.rest)
            .map(|p| hint_of(p))
            .collect();
        match (group.of, &hashes) {
            (Origin::Closed(all), Some(_)) => {
                let at = group.frames.first().map_or(0, |f| f.at);
                refs.extend(all.into_iter().map(|r| (at, r)));
            }
            (_, Some(hashes)) => refs.extend(group.frames.iter().filter_map(|f| {
                let r = Reference {
                    hash: hashes.get(&f.hint)?.clone(),
                    hint: f.hint.clone(),
                    version: None,
                };
                Some((f.at, r))
            })),
            (_, None) => (),
        }
        let all = group.frames.len();
        let before = frames.len();
        frames.extend(group.frames.into_iter().filter(|f| taken.contains(&f.hint)));
        let left = all - (frames.len() - before);
        if left > 0 {
            tracing::info!("merge: {left} files that are no frames of their own left out");
        }
    }
    frames.sort_by_key(|f| f.at);
    refs.sort_by_key(|(at, _)| *at);
    let stack = hashes.map(|_| refs.into_iter().map(|(_, r)| r).collect());
    merge_from(st, frames, stack)
}

/// The HDR merge of `frames`.
fn merge_from(st: &State, frames: Vec<Frame>, stack: Option<Vec<Reference>>) -> Merge {
    let mut merge = Merge {
        kind: Kind::Hdr,
        files: Vec::new(),
        edits: Vec::new(),
        waiting: Vec::new(),
        stack,
        placement: st.window.placement,
        write_sidecars: st.window.write_sidecars,
        fresh: st.window.fresh(),
    };
    for f in frames {
        merge.files.push(f.path);
        merge.edits.push(f.edit);
        merge.waiting.push(f.waiting);
    }
    merge
}

/// A merge for each bracket not merged yet, in the list's order, and how
/// many of the frames selected are in none of them, a closed stack counted
/// as the one frame it shows. A stack with a frame in no bracket is no
/// bracket's.
fn merges_of(
    st: &State,
    groups: Vec<Group>,
    found: Vec<Found>,
    stacks: bool,
) -> (Vec<Merge>, usize) {
    let mut out: Vec<(usize, Merge)> = Vec::new();
    let mut skipped = 0;
    for (group, of) in groups.into_iter().zip(found) {
        let closed = matches!(group.of, Origin::Closed(_));
        let loose = matches!(group.of, Origin::Loose);
        if !loose && (of.brackets.is_empty() || !of.rest.is_empty()) {
            skipped += if closed { 1 } else { group.frames.len() };
            continue;
        }
        skipped += if closed { 0 } else { of.rest.len() };
        let before = out.len();
        // A closed stack that is one bracket keeps every member under
        // its merge, a raw's JPEG among them.
        let mut kept = match group.of {
            Origin::Closed(refs) if of.brackets.len() == 1 => Some(refs),
            _ => None,
        };
        let mut frames = group.frames;
        for (bracket, made) in of.brackets {
            let hashes: HashMap<String, String> = bracket
                .rows
                .into_iter()
                .map(|r| (hint_of(&r.path), r.hash))
                .collect();
            let (ours, rest): (Vec<Frame>, Vec<Frame>) = frames
                .into_iter()
                .partition(|f| hashes.contains_key(&f.hint));
            frames = rest;
            let Some(at) = ours.first().map(|f| f.at) else {
                continue;
            };
            if made || asked_already(&ours) {
                skipped += if closed { 0 } else { ours.len() };
                continue;
            }
            let stack = stacks.then(|| {
                kept.take().unwrap_or_else(|| {
                    ours.iter()
                        .map(|f| Reference {
                            hash: hashes[&f.hint].clone(),
                            hint: f.hint.clone(),
                            version: None,
                        })
                        .collect()
                })
            });
            out.push((at, merge_from(st, ours, stack)));
        }
        // A closed stack all merged already.
        skipped += usize::from(closed && out.len() == before);
    }
    out.sort_by_key(|(at, _)| *at);
    (out.into_iter().map(|(_, m)| m).collect(), skipped)
}

/// What the menus know of the selection's brackets.
#[derive(Default)]
pub(crate) struct Offer {
    /// The selection last asked about; none for one that is one merge.
    of: Option<u64>,
    /// Whether the index has had new rows since: the same selection may
    /// hold other brackets.
    stale: bool,
    /// The look under way, by what stops it: one at a time, however fast
    /// the selection moves.
    looking: Option<Arc<AtomicBool>>,
    /// The look to make after it.
    next: Option<(u64, Search)>,
}

/// The menus' merges to HDR settled for the frames selected: how many
/// brackets they are, once a look at them on a thread of its own has found
/// out, and until then none. The same selection is looked at once, and
/// again only when the index has had new rows. A look at another stops.
pub(crate) fn offer(st: &mut State, app: &App) {
    let cells = super::chosen_files(st);
    let by_stack = cells.len() > 1 && by_stack(st, &cells);
    let db = (by_stack || cells.len() >= FEWEST)
        .then(|| crate::panel::bursts::index_file(st))
        .flatten();
    let Some(db) = db else {
        let offer = &mut st.work.brackets;
        offer.of = None;
        offer.next = None;
        offer.give_up();
        app.set_menu_brackets(0);
        return;
    };
    let search = Search {
        db,
        groups: groups_of(st, &cells, by_stack, false),
        by_stack,
        gone: Arc::default(),
    };
    let key = search.key();
    let offer = &mut st.work.brackets;
    let stale = std::mem::take(&mut offer.stale);
    if offer.of != Some(key) {
        offer.of = Some(key);
        offer.give_up();
        app.set_menu_brackets(0);
    } else if !stale {
        return;
    }
    if offer.looking.is_some() {
        offer.next = Some((key, search));
    } else {
        look(st, app, key, search);
    }
}

impl Offer {
    /// The look under way is of a selection gone: it stops.
    fn give_up(&self) {
        if let Some(gone) = &self.looking {
            gone.store(true, Ordering::Relaxed);
        }
    }
}

/// The index has new rows: the selection is looked at anew when the menus
/// are next settled.
pub(super) fn stale(st: &mut State) {
    st.work.brackets.stale = true;
}

impl Search {
    /// The selection it is of: the frames, and how they are stacked.
    fn key(&self) -> u64 {
        let mut h = std::hash::DefaultHasher::new();
        for g in &self.groups {
            matches!(g.of, Origin::Loose).hash(&mut h);
            g.frames.len().hash(&mut h);
            for f in &g.frames {
                f.hint.hash(&mut h);
            }
        }
        h.finish()
    }
}

/// A look for the menus, on a thread of its own.
#[cfg(not(test))]
fn look(st: &mut State, app: &App, key: u64, search: Search) {
    st.work.brackets.looking = Some(search.gone.clone());
    let app_weak = app.as_weak();
    let spawned = std::thread::Builder::new()
        .name("greycard brackets".into())
        .spawn(move || {
            let found = search.run();
            let _ = slint::invoke_from_event_loop(move || {
                let (Some(app), Some(state)) = (
                    app_weak.upgrade(),
                    crate::STATE.with(|s| s.borrow().clone()),
                ) else {
                    return;
                };
                looked(&mut state.borrow_mut(), &app, key, &search, found);
            });
        });
    if let Err(e) = spawned {
        tracing::warn!("merge: the menu's brackets: {e}");
        st.work.brackets.looking = None;
        st.work.brackets.of = None;
    }
}

/// In a test the look is made where it is asked, or kept for the test to
/// land ([`tests::HELD`]).
#[cfg(test)]
fn look(st: &mut State, app: &App, key: u64, search: Search) {
    st.work.brackets.looking = Some(search.gone.clone());
    if let Some(search) = tests::hold(key, search) {
        let found = search.run();
        looked(st, app, key, &search, found);
    }
}

/// A look done: said by the menus when it is of the selection still.
fn looked(
    st: &mut State,
    app: &App,
    key: u64,
    search: &Search,
    found: greycard_library::Result<Vec<Found>>,
) {
    let offer = &mut st.work.brackets;
    offer.looking = None;
    let gone = search.gone.load(Ordering::Relaxed);
    match found {
        Ok(found) if !gone && offer.of == Some(key) => {
            app.set_menu_brackets(brackets_in(&search.groups, &found) as i32);
        }
        Ok(_) => (),
        Err(e) => {
            tracing::warn!("merge: the menu's brackets: {e}");
            // Looked at again when the menus are next settled.
            if offer.of == Some(key) {
                offer.of = None;
            }
        }
    }
    if let Some((key, search)) = offer.next.take() {
        look(st, app, key, search);
    }
}

/// Whether a run still has a merge of these frames to make: the same
/// brackets asked again before it is done.
fn asked_already(frames: &[Frame]) -> bool {
    let ours: HashSet<&Path> = frames.iter().map(|f| f.path.as_path()).collect();
    with_queue(|q| {
        let asked = q.runs.iter().flat_map(|r| &r.asked);
        asked
            .into_iter()
            .any(|(_, a)| a.len() == ours.len() && a.iter().all(|p| ours.contains(p.as_path())))
    })
}

/// A run of many brackets' merges, asked together: one row on the jobs
/// list.
pub(super) struct Run {
    /// Its row's id.
    id: i32,
    total: usize,
    made: usize,
    /// Those not merged, by the first frame's name, and why.
    failed: Vec<(String, String)>,
    /// The merges still in the queue or in hand: each one's place in the
    /// run, and its frames.
    asked: Vec<(usize, Vec<PathBuf>)>,
}

/// A merge's place in a run.
pub(super) struct Part {
    run: i32,
    at: usize,
    /// The bracket's first frame's name, which its file is named after.
    named: String,
}

/// `merges` queued as one run.
fn start(st: &mut State, app: &App, worker: &Worker, merges: Vec<Merge>) {
    app.set_merge_running(true);
    let total = merges.len();
    let id = st.work.jobs.start_work(
        // Jobs list: one merge for each bracket, one after another
        tr!("Merge {n} bracket to HDR" | "Merge {n} brackets to HDR" % total),
        total,
        crate::jobs::Kind::Merge,
        true,
    );
    st.work.jobs.show(app);
    with_queue(|q| {
        q.runs.push(Run {
            id,
            total,
            made: 0,
            failed: Vec::new(),
            asked: merges.iter().map(|m| m.files.clone()).enumerate().collect(),
        });
    });
    let asked: Vec<Asked> = merges
        .into_iter()
        .enumerate()
        .map(|(at, m)| Asked {
            of: Some(Part {
                run: id,
                at,
                named: file_name(&m.files[0]),
            }),
            job: Job::Merge(m),
        })
        .collect();
    begin(st, app, worker, asked);
}

/// Run `id`'s merges at `gone` out of the queue or done, `note` taken of
/// it: how many are merged or failed, and the run itself at its end.
fn count_off(id: i32, gone: &[usize], note: impl FnOnce(&mut Run)) -> Option<(usize, Option<Run>)> {
    with_queue(|q| {
        let at = q.runs.iter().position(|r| r.id == id)?;
        let run = &mut q.runs[at];
        note(run);
        run.asked.retain(|(at, _)| !gone.contains(at));
        let done = run.made + run.failed.len();
        let ended = run.asked.is_empty().then(|| q.runs.remove(at));
        Some((done, ended))
    })
}

/// One merge of a run done, `line` saying how it went, `failed` why it
/// was not merged: its row counts it, and ends with the last. The run's
/// last line, then.
pub(super) fn landed(
    st: &mut State,
    app: &App,
    part: &Part,
    line: &str,
    failed: Option<&str>,
) -> Option<String> {
    let (done, ended) = count_off(part.run, &[part.at], |run| match failed {
        Some(why) => run.failed.push((part.named.clone(), why.to_string())),
        None => run.made += 1,
    })?;
    st.work.jobs.progress(part.run, done, line.to_string());
    let said = ended.map(|run| end(st, run));
    st.work.jobs.show(app);
    said
}

/// A run at its end, all merged or stopped: its row's last line, and
/// under it each bracket that failed.
fn end(st: &mut State, run: Run) -> String {
    let said = tr!(
        // Jobs list: a run of HDR merges at its end, finished or stopped
        "merged {made} of {n} bracket" | "merged {made} of {n} brackets" % run.total,
        made = run.made
    );
    let stopped = run.made + run.failed.len() < run.total;
    st.work.jobs.keep_failures(run.id, &run.failed);
    st.work.jobs.finish(run.id, stopped, said.clone());
    said
}

/// The Stop of row `id`: its run's merges not begun leave the queue, and
/// the one in hand runs to its end, as a merge does.
pub(crate) fn stop(st: &mut State, app: &App, id: i32) {
    let dropped = with_queue(|q| {
        let mut dropped = Vec::new();
        q.waiting.retain(|a| match &a.of {
            Some(p) if p.run == id => {
                dropped.push(p.at);
                false
            }
            _ => true,
        });
        dropped
    });
    match count_off(id, &dropped, |_| ()) {
        Some((_, Some(run))) => {
            end(st, run);
        }
        Some((_, None)) => st.work.jobs.stopping(id),
        None => return,
    }
    st.work.jobs.show(app);
}

#[cfg(test)]
mod tests;
