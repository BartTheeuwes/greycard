//! Back and forward navigation across screens, like a web browser's
//! history. Triggered from the top bar buttons, Alt+Left and Alt+Right,
//! or mouse side buttons.
//!
//! A screen is a place, a module, and the module's view (for example,
//! Library's grid, its Loupe, or Develop on a folder). Every screen
//! shown is recorded in order, including revisits. Changing a tool,
//! frame, filter, or sheet does not add a stop.
//!
//! A place is a folder, all the roots, or a collection. Every list the
//! browser takes lands through `recent::opened`, which hands the place
//! here ([`Visited::landed`]): a new one puts the place before it on
//! the back stack and clears the forward one, however it was opened (a
//! tile, the tree, Recently opened, Open folder). The stacks move only
//! when a place lands: a press asks for a place, and should something
//! else land first (a tile clicked meanwhile), or nothing land at all
//! (a folder emptied meanwhile), the history holds what was shown. A
//! place no longer there is dropped, and one not answering passed over
//! and kept, each with a line in the log. Each place on a stack keeps
//! the frame current when it was left, and back or forward opens it on
//! that frame when its list still has it. The history is the window's,
//! for the session.
//!
//! The window computes `screen` from its UI flags. It is read after the
//! event that changed it, or after a list lands ([`settle`]), once all
//! flags have updated, so multi-flag transitions (such as opening a
//! folder from the Loupe) record one stop. While a requested list is
//! loading, screen reads are suppressed (`reading`) until the read lands
//! or ends so intermediate screens are not recorded.
//!
//! Stepping to a stop in the already-open place avoids disk I/O and
//! switches screens via `show-screen` (the same path as the module strip
//! and view switch). Stepping to another place opens that place first
//! and applies the target screen when its list lands. Saved frames are
//! restored only when changing lists, while same-place steps keep the current
//! frame. If a target screen cannot be shown (for example, Loupe on an
//! emptied folder), the history accepts whatever screen ends up shown.

use std::collections::VecDeque;
use std::fmt;
use std::path::PathBuf;
use std::rc::Rc;

use slint::ComponentHandle;

use crate::roots::View;
use crate::worker::Worker;
use crate::{App, Shared, State, tr};

/// Maximum stops kept on each stack (oldest entries are evicted first).
const KEPT: usize = 500;

/// Direction of a navigation step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Direction {
    Back,
    Forward,
}

impl Direction {
    fn from_back(back: bool) -> Self {
        if back { Self::Back } else { Self::Forward }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Back => "back",
            Self::Forward => "forward",
        }
    }
}

/// A list the browser can be asked for again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// One folder: from the disk, of a root's tree, or a root itself.
    /// How it is listed (from the disk or the index, with the folders
    /// under it or not) is the switch's and the roots', not the
    /// place's, so a folder is one place however it was opened.
    Folder(PathBuf),
    /// Every root.
    AllRoots,
    /// A collection, by its id.
    Collection(String),
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Place::Folder(dir) => write!(f, "{}", dir.display()),
            Place::AllRoots => write!(f, "all roots"),
            Place::Collection(id) => write!(f, "the collection {id}"),
        }
    }
}

/// A module, as the window's `workspace` names it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Module {
    #[default]
    Library,
    Develop,
}

/// A view of Library. Develop has none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Show {
    #[default]
    Grid,
    Loupe,
    Compare,
    Lightbox,
}

/// What the window shows of a place: the module, and the view for a
/// module that has views.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Screen {
    pub(crate) module: Module,
    pub(crate) view: Option<Show>,
}

impl Default for Screen {
    fn default() -> Self {
        Screen {
            module: Module::Library,
            view: Some(Show::Grid),
        }
    }
}

impl Screen {
    /// Parses the window's `screen`, such as `"library/grid"` or
    /// `"develop/"`. Returns `None` for an unknown module or Library view.
    pub(crate) fn named(name: &str) -> Option<Screen> {
        let (module, view) = name.split_once('/').unwrap_or((name, ""));
        let module = match module {
            "library" => Module::Library,
            "develop" => Module::Develop,
            _ => {
                tracing::warn!("visited: unknown screen {name:?}");
                return None;
            }
        };
        let view = match module {
            Module::Library => Some(match view {
                "grid" => Show::Grid,
                "loupe" => Show::Loupe,
                "compare" => Show::Compare,
                "lightbox" => Show::Lightbox,
                _ => {
                    tracing::warn!("visited: unknown screen {name:?}");
                    return None;
                }
            }),
            Module::Develop => None,
        };
        Some(Screen { module, view })
    }

    fn module_name(self) -> &'static str {
        match self.module {
            Module::Library => "library",
            Module::Develop => "develop",
        }
    }

    fn view_name(self) -> &'static str {
        match self.view {
            Some(Show::Grid) => "grid",
            Some(Show::Loupe) => "loupe",
            Some(Show::Compare) => "compare",
            Some(Show::Lightbox) => "lightbox",
            None => "",
        }
    }
}

impl fmt::Display for Screen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.view {
            Some(_) => write!(f, "{} {}", self.module_name(), self.view_name()),
            None => write!(f, "{}", self.module_name()),
        }
    }
}

/// What Compare was showing, so that going back to a stop in Compare
/// can show it again. Kept as what the set is made of (a file or a
/// stack id), never as rows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Compared {
    /// The chosen frames, or the open frame and the ones after it.
    #[default]
    Chosen,
    /// A file and its versions (Compare versions).
    Versions(PathBuf),
    /// A stack's frames, by the stack's id.
    Stack(String),
}

/// A screen on a stack, with what it was left on: the current frame
/// (none if no frame was current) and what Compare was showing. The
/// frame is kept as a file, as the selection keeps files (§156), and
/// not as a row, because the filter and the sort move rows. Each thing
/// a stop keeps is restored by the function a user action would call,
/// and that function decides what happens when the thing is gone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Stop {
    place: Place,
    screen: Screen,
    frame: Option<PathBuf>,
    compared: Compared,
}

/// A press's place asked for and not landed yet: where it is on the
/// stack it was taken from, counted from the nearest, and the places
/// nearer it found gone.
#[derive(Clone, Debug)]
struct Asked {
    dir: Direction,
    at: usize,
    gone: Vec<usize>,
    to: Place,
}

/// How the next screen read from the window should be handled.
#[derive(Default)]
enum ScreenSync {
    /// Normal operation: compare against `at` and push a stop if changed.
    #[default]
    Ready,
    /// A place landed or a step moved the stacks, so accept the next screen as
    /// `at` without pushing a stop. If `stepped` is set and the screen did
    /// not change, pop the redundant stop pushed onto the opposite stack.
    AcceptNext { stepped: Option<Direction> },
    /// Waiting for an in-flight list read to finish before applying the
    /// target screen and Compare state.
    ApplyAfterLand {
        screen: Screen,
        compared: Compared,
        stepped: Option<Direction>,
    },
}

/// The places behind and ahead, and the one the browser lists.
#[derive(Default)]
pub(crate) struct Visited {
    /// Nearest last.
    back: VecDeque<Stop>,
    /// Nearest last.
    forward: VecDeque<Stop>,
    /// The last place that landed. A list that is no place (the export
    /// queue, files from several folders) leaves it be.
    here: Option<Place>,
    /// The list shown is the one `here` names: false over a list that
    /// is no place, whose frame is not the place's to keep.
    shown: bool,
    asked: Option<Asked>,
    /// A press's look at the disk is out; a press meanwhile is dropped.
    looking: bool,
    /// The screen of the current place as last read, and what Compare
    /// was showing then.
    at: Screen,
    compared: Compared,
    /// True while a requested list read is in flight, suppressing screen
    /// recording until the read lands or ends.
    reading: bool,
    sync: ScreenSync,
}

/// What the window knows of a candidate before any look at the disk.
enum Check {
    There,
    Gone(&'static str),
    /// A folder on the disk, looked at off the window's thread.
    Look(PathBuf),
    /// Same place as the candidate this many entries nearer. Uses that
    /// candidate's answer instead of checking the disk again, since one
    /// place often has many stops.
    As(usize),
}

/// A candidate's answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    There,
    /// Gone for good: dropped.
    Gone(&'static str),
    /// Not answering: passed over, kept.
    Silent,
}

impl Visited {
    /// The stacks compared, by the ids they were put back under.
    pub(crate) fn renamed(&mut self, ids: &std::collections::HashMap<String, String>) {
        let stops = self.back.iter_mut().chain(&mut self.forward);
        let stops = stops.map(|s| &mut s.compared);
        let after = match &mut self.sync {
            ScreenSync::ApplyAfterLand { compared, .. } => Some(compared),
            _ => None,
        };
        for compared in stops.chain([&mut self.compared]).chain(after) {
            if let Compared::Stack(id) = compared
                && let Some(new) = ids.get(id)
            {
                *id = new.clone();
            }
        }
    }

    /// The browser lists `place` now, `left` the frame current on the
    /// list before it. The place here (a list read again) and no place
    /// (the export queue) move nothing; a place on the way a press
    /// asked for moves the stacks that far; any other is a new open.
    /// The place left goes on a stack with `left`.
    pub(crate) fn landed(&mut self, place: Option<Place>, left: Option<PathBuf>) {
        self.reading = false;
        let Some(place) = place else {
            self.shown = false;
            return;
        };
        if self.here.as_ref() == Some(&place) {
            self.shown = true;
            return;
        }
        let frame = left.filter(|_| self.shown);
        self.shown = true;
        let (screen, compared) = (self.at, self.compared.clone());
        let here = self.here.take().map(|place| Stop {
            place,
            screen,
            frame,
            compared,
        });
        // The new place's screen is read after the next event and taken
        // as it is. The stop for the place being left is made here.
        self.sync = ScreenSync::AcceptNext { stepped: None };
        if let Some(asked) = self.asked.take()
            && let Some(at) = self.on_the_way(&asked, &place)
        {
            let to = self.way_taken(asked.dir, at, &asked.gone, here);
            if let Some(stop) = to {
                self.sync = ScreenSync::ApplyAfterLand {
                    screen: stop.screen,
                    compared: stop.compared,
                    stepped: None,
                };
            }
            self.here = Some(place);
            // A press past this one is still out: what it asked for
            // is nearer now by the places taken.
            if at < asked.at {
                let taken = at + 1;
                self.asked = Some(Asked {
                    at: asked.at - taken,
                    gone: asked
                        .gone
                        .iter()
                        .filter(|g| **g > at)
                        .map(|g| g - taken)
                        .collect(),
                    ..asked
                });
            }
            return;
        }
        if let Some(here) = here {
            push(&mut self.back, here);
        }
        self.forward.clear();
        self.here = Some(place);
    }

    /// An open by hand: no press's place is waited for any more, so
    /// only a landing of what a press asked for moves the stacks its
    /// way.
    pub(crate) fn opened_by_hand(&mut self) {
        self.asked = None;
    }

    /// Marks that a list read was sent (`roots::open_listing`, `send_view`).
    /// Screen changes are not recorded until the read lands or ends.
    pub(crate) fn reading(&mut self) {
        self.reading = true;
    }

    /// Marks that an in-flight list read ended without landing (empty
    /// folder, read failure, or timeout). Leaves `asked` in place so a
    /// follow-up press steps past the folder that failed to open.
    pub(crate) fn read_ended(&mut self) {
        self.reading = false;
        if matches!(self.sync, ScreenSync::ApplyAfterLand { .. }) {
            self.sync = ScreenSync::Ready;
        }
    }

    /// Records that the window shows `screen` with `frame` current.
    /// Called after the event that changed the screen, or after a list
    /// lands. A screen of the current place that differs from the last
    /// one read is a new stop: the previous screen goes on the back
    /// stack and the forward stack is cleared. After a place lands or a
    /// step is taken the stacks have already moved, so the screen is
    /// only recorded. If a step ended on the screen it started from
    /// (its own screen could not be shown), the stop that step pushed
    /// is removed.
    pub(crate) fn shows(&mut self, screen: Screen, frame: Option<PathBuf>, compared: Compared) {
        if self.reading {
            return;
        }
        let was_compared = std::mem::replace(&mut self.compared, compared);
        if matches!(self.sync, ScreenSync::AcceptNext { .. }) {
            let ScreenSync::AcceptNext { stepped } = std::mem::take(&mut self.sync) else {
                unreachable!();
            };
            self.at = screen;
            if let Some(dir) = stepped {
                let here = self.here.clone();
                let (_, onto) = self.stacks(dir);
                if onto
                    .back()
                    .is_some_and(|s| Some(&s.place) == here.as_ref() && s.screen == screen)
                {
                    onto.pop_back();
                }
            }
            return;
        }
        if screen == self.at {
            return;
        }
        let was = std::mem::replace(&mut self.at, screen);
        let Some(place) = self.here.clone() else {
            return;
        };
        self.asked = None;
        let frame = frame.filter(|_| self.shown);
        push(
            &mut self.back,
            Stop {
                place,
                screen: was,
                frame,
                compared: was_compared,
            },
        );
        self.forward.clear();
    }

    /// Whether there is a stop to go back to, and one to go forward to.
    pub(crate) fn ways(&self) -> (bool, bool) {
        (!self.back.is_empty(), !self.forward.is_empty())
    }

    /// How far down the asked stack `place` is, when a press asked for
    /// it: the place `asked` names, or one nearer that a press before
    /// it asked for and is landing late. None for any other.
    fn on_the_way(&mut self, asked: &Asked, place: &Place) -> Option<usize> {
        let (from, _) = self.stacks(asked.dir);
        let n = from.len();
        if asked.at >= n || from[n - 1 - asked.at].place != asked.to {
            return None;
        }
        (0..=asked.at).find(|d| !asked.gone.contains(d) && from[n - 1 - d].place == *place)
    }

    fn stack(&self, dir: Direction) -> &VecDeque<Stop> {
        match dir {
            Direction::Back => &self.back,
            Direction::Forward => &self.forward,
        }
    }

    fn stacks(&mut self, dir: Direction) -> (&mut VecDeque<Stop>, &mut VecDeque<Stop>) {
        match dir {
            Direction::Back => (&mut self.back, &mut self.forward),
            Direction::Forward => (&mut self.forward, &mut self.back),
        }
    }

    /// The place `at` down the stack landed: it and every place nearer
    /// it taken from the stack, and the place left given to the other
    /// with those passed over that are not gone, the nearest to the
    /// place landed on top, as a browser's back of several steps. Each
    /// keeps its frame. Returns the stop landed on.
    fn way_taken(
        &mut self,
        dir: Direction,
        at: usize,
        gone: &[usize],
        here: Option<Stop>,
    ) -> Option<Stop> {
        let (from, onto) = self.stacks(dir);
        let n = from.len();
        let mut passed: Vec<Stop> = from.drain(n - 1 - at..).rev().collect();
        let to = passed.pop();
        if let Some(here) = here {
            push(onto, here);
        }
        for (d, place) in passed.into_iter().enumerate() {
            if !gone.contains(&d) {
                push(onto, place);
            }
        }
        to
    }

    /// The places at `gone` (from the nearest) taken off a stack.
    fn drop_gone(&mut self, dir: Direction, gone: &[usize]) {
        let (from, _) = self.stacks(dir);
        let mut gone = gone.to_vec();
        // The farthest first: taking a place off shifts those beyond
        // it one nearer, and leaves those nearer where they are.
        gone.sort_unstable_by(|a, b| b.cmp(a));
        gone.dedup();
        for at in gone {
            let n = from.len();
            if at < n {
                from.remove(n - 1 - at);
            }
        }
    }
}

fn push(stack: &mut VecDeque<Stop>, stop: Stop) {
    stack.push_back(stop);
    if stack.len() > KEPT {
        stack.pop_front();
    }
}

/// The frame current now, as a stack keeps it: one frame, a selection
/// of several kept as the frame current.
pub(crate) fn frame_of(st: &State) -> Option<PathBuf> {
    st.current.and_then(|c| st.path_at(c)).cloned()
}

/// The place the browser lists now, after `recent::opened` has named
/// the folder.
pub(crate) fn place_of(st: &State) -> Option<Place> {
    match &st.views.view {
        View::Folder => st.views.recent.open.clone().map(Place::Folder),
        View::Branch { folder, .. } => Some(Place::Folder(folder.clone())),
        View::Roots(Some(root)) => Some(Place::Folder(root.clone())),
        View::Roots(None) => Some(Place::AllRoots),
        View::Collection { id } => Some(Place::Collection(id.clone())),
        View::Queue => None,
    }
}

/// `place` opened as its own way of opening it would: a folder under
/// a root as its row in the tree opens it, the switch as it stands; a
/// folder under none as Open folder does. On `frame` when its list has
/// it, else on the frame that way would start on.
fn open(state: &Rc<Shared>, app: &App, worker: &Rc<Worker>, place: &Place, frame: Option<PathBuf>) {
    let view = {
        let st = state.borrow();
        match place {
            Place::Folder(dir) => st
                .views
                .library
                .roots
                .root_of(dir)
                .map(|root| crate::tree::view_for(root, dir, st.views.tree.subfolders)),
            Place::AllRoots => Some(View::Roots(None)),
            Place::Collection(id) => Some(View::Collection { id: id.clone() }),
        }
    };
    match (view, place) {
        (Some(view), _) => {
            let on = frame.map_or(crate::roots::On::Screen, crate::roots::On::Left);
            crate::roots::open_view_on(state, app, worker, view, on);
        }
        (None, Place::Folder(dir)) => {
            crate::panel::browser::open_folder_on(state, app, worker, dir, frame);
        }
        (None, _) => {}
    }
}

/// Whether `place` can be gone to, so far as the window knows without
/// the disk.
fn check(st: &State, place: &Place) -> Check {
    match place {
        // The open place: its screens are shown without reading a list.
        _ if st.views.visited.here.as_ref() == Some(place) => Check::There,
        // An offline root's folders are listed from the index.
        Place::Folder(dir)
            if st
                .views
                .library
                .roots
                .root_of(dir)
                .is_some_and(|r| st.views.library.offline.contains(r)) =>
        {
            Check::There
        }
        Place::Folder(dir) => Check::Look(dir.clone()),
        Place::AllRoots => Check::There,
        Place::Collection(id) if st.views.collections.collection(id).is_none() => {
            Check::Gone("deleted")
        }
        Place::Collection(_) => Check::There,
    }
}

/// The most folders one press looks at; the walk stops at the last
/// of them rather than passing over any it has not looked at.
const LOOKS: usize = 16;

/// What a look at the disk says of a folder.
fn said(there: Option<bool>) -> Answer {
    match there {
        Some(true) => Answer::There,
        Some(false) => Answer::Gone("not there"),
        None => Answer::Silent,
    }
}

/// The candidates up to the walk's reach, and how each is known
/// without the disk.
fn known(checks: &[Check]) -> Vec<Option<Answer>> {
    let mut looks = 0;
    let mut out = Vec::new();
    for c in checks {
        if looks == LOOKS {
            break;
        }
        out.push(match c {
            Check::There => Some(Answer::There),
            Check::Gone(why) => Some(Answer::Gone(why)),
            Check::Look(_) => {
                looks += 1;
                None
            }
            // Answered once the candidate it points to is.
            Check::As(_) => None,
        });
    }
    out
}

/// Propagates answers from earlier candidates to any later `Check::As`
/// entries that share the same place.
fn shared(checks: &[Check], got: &mut [Option<Answer>]) {
    for i in 0..got.len() {
        if let Check::As(nearer) = checks[i]
            && got[i].is_none()
        {
            got[i] = got[i - nearer];
        }
    }
}

/// Builds per-stop checks, nearest first. Stops sharing a place with an
/// earlier `Check::Look` reuse that check via `Check::As`.
fn checks(st: &State, stops: &[&Stop]) -> Vec<Check> {
    let mut out: Vec<Check> = Vec::with_capacity(stops.len());
    for (i, stop) in stops.iter().enumerate() {
        let check = match check(st, &stop.place) {
            Check::Look(dir) => match (0..i)
                .rev()
                .find(|&j| stops[j].place == stop.place && matches!(out[j], Check::Look(_)))
            {
                Some(j) => Check::As(i - j),
                None => Check::Look(dir),
            },
            known => known,
        };
        out.push(check);
    }
    out
}

/// Evaluates candidates in parallel using `probe`, returning answers
/// nearest-first up to the first `Answer::There`.
fn answer_threaded<F>(checks: &[Check], probe: F) -> Vec<Answer>
where
    F: Fn(&std::path::Path) -> Option<bool> + Send + Sync + 'static,
{
    let mut got = known(checks);
    let probe = std::sync::Arc::new(probe);
    let (tx, rx) = std::sync::mpsc::channel();
    for (i, c) in checks.iter().enumerate().take(got.len()) {
        let Check::Look(dir) = c else {
            continue;
        };
        let (tx, dir, probe) = (tx.clone(), dir.clone(), probe.clone());
        let spawned = std::thread::Builder::new()
            .name("greycard visited look".into())
            .spawn(move || {
                let there = probe(&dir);
                let _ = tx.send((i, there));
            });
        if spawned.is_err() {
            got[i] = Some(Answer::Silent);
        }
    }
    drop(tx);
    let mut out = Vec::new();
    loop {
        shared(checks, &mut got);
        while let Some(Some(a)) = got.get(out.len()) {
            out.push(*a);
            if *a == Answer::There {
                return out;
            }
        }
        if out.len() == got.len() {
            return out;
        }
        match rx.recv() {
            Ok((i, there)) => got[i] = Some(said(there)),
            Err(_) => {
                for a in got.iter_mut().filter(|a| a.is_none()) {
                    *a = Some(Answer::Silent);
                }
            }
        }
    }
}

/// The candidates answered nearest first, up to the first that is
/// there. Every folder in reach is looked at at once, each look its own
/// wait (`answer_of`), so a press waits one look at most, and no longer
/// than the nearest folder there takes to answer: the answers are
/// settled in order as they come.
#[cfg(not(test))]
fn answer(checks: &[Check]) -> Vec<Answer> {
    answer_threaded(checks, |dir| {
        crate::roots::answer_of(dir, crate::roots::ROOT_WAIT)
    })
}

/// In a test, in place and in order, up to the first there.
#[cfg(test)]
fn answer(checks: &[Check]) -> Vec<Answer> {
    let got = known(checks);
    let mut out: Vec<Answer> = Vec::new();
    for (i, (c, a)) in checks.iter().zip(got).enumerate() {
        let a = a.unwrap_or_else(|| match c {
            Check::Look(dir) => said(crate::roots::answer_of(dir, crate::roots::ROOT_WAIT)),
            Check::As(nearer) => out[i - nearer],
            _ => Answer::Silent,
        });
        out.push(a);
        if a == Answer::There {
            break;
        }
    }
    out
}

/// What a press saw when it was made, for its look to land against.
struct Press {
    dir: Direction,
    generation: u64,
    /// The stack as it was, nearest last.
    stack: VecDeque<Stop>,
    /// The first candidate, from the nearest: past a place the last
    /// press this way asked for and has not landed.
    start: usize,
    /// The places nearer `start` found gone by that press.
    gone: Vec<usize>,
}

/// Navigates back or forward to the nearest reachable stop. Pressing
/// again before an in-flight open lands advances past it, like a
/// browser. Dropped while a disk check from an earlier press is still
/// running.
pub(crate) fn go(state: &Rc<Shared>, app: &App, worker: &Rc<Worker>, dir: Direction) {
    let way = dir.name();
    // Start from the screen on show, whatever the last read recorded.
    settle(state, app, worker);
    let near = {
        let st = state.borrow();
        let visited = &st.views.visited;
        let stack = visited.stack(dir);
        !visited.looking
            && visited.asked.is_none()
            && stack
                .back()
                .is_some_and(|s| Some(&s.place) == visited.here.as_ref())
    };
    if near {
        step(state, app, worker, dir, 0, &[]);
        return;
    }
    let (press, checks) = {
        let mut st = state.borrow_mut();
        let visited = &st.views.visited;
        if visited.looking {
            tracing::info!("visited: {way} pressed while a look is out; dropped");
            return;
        }
        let stack = visited.stack(dir).clone();
        let (start, gone) = match &visited.asked {
            Some(a) if a.dir == dir => (a.at + 1, a.gone.clone()),
            _ => (0, Vec::new()),
        };
        if start >= stack.len() {
            tracing::info!("visited: nothing to go {way} to");
            return;
        }
        let stops: Vec<&Stop> = stack.iter().rev().skip(start).collect();
        let checks = checks(&st, &stops);
        st.views.visited.looking = true;
        let press = Press {
            dir,
            generation: st.views.view_generation,
            stack,
            start,
            gone,
        };
        (press, checks)
    };
    look(state, app, worker, press, checks);
}

/// The candidates looked at off the window's thread (a share that has
/// stopped answering holds a look for as long as it likes), and the
/// way taken back on it.
#[cfg(not(test))]
fn look(state: &Rc<Shared>, app: &App, _worker: &Rc<Worker>, press: Press, checks: Vec<Check>) {
    let app_weak = app.as_weak();
    let spawned = std::thread::Builder::new()
        .name("greycard visited check".into())
        .spawn(move || {
            let answers =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| answer(&checks)));
            let _ = slint::invoke_from_event_loop(move || {
                let (Some(app), Some(state), Some(worker)) = (
                    app_weak.upgrade(),
                    crate::STATE.with(|s| s.borrow().clone()),
                    crate::WORKER.with(|w| w.borrow().clone()),
                ) else {
                    return;
                };
                match answers {
                    Ok(answers) => arrive(&state, &app, &worker, press, &answers),
                    Err(_) => {
                        tracing::warn!("visited: check thread panicked");
                        state.borrow_mut().views.visited.looking = false;
                    }
                }
            });
        });
    if let Err(e) = spawned {
        tracing::warn!("visited: {e}");
        state.borrow_mut().views.visited.looking = false;
    }
}

/// In a test the places are looked at in place: there is no event
/// loop to land the look on.
#[cfg(test)]
fn look(state: &Rc<Shared>, app: &App, worker: &Rc<Worker>, press: Press, checks: Vec<Check>) {
    let answers = answer(&checks);
    arrive(state, app, worker, press, &answers);
}

/// The look back: dropped when another list opened meanwhile or the
/// stack changed; else the first place there asked for, those gone
/// before it noted to drop when it lands. With none there, the gone
/// are dropped now.
fn arrive(state: &Rc<Shared>, app: &App, worker: &Rc<Worker>, press: Press, answers: &[Answer]) {
    let way = press.dir.name();
    let to = {
        let mut st = state.borrow_mut();
        let generation = st.views.view_generation;
        let visited = &mut st.views.visited;
        visited.looking = false;
        let now = visited.stack(press.dir);
        if generation != press.generation {
            tracing::info!("visited: {way} came back after another list opened; dropped");
            return;
        }
        if *now != press.stack {
            tracing::info!(
                "visited: {way} came back after a place landed and moved the history; dropped"
            );
            return;
        }
        let stops: Vec<&Stop> = press.stack.iter().rev().skip(press.start).collect();
        let mut gone = press.gone.clone();
        let mut found = None;
        for (k, (stop, answer)) in stops.iter().zip(answers).enumerate() {
            let at = press.start + k;
            let place = &stop.place;
            match answer {
                Answer::There => {
                    found = Some((at, (*stop).clone()));
                    break;
                }
                Answer::Gone(why) => {
                    tracing::info!("visited: {way} drops {place}: {why}");
                    gone.push(at);
                }
                Answer::Silent => {
                    tracing::info!("visited: {way} passes over {place}: not answering");
                }
            }
        }
        let Some((
            at,
            Stop {
                place: to, frame, ..
            },
        )) = found
        else {
            // A press past one still out leaves that one be: only the
            // places this press found gone, all beyond it, are dropped,
            // so its place stays where it was asked for.
            let new: Vec<usize> = gone
                .iter()
                .copied()
                .filter(|g| !press.gone.contains(g))
                .collect();
            if press.start == 0 {
                visited.asked = None;
            }
            visited.drop_gone(press.dir, &new);
            tracing::info!("visited: nothing further to go {way} to");
            // The button was enabled for a place that turned out gone
            // or not responding. Say so, since the press showed
            // nothing.
            app.set_status(nowhere(press.dir).into());
            let (back, forward) = visited.ways();
            app.set_visit_back_on(back);
            app.set_visit_forward_on(forward);
            return;
        };
        // A stop in the open place, after skipping places that are
        // gone: show its screen, with no list to read.
        if visited.here.as_ref() == Some(&to) {
            drop(st);
            step(state, app, worker, press.dir, at, &gone);
            return;
        }
        tracing::info!("visited: {way} to {to}");
        (
            Asked {
                dir: press.dir,
                at,
                gone,
                to: to.clone(),
            },
            to,
            frame,
        )
    };
    // Opened as by hand, which lets go of any ask, and then asked
    // if a list read is now in flight.
    let (asked, to, frame) = to;
    open(state, app, worker, &to, frame);
    let mut st = state.borrow_mut();
    if st.views.visited.reading {
        st.views.visited.asked = Some(asked);
    }
}

/// The status line for a press that found nowhere to go.
fn nowhere(dir: Direction) -> String {
    match dir {
        Direction::Back => tr!("nothing to go back to"),
        Direction::Forward => tr!("nothing to go forward to"),
    }
}

/// The window's screen, as the history keeps one.
fn screen_of(app: &App) -> Option<Screen> {
    Screen::named(app.get_screen().as_str())
}

/// What Compare shows now: a set of its own, or the photos chosen.
fn compared_of(st: &State) -> Compared {
    let Some(cull) = &st.culling.cull else {
        return Compared::Chosen;
    };
    match (&cull.versions_of, &cull.stack_of) {
        (Some(file), _) => Compared::Versions(file.clone()),
        (None, Some(id)) => Compared::Stack(id.clone()),
        (None, None) => Compared::Chosen,
    }
}

/// Switches to `screen` via `show-screen`, then restores Compare's
/// target set (versions or stack) using the same compare helpers the
/// frame menu calls. If the versions or stack no longer exist, those
/// helpers report the status and fall back to normal Compare or Loupe.
fn show(state: &Rc<Shared>, app: &App, worker: &Rc<Worker>, screen: Screen, compared: &Compared) {
    app.invoke_show_screen(screen.module_name().into(), screen.view_name().into());
    if screen.view != Some(Show::Compare)
        || screen_of(app).is_none_or(|s| s.module != screen.module)
    {
        return;
    }
    let Ok(mut st) = state.try_borrow_mut() else {
        return;
    };
    if compared_of(&st) == *compared {
        return;
    }
    let cell = match compared {
        Compared::Chosen => return,
        Compared::Versions(file) => st.find_cell(&crate::versions::Key::of(file.clone(), None)),
        Compared::Stack(id) => crate::panel::stacks::first_of(&st, id),
    };
    let Some(row) = cell.and_then(|c| crate::panel::browser::row_of(&st, c)) else {
        return;
    };
    if st.current != cell {
        crate::panel::browser::open_row(&mut st, app, worker, row as i32, false);
    }
    match compared {
        Compared::Versions(_) => crate::panel::versions::compare(&mut st, app, worker, false),
        Compared::Stack(_) => crate::panel::stacks::compare(&mut st, app, worker, false),
        Compared::Chosen => {}
    }
}

/// Steps to the stop `at` entries down the stack within the currently
/// open place: cancels any in-flight list read, updates the stacks
/// immediately, keeps the current frame, and switches screens. If
/// switching triggers a new list reload (such as leaving the export
/// queue), the target screen is queued to apply when the list lands.
fn step(
    state: &Rc<Shared>,
    app: &App,
    worker: &Rc<Worker>,
    dir: Direction,
    at: usize,
    gone: &[usize],
) {
    let way = dir.name();
    let to = {
        let mut st = state.borrow_mut();
        // Cancel any in-flight list read (from an earlier press or a
        // manual open) so it cannot land later and clobber this step.
        if st.views.visited.reading || st.views.visited.asked.is_some() {
            st.views.view_generation += 1;
            crate::roots::loading_done(&mut st.views.library, app);
            st.views.library.awaiting = false;
            st.views.visited.reading = false;
            st.views.visited.asked = None;
        }
        let frame = frame_of(&st);
        let visited = &mut st.views.visited;
        let frame = frame.filter(|_| visited.shown);
        let (screen, compared) = (visited.at, visited.compared.clone());
        let here = visited.here.clone().map(|place| Stop {
            place,
            screen,
            frame,
            compared,
        });
        let Some(to) = visited.way_taken(dir, at, gone, here) else {
            return;
        };
        visited.sync = ScreenSync::AcceptNext { stepped: Some(dir) };
        (to.screen, to.compared)
    };
    tracing::info!("visited: {way} to {}", to.0);
    show(state, app, worker, to.0, &to.1);
    {
        let mut st = state.borrow_mut();
        if st.views.visited.reading {
            st.views.visited.sync = ScreenSync::ApplyAfterLand {
                screen: to.0,
                compared: to.1,
                stepped: Some(dir),
            };
        }
    }
    settle(state, app, worker);
}

/// Records the current screen and updates the top bar button states.
/// Runs on `screen-changed` and before each step. If a pending screen
/// from a cross-place step is waiting after a list lands, applies it
/// first.
pub(crate) fn settle(state: &Rc<Shared>, app: &App, worker: &Rc<Worker>) {
    let apply = {
        let Ok(mut st) = state.try_borrow_mut() else {
            // Called from code that already holds the state: read after
            // the next event instead.
            heard(app);
            return;
        };
        let visited = &mut st.views.visited;
        if visited.reading {
            None
        } else if matches!(visited.sync, ScreenSync::ApplyAfterLand { .. }) {
            let ScreenSync::ApplyAfterLand {
                screen,
                compared,
                stepped,
            } = std::mem::take(&mut visited.sync)
            else {
                unreachable!();
            };
            visited.sync = ScreenSync::AcceptNext { stepped };
            Some((screen, compared))
        } else {
            None
        }
    };
    if let Some((screen, compared)) = apply {
        let needs_show = screen_of(app) != Some(screen)
            || (screen.view == Some(Show::Compare)
                && state
                    .try_borrow()
                    .is_ok_and(|st| compared_of(&st) != compared));
        if needs_show {
            show(state, app, worker, screen, &compared);
        }
    }
    let Ok(mut st) = state.try_borrow_mut() else {
        heard(app);
        return;
    };
    if let Some(screen) = screen_of(app) {
        let (frame, compared) = (frame_of(&st), compared_of(&st));
        st.views.visited.shows(screen, frame, compared);
    }
    let (back, forward) = st.views.visited.ways();
    drop(st);
    if app.get_visit_back_on() != back {
        app.set_visit_back_on(back);
    }
    if app.get_visit_forward_on() != forward {
        app.set_visit_forward_on(forward);
    }
}

/// The screens behind and ahead, nearest last, and the one read.
#[cfg(test)]
pub(crate) fn screens(st: &State) -> (Vec<Screen>, Vec<Screen>, Screen) {
    let v = &st.views.visited;
    let of = |stack: &VecDeque<Stop>| stack.iter().map(|s| s.screen).collect();
    (of(&v.back), of(&v.forward), v.at)
}

/// Marks a test's manually populated list as belonging to `dir` so
/// screen changes record history stops.
#[cfg(test)]
pub(crate) fn placed(st: &mut State, dir: &str) {
    st.views.visited.here = Some(Place::Folder(PathBuf::from(dir)));
    st.views.visited.shown = true;
}

/// Schedules a `settle` pass on the next event after a list lands
/// (`recent::opened`) or Compare changes its target set.
pub(crate) fn heard(app: &App) {
    app.set_screen_tick(app.get_screen_tick().wrapping_add(1));
}

pub(crate) fn install(app: &App, state: &Rc<Shared>, worker: &Rc<Worker>) {
    let (state, worker) = (state.clone(), worker.clone());
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        let worker = worker.clone();
        app.on_visit(move |back| {
            if let Some(app) = app_weak.upgrade() {
                go(&state, &app, &worker, Direction::from_back(back));
            }
        });
    }
    let app_weak = app.as_weak();
    app.on_screen_changed(move || {
        if let Some(app) = app_weak.upgrade() {
            settle(&state, &app, &worker);
        }
    });
}

#[cfg(test)]
mod tests;
