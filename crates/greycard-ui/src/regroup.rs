//! What a stack action did, for its undo: the stacks it touched as they
//! stood before it and as it left them.
//!
//! An action touches the stacks whose frames it takes and the ones it
//! makes, so a step holds those and no others. A step is taken back
//! frame by frame ([`Regroup::back_on`]): a frame goes to the stack it
//! was in only while it still stands where the action left it. One
//! restacked, or taken out by hand, since is left where it is, and the
//! rest go back without it.
//!
//! A step's stacks follow their files as the live ones do ([`follow`],
//! [`Regroup::left`]), by the same rules, so a frame renamed since goes
//! back under its new name, and one deleted or moved out of its folder
//! is in no step any more.
//!
//! A stack that went is put back whole (its order, its top, open or
//! closed, when it was made, its revisions) under a new id. Its
//! deletion is carried beside its frames under the old one, and takes
//! any copy of that id holding the same frames, on this machine as on
//! another ([`greycard_library::carry::Gone::covers`]).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;

use greycard_library::Rehash;
use greycard_library::collections::{Reference, hint_of};
use greycard_library::stacks::Stack;

/// A member as one stack tells it from another: its path and its
/// version. Not the hash, which two copies of one picture share: two
/// identical files in one folder are two frames.
pub type Frame = (String, Option<String>);

pub fn frame_of(r: &Reference) -> Frame {
    (r.hint.clone(), r.version.clone())
}

/// What an index pass found that the stacks follow: files moved, by
/// their old path and their new; folders renamed, the same; and files
/// rewritten in place.
#[derive(Clone, Copy)]
pub struct Found<'a> {
    pub moved: &'a [(PathBuf, PathBuf)],
    pub folders: &'a [(PathBuf, PathBuf)],
    pub rehashed: &'a [Rehash],
}

impl<'a> Found<'a> {
    pub fn of(report: &'a greycard_library::Report) -> Self {
        Found {
            moved: &report.moved_files,
            folders: &report.moved_folders,
            rehashed: &report.rehashed,
        }
    }

    fn is_empty(&self) -> bool {
        self.moved.is_empty() && self.folders.is_empty() && self.rehashed.is_empty()
    }
}

/// `list` with the members `goes` says out of it: the ids of the stacks
/// that lost one.
pub fn take_out(list: &mut [Stack], goes: impl Fn(&Reference) -> bool) -> BTreeSet<String> {
    let mut changed = BTreeSet::new();
    for s in list {
        let before = s.refs.len();
        s.refs.retain(|r| !goes(r));
        if s.refs.len() != before {
            changed.insert(s.id.clone());
        }
    }
    changed
}

/// What an index pass found, carried into the members of `list`: a
/// folder found renamed takes the references in it to the new folder, a
/// file found renamed in its folder takes its references to the new
/// name, one found moved to another folder leaves its stack (a stack
/// is one folder's, and the frame is no longer in it), and one
/// rewritten in place gives the references at its path its new
/// hash. The ids of the stacks changed.
pub fn follow(list: &mut [Stack], found: Found<'_>) -> BTreeSet<String> {
    let mut changed = BTreeSet::new();
    if list.is_empty() || found.is_empty() {
        return changed;
    }
    let Found {
        moved,
        folders,
        rehashed,
    } = found;
    // A frame is in one stack: a member carried to a frame another
    // stack holds already, or one carried before it, leaves.
    let moving = |r: &Reference| -> Option<String> {
        let hint = PathBuf::from(&r.hint);
        let (at, name) = (hint.parent()?, hint.file_name()?);
        let (_, to) = folders.iter().find(|(from, _)| from == at)?;
        Some(hint_of(&to.join(name)))
    };
    let mut held: HashSet<Frame> = list
        .iter()
        .flat_map(|s| s.refs.iter())
        .filter(|r| moving(r).is_none())
        .map(frame_of)
        .collect();
    for s in list.iter_mut() {
        s.refs.retain_mut(|r| {
            let Some(to) = moving(r) else {
                return true;
            };
            changed.insert(s.id.clone());
            r.hint = to;
            held.insert(frame_of(r))
        });
    }
    let (renamed, away): (Vec<_>, Vec<_>) = moved
        .iter()
        .partition(|(from, to)| from.parent() == to.parent());
    let to: HashMap<String, String> = renamed
        .iter()
        .map(|(from, to)| (hint_of(from), hint_of(to)))
        .collect();
    let away: HashSet<String> = away.iter().map(|(from, _)| hint_of(from)).collect();
    let rewritten: HashMap<(String, &str), &str> = rehashed
        .iter()
        .map(|r| ((hint_of(&r.path), r.old.as_str()), r.new.as_str()))
        .collect();
    // As with a folder: one renamed to a name another member still
    // holds (a file deleted, and another given its name) leaves.
    let mut held: HashSet<Frame> = list
        .iter()
        .flat_map(|s| s.refs.iter())
        .filter(|r| !to.contains_key(&r.hint) && !away.contains(&r.hint))
        .map(frame_of)
        .collect();
    for s in list {
        s.refs.retain_mut(|r| {
            if away.contains(&r.hint) {
                changed.insert(s.id.clone());
                return false;
            }
            let Some(new) = to.get(&r.hint) else {
                return true;
            };
            changed.insert(s.id.clone());
            r.hint = new.clone();
            held.insert(frame_of(r))
        });
        for r in &mut s.refs {
            if let Some(new) = rewritten.get(&(r.hint.clone(), r.hash.as_str())) {
                r.hash = (*new).to_string();
                changed.insert(s.id.clone());
            }
        }
    }
    changed
}

/// The stacks an action touched: as they were, and as it left them. A
/// stack it made is in `after` alone, one it took apart in `before`
/// alone, and one that only lost frames to it in both.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Regroup {
    pub before: Vec<Stack>,
    pub after: Vec<Stack>,
}

/// What a step taken back did to the live list.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Turned {
    /// The stacks made or changed; one left with fewer than two frames
    /// is no stack, and is the caller's to delete.
    pub changed: BTreeSet<String>,
    /// Each stack put back, by the id it had, and the one it has now.
    pub renamed: HashMap<String, String>,
}

impl Regroup {
    /// Nothing to take back.
    pub fn is_empty(&self) -> bool {
        self.before == self.after
    }

    /// The same step the other way.
    pub fn reversed(self) -> Regroup {
        Regroup {
            before: self.after,
            after: self.before,
        }
    }

    fn sides(&mut self) -> [&mut Vec<Stack>; 2] {
        [&mut self.before, &mut self.after]
    }

    fn refs(&self) -> impl Iterator<Item = &Reference> {
        self.before.iter().chain(&self.after).flat_map(|s| &s.refs)
    }

    /// Whether the file kept at `hint` is a frame of it.
    pub fn names(&self, hint: &str) -> bool {
        self.refs().any(|r| r.hint == hint)
    }

    /// Whether the two have a frame in common.
    pub fn meets(&self, other: &Regroup) -> bool {
        let ours: HashSet<Frame> = self.refs().map(frame_of).collect();
        other.refs().any(|r| ours.contains(&frame_of(r)))
    }

    /// Its stacks by the ids they were put back under.
    pub fn rename(&mut self, ids: &HashMap<String, String>) {
        for s in self.sides().into_iter().flatten() {
            if let Some(new) = ids.get(&s.id) {
                s.id = new.clone();
            }
        }
    }

    /// `change` made to both sides, a stack it leaves with fewer than
    /// two frames gone from its side, as the live one is.
    fn each(&mut self, change: impl Fn(&mut Vec<Stack>)) {
        for side in self.sides() {
            change(side);
            side.retain(|s| s.refs.len() > 1);
        }
    }

    /// [`follow`], for the frames as this step has them.
    pub fn follow(&mut self, found: Found<'_>) {
        if !found.is_empty() {
            self.each(|side| {
                follow(side, found);
            });
        }
    }

    /// The members `goes` says, deleted or moved out of their folder:
    /// no step's any more.
    pub fn left(&mut self, goes: impl Fn(&Reference) -> bool) {
        self.each(|side| {
            take_out(side, &goes);
        });
    }

    /// `list` with the step taken back, as far as it still applies: each
    /// frame that stands where `after` has it goes where `before` had
    /// it. A stack of both sides that has gone since stays gone, and a
    /// stack changed by hand since keeps its order, the frames coming
    /// back to it last.
    pub fn back_on(&self, list: &mut Vec<Stack>) -> Turned {
        let mut out = Turned::default();
        let touched: HashSet<Frame> = self.refs().map(frame_of).collect();
        let stood = holders(&self.after, &touched);
        let stand = holders(list, &touched);
        let moves: HashSet<&Frame> = touched
            .iter()
            .filter(|f| stood.get(*f) == stand.get(*f))
            .collect();
        let at: HashMap<String, usize> = list
            .iter()
            .enumerate()
            .map(|(i, s)| (s.id.clone(), i))
            .collect();
        let left: HashMap<&str, &Stack> = self.after.iter().map(|s| (s.id.as_str(), s)).collect();
        let mut put_back = Vec::new();
        for was in &self.before {
            let back: Vec<Reference> = was
                .refs
                .iter()
                .filter(|r| moves.contains(&frame_of(r)))
                .cloned()
                .collect();
            if let Some(left) = left.get(was.id.as_str()) {
                if let Some(&i) = at.get(&was.id) {
                    let live = &mut list[i];
                    let refs = joined(live, left, was, &back, &moves);
                    if refs != live.refs {
                        live.refs = refs;
                        out.changed.insert(live.id.clone());
                    }
                }
            } else if back.len() > 1 {
                let mut again = was.anew();
                again.refs = back;
                out.changed.insert(again.id.clone());
                out.renamed.insert(was.id.clone(), again.id.clone());
                put_back.push(again);
            }
        }
        let was: HashSet<&str> = self.before.iter().map(|s| s.id.as_str()).collect();
        for made in self.after.iter().filter(|s| !was.contains(s.id.as_str())) {
            if let Some(&i) = at.get(&made.id) {
                let live = std::slice::from_mut(&mut list[i]);
                out.changed
                    .extend(take_out(live, |r| moves.contains(&frame_of(r))));
            }
        }
        list.extend(put_back);
        greycard_library::stacks::sort(list);
        out
    }
}

/// The members of `live`, a stack the action changed and left as `left`,
/// with `back` in it again and the frames that go elsewhere out of it:
/// in the order of `was` while its own is as the action left it.
fn joined(
    live: &Stack,
    left: &Stack,
    was: &Stack,
    back: &[Reference],
    moves: &HashSet<&Frame>,
) -> Vec<Reference> {
    let coming: HashSet<Frame> = back.iter().map(frame_of).collect();
    let stays = |r: &Reference| {
        let f = frame_of(r);
        !moves.contains(&f) || coming.contains(&f)
    };
    let mut refs: Vec<Reference> = live.refs.iter().filter(|r| stays(r)).cloned().collect();
    let here: HashSet<Frame> = refs.iter().map(frame_of).collect();
    refs.extend(
        back.iter()
            .filter(|r| !here.contains(&frame_of(r)))
            .cloned(),
    );
    if live.refs == left.refs {
        let place: HashMap<Frame, usize> = was
            .refs
            .iter()
            .enumerate()
            .map(|(i, r)| (frame_of(r), i))
            .collect();
        refs.sort_by_key(|r| place.get(&frame_of(r)).copied().unwrap_or(usize::MAX));
    }
    refs
}

/// The stacks of `list` each of `frames` is in, by their ids; a frame in
/// none is not there.
fn holders<'a>(list: &'a [Stack], frames: &HashSet<Frame>) -> HashMap<Frame, BTreeSet<&'a str>> {
    let mut out: HashMap<Frame, BTreeSet<&str>> = HashMap::new();
    for s in list {
        for f in s.refs.iter().map(frame_of).filter(|f| frames.contains(f)) {
            out.entry(f).or_default().insert(&s.id);
        }
    }
    out
}
