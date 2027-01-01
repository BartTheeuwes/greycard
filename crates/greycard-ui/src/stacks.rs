//! Stacks: frames of one folder grouped by hand, one of them on top.
//!
//! A stack is kept beside the collections, one small file a stack
//! (`greycard_library::stacks`), and is per machine as they are. Its
//! members are references as a collection's are: the picture's hash,
//! the path it was last seen at, and the version, none for the file's
//! own; their order is the stack's, the top first.
//!
//! In the list a stack is found by its members' paths: a member is
//! listed when its path is a listed file's and its version is one the
//! sidecar has. The first member listed is the top; a stack with fewer
//! than two listed is no stack in that list, and its members are plain
//! frames. Closed, a stack is its top's cell alone, where the top
//! stands in the list, and its other members have no cell: the arrows,
//! the filter, the lightbox, culling and an export see one frame. Open,
//! its members follow the top in the stack's order. A collection's
//! list is its own order, and shows no stacks.
//!
//! The paths follow the file: a pass that finds a member moved, or
//! rewritten in place, carries its reference along (`Store::heal`).
//! A frame the window deletes, or moves out of its folder, leaves its
//! stack (`Store::left`); a stack down to one member is no stack, and
//! its file goes.
//!
//! The list here changes at once and its files after it, on a thread of
//! their own (`files`). What Stack, Unstack, Stack bursts, and Stack
//! brackets did is a step of the session's undo (`crate::regroup`,
//! `crate::tags`).
//!
//! The window's side, the menu, the keys and the badge, is
//! `panel::stacks`.

mod files;

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use greycard_library::carry::Item;
use greycard_library::collections::{Reference, hint_of};
pub(crate) use greycard_library::stacks::Stack;
use greycard_library::stacks::{VERSION, read_folder};

use crate::State;
pub(crate) use crate::regroup::Found;
use crate::regroup::{Frame, Regroup, Turned, follow, frame_of, take_out};
use crate::versions::Cell;

/// The stacks as the editor holds them.
#[derive(Default)]
pub(crate) struct Store {
    pub(crate) list: Vec<Stack>,
    /// Their files' writer; none for a session that keeps nothing (a
    /// test's, unless it gives a folder), or with no data directory.
    files: Option<files::Files>,
    /// Each member's path to the stacks it is in, by their place in
    /// `list`: what a listed file is looked up by.
    by_hint: HashMap<String, Vec<usize>>,
    /// A folder listed from the disk, to its path as the index keys it,
    /// asked once a session.
    canon: RefCell<HashMap<PathBuf, PathBuf>>,
    /// The writer of the copies carried beside the frames, the
    /// collections' own; none for a session that carries nothing.
    pub(crate) carrier: Option<Arc<crate::carried::Carrier>>,
}

impl Store {
    /// Every stack in `dir`. A file that will not read, or one a later
    /// build wrote, is said and left where it is. Each change is on the
    /// disk before the call that makes it returns: for the tests.
    pub(crate) fn load(dir: PathBuf) -> Store {
        let folder = read_folder(&dir, VERSION);
        let mut store = Store {
            list: folder.list,
            files: Some(files::Files::in_place(dir.clone(), folder.stamps)),
            ..Store::default()
        };
        store.index();
        tracing::info!("stacks: {} from {}", store.list.len(), dir.display());
        store
    }

    /// [`Store::load`] with the files written on a thread; `wake` is
    /// called there when it finds stacks to let go of
    /// ([`Store::drop_lost`]).
    pub(crate) fn threaded(mut self, wake: impl Fn() + Send + 'static) -> Store {
        self.files = self.files.map(|f| f.on_a_thread(wake));
        self
    }

    /// Back once every change so far is on the disk; false when the
    /// disk stopped answering first ([`files::Files::wait`]).
    pub(crate) fn wait(&self) -> bool {
        self.files.as_ref().is_none_or(|f| f.wait(files::STALL))
    }

    /// Whether `item` is a copy of a stack taken apart here, whose
    /// deletion is not kept yet.
    pub(crate) fn going(&self, item: &Item) -> bool {
        self.files.as_ref().is_some_and(|f| f.going(item))
    }

    /// The stacks whose files were found gone, unstacked elsewhere, gone
    /// here too rather than written back. True when there was one.
    pub(crate) fn drop_lost(&mut self) -> bool {
        let lost = self.files.as_mut().map(|f| f.lost()).unwrap_or_default();
        if lost.is_empty() {
            return false;
        }
        self.list.retain(|s| !lost.contains(&s.id));
        self.index();
        true
    }

    /// `by_hint` made again from the list.
    fn index(&mut self) {
        self.by_hint.clear();
        for (i, s) in self.list.iter().enumerate() {
            for r in &s.refs {
                let at = self.by_hint.entry(r.hint.clone()).or_default();
                if !at.contains(&i) {
                    at.push(i);
                }
            }
        }
    }

    pub(crate) fn stack(&self, id: &str) -> Option<&Stack> {
        self.list.iter().find(|s| s.id == id)
    }

    fn stack_mut(&mut self, id: &str) -> Option<&mut Stack> {
        self.list.iter_mut().find(|s| s.id == id)
    }

    /// Stack `id` written to its file (`files`).
    fn save(&mut self, id: &str) {
        self.change(&BTreeSet::from([id.to_string()]), &HashSet::new());
    }

    /// The stacks `write` written as they stand, and those of `gone`
    /// out of the list with their files, in one change to the disk.
    fn change(&mut self, write: &BTreeSet<String>, gone: &HashSet<String>) {
        let (at, host) = (crate::carried::now(), crate::carried::host());
        let mut change = files::Change {
            write: Vec::with_capacity(write.len()),
            gone: Vec::with_capacity(gone.len()),
            carrier: self.carrier.clone(),
        };
        self.list.retain_mut(|s| {
            if gone.contains(&s.id) {
                change.gone.push(s.clone());
                return false;
            }
            if write.contains(&s.id) {
                s.stamp(at, host);
                change.write.push(s.clone());
            }
            true
        });
        if let Some(files) = &mut self.files {
            files.change(change);
            // On a thread the writer calls the window, which lets them go
            // and shows the list again. Let go here, that call would find
            // nothing, and a caller with no change of its own to show
            // would leave them on screen.
            if !files.threaded() {
                self.drop_lost();
            }
        }
    }

    /// Every stack carried as it stands, as the collections' are.
    pub(crate) fn carry_all(&self) {
        if let Some(c) = &self.carrier {
            for s in &self.list {
                c.put(Item::Stack(s.clone()));
            }
        }
    }

    /// A stack carried here from another machine, or joined with one,
    /// taken as ours and written: added, or put in place of ours, open
    /// as ours was. A frame stays in one stack, the one made first (by
    /// the order every machine judges stacks in): a frame another stack
    /// here holds leaves the later of the two, and a stack left with
    /// fewer than two goes, as on the machine that made it once it meets
    /// the other.
    pub(crate) fn take(&mut self, mut stack: Stack) {
        let key = |s: &Stack| (s.made, s.id.clone());
        let theirs: HashSet<Frame> = stack.refs.iter().map(frame_of).collect();
        let mut changed = BTreeSet::new();
        let mut lost: HashSet<Frame> = HashSet::new();
        for o in &mut self.list {
            if o.id == stack.id {
                continue;
            }
            let shared: HashSet<Frame> = o
                .refs
                .iter()
                .map(frame_of)
                .filter(|f| theirs.contains(f))
                .collect();
            if shared.is_empty() {
                continue;
            }
            if key(o) < key(&stack) {
                lost.extend(shared);
            } else {
                o.refs.retain(|r| !shared.contains(&frame_of(r)));
                changed.insert(o.id.clone());
            }
        }
        stack.refs.retain(|r| !lost.contains(&frame_of(r)));
        if stack.refs.len() < 2 {
            if self.stack(&stack.id).is_some() {
                self.delete(&stack.id);
            }
        } else {
            match self.stack_mut(&stack.id) {
                Some(ours) => {
                    stack.open = ours.open;
                    *ours = stack.clone();
                }
                None => {
                    self.list.push(stack.clone());
                    greycard_library::stacks::sort(&mut self.list);
                }
            }
            self.save(&stack.id);
        }
        self.settle(&changed);
    }

    /// Stack `id` gone, with its file.
    fn delete(&mut self, id: &str) {
        self.change(&BTreeSet::new(), &HashSet::from([id.to_string()]));
    }

    /// The stacks `changed` written, each one left with fewer than two
    /// members gone instead, and the lookup made again.
    fn settle(&mut self, changed: &BTreeSet<String>) {
        let gone: HashSet<String> = self
            .list
            .iter()
            .filter(|s| s.refs.len() < 2 && changed.contains(&s.id))
            .map(|s| s.id.clone())
            .collect();
        self.change(changed, &gone);
        self.index();
    }

    /// The stacks that hold any of `frames`, as they stand.
    fn holding(&self, frames: &HashSet<Frame>) -> Vec<Stack> {
        let at: BTreeSet<usize> = frames
            .iter()
            .filter_map(|(hint, _)| self.by_hint.get(hint))
            .flatten()
            .copied()
            .collect();
        at.into_iter()
            .map(|i| &self.list[i])
            .filter(|s| s.refs.iter().any(|r| frames.contains(&frame_of(r))))
            .cloned()
            .collect()
    }

    /// A new stack of `refs`, the first on top. A frame in another stack
    /// leaves it first: a frame is in one stack. Its id.
    pub(crate) fn make(&mut self, refs: Vec<Reference>) -> String {
        self.make_all(vec![refs]).0.pop().unwrap_or_default()
    }

    /// [`Store::make`] over many at once, no frame in two of them: the
    /// lookup is made again once, not once a stack. Their ids, and the
    /// step it was.
    pub(crate) fn make_all(&mut self, stacks: Vec<Vec<Reference>>) -> (Vec<String>, Regroup) {
        let frames: HashSet<Frame> = stacks.iter().flatten().map(frame_of).collect();
        let before = self.holding(&frames);
        let mut changed = take_out(&mut self.list, |r| frames.contains(&frame_of(r)));
        let made: Vec<Stack> = stacks.into_iter().map(Stack::new).collect();
        let ids: Vec<String> = made.iter().map(|s| s.id.clone()).collect();
        changed.extend(ids.iter().cloned());
        self.list.extend(made);
        greycard_library::stacks::sort(&mut self.list);
        self.settle(&changed);
        let after = |s: &&Stack| changed.contains(&s.id);
        let after = self.list.iter().filter(after).cloned().collect();
        (ids, Regroup { before, after })
    }

    /// `step` taken back, as far as it still applies
    /// ([`Regroup::back_on`]), and written in one change.
    pub(crate) fn step_back(&mut self, step: &Regroup) -> Turned {
        let turned = step.back_on(&mut self.list);
        self.settle(&turned.changed);
        turned
    }

    /// `adding` stacked with the frame `with`: after it in its stack,
    /// or in a new stack of the two with `with` on top; either way the
    /// stack is opened, so `adding` shows beside it. Nothing when
    /// `adding` is in a stack already. The stack's id.
    pub(crate) fn stack_beside(&mut self, with: Reference, adding: Reference) -> Option<String> {
        let added = frame_of(&adding);
        if self
            .list
            .iter()
            .any(|s| s.refs.iter().any(|r| frame_of(r) == added))
        {
            return None;
        }
        let beside = frame_of(&with);
        let held = self.list.iter().find_map(|s| {
            let at = s.refs.iter().position(|r| frame_of(r) == beside)?;
            Some((s.id.clone(), at))
        });
        let id = match held {
            Some((id, at)) => {
                let s = self.stack_mut(&id)?;
                s.refs.insert(at + 1, adding);
                s.open = true;
                self.save(&id);
                self.index();
                id
            }
            None => {
                let id = self.make(vec![with, adding]);
                self.set_open(&id, true);
                id
            }
        };
        Some(id)
    }

    /// The frames `frames` (each a path and a version) out of every
    /// stack: a version deleted. True when a stack changed.
    fn drop_frames(&mut self, frames: &HashSet<Frame>) -> bool {
        let changed = take_out(&mut self.list, |r| frames.contains(&frame_of(r)));
        self.settle(&changed);
        !changed.is_empty()
    }

    /// Stack `id` no more: its frames are plain frames again.
    pub(crate) fn unstack(&mut self, id: &str) -> bool {
        !self.unstack_all([id]).is_empty()
    }

    /// [`Store::unstack`] over many, the lookup made again once and the
    /// disk changed once. The step it was.
    pub(crate) fn unstack_all<'a>(&mut self, ids: impl IntoIterator<Item = &'a str>) -> Regroup {
        let ids: HashSet<String> = ids.into_iter().map(str::to_string).collect();
        let going = |s: &&Stack| ids.contains(&s.id);
        let before = self.list.iter().filter(going).cloned().collect();
        self.change(&BTreeSet::new(), &ids);
        self.index();
        let after = Vec::new();
        Regroup { before, after }
    }

    /// The member at `at` in stack `id`'s references on top, the others
    /// keeping their order behind it. True when it moved.
    pub(crate) fn set_top_at(&mut self, id: &str, at: usize) -> bool {
        let Some(s) = self.stack_mut(id) else {
            return false;
        };
        if at == 0 || at >= s.refs.len() {
            return false;
        }
        let r = s.refs.remove(at);
        s.refs.insert(0, r);
        self.save(id);
        true
    }

    /// The members at `a` and `b` in stack `id`'s references traded
    /// places. True when they did.
    pub(crate) fn swap(&mut self, id: &str, a: usize, b: usize) -> bool {
        let Some(s) = self.stack_mut(id) else {
            return false;
        };
        if a == b || a.max(b) >= s.refs.len() {
            return false;
        }
        s.refs.swap(a, b);
        self.save(id);
        true
    }

    /// The members at `at` in stack `id`'s references out of it; the
    /// stack goes when fewer than two are left. How many came out.
    pub(crate) fn remove_at(&mut self, id: &str, at: &[usize]) -> usize {
        let Some(s) = self.stack_mut(id) else {
            return 0;
        };
        let before = s.refs.len();
        let mut i = 0;
        s.refs.retain(|_| {
            i += 1;
            !at.contains(&(i - 1))
        });
        let n = before - s.refs.len();
        if n > 0 {
            self.settle(&BTreeSet::from([id.to_string()]));
        }
        n
    }

    /// Stack `id` open, or closed.
    pub(crate) fn set_open(&mut self, id: &str, open: bool) -> bool {
        let Some(s) = self.stack_mut(id) else {
            return false;
        };
        if s.open == open {
            return false;
        }
        s.open = open;
        self.save(id);
        true
    }

    /// The files at `paths` (as the index keys them) gone from their
    /// folder by the window's own hand, deleted or moved out: every
    /// frame of each leaves its stack. True when a stack changed.
    pub(crate) fn left(&mut self, paths: &[PathBuf]) -> bool {
        let hints: HashSet<String> = paths.iter().map(|p| hint_of(p)).collect();
        if !hints.iter().any(|h| self.by_hint.contains_key(h)) {
            return false;
        }
        let changed = take_out(&mut self.list, |r| hints.contains(&r.hint));
        self.settle(&changed);
        !changed.is_empty()
    }

    /// What an index pass found, carried into the members ([`follow`]).
    /// True when a stack changed.
    pub(crate) fn heal(&mut self, found: Found<'_>) -> bool {
        let changed = follow(&mut self.list, found);
        if changed.is_empty() {
            return false;
        }
        for id in &changed {
            tracing::info!("stack {id}: its members followed the index's pass");
        }
        self.settle(&changed);
        true
    }
}

/// A stack as the list has it: its place in the store, its members
/// that are listed (their file listed, their version on the sidecar),
/// each once, in its order, the top first; and whether it is open.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Listed {
    pub(crate) id: String,
    pub(crate) members: Vec<Cell>,
    /// Each member's place among the stack's references.
    pub(crate) refs: Vec<usize>,
    pub(crate) open: bool,
}

/// The path file `file` is kept at in a stack: as the index keys it.
/// The list of a view of the index is in those paths already; a folder
/// listed from the disk is asked its own once a session; a frame the
/// window follows on an archive's copy is its local file's.
pub(crate) fn hint_of_file(st: &State, file: usize) -> Option<String> {
    let path = st.files.get(file)?;
    let path = crate::sync::local_of(st, path).unwrap_or(path);
    if st.views.view.lists_rows() {
        return Some(hint_of(path));
    }
    Some(hint_of_path(st, path))
}

/// [`hint_of_file`] for a path that is not the list's own, a file just
/// written beside one of them: always as the index keys its folder,
/// whatever the view, so a folder reached through a link is named as
/// the stacks name it from any view.
pub(crate) fn hint_of_path(st: &State, path: &Path) -> String {
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return hint_of(path);
    };
    let mut canon = st.views.stacks.canon.borrow_mut();
    let key = canon
        .entry(folder.to_path_buf())
        .or_insert_with(|| greycard_library::key_folder(folder));
    hint_of(&key.join(name))
}

/// The stacks the list shows: each with at least two members listed,
/// in the order of the store. None while a collection is the list.
pub(crate) fn listed(st: &State) -> Vec<Listed> {
    let store = &st.views.stacks;
    if store.list.is_empty() || st.views.collection_frames.is_some() {
        return Vec::new();
    }
    let mut touched: BTreeSet<usize> = BTreeSet::new();
    let mut file_at: HashMap<String, usize> = HashMap::new();
    for f in 0..st.files.len() {
        let Some(hint) = hint_of_file(st, f) else {
            continue;
        };
        if let Some(at) = store.by_hint.get(&hint) {
            touched.extend(at.iter().copied());
            file_at.insert(hint, f);
        }
    }
    // The library's rule, the command line's too: a stack none of whose
    // members is listed claims nothing, so the stacks touched suffice.
    let place = |r: &Reference| -> Option<Cell> {
        let file = *file_at.get(&r.hint)?;
        if let Some(v) = r.version.as_deref()
            && st
                .sidecars
                .get(file)
                .is_none_or(|sc| sc.version(v).is_none())
        {
            return None;
        }
        Some(Cell {
            file,
            version: r.version.as_deref().map(Arc::from),
        })
    };
    greycard_library::stacks::shown(touched.into_iter().map(|i| (i, &store.list[i])), &place)
        .into_iter()
        .map(|s| Listed {
            id: store.list[s.at].id.clone(),
            members: s.members,
            refs: s.refs,
            open: s.open,
        })
        .collect()
}

/// The cells `natural` (each file's own and its versions, in order)
/// with the stacks `listed` laid over them: a stack where its top
/// stands, its other members after it when it is open and nowhere when
/// it is closed.
pub(crate) fn arrange(natural: Vec<Cell>, listed: &[Listed]) -> Vec<Cell> {
    if listed.is_empty() {
        return natural;
    }
    let mut at: HashMap<&Cell, (usize, usize)> = HashMap::new();
    for (s, l) in listed.iter().enumerate() {
        for (i, m) in l.members.iter().enumerate() {
            at.insert(m, (s, i));
        }
    }
    let mut out = Vec::with_capacity(natural.len());
    for c in &natural {
        match at.get(c) {
            None => out.push(c.clone()),
            Some(&(s, 0)) => {
                out.push(c.clone());
                if listed[s].open {
                    out.extend(listed[s].members[1..].iter().cloned());
                }
            }
            Some(_) => {}
        }
    }
    out
}

/// The versions the list wants of file `file`, a member of a stack the
/// cells were last made with (`Views::stacks_listed`): the stacks that
/// hold it laid over their files alone, as the sidecars are now (a
/// member whose version a read took out is none). A version a read
/// brought that is a member stands as a plain one until the cells are
/// made again, which its own difference asks for.
pub(crate) fn wanted_of_file(st: &State, file: usize) -> Vec<Option<Arc<str>>> {
    let has = |c: &Cell| match c.version.as_deref() {
        None => true,
        Some(v) => st
            .sidecars
            .get(c.file)
            .is_some_and(|s| s.version(v).is_some()),
    };
    let stacks: Vec<Listed> = st
        .views
        .stacks_listed
        .iter()
        .filter(|l| l.members.iter().any(|m| m.file == file))
        .map(|l| {
            let (members, refs) = l
                .members
                .iter()
                .zip(&l.refs)
                .filter(|(m, _)| has(m))
                .map(|(m, r)| (m.clone(), *r))
                .unzip();
            Listed {
                members,
                refs,
                ..l.clone()
            }
        })
        .filter(|l| l.members.len() >= 2)
        .collect();
    let files: BTreeSet<usize> = std::iter::once(file)
        .chain(stacks.iter().flat_map(|l| l.members.iter().map(|m| m.file)))
        .collect();
    let natural: Vec<Cell> = files
        .iter()
        .flat_map(|&f| {
            std::iter::once(Cell {
                file: f,
                version: None,
            })
            .chain(st.sidecars.get(f).into_iter().flat_map(move |s| {
                s.versions.iter().map(move |v| Cell {
                    file: f,
                    version: Some(Arc::from(v.id.as_str())),
                })
            }))
        })
        .collect();
    arrange(natural, &stacks)
        .into_iter()
        .filter(|c| c.file == file)
        .map(|c| c.version)
        .collect()
}

/// The files a closed stack keeps out of the list, every frame of
/// them behind a top, by file: what the filter's counts leave out, so a
/// chip counts the frames it would show. None when no stack is listed.
pub(crate) fn behind(st: &State) -> Option<Vec<bool>> {
    if st.views.stacks_listed.is_empty() || st.views.collection_frames.is_some() {
        return None;
    }
    let mut out = vec![true; st.files.len()];
    for c in &st.cells {
        if let Some(b) = out.get_mut(c.file) {
            *b = false;
        }
    }
    Some(out)
}

/// Whether `cells` stand as `versions::cells_of` makes them, some left
/// out: the files in order, each file's cells together, its own first.
pub(crate) fn in_order(cells: &[Cell]) -> bool {
    cells
        .windows(2)
        .all(|w| w[0].file < w[1].file || (w[0].file == w[1].file && w[1].version.is_some()))
}

/// Each file's cells in `cells`, by file, for `files` files, when the
/// cells are not [`in_order`]: what the lookups by file read then.
pub(crate) fn by_file(cells: &[Cell], files: usize) -> Option<Vec<Vec<usize>>> {
    if in_order(cells) {
        return None;
    }
    let mut out = vec![Vec::new(); files];
    for (c, cell) in cells.iter().enumerate() {
        if let Some(of) = out.get_mut(cell.file) {
            of.push(c);
        }
    }
    Some(out)
}

/// What a cell of a stack wears: how many frames the stack shows, the
/// cell's place in it from 1, the top's, and whether it is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Mark {
    pub(crate) count: usize,
    pub(crate) place: usize,
    pub(crate) open: bool,
}

/// The marks of the cells of the stacks `listed`: a closed stack's
/// top, and every member of an open one.
pub(crate) fn marks(listed: &[Listed]) -> HashMap<Cell, Mark> {
    let mut out = HashMap::new();
    for l in listed {
        for (i, m) in l.members.iter().enumerate() {
            if i == 0 || l.open {
                out.insert(
                    m.clone(),
                    Mark {
                        count: l.members.len(),
                        place: i + 1,
                        open: l.open,
                    },
                );
            }
        }
    }
    out
}

/// The stack cell `c` is a member of in the list, and its place in it
/// from 0, when it is one.
pub(crate) fn stack_of(st: &State, c: usize) -> Option<(Listed, usize)> {
    let cell = st.cell(c)?;
    listed(st).into_iter().find_map(|l| {
        let at = l.members.iter().position(|m| m == cell)?;
        Some((l, at))
    })
}

/// The files `gone` (by their number in the list) deleted or moved out
/// of their folder by the window: each leaves its stack, before the
/// list forgets where they were. True when a stack changed.
pub(crate) fn left_files(st: &mut State, gone: &[usize]) -> bool {
    if st.views.stacks.list.is_empty() && !st.culling.tags.any() {
        return false;
    }
    let paths: Vec<PathBuf> = gone
        .iter()
        .filter_map(|&f| hint_of_file(st, f))
        .map(PathBuf::from)
        .collect();
    let hints: HashSet<String> = paths.iter().map(|p| hint_of(p)).collect();
    st.culling.tags.left(|r| hints.contains(&r.hint));
    st.views.stacks.left(&paths)
}

/// What an index pass found, carried into the stacks and into the undo's
/// steps. True when a stack changed.
pub(crate) fn found(st: &mut State, found: Found<'_>) -> bool {
    st.culling.tags.follow(found);
    st.views.stacks.heal(found)
}

/// Version `id` of file `file` deleted by the window: it leaves its
/// stack, as a frame deleted does. True when a stack changed.
pub(crate) fn version_left(st: &mut State, file: usize, id: &str) -> bool {
    let Some(hint) = hint_of_file(st, file) else {
        return false;
    };
    let frame = (hint, Some(id.to_string()));
    st.culling.tags.left(|r| frame_of(r) == frame);
    st.views.stacks.drop_frames(&HashSet::from([frame]))
}

/// The folder of file `file` as a stack keeps it, for the rule that a
/// stack is of one: a frame followed on an archive's copy is its local
/// file's.
pub(crate) fn folder_of(st: &State, file: usize) -> Option<PathBuf> {
    PathBuf::from(hint_of_file(st, file)?)
        .parent()
        .map(Path::to_path_buf)
}

#[cfg(test)]
mod timing;

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use greycard_library::Rehash;
    use greycard_library::stacks::{file_of, read_stack};

    use super::*;

    fn cell(file: usize, version: Option<&str>) -> Cell {
        Cell {
            file,
            version: version.map(Arc::from),
        }
    }

    fn r(path: &str, version: Option<&str>) -> Reference {
        Reference {
            hash: format!("h-{path}"),
            hint: path.into(),
            version: version.map(str::to_string),
        }
    }

    /// Closed, a stack is its top where the top stands; open, its
    /// members follow the top in the stack's order; a cell of no stack
    /// stays where it is.
    #[test]
    fn a_stack_is_laid_over_the_list_closed_and_open() {
        let natural = vec![
            cell(0, None),
            cell(1, None),
            cell(1, Some("v")),
            cell(2, None),
            cell(3, None),
        ];
        let mut stack = Listed {
            id: "s".into(),
            members: vec![cell(2, None), cell(0, None), cell(1, Some("v"))],
            refs: vec![0, 1, 2],
            open: false,
        };
        let closed = arrange(natural.clone(), std::slice::from_ref(&stack));
        assert_eq!(closed, [cell(1, None), cell(2, None), cell(3, None)]);
        assert!(in_order(&closed));
        stack.open = true;
        let open = arrange(natural.clone(), std::slice::from_ref(&stack));
        assert_eq!(
            open,
            [
                cell(1, None),
                cell(2, None),
                cell(0, None),
                cell(1, Some("v")),
                cell(3, None)
            ]
        );
        assert!(!in_order(&open));
        assert!(in_order(&natural));
        // The marks: the top alone closed, each member open.
        let m = marks(std::slice::from_ref(&stack));
        assert_eq!(m.len(), 3);
        assert_eq!(
            m[&cell(0, None)],
            Mark {
                count: 3,
                place: 2,
                open: true
            }
        );
        stack.open = false;
        let m = marks(std::slice::from_ref(&stack));
        assert_eq!(m.len(), 1);
        assert_eq!(m[&cell(2, None)].place, 1);
    }

    /// Many made in one ask: a frame leaves the stack it was in, and the
    /// lookup finds each, by its place in the list as sorted.
    #[test]
    fn many_stacks_are_made_and_unmade_at_once() {
        let mut store = Store::default();
        let old = store.make(vec![r("/s/0-0", None), r("/s/x", None), r("/s/y", None)]);
        let many = (0..50).map(|i| {
            let hint = |j: usize| format!("/s/{i}-{j}");
            (0..3).map(|j| r(&hint(j), None)).collect()
        });
        let ids = store.make_all(many.collect()).0;
        assert_eq!((ids.len(), store.list.len()), (50, 51));
        assert_eq!(store.stack(&old).unwrap().refs.len(), 2, "a frame left it");
        assert_eq!(store.by_hint.len(), 152);
        for id in &ids {
            let at = store.by_hint[&store.stack(id).unwrap().refs[0].hint][0];
            assert_eq!(&store.list[at].id, id);
        }
        store.unstack_all(ids.iter().map(String::as_str));
        assert_eq!(store.list.len(), 1);
        assert_eq!(store.by_hint.len(), 2);
    }

    /// The store: a frame is in one stack, so a new stack takes it from
    /// the one it was in; a stack down to one member goes with its
    /// file; the top moves; a frame deleted leaves; a pass's move and
    /// rewrite carry the references.
    #[test]
    fn the_store_keeps_a_frame_in_one_stack_and_drops_a_stack_of_one() {
        let dir = crate::testing::scratch_dir("stacks-store");
        let mut store = Store::load(dir.to_path_buf());
        let first = store.make(vec![r("/s/a", None), r("/s/b", None), r("/s/c", None)]);
        assert!(file_of(&dir, &first).exists());
        // b and d into a second: the first keeps a and c.
        let second = store.make(vec![r("/s/b", None), r("/s/d", None)]);
        assert_eq!(store.stack(&first).unwrap().refs.len(), 2);
        assert_eq!(store.by_hint["/s/b"].len(), 1);
        // c out of the first: one left, no stack.
        assert_eq!(store.remove_at(&first, &[1]), 1, "a and c left; c at 1");
        assert!(store.stack(&first).is_none());
        assert!(!file_of(&dir, &first).exists());
        // The top.
        assert!(store.set_top_at(&second, 1));
        assert!(!store.set_top_at(&second, 0), "on top already");
        assert_eq!(store.stack(&second).unwrap().refs[0].hint, "/s/d");
        assert!(store.set_open(&second, true));
        assert!(!store.set_open(&second, true));
        // Read back as written.
        let back = Store::load(dir.to_path_buf());
        assert_eq!(back.list, store.list);
        // A pass found d renamed in its folder and b rewritten.
        let third = store.make(vec![r("/s/e", None), r("/s/f", None), r("/s/g", None)]);
        assert!(store.heal(Found {
            moved: &[(PathBuf::from("/s/d"), PathBuf::from("/s/d2"))],
            folders: &[],
            rehashed: &[Rehash {
                path: PathBuf::from("/s/b"),
                old: "h-/s/b".into(),
                new: "new".into()
            }]
        }));
        let s = store.stack(&second).unwrap();
        assert_eq!(s.refs[0].hint, "/s/d2");
        assert_eq!(s.refs[1].hash, "new");
        assert!(store.by_hint.contains_key("/s/d2"));
        // g moved to another folder: it leaves its stack.
        assert!(store.heal(Found {
            moved: &[(PathBuf::from("/s/g"), PathBuf::from("/t/g"))],
            folders: &[],
            rehashed: &[],
        }));
        let hints: Vec<&str> = store
            .stack(&third)
            .unwrap()
            .refs
            .iter()
            .map(|r| r.hint.as_str())
            .collect();
        assert_eq!(hints, ["/s/e", "/s/f"]);
        // The folder renamed: every member in it follows, by name; one
        // in a folder under it is that folder's to follow.
        let fourth = store.make(vec![r("/s/h", None), r("/s/i", None)]);
        let fifth = store.make(vec![r("/s/in/j", None), r("/s/in/k", None)]);
        assert!(store.heal(Found {
            moved: &[],
            folders: &[(PathBuf::from("/s"), PathBuf::from("/u"))],
            rehashed: &[],
        }));
        // A hint after a rename is joined by the platform, so the
        // expected ones are too (a backslash on Windows).
        let at = |folder: &str, name: &str| hint_of(&PathBuf::from(folder).join(name));
        let hints = |store: &Store, id: &str| -> Vec<String> {
            store
                .stack(id)
                .unwrap()
                .refs
                .iter()
                .map(|r| r.hint.clone())
                .collect()
        };
        assert_eq!(hints(&store, &fourth), [at("/u", "h"), at("/u", "i")]);
        assert_eq!(hints(&store, &fifth), ["/s/in/j", "/s/in/k"]);
        assert_eq!(hints(&store, &second), [at("/u", "d2"), at("/u", "b")]);
        assert!(store.by_hint.contains_key(&at("/u", "h")));
        assert_eq!(Store::load(dir.to_path_buf()).list, store.list, "written");
        assert!(!store.heal(Found {
            moved: &[],
            folders: &[(PathBuf::from("/s"), PathBuf::from("/u"))],
            rehashed: &[],
        }));
        assert!(store.unstack(&fourth));
        assert!(store.unstack(&fifth));
        // Carried onto a frame another stack holds, it leaves its own.
        let sixth = store.make(vec![r("/v/m", None), r("/v/n", None), r("/v/o", None)]);
        let seventh = store.make(vec![r(&at("/w", "m"), None), r(&at("/w", "p"), None)]);
        assert!(store.heal(Found {
            moved: &[],
            folders: &[(PathBuf::from("/v"), PathBuf::from("/w"))],
            rehashed: &[],
        }));
        assert_eq!(hints(&store, &sixth), [at("/w", "n"), at("/w", "o")]);
        assert_eq!(hints(&store, &seventh), [at("/w", "m"), at("/w", "p")]);
        assert!(store.unstack(&sixth));
        assert!(store.unstack(&seventh));
        let hints: Vec<&str> = store
            .stack(&third)
            .unwrap()
            .refs
            .iter()
            .map(|r| r.hint.as_str())
            .collect();
        assert_eq!(hints, [at("/u", "e"), at("/u", "f")]);
        // e deleted by the window: one left, no stack.
        assert!(!store.left(&[PathBuf::from("/nowhere")]));
        assert!(store.left(&[PathBuf::from("/u").join("e")]));
        assert!(store.stack(&third).is_none());
        assert!(store.unstack(&second));
        assert!(store.list.is_empty());
        assert!(Store::load(dir.to_path_buf()).list.is_empty());
        crate::testing::remove_dir_retry(&dir);
    }

    /// A member renamed in its folder to a name another stack holds
    /// (that file deleted, and this one given its name) leaves its own
    /// stack: a frame is in one. Two that trade names keep their stacks.
    #[test]
    fn a_member_renamed_to_a_name_another_stack_holds_leaves_its_own() {
        let dir = crate::testing::scratch_dir("stacks-rename");
        let mut store = Store::load(dir.to_path_buf());
        let first = store.make(vec![r("/s/a", None), r("/s/b", None), r("/s/c", None)]);
        let second = store.make(vec![r("/s/x", None), r("/s/y", None)]);
        let hints = |store: &Store, id: &str| -> Vec<String> {
            let refs = &store.stack(id).unwrap().refs;
            refs.iter().map(|r| r.hint.clone()).collect()
        };
        let renamed = |from: &str, to: &str| (PathBuf::from(from), PathBuf::from(to));
        assert!(store.heal(Found {
            moved: &[renamed("/s/a", "/s/x")],
            folders: &[],
            rehashed: &[],
        }));
        assert_eq!(hints(&store, &first), ["/s/b", "/s/c"]);
        assert_eq!(hints(&store, &second), ["/s/x", "/s/y"]);
        assert_eq!(store.by_hint["/s/x"].len(), 1, "in one stack");
        assert!(store.heal(Found {
            moved: &[renamed("/s/b", "/s/y"), renamed("/s/y", "/s/b")],
            folders: &[],
            rehashed: &[],
        }));
        assert_eq!(hints(&store, &first), ["/s/y", "/s/c"]);
        assert_eq!(hints(&store, &second), ["/s/x", "/s/b"]);
        assert_eq!(Store::load(dir.to_path_buf()).list, store.list, "written");
        crate::testing::remove_dir_retry(&dir);
    }

    /// A stack's file changed on disk since it was read: gone (another
    /// editor unstacked it), the stack goes here too and is not written
    /// back; a later build's is never written over; one broken by hand
    /// is kept as `.json.bad` before ours goes over it.
    #[test]
    fn a_file_changed_on_disk_is_taken_as_it_stands() {
        let dir = crate::testing::scratch_dir("stacks-disk");
        let mut store = Store::load(dir.to_path_buf());
        let gone = store.make(vec![r("/s/a", None), r("/s/b", None)]);
        std::fs::remove_file(file_of(&dir, &gone)).unwrap();
        store.set_open(&gone, true);
        assert!(store.stack(&gone).is_none());
        assert!(!store.by_hint.contains_key("/s/a"));
        assert!(!file_of(&dir, &gone).exists(), "not written back");

        let later = store.make(vec![r("/s/c", None), r("/s/d", None)]);
        let text = r#"{"version": 9, "refs": []}"#;
        std::fs::write(file_of(&dir, &later), text).unwrap();
        store.set_open(&later, true);
        assert_eq!(
            std::fs::read_to_string(file_of(&dir, &later)).unwrap(),
            text
        );

        let broken = store.make(vec![r("/s/e", None), r("/s/f", None)]);
        std::fs::write(file_of(&dir, &broken), "{").unwrap();
        store.set_open(&broken, true);
        let aside = file_of(&dir, &broken).with_extension("json.bad");
        assert_eq!(std::fs::read_to_string(aside).unwrap(), "{");
        assert!(read_stack(&file_of(&dir, &broken)).unwrap().open);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A store and the session's undo over it, as the window has them.
    struct Undoing {
        store: Store,
        tags: crate::tags::History,
        dir: crate::testing::Scratch,
    }

    impl Undoing {
        fn new(what: &str) -> Undoing {
            let dir = crate::testing::scratch_dir(what);
            Undoing {
                store: Store::load(dir.to_path_buf()),
                tags: Default::default(),
                dir,
            }
        }

        fn stack(&mut self, stacks: &[&[&str]]) -> Vec<String> {
            let refs = |hints: &&[&str]| hints.iter().map(|h| r(h, None)).collect();
            let (ids, step) = self.store.make_all(stacks.iter().map(refs).collect());
            self.tags.record(step);
            ids
        }

        fn unstack(&mut self, ids: &[&String]) {
            let step = self.store.unstack_all(ids.iter().map(|id| id.as_str()));
            self.tags.record(step);
        }

        /// An undo, or a redo: whether it did anything.
        fn step(&mut self, back: bool) -> bool {
            let step = if back {
                self.tags.undo()
            } else {
                self.tags.redo()
            };
            let Some(crate::tags::Step::Stacks(step)) = step else {
                panic!("no step");
            };
            let turned = self.store.step_back(&step);
            self.tags.renamed(&turned.renamed);
            !turned.changed.is_empty()
        }

        fn found(&mut self, found: Found<'_>) {
            self.tags.follow(found);
            self.store.heal(found);
        }

        fn deleted(&mut self, path: &str) {
            self.tags.left(|r| r.hint == path);
            self.store.left(&[PathBuf::from(path)]);
        }

        /// Each stack's members by their paths, in order.
        fn stacks(&self) -> Vec<Vec<String>> {
            let hints = |s: &Stack| s.refs.iter().map(|r| r.hint.clone()).collect();
            let mut out: Vec<Vec<String>> = self.store.list.iter().map(hints).collect();
            out.sort();
            out
        }

        /// The stacks' files, whole, whatever their names; the store in
        /// memory is what they say.
        fn files(&self) -> Vec<String> {
            assert_eq!(Store::load(self.dir.to_path_buf()).list, self.store.list);
            let mut out: Vec<String> = std::fs::read_dir(&*self.dir)
                .unwrap()
                .map(|e| std::fs::read_to_string(e.unwrap().path()).unwrap())
                .collect();
            out.sort();
            out
        }

        fn end(self) {
            crate::testing::remove_dir_retry(&self.dir);
        }
    }

    /// Unstack taken back leaves the files byte for byte as they were
    /// (each stack's order and top, open or closed, a version among the
    /// members, when it was made), made again leaves none, and so for as
    /// many times as it is asked. A stack comes back under a new id.
    #[test]
    fn an_unstack_undone_leaves_every_file_as_it_was() {
        let mut u = Undoing::new("undo-unstack");
        let mut ids = u.stack(&[&["/s/a", "/s/b", "/s/c"], &["/s/d", "/s/e"]]);
        let version = vec![r("/s/f", Some("v")), r("/s/f", None)];
        ids.push(u.store.make(version));
        u.store.set_top_at(&ids[0], 2);
        u.store.set_open(&ids[1], true);
        let kept = u.store.make(vec![r("/s/x", None), r("/s/y", None)]);
        let was = u.files();
        u.unstack(&ids.iter().collect::<Vec<_>>());
        let left = u.files();
        assert_eq!(left.len(), 1);
        for _ in 0..3 {
            assert!(u.step(true));
            assert_eq!(u.files(), was);
            assert!(ids.iter().all(|id| u.store.stack(id).is_none()));
            assert!(u.store.stack(&kept).is_some());
            assert_eq!(u.store.by_hint.len(), 8);
            assert!(u.step(false));
            assert_eq!(u.files(), left);
        }
        u.end();
    }

    /// Many stacks made at once are one step: undone, the files are as
    /// they were; made again, as the action left them.
    #[test]
    fn many_stacks_made_are_undone_as_one_step() {
        let mut u = Undoing::new("undo-many");
        let hand = u.store.make(vec![r("/s/x", None), r("/s/y", None)]);
        u.store.set_open(&hand, true);
        let was = u.files();
        let names: Vec<[String; 3]> = (0..200)
            .map(|i| std::array::from_fn(|j| format!("/s/{i}-{j}")))
            .collect();
        let refs = names
            .iter()
            .map(|n| n.iter().map(|h| r(h, None)).collect())
            .collect();
        let (_, step) = u.store.make_all(refs);
        u.tags.record(step);
        let made = u.files();
        assert_eq!(made.len(), 201);
        for _ in 0..2 {
            assert!(u.step(true));
            assert_eq!(u.files(), was);
            assert!(u.step(false));
            assert_eq!(u.files(), made);
        }
        assert!(u.step(true));
        assert!(u.tags.undo().is_none(), "one step");
        u.end();
    }

    /// Stack over frames of stacks made by hand: one is left short of
    /// them and one goes. Undone, both are as they were, order, top,
    /// and open; made again, as the action left them. The one that
    /// stayed all along has its revisions go on, which a copy carried
    /// beside its frames is told by; the rest of its file is as it was.
    #[test]
    fn a_stack_undone_gives_the_frames_back_to_the_stacks_they_were_in() {
        let mut u = Undoing::new("undo-taken");
        let short = u
            .store
            .make(["/s/a", "/s/b", "/s/c", "/s/d"].map(|h| r(h, None)).into());
        let gone = u.store.make(vec![r("/s/e", None), r("/s/f", None)]);
        u.store.set_open(&short, true);
        u.store.set_open(&gone, true);
        let held = |u: &Undoing| {
            let mut all: Vec<_> = (u.store.list.iter())
                .map(|s| (s.made, s.open, s.refs.clone()))
                .collect();
            all.sort_by(|a, b| a.2[0].hint.cmp(&b.2[0].hint));
            all
        };
        let gone_was = std::fs::read_to_string(file_of(&u.dir, &gone)).unwrap();
        let was = held(&u);
        u.stack(&[&["/s/b", "/s/e", "/s/z", "/s/a"]]);
        let left = held(&u);
        assert_eq!(
            u.stacks(),
            [vec!["/s/b", "/s/e", "/s/z", "/s/a"], vec!["/s/c", "/s/d"]]
        );
        for _ in 0..2 {
            let revs = u.store.stack(&short).unwrap().lineage.revs.len();
            assert!(u.step(true));
            assert_eq!(held(&u), was);
            assert!(u.files().contains(&gone_was));
            assert!(u.store.stack(&short).unwrap().lineage.revs.len() > revs);
            assert!(u.step(false));
            assert_eq!(held(&u), left);
        }
        u.end();
    }

    /// Two steps, the second over a stack the first made: the ids the
    /// undo gives are followed down the history and up again.
    #[test]
    fn steps_over_a_stack_put_back_find_it() {
        let mut u = Undoing::new("undo-chain");
        let ids = u.stack(&[&["/s/a", "/s/b"]]);
        let was = u.files();
        u.unstack(&[&ids[0]]);
        for _ in 0..2 {
            assert!(u.step(true));
            assert_eq!(u.files(), was);
            assert!(u.step(true));
            assert!(u.files().is_empty());
            assert!(u.step(false));
            assert_eq!(u.files(), was);
            assert!(u.step(false));
            assert!(u.files().is_empty());
        }
        u.end();
    }

    /// A frame another stack took since is that stack's: the undo leaves
    /// it there, and puts the rest back.
    #[test]
    fn an_undo_steals_no_frame_from_a_stack_made_since() {
        let mut u = Undoing::new("undo-restacked");
        let ids = u.stack(&[&["/s/a", "/s/b", "/s/c"], &["/s/d", "/s/e"]]);
        u.unstack(&[&ids[0], &ids[1]]);
        u.store.make(vec![r("/s/b", None), r("/s/x", None)]);
        u.store.make(vec![r("/s/e", None), r("/s/y", None)]);
        assert!(u.step(true));
        assert_eq!(
            u.stacks(),
            [["/s/a", "/s/c"], ["/s/b", "/s/x"], ["/s/e", "/s/y"]]
        );
        // The redo takes apart what the undo put back, and no more.
        assert!(u.step(false));
        assert_eq!(u.stacks(), [["/s/b", "/s/x"], ["/s/e", "/s/y"]]);
        // Nothing left to put back: nothing done.
        u.store.make(vec![r("/s/a", None), r("/s/z", None)]);
        assert!(!u.step(true));
        u.end();
    }

    /// A frame deleted since comes back in no stack, whichever way it
    /// went, and a stack with one frame left of it is none.
    #[test]
    fn an_undo_brings_back_no_frame_deleted_since() {
        let mut u = Undoing::new("undo-deleted");
        let ids = u.stack(&[&["/s/a", "/s/b", "/s/c"], &["/s/d", "/s/e"]]);
        u.unstack(&[&ids[0], &ids[1]]);
        u.deleted("/s/b");
        u.deleted("/s/e");
        assert!(u.step(true));
        assert_eq!(u.stacks(), [["/s/a", "/s/c"]]);
        // Deleted out of the stack that took it: the frame it was taken
        // with goes back to where it was.
        let mut u2 = Undoing::new("undo-deleted-taken");
        u2.store.make(vec![r("/s/a", None), r("/s/b", None)]);
        u2.stack(&[&["/s/a", "/s/c"]]);
        u2.deleted("/s/c");
        assert!(u2.stacks().is_empty());
        assert!(u2.step(true));
        assert_eq!(u2.stacks(), [["/s/a", "/s/b"]]);
        u.end();
        u2.end();
    }

    /// Frames renamed, rewritten, or moved with their folder since go
    /// back as they are now; one moved to another folder does not.
    #[test]
    fn an_undo_follows_the_files_moved_since() {
        let mut u = Undoing::new("undo-moved");
        let ids = u.stack(&[&["/s/a", "/s/b", "/s/c"], &["/s/d", "/s/e", "/s/f"]]);
        u.unstack(&[&ids[0], &ids[1]]);
        assert!(u.store.list.is_empty());
        let moved = |from: &str, to: &str| (PathBuf::from(from), PathBuf::from(to));
        u.found(Found {
            moved: &[moved("/s/a", "/s/a2"), moved("/s/e", "/t/e")],
            folders: &[],
            rehashed: &[Rehash {
                path: PathBuf::from("/s/b"),
                old: "h-/s/b".into(),
                new: "new".into(),
            }],
        });
        u.found(Found {
            moved: &[],
            folders: &[moved("/s", "/u")],
            rehashed: &[],
        });
        assert!(u.step(true));
        let at = |name: &str| hint_of(&PathBuf::from("/u").join(name));
        assert_eq!(
            u.stacks(),
            [vec![at("a2"), at("b"), at("c")], vec![at("d"), at("f")]]
        );
        assert!((u.store.list.iter()).any(|s| s.refs.iter().any(|r| r.hash == "new")));
        // Renamed between the undo and the redo.
        u.found(Found {
            moved: &[(at("b").into(), at("b2").into())],
            folders: &[],
            rehashed: &[],
        });
        assert!(u.step(false));
        assert!(u.stacks().is_empty(), "{:?}", u.stacks());
        u.end();
    }

    /// The stack an action made changed by hand since: a new top is
    /// still its stack, taken apart; a frame taken out by hand stays
    /// out, and one put in by hand stays in. A stack the action left
    /// short, taken apart by hand since, stays gone.
    #[test]
    fn an_undo_leaves_what_was_done_by_hand_since() {
        let mut u = Undoing::new("undo-by-hand");
        let first = u
            .store
            .make(["/s/a", "/s/b", "/s/c"].map(|h| r(h, None)).into());
        let made = u.stack(&[&["/s/c", "/s/d", "/s/e"]]).remove(0);
        u.store.set_top_at(&made, 2);
        // d out of the new stack, and f and g in.
        let d = |s: &Stack| s.refs.iter().position(|r| r.hint == "/s/d").unwrap();
        let at = d(u.store.stack(&made).unwrap());
        u.store.remove_at(&made, &[at]);
        u.store.stack_beside(r("/s/e", None), r("/s/f", None));
        u.store.stack_beside(r("/s/e", None), r("/s/g", None));
        assert!(u.step(true));
        assert_eq!(
            u.stacks(),
            [vec!["/s/a", "/s/b", "/s/c"], vec!["/s/g", "/s/f"]]
        );
        u.end();

        // Its order changed by hand since: kept, the frame back at the end.
        let mut u = Undoing::new("undo-by-hand-order");
        let short = u
            .store
            .make(["/s/a", "/s/b", "/s/c"].map(|h| r(h, None)).into());
        u.stack(&[&["/s/a", "/s/d"]]);
        u.store.set_top_at(&short, 1);
        assert!(u.step(true));
        assert_eq!(u.stacks(), [["/s/c", "/s/b", "/s/a"]]);
        u.end();

        let mut u = Undoing::new("undo-by-hand-gone");
        let hints = ["/s/a", "/s/b", "/s/c", "/s/d"].map(|h| r(h, None));
        let short = u.store.make(hints.into());
        u.stack(&[&["/s/a", "/s/b", "/s/e"]]);
        assert!(u.store.unstack(&short));
        assert!(u.step(true));
        assert!(u.stacks().is_empty(), "{:?}", u.stacks());
        u.end();
        drop(first);
    }

    /// A few thousand actions, undos, redos, renames, deletions, and
    /// moves in no order, the files written on the thread: a frame is
    /// never in two stacks, nor a stack left with one; the list and a
    /// fresh read of the files agree at every stop; an undo straight
    /// after its action gives the groups back; and the files as they
    /// stand at any moment, writes still queued, all read.
    #[test]
    fn the_files_end_as_the_list_does_whatever_is_done() {
        for seed in 1..=4u64 {
            random_walk(seed, 1500);
        }
    }

    fn random_walk(seed: u64, turns: usize) {
        let mut rng = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut n = move |most: usize| -> usize {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            (rng >> 16) as usize % most
        };
        let mut u = Undoing::new("undo-walk");
        u.store = std::mem::take(&mut u.store).threaded(|| {});
        let at = u.dir.to_path_buf();
        let mut frames: Vec<String> = (0..24).map(|i| format!("/s/{i}")).collect();
        let mut named = frames.len();
        for turn in 0..turns {
            let was = u.stacks();
            let steps = |u: &Undoing| u.tags.undo_order().is_some();
            match n(16) {
                0..=2 => {
                    // One stack to three, no frame in two of them.
                    let mut left = frames.clone();
                    let mut many: Vec<Vec<String>> = Vec::new();
                    for _ in 0..1 + n(3) {
                        let size = 2 + n(3);
                        if left.len() < size {
                            break;
                        }
                        let take = |left: &mut Vec<String>, i| left.remove(i);
                        many.push(
                            (0..size)
                                .map(|_| {
                                    let i = n(left.len());
                                    take(&mut left, i)
                                })
                                .collect(),
                        );
                    }
                    let many: Vec<Vec<&str>> = many
                        .iter()
                        .map(|m| m.iter().map(String::as_str).collect())
                        .collect();
                    let many: Vec<&[&str]> = many.iter().map(Vec::as_slice).collect();
                    u.stack(&many);
                    if n(3) == 0 {
                        assert!(u.step(true));
                        assert_eq!(u.stacks(), was, "seed {seed}, turn {turn}");
                    }
                }
                3 | 4 if !u.store.list.is_empty() => {
                    let some = 1 + n(3);
                    let ids: Vec<String> = (0..some)
                        .map(|_| u.store.list[n(u.store.list.len())].id.clone())
                        .collect();
                    u.unstack(&ids.iter().collect::<Vec<_>>());
                    if n(3) == 0 {
                        assert!(u.step(true));
                        assert_eq!(u.stacks(), was, "seed {seed}, turn {turn}");
                    }
                }
                5..=7 if steps(&u) => {
                    u.step(true);
                }
                8 | 9 if u.tags.redo_order().is_some() => {
                    u.step(false);
                }
                10 if frames.len() > 6 => {
                    let gone = frames.remove(n(frames.len()));
                    u.deleted(&gone);
                }
                11 => {
                    // Renamed, or moved to another folder.
                    let i = n(frames.len());
                    named += 1;
                    let away = n(3) == 0;
                    let to = format!("/{}/{named}", if away { "t" } else { "s" });
                    let from = std::mem::replace(&mut frames[i], to.clone());
                    u.found(Found {
                        moved: &[(from.into(), to.into())],
                        folders: &[],
                        rehashed: &[],
                    });
                    if away {
                        frames[i] = format!("/s/{named}-new");
                    }
                }
                12 if !u.store.list.is_empty() => {
                    let s = &u.store.list[n(u.store.list.len())];
                    let (id, len) = (s.id.clone(), s.refs.len());
                    match n(3) {
                        0 => drop(u.store.set_top_at(&id, n(len))),
                        1 => drop(u.store.set_open(&id, n(2) == 0)),
                        _ => drop(u.store.remove_at(&id, &[n(len)])),
                    }
                }
                13 => {
                    let (a, b) = (n(frames.len()), n(frames.len()));
                    if a != b {
                        let r = |i: usize| r(&frames[i], None);
                        u.store.stack_beside(r(a), r(b));
                    }
                }
                14 if turn % 5 == 0 => {
                    // As a kill now would leave them.
                    for e in std::fs::read_dir(&at).unwrap().flatten() {
                        let path = e.path();
                        if path.extension().is_some_and(|x| x == "json")
                            && let Ok(text) = std::fs::read(&path)
                        {
                            serde_json::from_slice::<greycard_library::stacks::StackFile>(&text)
                                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                        }
                    }
                }
                _ => {}
            }
            let mut seen = HashSet::new();
            for s in &u.store.list {
                assert!(s.refs.len() > 1, "seed {seed}, turn {turn}: one frame");
                for r in &s.refs {
                    assert!(seen.insert(frame_of(r)), "seed {seed}, turn {turn}: {r:?}");
                    assert!(r.hint.starts_with("/s/"), "moved out: {r:?}");
                    assert!(frames.contains(&r.hint), "gone: {r:?}");
                }
            }
            if turn % 50 == 0 {
                assert!(u.store.wait());
                assert_eq!(Store::load(at.clone()).list, u.store.list, "turn {turn}");
            }
        }
        assert!(u.store.wait());
        u.files();
        assert!(u.store.list.iter().all(|s| s.lineage.revs.len() <= 256));
        u.end();
    }

    /// The disk stops answering: a wait gives it up once nothing has
    /// moved for its limit, the next at once, and the store's drop with
    /// it, so a quit ends, each file the old one, whole, or not there.
    /// Answering again, the queued changes are made whole.
    #[test]
    fn a_wait_on_a_disk_that_does_not_answer_ends() {
        let dir = crate::testing::scratch_dir("undo-hung");
        let mut store = Store::load(dir.to_path_buf()).threaded(|| {});
        let old = store.make(vec![r("/s/a", None), r("/s/b", None)]);
        assert!(store.wait());
        // Queued before the changes, so none can be made, however the
        // threads are scheduled.
        let go = store.files.as_mut().unwrap().hang_by_test();
        store.set_open(&old, true);
        let new = store.make(vec![r("/s/c", None), r("/s/d", None)]);
        let limit = std::time::Duration::from_millis(200);
        let asked = std::time::Instant::now();
        assert!(!store.files.as_ref().unwrap().wait(limit));
        assert!(asked.elapsed() >= limit, "given up early");
        let asked = std::time::Instant::now();
        assert!(!store.wait());
        drop(store);
        assert!(asked.elapsed() < files::STALL, "given up once");
        let open = || read_stack(&file_of(&dir, &old)).unwrap().open;
        assert!(!open(), "the old file, whole");
        assert!(!file_of(&dir, &new).exists());
        drop(go);
        let asked = std::time::Instant::now();
        while read_stack(&file_of(&dir, &new)).is_err() {
            assert!(asked.elapsed().as_secs() < 60);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(open(), "made in the order asked");
        crate::testing::remove_dir_retry(&dir);
    }

    /// The disk refuses a stack's file: the stacks deleted by the same
    /// action keep theirs, so no frame is left in none.
    #[test]
    fn a_refused_write_keeps_the_stacks_it_would_have_replaced() {
        let dir = crate::testing::scratch_dir("undo-refused");
        let mut store = Store::load(dir.to_path_buf());
        let goes = store.make(vec![r("/s/a", None), r("/s/b", None)]);
        let stays = store.make(["/s/c", "/s/d", "/s/e"].map(|h| r(h, None)).into());
        // A folder of the file's name: no file takes its place.
        std::fs::remove_file(file_of(&dir, &stays)).unwrap();
        std::fs::create_dir(file_of(&dir, &stays)).unwrap();
        store.make(["/s/a", "/s/b", "/s/c"].map(|h| r(h, None)).into());
        assert!(store.stack(&goes).is_none());
        assert!(file_of(&dir, &goes).exists());
        crate::testing::remove_dir_retry(&dir);
    }

    /// No file work on the caller's thread: fifty stacks taken apart,
    /// put back, and taken apart again, with the copies carried, are
    /// written by the writer's thread, in the order asked. The same in
    /// place does it here, which is what the count tells.
    #[test]
    fn the_files_are_written_off_the_window_s_thread() {
        let dir = crate::testing::scratch_dir("undo-thread");
        let (collections, shoot) = (dir.join("collections"), dir.join("shoot"));
        std::fs::create_dir_all(&shoot).unwrap();
        let stacks = greycard_library::stacks::dir_in(&collections);
        let refs = || -> Vec<Vec<Reference>> {
            let at = |i: usize, j: usize| hint_of(&shoot.join(format!("{i}-{j}.tif")));
            (0..50)
                .map(|i| (0..2).map(|j| r(&at(i, j), None)).collect())
                .collect()
        };
        let work = |store: &mut Store| -> (usize, u64) {
            let (here, synced) = (files::run_here(), greycard_edit::synced_writes());
            let (ids, made) = store.make_all(refs());
            store.step_back(&made);
            store.step_back(&made.reversed());
            let ids_now: Vec<String> = store.list.iter().map(|s| s.id.clone()).collect();
            assert_eq!(ids_now.len(), ids.len());
            let apart = store.unstack_all(ids_now.iter().map(String::as_str));
            store.step_back(&apart);
            (
                files::run_here() - here,
                greycard_edit::synced_writes() - synced,
            )
        };
        let carrier = || Some(Arc::new(crate::carried::Carrier::start(&collections, None)));
        let mut store = Store::load(stacks.clone()).threaded(|| {});
        store.carrier = carrier();
        assert_eq!(work(&mut store), (0, 0));
        store.wait();
        assert_eq!(Store::load(stacks.clone()).list, store.list);
        assert_eq!(store.list.len(), 50);
        // The carrier's own writes over before the folder goes.
        let carried = |store: &Store| {
            let long = std::time::Duration::from_secs(120);
            assert!(store.carrier.as_ref().unwrap().wait(long));
        };
        carried(&store);
        // Dropped with changes still to write, it waits for them.
        let id = store.list[0].id.clone();
        store.unstack(&id);
        drop(store);
        let mut store = Store::load(stacks);
        assert_eq!(store.list.len(), 49);
        store.carrier = carrier();
        let (here, synced) = work(&mut store);
        assert!(here == 5 && synced > 0, "in place: {here}, {synced}");
        carried(&store);
        drop(store);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A stack whose file another editor took away, found so by the
    /// writer's thread: the window is called, and lets it go.
    #[test]
    fn a_stack_found_gone_by_the_writer_is_let_go() {
        let dir = crate::testing::scratch_dir("undo-lost");
        let called = Arc::new(AtomicBool::new(false));
        let heard = called.clone();
        let mut store =
            Store::load(dir.to_path_buf()).threaded(move || heard.store(true, Ordering::SeqCst));
        let id = store.make(vec![r("/s/a", None), r("/s/b", None)]);
        store.wait();
        std::fs::remove_file(file_of(&dir, &id)).unwrap();
        store.set_open(&id, true);
        store.wait();
        assert!(called.load(Ordering::SeqCst));
        // Another change made before the window answers the call does not
        // take the news from it: only the call has the list shown again.
        let kept = store.make(vec![r("/s/c", None), r("/s/d", None)]);
        assert!(store.drop_lost());
        assert!(store.list.iter().all(|s| s.id == kept));
        assert!(!store.by_hint.contains_key("/s/a"));
        assert!(!file_of(&dir, &id).exists(), "not written back");
        assert!(!store.drop_lost());
        drop(store);
        crate::testing::remove_dir_retry(&dir);
    }

    /// While a loss is not taken the writer calls once a change at most,
    /// and once it is, no more; a stack found gone twice before that is
    /// let go once.
    #[test]
    fn the_writer_calls_only_until_a_loss_is_taken() {
        let dir = crate::testing::scratch_dir("lost-calls");
        let calls = Arc::new(AtomicUsize::new(0));
        let heard = calls.clone();
        let mut store = Store::load(dir.to_path_buf()).threaded(move || {
            heard.fetch_add(1, Ordering::SeqCst);
        });
        let gone = store.make(vec![r("/s/a", None), r("/s/b", None)]);
        let kept = store.make(vec![r("/s/c", None), r("/s/d", None)]);
        assert!(store.wait());
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        std::fs::remove_file(file_of(&dir, &gone)).unwrap();
        store.set_open(&gone, true);
        store.set_open(&gone, false);
        for i in 0..8 {
            store.set_open(&kept, i % 2 == 0);
        }
        assert!(store.wait());
        // Ten changes, and the wait's own question, which the writer may
        // still be about to call after.
        let held = calls.load(Ordering::SeqCst);
        assert!((10..=11).contains(&held), "{held} calls");
        assert!(store.drop_lost());
        assert!(!store.drop_lost());
        assert!(store.wait());
        let taken = calls.load(Ordering::SeqCst);
        assert!(taken <= 11, "{taken} calls");
        for i in 0..8 {
            store.set_open(&kept, i % 2 == 0);
        }
        assert!(store.wait());
        assert_eq!(calls.load(Ordering::SeqCst), taken);
        assert_eq!(store.list.len(), 1);
        drop(store);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A loss the window never takes, its loop over, holds no quit: the
    /// writer ends with the store, and on a disk that hangs is given up
    /// as with none.
    #[test]
    fn a_loss_never_taken_does_not_hold_a_quit() {
        let dir = crate::testing::scratch_dir("lost-quit");
        for hung in [false, true] {
            // Let go only when the writer's thread ends.
            let alive = Arc::new(());
            let held = alive.clone();
            let mut store = Store::load(dir.to_path_buf()).threaded(move || {
                let _ = &held;
            });
            let id = store.make(vec![r("/s/a", None), r("/s/b", None)]);
            assert!(store.wait());
            std::fs::remove_file(file_of(&dir, &id)).unwrap();
            store.set_open(&id, true);
            assert!(store.wait());
            let go = hung.then(|| store.files.as_mut().unwrap().hang_by_test());
            store.set_open(&id, false);
            let limit = match hung {
                true => std::time::Duration::from_millis(200),
                false => files::STALL,
            };
            assert_eq!(store.files.as_ref().unwrap().wait(limit), !hung);
            let asked = std::time::Instant::now();
            drop(store);
            assert!(asked.elapsed() < files::STALL);
            drop(go);
            let asked = std::time::Instant::now();
            while Arc::strong_count(&alive) > 1 {
                assert!(asked.elapsed().as_secs() < 60, "the writer goes on");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(!file_of(&dir, &id).exists());
        }
        crate::testing::remove_dir_retry(&dir);
    }
}
