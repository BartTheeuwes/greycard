//! The stacks in the window (`crate::stacks` keeps them and lays them
//! over the list): Stack and Unstack, Set as top and Remove from stack
//! in the frame menu and on their keys, a stack opened and closed by
//! its badge or by S, and Compare stack.
//!
//! The keys are Lightroom's: Ctrl+G stacks the selection, Ctrl+Shift+G
//! unstacks, S opens or closes, Shift+S puts the frame on top, and
//! Shift+[ and Shift+] move it up or down. S, Shift+S, and the Shift
//! brackets are the grid's, as in Lightroom's Library; everywhere else S
//! stays the proof, and in culling a stack opens and closes by its badge
//! on the strip.
//!
//! What acts on a closed stack acts on what is seen of it, its top:
//! a rating, a flag, an export, a delete, a collection's Add. What acts
//! on the stack (Unstack, S, Compare stack) takes the stack through any
//! of its frames shown.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

use greycard_library::collections::Reference;
use slint::ComponentHandle;

use crate::cells::View as Cells;
use crate::panel::browser::{chosen_frames, hold_views, open_row, row_of, views_stood};
use crate::panel::collections::frames_of;
use crate::regroup::Regroup;
use crate::stacks::{Listed, listed, stack_of};
use crate::versions::Cell;
use crate::worker::Worker;
use crate::{App, Shared, State, tr};

/// Most frames side by side; a stack of more compares its first four.
const COMPARE_MOST: usize = 4;

/// The cell the menu was opened on, or the frame on screen for a key.
fn cell_for(st: &State, from_menu: bool) -> Option<usize> {
    if from_menu {
        st.views.menu_file.or(st.current)
    } else {
        st.current
    }
}

/// The stacks the chosen cells are members of, each once, in the order
/// first met.
fn chosen_stacks(st: &State) -> Vec<Listed> {
    let all = listed(st);
    let mut of: HashMap<&Cell, usize> = HashMap::new();
    for (i, l) in all.iter().enumerate() {
        for m in &l.members {
            of.entry(m).or_insert(i);
        }
    }
    let mut met = HashSet::new();
    chosen_frames(st)
        .into_iter()
        .filter_map(|c| of.get(st.cell(c)?).copied())
        .filter(|&i| met.insert(i))
        .map(|i| all[i].clone())
        .collect()
}

/// The list made again after a change to the stacks, and the browser's
/// rows with it. The same list with frames folded or unfolded: the
/// strip and the grid hold their scroll, as they do under a delete
/// (issue 84's second report), but for the least move that shows the
/// frame on screen. A badge, which chooses none, has its own rule
/// ([`toggle`]).
pub(crate) fn settle(st: &mut State, app: &App, worker: &Worker) {
    if !crate::versions::settle(st, app, worker) {
        crate::panel::browser::rebuild_browser(st, app);
    }
    app.set_rows_held(true);
}

/// The name a stack goes by in the status line: its top's.
fn top_name(st: &State, l: &Listed) -> String {
    let Some(top) = l.members.first() else {
        return String::new();
    };
    let key = crate::versions::Key {
        path: st.files[top.file].clone(),
        version: top.version.clone(),
        name: top.version.as_deref().and_then(|v| {
            st.sidecars
                .get(top.file)?
                .version(v)
                .map(|x| std::sync::Arc::from(x.name.as_str()))
        }),
    };
    key.said()
}

/// A member Stack would make: a cell chosen, or a reference of a closed
/// stack whose top was chosen.
enum Planned {
    Cell(usize),
    Ref(Reference),
}

/// What Stack would make of the frames chosen: the frame on screen first
/// and the rest in the list's order, a closed stack's top standing for
/// its stack and bringing its other references after it, each frame
/// once by its path and version. The menu counts it before it is made.
fn planned(st: &State) -> Vec<Planned> {
    let chosen = chosen_frames(st);
    let all = listed(st);
    let mut order: Vec<usize> = Vec::with_capacity(chosen.len());
    if let Some(c) = st.current.filter(|c| chosen.contains(c)) {
        order.push(c);
    }
    order.extend(chosen.iter().copied().filter(|c| Some(*c) != st.current));
    let closed: HashMap<&Cell, &Listed> = all
        .iter()
        .filter(|l| !l.open)
        .filter_map(|l| Some((l.members.first()?, l)))
        .collect();
    let mut seen: HashSet<(String, Option<String>)> = HashSet::new();
    let mut out = Vec::new();
    for c in order {
        let cell = &st.cells[c];
        let Some(hint) = crate::stacks::hint_of_file(st, cell.file) else {
            continue;
        };
        if seen.insert((hint, cell.version.as_deref().map(str::to_string))) {
            out.push(Planned::Cell(c));
        }
        if let Some(l) = closed.get(cell)
            && let Some(s) = st.views.stacks.stack(&l.id)
        {
            for (i, r) in s.refs.iter().enumerate() {
                if i != l.refs[0] && seen.insert((r.hint.clone(), r.version.clone())) {
                    out.push(Planned::Ref(r.clone()));
                }
            }
        }
    }
    out
}

/// Stack (Ctrl+G): the frames chosen made a stack, the frame on screen
/// on top and the rest after it in the list's order (`planned`). A
/// frame in another stack leaves that one. The frames must be of one
/// folder, and a collection's list, which is its own order, makes none.
/// A member is kept at the path the list finds it by, a frame followed
/// on an archive's copy at its local one.
pub(crate) fn make(st: &mut State, app: &App, worker: &Worker) {
    if st.views.collection_frames.is_some() {
        app.set_status(tr!("a stack is made in a folder's list, not in a collection's").into());
        return;
    }
    let plan = planned(st);
    let cells: Vec<usize> = plan
        .iter()
        .filter_map(|p| match p {
            Planned::Cell(c) => Some(*c),
            Planned::Ref(_) => None,
        })
        .collect();
    let folders: HashSet<Option<PathBuf>> = cells
        .iter()
        .map(|&c| crate::stacks::folder_of(st, st.file_of(c)))
        .collect();
    if folders.len() > 1 {
        app.set_status(tr!("a stack is made of frames in one folder").into());
        return;
    }
    let frames = frames_of(st, &cells);
    if frames.len() != cells.len() {
        app.set_status(tr!("not stacked: a frame selected could not be read").into());
        return;
    }
    let mut hashes = frames.into_iter();
    let mut refs: Vec<Reference> = Vec::with_capacity(plan.len());
    for p in plan {
        match p {
            Planned::Cell(c) => {
                let Some((hash, _, version)) = hashes.next() else {
                    break;
                };
                let Some(hint) = crate::stacks::hint_of_file(st, st.file_of(c)) else {
                    continue;
                };
                refs.push(Reference {
                    hash,
                    hint,
                    version,
                });
            }
            Planned::Ref(r) => refs.push(r),
        }
    }
    if refs.len() < 2 {
        app.set_status(tr!("select two frames or more to stack").into());
        return;
    }
    let n = refs.len();
    let (_, step) = st.views.stacks.make_all(vec![refs]);
    st.culling.tags.record(step);
    let name = st.current.and_then(|c| st.key_of(c)).map(|k| k.said());
    settle(st, app, worker);
    let said = tr!(
        "{n} frame stacked{under}" | "{n} frames stacked{under}" % n,
        under = name.map(|n| tr!(" under {n}", n = n)).unwrap_or_default()
    );
    tracing::info!("{said}");
    crate::panel::plate::say_done(st, app, said);
}

/// Unstack (Ctrl+Shift+G): each stack a frame chosen is in, no more.
pub(crate) fn unmake(st: &mut State, app: &App, worker: &Worker) {
    let stacks = chosen_stacks(st);
    if stacks.is_empty() {
        app.set_status(tr!("no stack selected").into());
        return;
    }
    let said = match stacks.as_slice() {
        [one] => tr!(
            "{name}'s stack of {n} unstacked"
                | "{name}'s stack of {n} unstacked" % one.members.len(),
            name = top_name(st, one)
        ),
        many => tr!("{n} stack unstacked" | "{n} stacks unstacked" % many.len()),
    };
    let ids = stacks.iter().map(|l| l.id.as_str());
    let step = st.views.stacks.unstack_all(ids);
    st.culling.tags.record(step);
    settle(st, app, worker);
    tracing::info!("{said}");
    crate::panel::plate::say_done(st, app, said);
}

/// What a stack action did taken back (`back`) or made again, by the
/// undo the marks have, with the word their steps over several frames
/// have. A frame on screen that goes behind a closed top gives way to
/// that top, as when its stack is closed ([`toggle`]).
pub(crate) fn step_back(st: &mut State, app: &App, worker: &Worker, back: bool, step: &Regroup) {
    let turned = st.views.stacks.step_back(step);
    renamed(st, &turned.renamed);
    if turned.changed.is_empty() {
        return;
    }
    if let Some(cell) = st.current.and_then(|c| st.cell(c)).cloned()
        && let Some(l) = listed(st)
            .iter()
            .find(|l| !l.open && l.members[1..].contains(&cell))
        && let Some(top) = st.cell_of(l.members[0].file, l.members[0].version.as_deref())
        && let Some(row) = row_of(st, top)
    {
        open_row(st, app, worker, row as i32, false);
    }
    settle(st, app, worker);
    let said = crate::tags::step_notice(back, &[]);
    tracing::info!("{said}: {} stacks", turned.changed.len());
    let info = crate::toast::Kind::Info;
    crate::panel::browser::say_mark(st, app, crate::toast::Slot::Mark, info, said);
}

/// Stacks put back under ids of their own, told to what holds one by
/// the id it had: the undo's steps, Last view's Compare, and the places
/// Back and Forward go to.
fn renamed(st: &mut State, ids: &HashMap<String, String>) {
    st.culling.tags.renamed(ids);
    if let Some(left) = &mut st.culling.left {
        left.renamed(ids);
    }
    st.views.visited.renamed(ids);
}

/// The stacks a write found gone from the disk, unstacked by another
/// editor, let go of here (`stacks::Store::drop_lost`).
pub(crate) fn lost_elsewhere(state: &Rc<Shared>, app: &App, worker: &Worker) {
    let mut st = state.borrow_mut();
    if st.views.stacks.drop_lost() {
        let stood = views_stood(&st, app);
        settle(&mut st, app, worker);
        hold_views(&st, app, stood, None);
    }
}

/// The stacks in the folder `dir` for the window, their files written on
/// a thread; in a test, before each call returns.
pub(crate) fn load(app: &App, dir: PathBuf) -> crate::stacks::Store {
    let store = crate::stacks::Store::load(dir);
    if cfg!(test) {
        return store;
    }
    let app = app.as_weak();
    store.threaded(move || {
        let _ = app.upgrade_in_event_loop(|app| {
            if let (Some(state), Some(worker)) = (
                crate::STATE.with(|s| s.borrow().clone()),
                crate::WORKER.with(|w| w.borrow().clone()),
            ) {
                lost_elsewhere(&state, &app, &worker);
            }
        });
    })
}

/// A stack opened, or closed: the stack of a badge, by its browser row
/// and the view it was clicked in, or, for none, those of the frames
/// chosen (S), opened all when any is closed and closed all otherwise. A
/// stack closed with the frame on screen behind its top opens its top in
/// its place.
///
/// The view a badge is clicked in stays where it is, the badge under the
/// pointer, but closed from a member it shows the top left of it. The
/// other view keeps the frame on screen in sight if it was.
pub(crate) fn toggle(st: &mut State, app: &App, worker: &Worker, badge: Option<(usize, Cells)>) {
    let stood = views_stood(st, app);
    let stacks = match badge {
        Some((r, _)) => st
            .views
            .shown
            .get(r)
            .and_then(|&c| stack_of(st, c))
            .map(|(l, _)| vec![l])
            .unwrap_or_default(),
        None => chosen_stacks(st),
    };
    if stacks.is_empty() {
        app.set_status(tr!("no stack selected").into());
        return;
    }
    let open = stacks.iter().any(|l| !l.open);
    let from_member = badge
        .and_then(|(r, _)| st.cell(*st.views.shown.get(r)?))
        .is_some_and(|cell| *cell != stacks[0].members[0]);
    if !open
        && let Some(c) = st.current
        && let Some(cell) = st.cell(c).cloned()
        && let Some(l) = stacks.iter().find(|l| l.members[1..].contains(&cell))
        && let Some(top) = st.cell_of(l.members[0].file, l.members[0].version.as_deref())
        && let Some(row) = row_of(st, top)
    {
        open_row(st, app, worker, row as i32, false);
    }
    for l in &stacks {
        st.views.stacks.set_open(&l.id, open);
    }
    settle(st, app, worker);
    if let Some((_, view)) = badge {
        let top = stacks[0]
            .members
            .first()
            .filter(|_| from_member && !open)
            .and_then(|m| st.cell_of(m.file, m.version.as_deref()))
            .and_then(|c| row_of(st, c));
        hold_views(st, app, stood, Some((view, top)));
    }
}

/// Set as top (Shift+S): the frame right-clicked, or the one on
/// screen, on top of its stack.
pub(crate) fn set_top(st: &mut State, app: &App, worker: &Worker, from_menu: bool) {
    let Some((l, at)) = cell_for(st, from_menu).and_then(|c| stack_of(st, c)) else {
        app.set_status(tr!("not in a stack").into());
        return;
    };
    if at == 0 {
        return;
    }
    st.views.stacks.set_top_at(&l.id, l.refs[at]);
    settle(st, app, worker);
    let top = Listed {
        members: vec![l.members[at].clone()],
        ..l
    };
    app.set_status(tr!("{} on top of its stack", top_name(st, &top)).into());
}

/// Up or down in the stack (Shift+[ and Shift+]): the frame on screen
/// trades places with the member listed before it (`by` -1) or after
/// it (1); the first place is the top's. A closed stack's top moved
/// down leaves the member after it on top, and on screen.
pub(crate) fn step(st: &mut State, app: &App, worker: &Worker, by: i32) {
    let Some((l, at)) = st.current.and_then(|c| stack_of(st, c)) else {
        app.set_status(tr!("not in a stack").into());
        return;
    };
    let Some(to) = at
        .checked_add_signed(by as isize)
        .filter(|&to| to < l.members.len())
    else {
        return;
    };
    if !st.views.stacks.swap(&l.id, l.refs[at], l.refs[to]) {
        return;
    }
    settle(st, app, worker);
    if !l.open
        && let Some(top) = st.cell_of(l.members[to].file, l.members[to].version.as_deref())
        && let Some(row) = row_of(st, top)
    {
        open_row(st, app, worker, row as i32, false);
    }
}

/// Remove from stack: the frames chosen that are members out of their
/// stacks; a stack left with one goes. A closed stack's top chosen is
/// its top alone, and the next member comes up.
pub(crate) fn remove(st: &mut State, app: &App, worker: &Worker) {
    let all = listed(st);
    let mut out: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for c in chosen_frames(st) {
        let Some(cell) = st.cell(c) else {
            continue;
        };
        for l in &all {
            if let Some(at) = l.members.iter().position(|m| m == cell) {
                out.entry(l.id.clone()).or_default().push(l.refs[at]);
            }
        }
    }
    if out.is_empty() {
        app.set_status(tr!("no frame selected is in a stack").into());
        return;
    }
    let n: usize = out
        .iter()
        .map(|(id, at)| st.views.stacks.remove_at(id, at))
        .sum();
    settle(st, app, worker);
    app.set_status(
        tr!(
            "{n} frame removed from {stacks}" | "{n} frames removed from {stacks}" % n,
            stacks = if out.len() == 1 {
                tr!("its stack")
            } else {
                tr!("their stacks")
            }
        )
        .into(),
    );
}

/// The cells Compare stack shows of stack `id`: its members listed and
/// shown, four at most, and how many more it has.
fn compare_set(st: &State, id: &str) -> Option<(Vec<usize>, usize)> {
    let l = listed(st).into_iter().find(|l| l.id == id)?;
    let all: Vec<usize> = l
        .members
        .iter()
        .filter_map(|m| st.cell_of(m.file, m.version.as_deref()))
        .filter(|&c| row_of(st, c).is_some())
        .collect();
    let left = all.len().saturating_sub(COMPARE_MOST);
    Some((all.into_iter().take(COMPARE_MOST).collect(), left))
}

/// Returns a cell in stack `id` (preferring the stack top), used to
/// reopen Compare stack when navigating back (`panel::visited`).
pub(crate) fn first_of(st: &State, id: &str) -> Option<usize> {
    let l = listed(st).into_iter().find(|l| l.id == id)?;
    l.members
        .iter()
        .find_map(|m| st.cell_of(m.file, m.version.as_deref()))
}

/// Compare stack: culling with the stack's members side by side, its
/// top first, two, three or four up by how many there are; a closed
/// stack is opened for it. The view stays the stack's as the list
/// changes under it, as Compare versions' stays its file's.
pub(crate) fn compare(st: &mut State, app: &App, worker: &Worker, from_menu: bool) {
    let Some((l, at)) = cell_for(st, from_menu).and_then(|c| stack_of(st, c)) else {
        app.set_status(tr!("not in a stack").into());
        return;
    };
    if !l.open {
        st.views.stacks.set_open(&l.id, true);
        settle(st, app, worker);
    }
    let Some((set, left)) = compare_set(st, &l.id) else {
        return;
    };
    if set.len() < 2 {
        app.set_status(tr!("the stack's frames are hidden by the filter").into());
        return;
    }
    let focus = st
        .cell_of(l.members[at].file, l.members[at].version.as_deref())
        .filter(|c| set.contains(c))
        .unwrap_or(set[0]);
    if st.culling.cull.is_none() {
        crate::panel::cull::enter_cull(st, app, 1);
    }
    if st.current != Some(focus) {
        if let Some(row) = row_of(st, focus) {
            open_row(st, app, worker, row as i32, false);
        }
    } else {
        st.views.picked = vec![focus];
        crate::panel::browser::show_set(st, app);
    }
    fit_compare(st, app, &l.id, None);
    let name = top_name(st, &l);
    let said = if left > 0 {
        tr!(
            "comparing {name}'s stack; {left} more of it left out",
            name = name,
            left = left
        )
    } else {
        tr!("comparing {name}'s stack", name = name)
    };
    tracing::info!("{said}");
    app.set_status(said.into());
    // The history records what Compare shows along with its screen.
    crate::panel::visited::heard(app);
}

/// The culling view fitted to stack `id`'s members as the cells are
/// now, as `versions::fit_compare` fits it to a file's: as many tiles
/// as are shown, four at most, by name. With fewer than two left (the
/// stack gone, closed, or its members filtered out) the view is no
/// longer the stack's.
pub(crate) fn fit_compare(st: &mut State, app: &App, id: &str, was: Option<usize>) {
    let set = compare_set(st, id)
        .filter(|(set, _)| set.len() > 1)
        .and_then(|(set, left)| Some((row_of(st, *set.first()?)?, set, left)));
    let Some((first, set, left)) = set else {
        if let Some(cull) = st.culling.cull.as_mut() {
            cull.leave_versions(app);
        }
        if let Some(c) = st.current {
            crate::panel::cull::cull_select(st, app, c);
        }
        return;
    };
    let up = set.len();
    let Some(cull) = st.culling.cull.as_mut() else {
        return;
    };
    let changed = was.unwrap_or(cull.compare) != up;
    cull.compare = up;
    cull.anchor = first;
    cull.keep_pair(app, None);
    cull.note = (left > 0).then(|| tr!("{left} more of the stack left out", left = left));
    cull.versions_of = None;
    cull.stack_of = Some(id.to_string());
    cull.set = Some(set);
    cull.line_for = None;
    app.set_compare(up as i32);
    if changed {
        st.develop.zoom = 0.0;
        st.develop.image_size = (0, 0);
    }
    crate::panel::cull::cull_refresh(st);
    app.window().request_redraw();
}

/// What the frame menu says of the stack under the cell right-clicked:
/// how many frames it shows (none for no stack), whether it is open,
/// whether the cell is its top; and whether the frames chosen can be
/// stacked.
pub(crate) fn menu_asked(st: &State, app: &App, c: usize) {
    let of = stack_of(st, c);
    app.set_menu_stack(of.as_ref().map_or(0, |(l, _)| l.members.len() as i32));
    app.set_menu_stack_open(of.as_ref().is_some_and(|(l, _)| l.open));
    app.set_menu_stack_top(of.as_ref().is_some_and(|&(_, at)| at == 0));
    // Counted as it would be made: a closed top brings its stack.
    let holds = planned(st).len();
    app.set_menu_can_stack(st.views.collection_frames.is_none() && chosen_frames(st).len() > 1);
    app.set_menu_stack_holds(holds as i32);
}

/// The index found members moved or rewritten, or their folder
/// renamed: the stacks follow, and the list with them.
pub(crate) fn healed(state: &Rc<Shared>, app: &App, found: crate::stacks::Found<'_>) {
    let mut st = state.borrow_mut();
    if !crate::stacks::found(&mut st, found) {
        return;
    }
    if let Some(worker) = crate::WORKER.with(|w| w.borrow().clone()) {
        // Nobody at the window asked for it: the views stay.
        let stood = views_stood(&st, app);
        settle(&mut st, app, &worker);
        hold_views(&st, app, stood, None);
    }
}

pub(crate) fn install(app: &App, state: &Rc<Shared>, worker: &Rc<Worker>) {
    crate::panel::bursts::install(app, state, worker);
    crate::panel::merge::install(app, state, worker);
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_stack_make(move || {
            if let Some(app) = app_weak.upgrade() {
                make(&mut state.borrow_mut(), &app, &worker);
            }
        });
    }
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_stack_unmake(move || {
            if let Some(app) = app_weak.upgrade() {
                unmake(&mut state.borrow_mut(), &app, &worker);
            }
        });
    }
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_stack_toggle(move || {
            if let Some(app) = app_weak.upgrade() {
                toggle(&mut state.borrow_mut(), &app, &worker, None);
            }
        });
    }
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_stack_badge(move |row, in_grid| {
            if let Some(app) = app_weak.upgrade() {
                toggle(
                    &mut state.borrow_mut(),
                    &app,
                    &worker,
                    usize::try_from(row)
                        .ok()
                        .map(|row| (row, if in_grid { Cells::Grid } else { Cells::Strip })),
                );
            }
        });
    }
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_stack_top(move |from_menu| {
            if let Some(app) = app_weak.upgrade() {
                set_top(&mut state.borrow_mut(), &app, &worker, from_menu);
            }
        });
    }
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_stack_step(move |by| {
            if let Some(app) = app_weak.upgrade() {
                step(&mut state.borrow_mut(), &app, &worker, by);
            }
        });
    }
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_stack_remove(move || {
            if let Some(app) = app_weak.upgrade() {
                remove(&mut state.borrow_mut(), &app, &worker);
            }
        });
    }
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_stack_compare(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let in_stack = {
                let st = state.borrow();
                cell_for(&st, true).is_some_and(|c| stack_of(&st, c).is_some())
            };
            if in_stack {
                // The loupe is where compare shows, as Compare versions
                // has it.
                if app.get_lightbox() {
                    app.invoke_lightbox_leave();
                }
                app.set_grid_open(false);
                // Out of the lightbox's loupe the grid opened and shut
                // in one go: no change for the strip's handler to hear.
                app.invoke_swap_strip();
            }
            compare(&mut state.borrow_mut(), &app, &worker, true);
        });
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::roots::{View, land_sent, open_view};
    use crate::testing::{press, state_for, window};
    use greycard_library::fixture::{A7, R5, R6, write_frame};
    use slint::Model;
    use slint::platform::{Key, WindowEvent};

    struct Setup {
        /// x0 to x4 in the shoot.
        files: Vec<PathBuf>,
        writer: greycard_library::Library,
        app: App,
        state: Rc<Shared>,
        worker: Rc<Worker>,
        dir: crate::testing::Scratch,
    }

    /// A root of a shoot of five frames, indexed, on a window with the
    /// grid up over every root, its collections and stacks kept in the
    /// test's own folder.
    fn setup(what: &str) -> Setup {
        setup_of(what, 5)
    }

    /// [`setup`] with `count` frames, their names in the list's order.
    fn setup_of(what: &str, count: usize) -> Setup {
        let dir = crate::testing::scratch_dir(&format!("stack-{what}"));
        let root = dir.join("photos");
        let shoot = root.join("shoot");
        std::fs::create_dir_all(&shoot).unwrap();
        let digits = count.saturating_sub(1).max(1).to_string().len();
        let files: Vec<PathBuf> = (0..count)
            .map(|i| {
                let p = shoot.join(format!("x{i:0digits$}.tif"));
                write_frame(&p, [&R5, &R6, &A7][i % 3], i as u16 + 1);
                p
            })
            .collect();
        let db = dir.join("index").join("library.sqlite");
        let mut writer = greycard_library::Library::open(&db).unwrap();
        writer.index_tree(&root, &mut |_| {}).unwrap();
        let app = window(0);
        app.window()
            .set_size(slint::LogicalSize::new(1400.0, 900.0));
        app.set_grid_open(true);
        let (state, worker) = state_for(&app, Vec::new());
        {
            let mut st = state.borrow_mut();
            st.views.index_reader = Some(greycard_library::Library::open_read_only(&db).unwrap());
            // By name over the folders: the frames are told apart by their
            // place in the list this built, in that order.
            st.views.sort = crate::sort::Kept::by_name();
            st.views.library.roots.add(&root).unwrap();
            let collections = dir.join(crate::collections::DIR);
            st.views.collections.dir = Some(collections.clone());
            st.views.stacks =
                crate::stacks::Store::load(greycard_library::stacks::dir_in(&collections));
        }
        open_view(&state, &app, &worker, View::Roots(None));
        land_sent(&state, &app, &worker);
        Setup {
            dir,
            files,
            writer,
            app,
            state,
            worker,
        }
    }

    fn teardown(s: Setup) {
        let Setup {
            dir,
            writer,
            app,
            state,
            worker,
            ..
        } = s;
        drop(writer);
        state.borrow_mut().views.index_reader = None;
        drop(app);
        drop(worker);
        drop(state);
        crate::testing::remove_dir_retry(&dir);
    }

    /// The browser's rows: each frame's name, a version's after a slash,
    /// and its stack's mark, "[3]" on a closed stack's top and "[2/3]" on
    /// an open one's members.
    fn rows(app: &App) -> Vec<String> {
        let thumbs = app.get_thumbs();
        (0..thumbs.row_count())
            .map(|r| {
                let t = thumbs.row_data(r).unwrap();
                let mut s = t.name.to_string();
                if !t.version.is_empty() {
                    s = format!("{s}/{}", t.version);
                }
                match (t.stack, t.stack_open) {
                    (0, _) => s,
                    (n, false) => format!("{s} [{n}]"),
                    (n, true) => format!("{s} [{}/{n}]", t.stack_place),
                }
            })
            .collect()
    }

    /// The own cell of shoot frame `i`.
    fn cell(s: &Setup, i: usize) -> usize {
        let st = s.state.borrow();
        let f = st.file_by_path(&s.files[i]).unwrap();
        st.own_cell(f).unwrap()
    }

    fn row(s: &Setup, c: usize) -> i32 {
        row_of(&s.state.borrow(), c).unwrap() as i32
    }

    /// Frame `on` opened and the frames `also` chosen beside it.
    fn choose(s: &Setup, on: usize, also: &[usize]) {
        let c = cell(s, on);
        s.app.invoke_select(row(s, c));
        let mut picked: Vec<usize> = also.iter().map(|&i| cell(s, i)).collect();
        picked.push(c);
        picked.sort_unstable();
        s.state.borrow_mut().views.picked = picked;
    }

    /// Each file's own answer to which of its frames the list wants is
    /// the whole list's: what a read landing asks of one file.
    fn wants_agree(s: &Setup) {
        let st = s.state.borrow();
        let all = st.wanted_cells();
        assert_eq!(all, st.cells);
        for f in 0..st.files.len() {
            let whole: Vec<_> = all
                .iter()
                .filter(|c| c.file == f)
                .map(|c| c.version.clone())
                .collect();
            assert_eq!(st.wanted_of_file(f), whole, "{}", st.files[f].display());
            assert!(!crate::rows::versions_differ(&st, f));
        }
    }

    fn with_modifier(app: &App, key: Key, f: impl FnOnce()) {
        app.window()
            .dispatch_event(WindowEvent::KeyPressed { text: key.into() });
        f();
        app.window()
            .dispatch_event(WindowEvent::KeyReleased { text: key.into() });
    }

    /// The stacks' files, each as its members' names in order.
    fn on_disk(s: &Setup) -> Vec<Vec<String>> {
        let dir = greycard_library::stacks::dir_in(&s.dir.join(crate::collections::DIR));
        let mut out: Vec<Vec<String>> =
            greycard_library::stacks::read_folder(&dir, greycard_library::stacks::VERSION)
                .list
                .iter()
                .map(|st| {
                    st.refs
                        .iter()
                        .map(|r| {
                            let name = Path::new(&r.hint).file_name().unwrap().to_string_lossy();
                            match &r.version {
                                Some(_) => format!("{name}/v"),
                                None => name.into_owned(),
                            }
                        })
                        .collect()
                })
                .collect();
        out.sort();
        out
    }

    /// Shift+[ and Shift+] move the frame on screen up and down in its
    /// open stack, up to the top's place and no further either way; on a
    /// closed stack's top, Shift+] puts the next member on top and on
    /// screen. Each is on disk. Out of a stack, the key says so.
    #[test]
    fn the_shift_brackets_move_a_member_within_its_stack() {
        let s = setup("step");
        let app = &s.app;
        choose(&s, 1, &[3, 4]);
        with_modifier(app, Key::Control, || press(app, "g"));
        press(app, "s");
        let open = [
            "x0.tif",
            "x1.tif [1/3]",
            "x3.tif [2/3]",
            "x4.tif [3/3]",
            "x2.tif",
        ];
        assert_eq!(rows(app), open);
        choose(&s, 3, &[]);
        // Shift+[ to the top: the stack stands where x3 does.
        press(app, "{");
        assert_eq!(on_disk(&s), [["x3.tif", "x1.tif", "x4.tif"]]);
        assert_eq!(
            rows(app),
            [
                "x0.tif",
                "x2.tif",
                "x3.tif [1/3]",
                "x1.tif [2/3]",
                "x4.tif [3/3]"
            ]
        );
        assert_eq!(s.state.borrow().current, Some(cell(&s, 3)));
        press(app, "{");
        assert_eq!(on_disk(&s), [["x3.tif", "x1.tif", "x4.tif"]], "top already");
        // Shift+] down, twice, and no further.
        press(app, "}");
        assert_eq!(rows(app), open);
        press(app, "}");
        press(app, "}");
        assert_eq!(on_disk(&s), [["x1.tif", "x4.tif", "x3.tif"]]);
        assert_eq!(s.state.borrow().current, Some(cell(&s, 3)));
        wants_agree(&s);

        // Closed, the top moved down: x4 on top, and on screen.
        choose(&s, 1, &[]);
        press(app, "s");
        assert_eq!(rows(app), ["x0.tif", "x1.tif [3]", "x2.tif"]);
        press(app, "}");
        assert_eq!(on_disk(&s), [["x4.tif", "x1.tif", "x3.tif"]]);
        assert_eq!(rows(app), ["x0.tif", "x2.tif", "x4.tif [3]"]);
        assert_eq!(s.state.borrow().current, Some(cell(&s, 4)));
        wants_agree(&s);

        // Not a stack's: said, nothing moved.
        choose(&s, 0, &[]);
        press(app, "}");
        assert_eq!(app.get_status(), "not in a stack");
        assert_eq!(on_disk(&s), [["x4.tif", "x1.tif", "x3.tif"]]);
        teardown(s);
    }

    /// A folder renamed by another hand keeps its stack, the editor
    /// open: the watcher's two passes, the new folder's and the old's, in
    /// either order, find the rename between them, the members follow by
    /// name, and the list of the root shows the stack as it was. Renamed
    /// back, its rows come back from missing, and the stack comes back.
    #[test]
    fn a_folder_renamed_keeps_its_stacks() {
        let mut s = setup("renamed");
        choose(&s, 1, &[3, 4]);
        with_modifier(&s.app, Key::Control, || press(&s.app, "g"));
        assert_eq!(rows(&s.app), ["x0.tif", "x1.tif [3]", "x2.tif"]);
        let shoot = s.files[0].parent().unwrap().to_path_buf();
        let renamed = shoot.with_file_name("renamed");
        let folder_of_members = |s: &Setup| -> Vec<PathBuf> {
            let st = s.state.borrow();
            st.views.stacks.list[0]
                .refs
                .iter()
                .map(|r| Path::new(&r.hint).parent().unwrap().to_path_buf())
                .collect()
        };
        for (from, to, first) in [(&shoot, &renamed, &renamed), (&renamed, &shoot, &renamed)] {
            let key = greycard_library::key_folder(from);
            greycard_core::testing::rename_retry(from, to);
            let then = if first == to { from } else { to };
            for pass in [first, then] {
                let report = s.writer.index_tree(pass, &mut |_| {}).unwrap();
                healed(&s.state, &s.app, crate::stacks::Found::of(&report));
            }
            open_view(&s.state, &s.app, &s.worker, View::Roots(None));
            land_sent(&s.state, &s.app, &s.worker);
            assert_eq!(rows(&s.app), ["x0.tif", "x1.tif [3]", "x2.tif"]);
            assert_eq!(on_disk(&s), [["x1.tif", "x3.tif", "x4.tif"]]);
            let at = greycard_library::key_folder(to);
            assert_eq!(
                folder_of_members(&s),
                [&at; 3].map(PathBuf::clone),
                "from {}",
                key.display()
            );
        }
        teardown(s);
    }

    /// A member moved by another hand out of every root stays in its
    /// stack while it is away, its row missing and the member not
    /// shown; moved back into its folder under another name, the pass
    /// finds it by its hash and the stack has it again, its edit with
    /// it. Its folder renamed while it was away, the stack follows the
    /// folder, and the member moved back into the renamed one is found
    /// the same way.
    #[test]
    fn a_member_moved_out_of_every_root_and_back_is_found_again() {
        let mut s = setup("out-and-back");
        choose(&s, 1, &[3, 4]);
        with_modifier(&s.app, Key::Control, || press(&s.app, "g"));
        assert_eq!(rows(&s.app), ["x0.tif", "x1.tif [3]", "x2.tif"]);
        let shoot = s.files[0].parent().unwrap().to_path_buf();
        let root = shoot.parent().unwrap().to_path_buf();
        let away = s.dir.join("elsewhere");
        std::fs::create_dir_all(&away).unwrap();
        // x3's edit, in the sidecar the raw leaves behind when moved.
        let mut edit = greycard_edit::Sidecar::default();
        edit.meta.rating = 4;
        edit.save(&s.files[3]).unwrap();
        let rating = |raw: &Path| -> Option<u8> {
            greycard_edit::Sidecar::load_as_file(raw)
                .unwrap()
                .map(|sc| sc.meta.rating)
        };
        let pass = |s: &mut Setup| {
            let report = s.writer.index_tree(&root, &mut |_| {}).unwrap();
            healed(&s.state, &s.app, crate::stacks::Found::of(&report));
            open_view(&s.state, &s.app, &s.worker, View::Roots(None));
            land_sent(&s.state, &s.app, &s.worker);
        };

        // Out of every root: kept, its row missing, not shown.
        greycard_core::testing::rename_retry(&s.files[3], away.join("x3.tif"));
        pass(&mut s);
        assert_eq!(rows(&s.app), ["x0.tif", "x1.tif [2]", "x2.tif"]);
        assert_eq!(on_disk(&s), [["x1.tif", "x3.tif", "x4.tif"]]);
        assert!(s.writer.by_path(&s.files[3]).unwrap().unwrap().missing);

        // Back under another name: found by its hash.
        greycard_core::testing::rename_retry(away.join("x3.tif"), shoot.join("x3b.tif"));
        pass(&mut s);
        assert_eq!(rows(&s.app), ["x0.tif", "x1.tif [3]", "x2.tif"]);
        assert_eq!(on_disk(&s), [["x1.tif", "x3b.tif", "x4.tif"]]);
        assert_eq!(rating(&shoot.join("x3b.tif")), Some(4));

        // Out again, its folder renamed while it is away, and back into
        // the renamed folder under a third name.
        greycard_core::testing::rename_retry(shoot.join("x3b.tif"), away.join("x3b.tif"));
        pass(&mut s);
        let renamed = shoot.with_file_name("renamed");
        greycard_core::testing::rename_retry(&shoot, &renamed);
        pass(&mut s);
        assert_eq!(rows(&s.app), ["x0.tif", "x1.tif [2]", "x2.tif"]);
        greycard_core::testing::rename_retry(away.join("x3b.tif"), renamed.join("x3c.tif"));
        pass(&mut s);
        assert_eq!(rows(&s.app), ["x0.tif", "x1.tif [3]", "x2.tif"]);
        assert_eq!(on_disk(&s), [["x1.tif", "x3c.tif", "x4.tif"]]);
        assert_eq!(rating(&renamed.join("x3c.tif")), Some(4));
        let at = greycard_library::key_folder(&renamed);
        let st = s.state.borrow();
        assert!(
            st.views.stacks.list[0]
                .refs
                .iter()
                .all(|r| Path::new(&r.hint).parent() == Some(at.as_path())),
            "{:?}",
            st.views.stacks.list[0].refs
        );
        drop(st);
        teardown(s);
    }

    /// Ctrl+G stacks the selection under the frame on screen, closed: its
    /// top alone is listed, counted, and is the selection. S opens it,
    /// the members after the top; Set as top from the menu moves the
    /// stack to where its new top stands; Remove takes a member out, and
    /// a stack down to one goes with its file; Ctrl+Shift+G unstacks.
    /// Each change is on disk, and a new session reads it back.
    #[test]
    fn stack_open_top_remove_and_unstack() {
        let s = setup("make");
        let (app, state) = (&s.app, &s.state);
        assert_eq!(
            rows(app),
            ["x0.tif", "x1.tif", "x2.tif", "x3.tif", "x4.tif"]
        );
        choose(&s, 1, &[3, 4]);
        with_modifier(app, Key::Control, || press(app, "g"));
        assert_eq!(crate::testing::toast(app), "3 frames stacked under x1.tif");
        assert_eq!(rows(app), ["x0.tif", "x1.tif [3]", "x2.tif"]);
        assert!(app.get_rows_held(), "the strip holds under a stack");
        assert_eq!(on_disk(&s), [["x1.tif", "x3.tif", "x4.tif"]]);
        wants_agree(&s);
        assert_eq!(chosen_frames(&state.borrow()), [cell(&s, 1)]);

        // S in the grid opens it, the members after the top.
        press(app, "s");
        assert_eq!(
            rows(app),
            [
                "x0.tif",
                "x1.tif [1/3]",
                "x3.tif [2/3]",
                "x4.tif [3/3]",
                "x2.tif"
            ]
        );
        {
            // Out of the folder's order: the lookups by file read the
            // index made with the cells.
            let st = state.borrow();
            assert!(st.views.cells_by_file.is_some());
            let x3 = st.file_by_path(&s.files[3]).unwrap();
            assert_eq!(st.cells_of_file(x3), [2]);
            assert_eq!(st.own_cell(x3), Some(2));
        }
        wants_agree(&s);

        // x4 on top from its menu: the stack stands where x4 does.
        let x4 = row(&s, cell(&s, 4));
        app.invoke_select(x4);
        app.invoke_frame_menu_asked(x4);
        assert_eq!(app.get_menu_stack(), 3);
        assert!(app.get_menu_stack_open());
        assert!(!app.get_menu_stack_top());
        app.invoke_stack_top(true);
        assert_eq!(
            rows(app),
            [
                "x0.tif",
                "x2.tif",
                "x4.tif [1/3]",
                "x1.tif [2/3]",
                "x3.tif [3/3]"
            ]
        );
        assert_eq!(on_disk(&s), [["x4.tif", "x1.tif", "x3.tif"]]);
        wants_agree(&s);

        // x1 out: a plain frame where it stands.
        app.invoke_select(row(&s, cell(&s, 1)));
        app.invoke_stack_remove();
        assert_eq!(app.get_status(), "1 frame removed from its stack");
        assert_eq!(
            rows(app),
            ["x0.tif", "x1.tif", "x2.tif", "x4.tif [1/2]", "x3.tif [2/2]"]
        );
        // x3 out: one left is no stack, and its file goes.
        app.invoke_select(row(&s, cell(&s, 3)));
        app.invoke_stack_remove();
        assert_eq!(
            rows(app),
            ["x0.tif", "x1.tif", "x2.tif", "x3.tif", "x4.tif"]
        );
        assert!(on_disk(&s).is_empty());

        // From the menu, and Ctrl+Shift+G.
        choose(&s, 2, &[0]);
        app.invoke_frame_menu_asked(row(&s, cell(&s, 2)));
        assert!(app.get_menu_can_stack());
        app.invoke_stack_make();
        assert_eq!(rows(app), ["x1.tif", "x2.tif [2]", "x3.tif", "x4.tif"]);
        let back = crate::stacks::Store::load(greycard_library::stacks::dir_in(
            &s.dir.join(crate::collections::DIR),
        ));
        assert_eq!(back.list, state.borrow().views.stacks.list);
        with_modifier(app, Key::Control, || {
            with_modifier(app, Key::Shift, || press(app, "G"))
        });
        assert_eq!(crate::testing::toast(app), "x2.tif's stack of 2 unstacked");
        assert_eq!(
            rows(app),
            ["x0.tif", "x1.tif", "x2.tif", "x3.tif", "x4.tif"]
        );
        assert!(on_disk(&s).is_empty());
        assert!(app.get_rows_held(), "and under an unstack");
        teardown(s);
    }

    /// A stack's badge folds and unfolds it with the grid where it was
    /// scrolled, wherever the frame on screen stands: far above, far
    /// below, in the stack, or its top. Above, at, and below what the
    /// grid shows alike. The frame chosen is not brought into view: the
    /// badge did not choose it. A key that moves it still does.
    #[test]
    fn a_badge_leaves_the_grid_where_it_was_scrolled() {
        let s = setup_of("scrolled", 96);
        let app = &s.app;
        choose(&s, 48, &[49, 50, 51]);
        app.invoke_stack_make();
        crate::testing::settle(app);
        let badge = |to: &str| {
            app.invoke_stack_badge(row(&s, cell(&s, 48)), true);
            crate::testing::settle(app);
            assert!(rows(app)[48].ends_with(to), "{}", rows(app)[48]);
        };
        // The stack's top in the middle of the grid, and a screen past it
        // either way.
        app.invoke_select(0);
        crate::testing::settle(app);
        assert_eq!(app.get_grid_scroll(), 0.0);
        app.invoke_scroll_by(100_000.0);
        let end = app.get_grid_scroll();
        let place = end / 2.0;
        assert!(place > 1.2 * app.get_grid_h(), "{end}");
        let mut wrong = Vec::new();
        for on in [0, 95, 47, 48, 50] {
            for from in [-1.0, 0.0, 1.0] {
                badge("[1/4]");
                choose(&s, on, &[]);
                crate::testing::settle(app);
                let to = place + from * app.get_grid_h();
                app.invoke_scroll_by(to - app.get_grid_scroll());
                let was = app.get_grid_scroll();
                crate::testing::settle(app);
                assert_eq!(app.get_grid_scroll(), was);
                badge("[4]");
                if app.get_grid_scroll() != was {
                    wrong.push((on, from, "fold", was, app.get_grid_scroll()));
                }
                app.invoke_scroll_by(was - app.get_grid_scroll());
                crate::testing::settle(app);
                badge("[1/4]");
                if app.get_grid_scroll() != was {
                    wrong.push((on, from, "unfold", was, app.get_grid_scroll()));
                }
                badge("[4]");
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");

        // The frame on screen far above, its row as it was or moved by
        // the fold: the next key that moves it brings it into view.
        for on in [0, 95] {
            choose(&s, on, &[]);
            crate::testing::settle(app);
            app.invoke_scroll_by(place - app.get_grid_scroll());
            badge("[1/4]");
            badge("[4]");
            assert_eq!(app.get_grid_scroll(), place);
            press(
                app,
                if on == 0 {
                    Key::RightArrow
                } else {
                    Key::LeftArrow
                },
            );
            crate::testing::settle(app);
            let now = app.get_grid_scroll();
            assert!((now - place).abs() > 100.0, "{on}: {now}");
        }
        teardown(s);
    }

    /// The strip under the grid holds the same way under a badge, except
    /// kept centered: there it goes to the frame on screen.
    #[test]
    fn a_badge_leaves_the_strip_where_it_was_scrolled() {
        let s = setup_of("strip-scrolled", 96);
        let app = &s.app;
        choose(&s, 48, &[49, 50, 51]);
        app.invoke_stack_make();
        crate::testing::settle(app);
        assert!(!app.get_strip_hidden() && app.get_strip_view() > 0.0);
        let badge = || {
            app.invoke_stack_badge(row(&s, cell(&s, 48)), false);
            crate::testing::settle(app);
        };
        app.invoke_strip_hold(1e6);
        let place = app.get_strip_scroll() / 2.0;
        assert!(place > app.get_strip_view());
        for on in [0, 95] {
            choose(&s, on, &[]);
            crate::testing::settle(app);
            app.invoke_strip_hold(place);
            assert_eq!(app.get_strip_scroll(), place);
            for way in ["unfold", "fold"] {
                badge();
                assert_eq!(app.get_strip_scroll(), place, "{way}, {on} on screen");
            }
        }
        app.set_strip_centered(true);
        crate::testing::settle(app);
        app.invoke_strip_hold(place);
        badge();
        assert!(app.get_strip_scroll() > place, "at the last frame");
        teardown(s);
    }

    /// Ninety-six frames, twenty of them, x20 to x39, in a closed stack.
    fn long_stack(what: &str) -> Setup {
        let s = setup_of(what, 96);
        choose(&s, 20, &(21..40).collect::<Vec<_>>());
        s.app.invoke_stack_make();
        crate::testing::settle(&s.app);
        s
    }

    /// Whether the strip and the grid each show frame `i` whole.
    fn in_sight(s: &Setup, i: usize) -> (bool, bool) {
        let at = row(s, cell(s, i));
        let app = &s.app;
        let (left, width) = crate::cells::strip_layout(app).place(at).unwrap();
        let from = app.get_strip_scroll();
        let strip = left >= from && left + width <= from + app.get_strip_view();
        let cell = app.get_tile_cell();
        let cols = crate::grid::columns(app.get_grid_w(), cell);
        let top = if app.get_lightbox() {
            0.0
        } else {
            crate::grid::tiles_top(app.get_grid_tiles().row_count() as i32, cell, cols)
        };
        let count = app.get_thumbs().row_count() as i32;
        let label = app.get_grid_label();
        let grid = crate::grid::Layout::square(cell, cols, count, &[], label).shows(
            app.get_grid_scroll(),
            app.get_grid_h(),
            at,
            top,
        );
        (strip, grid)
    }

    /// A badge clicked in one view leaves the other with the frame on
    /// screen in sight, if it showed it: a stack before it opened from the
    /// grid's badge pushes it along the strip, which follows, and the
    /// grid does under the strip's. Out of sight, it stays out.
    #[test]
    fn a_badge_in_one_view_leaves_the_other_its_frame() {
        let s = long_stack("other-view");
        let app = &s.app;
        for in_grid in [true, false] {
            let badge = || {
                app.invoke_stack_badge(row(&s, cell(&s, 20)), in_grid);
                crate::testing::settle(app);
            };
            let other = |(strip, grid): (bool, bool)| if in_grid { strip } else { grid };
            let scroll = || {
                if in_grid {
                    app.get_strip_scroll()
                } else {
                    app.get_grid_scroll()
                }
            };
            choose(&s, 0, &[]);
            crate::testing::settle(app);
            choose(&s, 60, &[]);
            crate::testing::settle(app);
            assert!(other(in_sight(&s, 60)));
            badge();
            assert!(other(in_sight(&s, 60)), "opened, in the grid: {in_grid}");
            badge();
            assert!(other(in_sight(&s, 60)), "closed, in the grid: {in_grid}");
            app.invoke_strip_hold(0.0);
            app.invoke_scroll_by(-1e6);
            assert!(!other(in_sight(&s, 60)));
            badge();
            assert_eq!(scroll(), 0.0, "the other view went to its frame");
            badge();
            assert_eq!(scroll(), 0.0, "the other view went to its frame");
        }
        teardown(s);
    }

    /// A long stack closed from its last member's badge, its top far out
    /// of sight: the view clicked in shows the top, wherever the frame on
    /// screen is.
    #[test]
    fn a_stack_closed_from_a_far_member_shows_its_top() {
        let s = setup_of("far-member", 96);
        let app = &s.app;
        choose(&s, 20, &(21..70).collect::<Vec<_>>());
        app.invoke_stack_make();
        crate::testing::settle(app);
        for in_grid in [true, false] {
            // The grid's members have badges in the lightbox alone.
            if in_grid {
                app.invoke_lightbox_enter();
            } else {
                app.invoke_lightbox_leave();
            }
            crate::testing::settle(app);
            for on in [0, 69, 95] {
                app.invoke_stack_badge(row(&s, cell(&s, 20)), in_grid);
                choose(&s, 69, &[]);
                crate::testing::settle(app);
                let place = (app.get_strip_scroll(), app.get_grid_scroll());
                choose(&s, on, &[]);
                crate::testing::settle(app);
                app.invoke_strip_hold(place.0);
                app.invoke_scroll_by(place.1 - app.get_grid_scroll());
                let mine = |(strip, grid): (bool, bool)| if in_grid { grid } else { strip };
                assert!(!mine(in_sight(&s, 20)) && mine(in_sight(&s, 69)));
                app.invoke_stack_badge(row(&s, cell(&s, 69)), in_grid);
                crate::testing::settle(app);
                assert!(mine(in_sight(&s, 20)), "{on} on screen, grid: {in_grid}");
            }
        }
        teardown(s);
    }

    /// The list changed by nobody at the window, a version a read
    /// brought and a member renamed on disk: the grid and the strip stay
    /// where they were scrolled. A new list not laid out yet still is,
    /// from its start.
    #[test]
    fn a_change_nobody_made_leaves_the_views_where_they_were() {
        let mut s = long_stack("nobody");
        let version = |s: &Setup, i: usize| {
            let mut st = s.state.borrow_mut();
            let f = st.file_by_path(&s.files[i]).unwrap();
            st.sidecars[f].new_version(None, Some("Warm")).unwrap();
            crate::versions::settle_later(&s.app);
            assert!(crate::versions::settle_pending(&mut st, &s.app, &s.worker) > 0);
        };
        s.app.invoke_select(0);
        crate::testing::settle(&s.app);
        s.app.invoke_scroll_by(1e6);
        s.app.invoke_strip_hold(1e6);
        let place = (
            s.app.get_strip_scroll() / 2.0,
            s.app.get_grid_scroll() / 2.0,
        );
        s.app.invoke_strip_hold(place.0);
        s.app.invoke_scroll_by(place.1 - s.app.get_grid_scroll());
        let at = |s: &Setup| (s.app.get_strip_scroll(), s.app.get_grid_scroll());
        assert_eq!(at(&s), place);

        version(&s, 2);
        crate::testing::settle(&s.app);
        assert!(rows(&s.app).contains(&"x02.tif/Warm".to_string()));
        assert_eq!(at(&s), place, "a version read");

        let to = s.files[30].with_file_name("x30b.tif");
        greycard_core::testing::rename_retry(&s.files[30], &to);
        let root = s.files[0].parent().unwrap().parent().unwrap().to_path_buf();
        let report = s.writer.index_tree(&root, &mut |_| {}).unwrap();
        crate::WORKER.with(|w| *w.borrow_mut() = Some(s.worker.clone()));
        healed(&s.state, &s.app, crate::stacks::Found::of(&report));
        crate::WORKER.with(|w| *w.borrow_mut() = None);
        crate::testing::settle(&s.app);
        assert_eq!(on_disk(&s)[0][10], "x30b.tif", "the stack followed");
        assert_eq!(at(&s), place, "a member renamed");

        crate::panel::browser::rebuild_browser(&mut s.state.borrow_mut(), &s.app);
        version(&s, 3);
        crate::testing::settle(&s.app);
        assert_eq!(at(&s), (0.0, 0.0), "a new list, from its start");
        teardown(s);
    }

    /// Verify that menu-bar stack state tracks the active photo and
    /// restores after dismissing a context menu opened on another photo.
    #[test]
    fn the_bars_stack_state_follows_the_selection_and_returns_after_a_context_menu() {
        let s = setup("bar-facts");
        let app = &s.app;
        choose(&s, 2, &[0]);
        app.invoke_stack_make();
        assert_eq!(rows(app), ["x1.tif", "x2.tif [2]", "x3.tif", "x4.tif"]);

        app.invoke_select(row(&s, cell(&s, 2)));
        app.invoke_bar_facts_asked();
        assert_eq!(app.get_menu_stack(), 2);
        app.invoke_select(row(&s, cell(&s, 3)));
        app.invoke_bar_facts_asked();
        assert_eq!(app.get_menu_stack(), 0);

        // Select x3 while also including the stack top (x2). Right-clicking x2
        // keeps the selection and loads x2's stack state.
        choose(&s, 3, &[2]);
        app.set_menu_up(true);
        app.invoke_frame_menu_asked(row(&s, cell(&s, 2)));
        assert_eq!(app.get_menu_stack(), 2);
        // Refreshes are skipped while the context menu is open.
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(400));
        assert_eq!(app.get_menu_stack(), 2);
        // After closing the menu without picking an item, bar state returns to x3.
        app.set_menu_up(false);
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(10));
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(400));
        assert_eq!(app.get_menu_stack(), 0);
        teardown(s);
    }

    /// Culling's arrows step over a closed stack as one frame and through
    /// an open one's members; closing it from a member opens its top.
    #[test]
    fn culling_steps_over_a_closed_stack_and_through_an_open_one() {
        let s = setup("cull");
        let (app, state, worker) = (&s.app, &s.state, &s.worker);
        choose(&s, 1, &[3]);
        app.invoke_stack_make();
        app.set_grid_open(false);
        crate::panel::cull::enter_cull(&mut state.borrow_mut(), app, 1);
        app.invoke_select(row(&s, cell(&s, 0)));
        let on = |st: &State| {
            st.current
                .and_then(|c| st.path_at(c))
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap()
        };
        let mut seen = Vec::new();
        for _ in 0..3 {
            app.invoke_step(1, false);
            seen.push(on(&state.borrow()));
        }
        assert_eq!(seen, ["x1.tif", "x2.tif", "x4.tif"]);
        // S in culling is the proof; the badge opens the stack.
        app.invoke_select(row(&s, cell(&s, 1)));
        press(app, "s");
        assert_eq!(rows(app), ["x0.tif", "x1.tif [2]", "x2.tif", "x4.tif"]);
        app.invoke_stack_badge(row(&s, cell(&s, 1)), true);
        seen.clear();
        for _ in 0..2 {
            app.invoke_step(1, false);
            seen.push(on(&state.borrow()));
        }
        assert_eq!(seen, ["x3.tif", "x2.tif"]);
        // Closed from x3, a member: x1, its top, is on screen.
        app.invoke_select(row(&s, cell(&s, 3)));
        toggle(&mut state.borrow_mut(), app, worker, None);
        assert_eq!(on(&state.borrow()), "x1.tif");
        assert_eq!(rows(app), ["x0.tif", "x1.tif [2]", "x2.tif", "x4.tif"]);
        teardown(s);
    }

    /// A closed stack is its top to everything that acts on the frames
    /// shown: the filter passes it when its top passes, and the
    /// selection an export or a collection takes is its top alone.
    #[test]
    fn a_closed_stack_is_its_top_to_the_filter_and_the_selection() {
        let s = setup("filter");
        let (app, state) = (&s.app, &s.state);
        choose(&s, 1, &[3]);
        app.invoke_stack_make();
        // The bar counts the frames shown: x3, behind the top, is not.
        assert_eq!(app.global::<crate::FilterState>().get_total(), 4);
        // Add to collection takes the top's frame, not the stack's.
        app.invoke_collection_menu_new();
        assert!(matches!(
            &state.borrow().views.collections_held.asked,
            Some(crate::panel::collections::Asked::New { add }) if add.len() == 1
        ));
        state.borrow_mut().views.collections_held.asked = None;
        app.set_collection_sheet_open(false);
        // x3, behind the top, rated; the filter at three stars.
        {
            let mut st = state.borrow_mut();
            let x3 = st.file_by_path(&s.files[3]).unwrap();
            st.sidecars[x3].meta.rating = 3;
            st.views.filter.stars = crate::filter::Stars::AtLeast(3);
        }
        crate::panel::cull::apply_filter(state, app);
        assert!(rows(app).is_empty(), "{:?}", rows(app));
        // Opened, x3 passes on its own.
        let mut st = state.borrow_mut();
        let top = st.own_cell(st.file_by_path(&s.files[1]).unwrap()).unwrap();
        let id = stack_of(&st, top).unwrap().0.id;
        st.views.stacks.set_open(&id, true);
        settle(&mut st, app, &s.worker);
        assert_eq!(rows(app), ["x3.tif [2/2]"]);
        // Closed again with the top rated: the stack, by its top.
        st.views.stacks.set_open(&id, false);
        let x1 = st.file_by_path(&s.files[1]).unwrap();
        st.sidecars[x1].meta.rating = 3;
        settle(&mut st, app, &s.worker);
        assert_eq!(rows(app), ["x1.tif [2]"]);
        drop(st);
        teardown(s);
    }

    /// A member gone from the disk is not shown or counted and stays in
    /// the file; the first member there is the top. A frame the window
    /// moves out of the folder (a rejects move, a delete) leaves its
    /// stack. A pass that finds a member renamed carries its path.
    #[test]
    fn a_member_gone_moved_out_or_renamed() {
        let mut s = setup("gone");
        choose(&s, 1, &[2, 4]);
        s.app.invoke_stack_make();
        // x1, the top, deleted by another hand, and the index's pass.
        std::fs::remove_file(&s.files[1]).unwrap();
        let shoot = s.files[0].parent().unwrap().to_path_buf();
        s.writer.index_folder(&shoot, &mut |_| {}).unwrap();
        open_view(&s.state, &s.app, &s.worker, View::Roots(None));
        land_sent(&s.state, &s.app, &s.worker);
        assert_eq!(rows(&s.app), ["x0.tif", "x2.tif [2]", "x3.tif"]);
        assert_eq!(on_disk(&s), [["x1.tif", "x2.tif", "x4.tif"]]);

        // x2 moved out of the folder by the window: it leaves; the
        // stack shows one member and is no stack in the list, kept.
        {
            let mut st = s.state.borrow_mut();
            let x2 = st.file_by_path(&s.files[2]).unwrap();
            crate::panel::cull::drop_files(&mut st, &s.app, &s.worker, &[x2], "moved".into());
        }
        assert_eq!(rows(&s.app), ["x0.tif", "x3.tif", "x4.tif"]);
        assert_eq!(on_disk(&s), [["x1.tif", "x4.tif"]]);

        // x4 renamed by another hand: the pass's move carries it.
        let renamed = s.files[4].with_file_name("x5.tif");
        greycard_core::testing::rename_retry(&s.files[4], &renamed);
        let report = s.writer.index_folder(&shoot, &mut |_| {}).unwrap();
        assert_eq!(report.moved_files.len(), 1, "{report:?}");
        healed(&s.state, &s.app, crate::stacks::Found::of(&report));
        assert_eq!(on_disk(&s), [["x1.tif", "x5.tif"]]);
        teardown(s);
    }

    /// A stack another machine made in this shoot, carried beside its
    /// frames, comes in with the pass over the folder and shows in the
    /// grid; this window's own is carried there in turn.
    #[test]
    fn a_stack_carried_from_another_machine_shows_in_the_grid() {
        let mut s = setup("carried");
        let shoot = s.files[0].parent().unwrap().to_path_buf();
        let refs: Vec<Reference> = [3, 0, 1]
            .iter()
            .map(|&i| {
                let row = s.writer.by_path(&s.files[i]).unwrap().unwrap();
                Reference {
                    hash: row.hash,
                    hint: crate::collections::hint_of(&row.path),
                    version: None,
                }
            })
            .collect();
        let mut theirs = greycard_library::stacks::Stack::new(refs);
        theirs.stamp(1, "elsewhere");
        greycard_library::carry::put(
            &shoot,
            &greycard_library::carry::Item::Stack(theirs.clone()),
        )
        .unwrap();
        let report = s.writer.index_folder(&shoot, &mut |_| {}).unwrap();
        assert_eq!(report.sets.len(), 1, "{report:?}");
        crate::panel::carried::landed(&s.state, &s.app, &report.sets);
        land_sent(&s.state, &s.app, &s.worker);
        assert_eq!(rows(&s.app), ["x2.tif", "x3.tif [3]", "x4.tif"]);
        assert_eq!(on_disk(&s), [["x3.tif", "x0.tif", "x1.tif"]]);
        // A pass that finds the copy as it was brings nothing again.
        let again = s.writer.index_folder(&shoot, &mut |_| {}).unwrap();
        assert!(again.sets.is_empty());

        // With a carrier, this window's stack goes beside its frames.
        {
            let mut st = s.state.borrow_mut();
            let library = s.dir.join("index").join("library.sqlite");
            st.views
                .library
                .roots
                .save(&greycard_library::Roots::path_beside(&library))
                .unwrap();
            crate::panel::carried::attach(&mut st, &library);
        }
        let made = {
            let mut st = s.state.borrow_mut();
            let refs: Vec<Reference> = [2, 4]
                .iter()
                .map(|&i| {
                    let row = s.writer.by_path(&s.files[i]).unwrap().unwrap();
                    Reference {
                        hash: row.hash,
                        hint: crate::collections::hint_of(&row.path),
                        version: None,
                    }
                })
                .collect();
            st.views.stacks.make(refs)
        };
        let names: Vec<String> = greycard_library::carry::read_folder(&shoot)
            .into_iter()
            .map(|f| f.name)
            .collect();
        assert!(names.contains(&format!("{made}.stack.json")), "{names:?}");
        assert!(
            names.contains(&format!("{}.stack.json", theirs.id)),
            "{names:?}"
        );
        teardown(s);
    }

    /// A version is a member by its own: on top, it shows beside its
    /// file's own; its file's own stacked under it is behind it.
    #[test]
    fn versions_in_a_stack() {
        let s = setup("versions");
        let (app, state, worker) = (&s.app, &s.state, &s.worker);
        let warm = {
            let mut st = state.borrow_mut();
            let x0 = st.file_by_path(&s.files[0]).unwrap();
            let id = st.sidecars[x0].new_version(None, Some("Warm")).unwrap();
            crate::versions::settle(&mut st, app, worker);
            id
        };
        assert_eq!(
            rows(app),
            [
                "x0.tif",
                "x0.tif/Warm",
                "x1.tif",
                "x2.tif",
                "x3.tif",
                "x4.tif"
            ]
        );
        let warm_cell = || {
            let st = state.borrow();
            let x0 = st.file_by_path(&s.files[0]).unwrap();
            st.cell_of(x0, Some(&warm)).unwrap()
        };
        // Warm on top, with x2.
        let w = warm_cell();
        app.invoke_select(row(&s, w));
        state.borrow_mut().views.picked = vec![w, cell(&s, 2)];
        app.invoke_stack_make();
        assert_eq!(
            rows(app),
            ["x0.tif", "x0.tif/Warm [2]", "x1.tif", "x3.tif", "x4.tif"]
        );
        assert_eq!(on_disk(&s), [["x0.tif/v", "x2.tif"]]);
        // The file's own stacked with Warm, the closed top, which brings
        // its stack along: x0's own goes behind them.
        let w = warm_cell();
        app.invoke_select(row(&s, w));
        state.borrow_mut().views.picked = vec![cell(&s, 0), w];
        app.invoke_stack_make();
        assert_eq!(on_disk(&s), [["x0.tif/v", "x2.tif", "x0.tif"]]);
        assert_eq!(rows(app), ["x0.tif/Warm [3]", "x1.tif", "x3.tif", "x4.tif"]);
        wants_agree(&s);
        {
            let st = state.borrow();
            let x0 = st.file_by_path(&s.files[0]).unwrap();
            assert_eq!(st.own_cell(x0), None, "the file's own is behind");
            assert_eq!(st.file_cell(x0), Some(0));
        }
        // Warm gone from the sidecar (a join, a read): its cell asks to
        // go, and the first member left, x2, comes up.
        {
            let mut st = state.borrow_mut();
            let x0 = st.file_by_path(&s.files[0]).unwrap();
            st.sidecars[x0].delete_version(&warm);
            assert!(crate::rows::versions_differ(&st, x0));
            crate::versions::settle(&mut st, app, worker);
        }
        assert_eq!(rows(app), ["x1.tif", "x2.tif [2]", "x3.tif", "x4.tif"]);
        wants_agree(&s);
        teardown(s);
    }

    /// Compare stack from the lightbox's loupe: the grid opens and
    /// shuts in one go, and the strip is still handed over, so Compare
    /// shows one picture's strip and F6 there is its own.
    #[test]
    fn compare_stack_from_the_lightboxs_loupe_has_one_pictures_strip() {
        use slint::platform::Key;
        let s = setup("compare-strip");
        let app = &s.app;
        choose(&s, 1, &[2, 3]);
        app.invoke_stack_make();
        crate::testing::settle(app);
        assert!(app.get_grid_open());
        press(app, Key::F6);
        assert!(app.get_strip_hidden(), "the grid's, away");
        press(app, "l");
        press(app, Key::Return);
        assert!(app.get_lightbox_loupe(), "the lightbox's loupe");
        let x1 = row(&s, cell(&s, 1));
        app.invoke_frame_menu_asked(x1);
        app.invoke_stack_compare();
        crate::testing::settle(app);
        assert!(!app.get_lightbox() && !app.get_grid_open(), "in Compare");
        assert!(!app.get_strip_hidden(), "one picture's, showing");
        press(app, Key::F6);
        let kept = crate::panel::startup::remember(app);
        assert!(
            kept.hide_grid_strip && kept.hide_strip,
            "F6 put its own away"
        );
        teardown(s);
    }

    /// Compare stack opens a closed stack and shows its members side by
    /// side in culling, the view kept to the stack as it changes.
    #[test]
    fn compare_stack_shows_the_members_side_by_side() {
        let s = setup("compare");
        let (app, state, worker) = (&s.app, &s.state, &s.worker);
        choose(&s, 1, &[2, 3]);
        app.invoke_stack_make();
        let x1 = row(&s, cell(&s, 1));
        app.invoke_frame_menu_asked(x1);
        assert_eq!(app.get_menu_stack(), 3);
        app.invoke_stack_compare();
        let id = {
            let st = state.borrow();
            let cull = st.culling.cull.as_ref().expect("culling");
            assert_eq!(cull.compare, 3);
            cull.stack_of.clone().unwrap()
        };
        assert_eq!(
            state.borrow().culling.cull.as_ref().unwrap().set.as_deref(),
            Some([cell(&s, 1), cell(&s, 2), cell(&s, 3)].as_slice())
        );
        assert!(!app.get_grid_open());
        assert_eq!(app.get_status(), "comparing x1.tif's stack");
        // x2 out of the stack: the view closes up on the two left.
        {
            let mut st = state.borrow_mut();
            st.views.stacks.remove_at(&id, &[1]);
            crate::versions::settle(&mut st, app, worker);
            let cull = st.culling.cull.as_ref().unwrap();
            assert_eq!(cull.compare, 2);
            assert_eq!(cull.stack_of.as_deref(), Some(id.as_str()));
        }
        assert_eq!(
            state.borrow().culling.cull.as_ref().unwrap().set.as_deref(),
            Some([cell(&s, 1), cell(&s, 3)].as_slice())
        );
        // Unstacked: the view is no longer the stack's.
        {
            let mut st = state.borrow_mut();
            st.views.stacks.unstack(&id);
            crate::versions::settle(&mut st, app, worker);
            assert_eq!(st.culling.cull.as_ref().unwrap().stack_of, None);
        }
        teardown(s);
    }

    /// Delete version on a member takes its reference out of the stack's
    /// file, as a delete of a file does; the stack's next member comes up.
    #[test]
    fn delete_version_takes_it_out_of_its_stack() {
        let s = setup("delete-version");
        let (app, state, worker) = (&s.app, &s.state, &s.worker);
        let (x0, warm) = {
            let mut st = state.borrow_mut();
            let x0 = st.file_by_path(&s.files[0]).unwrap();
            // Its sidecar in hand, as a version's delete asks.
            st.from_row[x0] = crate::rows::FromRow::read();
            let id = st.sidecars[x0].new_version(None, Some("Warm")).unwrap();
            crate::versions::settle(&mut st, app, worker);
            (x0, id)
        };
        let w = state.borrow().cell_of(x0, Some(&warm)).unwrap();
        app.invoke_select(row(&s, w));
        state.borrow_mut().views.picked = vec![w, cell(&s, 1), cell(&s, 2)];
        app.invoke_stack_make();
        assert_eq!(on_disk(&s), [["x0.tif/v", "x1.tif", "x2.tif"]]);
        {
            let mut st = state.borrow_mut();
            let w = st.cell_of(x0, Some(&warm)).unwrap();
            crate::panel::versions::ask_delete(&mut st, app, &[w]);
            crate::panel::versions::answered(&mut st, app, worker, 1);
        }
        assert_eq!(on_disk(&s), [["x1.tif", "x2.tif"]]);
        assert_eq!(rows(app), ["x0.tif", "x1.tif [2]", "x3.tif", "x4.tif"]);
        teardown(s);
    }

    /// Two stack files claiming one frame (two editors): the older has
    /// it, the newer is left with one and is no stack, as the command
    /// line has it; a new stack takes its frames out of the others.
    /// The menu counts what Stack would make: a closed top chosen brings
    /// its stack.
    #[test]
    fn a_frame_two_stacks_claim_is_the_older_s() {
        let s = setup("claimed");
        let (app, state, worker) = (&s.app, &s.state, &s.worker);
        {
            let mut st = state.borrow_mut();
            let hint = |i: usize| greycard_library::collections::hint_of(&s.files[i]);
            let r = |i: usize| Reference {
                hash: format!("h{i}"),
                hint: hint(i),
                version: None,
            };
            let mut older = greycard_library::stacks::Stack::new(vec![r(0), r(2)]);
            let mut newer = greycard_library::stacks::Stack::new(vec![r(2), r(3)]);
            older.made = 10;
            newer.made = 20;
            let dir = greycard_library::stacks::dir_in(&s.dir.join(crate::collections::DIR));
            newer.write(&dir).unwrap();
            older.write(&dir).unwrap();
            st.views.stacks = crate::stacks::Store::load(dir);
            crate::versions::settle(&mut st, app, worker);
        }
        assert_eq!(rows(app), ["x0.tif [2]", "x1.tif", "x3.tif", "x4.tif"]);
        wants_agree(&s);
        // x0's closed stack and x4 chosen: the stack would hold three.
        choose(&s, 0, &[4]);
        app.invoke_frame_menu_asked(row(&s, cell(&s, 0)));
        assert!(app.get_menu_can_stack());
        assert_eq!(app.get_menu_stack_holds(), 3);
        app.invoke_stack_make();
        assert_eq!(crate::testing::toast(app), "3 frames stacked under x0.tif");
        // Both gave their frames up and, left with one or none, went.
        assert_eq!(on_disk(&s), [["x0.tif", "x2.tif", "x4.tif"]]);
        assert_eq!(rows(app), ["x0.tif [3]", "x1.tif", "x3.tif"]);
        teardown(s);
    }

    /// A frame the window follows on an archive's copy is stacked, and
    /// found, by its local path.
    #[test]
    fn a_followed_frame_is_stacked_by_its_local_path() {
        let s = setup("followed");
        let (app, state, worker) = (&s.app, &s.state, &s.worker);
        let copy = s.dir.join("archive").join("x1.tif");
        std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
        std::fs::copy(&s.files[1], &copy).unwrap();
        {
            let mut st = state.borrow_mut();
            let x1 = st.file_by_path(&s.files[1]).unwrap();
            st.move_file(x1, copy.clone());
            crate::sync::follow_for_test(
                &mut st,
                copy.clone(),
                s.files[1].clone(),
                s.dir.join("archive"),
            );
            crate::versions::settle(&mut st, app, worker);
        }
        let x1 = {
            let st = state.borrow();
            st.own_cell(st.file_by_path(&copy).unwrap()).unwrap()
        };
        app.invoke_select(row(&s, x1));
        state.borrow_mut().views.picked = vec![x1, cell(&s, 2)];
        app.invoke_stack_make();
        assert_eq!(on_disk(&s), [["x1.tif", "x2.tif"]], "{}", app.get_status());
        let hints: Vec<String> = state.borrow().views.stacks.list[0]
            .refs
            .iter()
            .map(|r| r.hint.clone())
            .collect();
        assert_eq!(
            hints[0],
            greycard_library::collections::hint_of(&s.files[1])
        );
        assert_eq!(rows(app), ["x0.tif", "x1.tif [2]", "x3.tif", "x4.tif"]);
        teardown(s);
    }

    /// A stack is made of one folder's frames, and not in a
    /// collection's list.
    #[test]
    fn a_stack_is_of_one_folder() {
        let mut s = setup("folders");
        let other = s.dir.join("photos").join("other");
        std::fs::create_dir_all(&other).unwrap();
        write_frame(&other.join("y.tif"), &R5, 40);
        s.writer.index_folder(&other, &mut |_| {}).unwrap();
        open_view(&s.state, &s.app, &s.worker, View::Roots(None));
        land_sent(&s.state, &s.app, &s.worker);
        let y = {
            let st = s.state.borrow();
            st.own_cell(st.file_by_path(&other.join("y.tif")).unwrap())
                .unwrap()
        };
        s.app.invoke_select(row(&s, cell(&s, 0)));
        s.state.borrow_mut().views.picked = vec![cell(&s, 0), y];
        s.app.invoke_stack_make();
        assert_eq!(
            s.app.get_status(),
            "a stack is made of frames in one folder"
        );
        assert!(on_disk(&s).is_empty());
        s.state.borrow_mut().views.collection_frames = Some(Vec::new());
        s.app.invoke_stack_make();
        assert_eq!(
            s.app.get_status(),
            "a stack is made in a folder's list, not in a collection's"
        );
        s.state.borrow_mut().views.collection_frames = None;
        teardown(s);
    }

    /// The stacks' files, whole, whatever their names.
    fn whole(s: &Setup) -> Vec<String> {
        let dir = greycard_library::stacks::dir_in(&s.dir.join(crate::collections::DIR));
        let mut out: Vec<String> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .map(|e| std::fs::read_to_string(e.unwrap().path()).unwrap())
            .collect();
        out.sort();
        out
    }

    /// Ctrl+Z after Ctrl+G and after Ctrl+Shift+G takes the one action
    /// back, the list and the files as they were, and Ctrl+Shift+Z makes
    /// it again; a rating given since goes first, as the later. A stack
    /// put back over the frame on screen shows its top.
    #[test]
    fn stack_and_unstack_are_undone_and_redone_by_the_keys() {
        let s = setup("undo-keys");
        let app = &s.app;
        let undo = || with_modifier(app, Key::Control, || press(app, "z"));
        let redo = || {
            with_modifier(app, Key::Control, || {
                with_modifier(app, Key::Shift, || press(app, "Z"))
            })
        };
        let plain = ["x0.tif", "x1.tif", "x2.tif", "x3.tif", "x4.tif"];
        choose(&s, 1, &[3, 4]);
        with_modifier(app, Key::Control, || press(app, "g"));
        let stacked = whole(&s);
        for _ in 0..2 {
            undo();
            assert_eq!(crate::testing::toast(app), "Undone");
            assert_eq!(rows(app), plain);
            assert!(whole(&s).is_empty());
            wants_agree(&s);
            redo();
            assert_eq!(crate::testing::toast(app), "Redone");
            assert_eq!(rows(app), ["x0.tif", "x1.tif [3]", "x2.tif"]);
            assert_eq!(whole(&s), stacked);
            wants_agree(&s);
        }

        // Another by hand, open; both taken apart in one step.
        choose(&s, 0, &[2]);
        app.invoke_stack_make();
        press(app, "s");
        let both = ["x0.tif [1/2]", "x2.tif [2/2]", "x1.tif [3]"];
        assert_eq!(rows(app), both);
        let were = whole(&s);
        app.invoke_select_all();
        app.invoke_stack_unmake();
        assert_eq!(crate::testing::toast(app), "2 stacks unstacked");
        assert_eq!(rows(app), plain);
        // x4 rated since, then on screen as its stack comes back.
        choose(&s, 4, &[]);
        press(app, "3");
        undo();
        assert_eq!(crate::testing::toast(app), "Undo: No stars");
        assert_eq!(rows(app), plain);
        undo();
        assert_eq!(rows(app), both);
        assert_eq!(whole(&s), were);
        assert_eq!(s.state.borrow().current, Some(cell(&s, 1)), "its top");
        wants_agree(&s);
        redo();
        assert_eq!(rows(app), plain);
        assert!(whole(&s).is_empty());
        teardown(s);
    }

    /// In Develop the undo reaches a stack action over the open frame,
    /// and none over others, as with the marks; in culling, the last one
    /// done.
    #[test]
    fn develop_undoes_a_stack_action_on_the_open_frame_alone() {
        let s = setup("undo-develop");
        let app = &s.app;
        choose(&s, 1, &[3]);
        app.invoke_stack_make();
        let stacked = whole(&s);
        app.set_grid_open(false);
        app.invoke_select(row(&s, cell(&s, 0)));
        app.invoke_undo();
        assert_eq!(whole(&s), stacked, "x0 is in no step");
        app.invoke_select(row(&s, cell(&s, 1)));
        app.invoke_undo();
        assert!(whole(&s).is_empty());
        app.invoke_redo();
        assert_eq!(whole(&s), stacked);
        app.invoke_select(row(&s, cell(&s, 0)));
        crate::panel::cull::enter_cull(&mut s.state.borrow_mut(), app, 1);
        app.invoke_undo();
        assert!(whole(&s).is_empty(), "culling's is the last done");
        teardown(s);
    }

    /// Frames the window moved out of the folder between an Unstack and
    /// its undo come back in no stack.
    #[test]
    fn a_frame_moved_out_since_is_not_put_back() {
        let s = setup("undo-moved-out");
        let app = &s.app;
        choose(&s, 1, &[2, 4]);
        app.invoke_stack_make();
        app.invoke_stack_unmake();
        assert!(whole(&s).is_empty());
        {
            let mut st = s.state.borrow_mut();
            let x2 = st.file_by_path(&s.files[2]).unwrap();
            crate::panel::cull::drop_files(&mut st, app, &s.worker, &[x2], "moved".into());
        }
        app.invoke_undo();
        assert_eq!(on_disk(&s), [["x1.tif", "x4.tif"]]);
        assert_eq!(rows(app), ["x0.tif", "x1.tif [2]", "x3.tif"]);
        teardown(s);
    }

    /// A stack the writer found gone leaves the list on screen, though an
    /// undo that changed nothing came before the window heard of it.
    #[test]
    fn a_stack_found_gone_leaves_the_rows_after_an_idle_undo() {
        let s = setup("undo-lost");
        let app = &s.app;
        choose(&s, 1, &[2]);
        app.invoke_stack_make();
        let made = s.state.borrow().views.stacks.list[0].id.clone();
        choose(&s, 3, &[4]);
        app.invoke_stack_make();
        {
            let mut st = s.state.borrow_mut();
            let store = std::mem::take(&mut st.views.stacks);
            st.views.stacks = store.threaded(|| {});
            let other = st.views.stacks.list.iter().find(|l| l.id != made);
            let other = other.unwrap().id.clone();
            // Taken apart by hand: the undo of the last Stack has nothing
            // to put back.
            st.views.stacks.remove_at(&other, &[1]);
            settle(&mut st, app, &s.worker);
            assert!(st.views.stacks.wait());
            let dir = greycard_library::stacks::dir_in(&s.dir.join(crate::collections::DIR));
            std::fs::remove_file(greycard_library::stacks::file_of(&dir, &made)).unwrap();
            st.views.stacks.set_open(&made, true);
            assert!(st.views.stacks.wait());
        }
        assert_eq!(rows(app), ["x0.tif", "x1.tif [2]", "x3.tif", "x4.tif"]);
        app.invoke_undo();
        lost_elsewhere(&s.state, app, &s.worker);
        assert_eq!(
            rows(app),
            ["x0.tif", "x1.tif", "x2.tif", "x3.tif", "x4.tif"]
        );
        teardown(s);
    }

    /// The same where a pass brings copies that show nothing of the
    /// stacks: revisions alone of one that is here, then those and a
    /// collection. Each writes a stack, and says nothing changed.
    #[test]
    fn a_stack_found_gone_leaves_the_rows_after_a_pass_of_revisions() {
        use greycard_library::carry::{Item, read_folder};
        for with_a_collection in [false, true] {
            let s = setup(&format!("pass-lost-{with_a_collection}"));
            let app = &s.app;
            choose(&s, 1, &[2]);
            app.invoke_stack_make();
            let made = s.state.borrow().views.stacks.list[0].id.clone();
            choose(&s, 3, &[4]);
            app.invoke_stack_make();
            let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let called = || calls.load(std::sync::atomic::Ordering::SeqCst);
            let mut theirs = {
                let mut st = s.state.borrow_mut();
                let store = std::mem::take(&mut st.views.stacks);
                let heard = calls.clone();
                st.views.stacks = store.threaded(move || {
                    heard.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                });
                let stacks = &mut st.views.stacks;
                let dir = greycard_library::stacks::dir_in(&s.dir.join(crate::collections::DIR));
                std::fs::remove_file(greycard_library::stacks::file_of(&dir, &made)).unwrap();
                stacks.set_open(&made, true);
                assert!(stacks.wait());
                stacks.list.iter().find(|l| l.id != made).unwrap().clone()
            };
            // Its top changed and put back elsewhere: the same stack, with
            // two revisions more.
            let other = theirs.id.clone();
            for at in [2, 3] {
                theirs.refs.swap(0, 1);
                theirs.stamp(at, "elsewhere");
            }
            let theirs_revs = theirs.lineage.revs.clone();
            let shoot = s.files[0].parent().unwrap();
            greycard_library::carry::put(shoot, &Item::Stack(theirs)).unwrap();
            if with_a_collection {
                let mut picks = crate::collections::Collection::new("Picks");
                let hint = crate::collections::hint_of(&s.files[0]);
                picks.refs = vec![Reference {
                    hash: "h0".into(),
                    hint,
                    version: None,
                }];
                picks.stamp(1, "elsewhere");
                greycard_library::carry::put(shoot, &Item::Collection(picks)).unwrap();
            }
            let before = called();
            crate::panel::carried::landed(&s.state, app, &read_folder(shoot));
            {
                let st = s.state.borrow();
                assert!(st.views.stacks.wait());
                let revs = &st.views.stacks.stack(&other).unwrap().lineage.revs;
                assert!(theirs_revs.iter().all(|r| revs.contains(r)), "taken in");
                let picks = usize::from(with_a_collection);
                assert_eq!(st.views.collections.list.len(), picks);
            }
            assert!(called() > before, "the window is called again");
            lost_elsewhere(&s.state, app, &s.worker);
            assert_eq!(rows(app), ["x0.tif", "x1.tif", "x2.tif", "x3.tif [2]"]);
            teardown(s);
        }
    }

    /// How long the window's thread is held by Unstack over a whole list
    /// and by its undo and redo, the choosing and the list made again
    /// with them, carried copies on: timed, not judged. The counts as in
    /// `stacks::timing`.
    #[test]
    #[ignore = "a timing, for a person to read"]
    fn a_long_list_unstacked_undone_and_redone() {
        let counts = std::env::var("GREYCARD_STACK_COUNTS").unwrap_or("200,5000".into());
        for n in counts.split(',').map(|n| n.parse::<usize>().unwrap()) {
            let s = setup_of("timing", n * 2);
            let app = &s.app;
            let stacks = s.files.chunks(2).map(|two| {
                let of = |p: &PathBuf| Reference {
                    hash: String::new(),
                    hint: greycard_library::collections::hint_of(p),
                    version: None,
                };
                two.iter().map(of).collect()
            });
            {
                let mut st = s.state.borrow_mut();
                st.views.stacks.make_all(stacks.collect());
                let collections = s.dir.join(crate::collections::DIR);
                let carrier = crate::carried::Carrier::start(&collections, None);
                let store = std::mem::take(&mut st.views.stacks);
                st.views.stacks = store.threaded(|| {});
                st.views.stacks.carrier = Some(std::sync::Arc::new(carrier));
                settle(&mut st, app, &s.worker);
            }
            app.invoke_select(0);
            app.invoke_select_all();
            let timed = |what: &str, act: &dyn Fn()| {
                let started = std::time::Instant::now();
                act();
                eprintln!("{n} stacks, {what}: {:?} held", started.elapsed());
                s.state.borrow().views.stacks.wait();
            };
            let held = || s.state.borrow().views.stacks.list.len();
            timed("unstacked", &|| app.invoke_stack_unmake());
            assert_eq!(held(), 0);
            timed("undone", &|| app.invoke_undo());
            assert_eq!(held(), n);
            timed("redone", &|| app.invoke_redo());
            assert_eq!(held(), 0);
            teardown(s);
        }
    }
}
