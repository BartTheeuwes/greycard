//! The neighbors' bases, made while the worker has nothing else to do
//! and put on the shelf, so a step to the next frame or the one before
//! finds its base made.
//!
//! The window says, with each open, which frames are around the frame
//! opened and which way the strip is being walked: the nearest ahead,
//! the one behind, then two more ahead, under the filter and the sort
//! the strip shows, each with the edit, the turn, and the seed an open
//! of it would send ([`Neighbor`]). The shelf's room says how many of
//! them are made ([`depth`]). Once that open's develop has landed, the
//! frame is still open in the editor, nothing is queued, no save waits
//! on a develop, no reduced develop is in hand, and the window has been
//! quiet for [`QUIET`] (the next frame of a walk waits only
//! [`AFTER_A_STEP`], where a stage is short to wait out), the worker decodes one neighbor and makes its
//! base as an open would, and shelves it as a base left behind is
//! shelved ([`Shelf::put`]): same key, same budget, the least recently
//! left going first. One neighbor at a time, so no more than one frame is
//! decoded beyond the open one.
//!
//! The engine cannot stop inside a stage, so the prefetch asks between
//! them (after the decode, the prepare, the demosaic, and the finish)
//! whether anything has been asked for since, and gives way when it
//! has: the request then waits for one stage at most. The one request
//! it does not give way to is the open of the very frame it is making,
//! which the rest of the base serves sooner than a base begun again.
//!
//! A neighbor under the learned denoiser is made from the network's
//! answer in the disk cache; without one, the network runs for the next
//! frame alone, at rest, and the others have their decode kept
//! ([`super::ahead`]).

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::ahead::{Denoises, Nearness};
use super::engine::file_label;
use super::shelf::{Decoded, Ends, FileKey, Shelf};
use super::*;
use crate::stages::{Facts, Purpose, Stage, Step, stages};
use crate::walk::{Hold, Kept, NoLearned, Place, Stopped, plan, walk};

/// Which way from the open frame a neighbor is, in the strip's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Next,
    Previous,
}

impl Side {
    /// The side in words, for the log.
    pub fn word(self) -> &'static str {
        match self {
            Side::Next => "next",
            Side::Previous => "previous",
        }
    }

    /// The frame `steps` away on this side, in words: "next", "second
    /// next", "third previous".
    pub fn at(self, steps: u8) -> String {
        match steps {
            0 | 1 => self.word().to_string(),
            2 => format!("second {}", self.word()),
            3 => format!("third {}", self.word()),
            n => format!("{n}th {}", self.word()),
        }
    }

    /// The other side.
    pub fn other(self) -> Side {
        match self {
            Side::Next => Side::Previous,
            Side::Previous => Side::Next,
        }
    }

    /// Which way the strip is walked toward this side, for the log.
    pub fn way(self) -> &'static str {
        match self {
            Side::Next => "right",
            Side::Previous => "left",
        }
    }
}

/// How many neighbors are made each way from the open frame: `ahead`
/// in the direction the strip is walked, `behind` the other way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Depth {
    pub ahead: u8,
    pub behind: u8,
}

/// The most the window sends and the worker makes: three ahead, one
/// behind.
pub const DEEPEST: Depth = Depth {
    ahead: 3,
    behind: 1,
};

/// Which way the strip is being walked: the side ahead, and how many
/// steps in a row have just gone that way (`streak`, none after a jump
/// or a step back).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Heading {
    pub ahead: Side,
    pub streak: u8,
}

impl Heading {
    /// A walk under way toward `ahead`, two steps or more.
    pub const fn steady(ahead: Side) -> Self {
        Self {
            ahead,
            streak: STREAK_FOR_ONE,
        }
    }
}

/// The steps in a row ahead before a shelf with room for one base
/// makes the next: one step is as likely half a compare of two frames,
/// whose second the prefetch would push out.
pub const STREAK_FOR_ONE: u8 = 2;

/// How deep the prefetch goes with `room` bases the size of the open
/// frame's on the shelf beside it, the strip walked as `heading` says:
/// never more neighbors than the shelf holds. One behind once there is
/// room for two, since the one behind on a walk is the frame just left,
/// already shelved; the rest ahead, to [`DEEPEST`]. With room for one,
/// the next ahead only once [`STREAK_FOR_ONE`] steps have gone that
/// way, since it takes the place of the frame just left; a compare of
/// two frames then keeps both.
pub fn depth(room: u64, heading: Heading) -> Depth {
    if room == 1 && heading.streak < STREAK_FOR_ONE {
        return Depth {
            ahead: 0,
            behind: 0,
        };
    }
    let behind = u8::from(room >= 2).min(DEEPEST.behind);
    let ahead = room
        .saturating_sub(u64::from(behind))
        .min(u64::from(DEEPEST.ahead)) as u8;
    Depth { ahead, behind }
}

/// A frame beside the open one, as an open of it would be asked for:
/// its file, the edit its line holds, its quarter turns, and whether
/// its learned blend is still to be seeded from its ISO; which side of
/// the open frame it is on, and how many steps away (1 for the frame
/// an arrow key reaches). With `read_first`, the window does not hold
/// its edit (its sidecar stands in from the index's row, which says it
/// is edited): the edit, the turn, and the seed sent are placeholders,
/// and the worker reads the sidecar for them in the prefetch's own idle
/// slot ([`read_first`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Neighbor {
    pub path: PathBuf,
    pub edit: Edit,
    pub turn: u8,
    pub seed_blend: bool,
    pub side: Side,
    pub steps: u8,
    pub read_first: Option<ReadFirst>,
}

/// What the worker needs to read a neighbor's edit from its sidecar:
/// which line of it the strip's cell is, a version's id or none for the
/// file's own.
#[derive(Clone, Debug, PartialEq)]
pub struct ReadFirst {
    pub version: Option<Arc<str>>,
    /// What a raw's line nobody developed starts with, as the window's
    /// settings say: the edit its open would send.
    pub fresh: greycard_edit_io::on_disk::Fresh,
}

impl Neighbor {
    /// Where it is from the open frame, in words, for the log.
    pub fn place(&self) -> String {
        self.side.at(self.steps)
    }
}

/// The neighbors of the frame opened at `generation` still to be made,
/// in the order the window sent them (the nearest ahead first), which
/// way the strip is being walked (`walking`, the side ahead), and how
/// long the window must be quiet before the next of them begins:
/// [`QUIET`], longer each time one gives way.
pub(super) struct Neighbors {
    pub generation: u64,
    pub heading: Heading,
    pub waiting: VecDeque<Neighbor>,
    pub quiet: Duration,
    /// The files of the list as trimmed to its depth, made or still to
    /// be: no prefetch of it pushes one of their bases off the shelf
    /// ([`keep`]).
    pub named: Option<Vec<PathBuf>>,
    /// The depth it was trimmed to.
    pub depth: Option<Depth>,
    /// The next frame's learned denoise is not on disk, and it waits,
    /// last in line, for the editor to be at rest to have the network
    /// run ([`Neighbors::run_at_rest`]).
    pub run: bool,
    /// How many times that run was cut off ([`CUTS_MOST`]).
    pub cuts: u8,
    /// Which list this is, of all the worker was sent: a neighbor that
    /// gave way goes back only onto its own list, not one sent since.
    pub round: u64,
}

/// The files whose bases a prefetch of `list` may not push off the
/// shelf: those the list names, and the frame just left (`left`)
/// unless the depth keeps none behind, which is room for one base on a
/// walk under way, where the next frame takes its place.
pub(super) fn keep(list: &Neighbors, left: Option<&Path>) -> Vec<PathBuf> {
    let mut keep = list.named.clone().unwrap_or_default();
    if list.depth.is_some_and(|d| d.behind > 0) {
        keep.extend(left.map(Path::to_path_buf));
    }
    keep
}

/// The file at `path` opened, `opened` the file open before it and
/// `left` the one left before that: the frame left is the last other
/// file, so an open of the file already open (another version of it,
/// a reload after an outside edit, culling left on the same frame)
/// leaves it as it was.
pub(super) fn opened(opened: &mut Option<PathBuf>, left: &mut Option<PathBuf>, path: PathBuf) {
    if opened.as_ref() != Some(&path) {
        *left = opened.replace(path);
    }
}

/// The rounds of the lists sent ([`Neighbors::round`]).
static ROUNDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl Neighbors {
    /// The neighbors of the frame opened at `generation`, the strip
    /// walked as `heading` says.
    pub(super) fn new(generation: u64, heading: Heading, waiting: Vec<Neighbor>) -> Self {
        Self {
            generation,
            heading,
            waiting: waiting.into(),
            quiet: QUIET,
            named: None,
            depth: None,
            run: false,
            cuts: 0,
            round: ROUNDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        }
    }

    /// How long the window must be quiet before the next of them begins:
    /// [`AFTER_A_STEP`] for the frame the next step reaches, when a
    /// step that way opened this one, nothing has touched it since
    /// (`untouched`, its masks settled), and what a request would meet
    /// is short: the machine's stages are ([`Idle::quick`]), and the
    /// frame is not on a network share (`far`), whose read alone can
    /// take seconds and cannot give way. [`Self::quiet`] for any other,
    /// and for that one too once it has given way.
    fn wait(&self, now: &Idle<'_>) -> Duration {
        if now.untouched && !now.settling && now.quick && !now.far && self.next_step().is_some() {
            AFTER_A_STEP
        } else {
            self.quiet
        }
    }

    /// The frame the next step reaches, where it is the next to be made
    /// after a step that way and has not given way: the one that may
    /// begin [`AFTER_A_STEP`].
    pub(super) fn next_step(&self) -> Option<&Path> {
        self.waiting
            .front()
            .filter(|n| n.side == self.heading.ahead && n.steps <= 1)
            .filter(|_| self.heading.streak > 0 && self.quiet == QUIET && !self.run)
            .map(|n| n.path.as_path())
    }

    /// Those beyond `depth` let go, the order kept; the first time, the
    /// files of those left are what the list names.
    fn trim(&mut self, depth: Depth) {
        let walking = self.heading.ahead;
        self.waiting.retain(|n| {
            n.steps
                <= if n.side == walking {
                    depth.ahead
                } else {
                    depth.behind
                }
        });
        if self.named.is_none() {
            self.named = Some(self.waiting.iter().map(|n| n.path.clone()).collect());
        }
        self.depth = Some(depth);
    }

    /// The next frame, found with no denoise on disk while others wait or
    /// the editor is not at rest: last in line for its run, once. The
    /// others cost a fraction of a second each, and a run cut off again
    /// and again would keep them from ever being made.
    pub(super) fn run_at_rest(&mut self, n: Neighbor, round: u64) {
        if round == self.round && !self.run {
            self.run = true;
            self.waiting.push_back(n);
        }
    }

    /// Whether the network may run for the frame just taken from the
    /// line, the next one: none other waits, and it was not cut off too
    /// often.
    pub(super) fn may_run(&self) -> bool {
        self.waiting.is_empty() && self.cuts < CUTS_MOST
    }

    /// Whether the only frame left waits for its run.
    fn only_the_run_left(&self) -> bool {
        self.run && self.waiting.len() == 1
    }

    /// The network's run for `n` was cut off: last in line again, the
    /// quiet doubled as for any ([`Self::gave_way`]), and let go after
    /// [`CUTS_MOST`]. Whether it is to be begun again.
    pub(super) fn run_cut(&mut self, n: Neighbor, round: u64) -> bool {
        if round != self.round {
            return true;
        }
        self.run = true;
        self.cuts += 1;
        self.quiet = (self.quiet * 2).min(QUIET * 8);
        let again = self.cuts < CUTS_MOST;
        if again {
            self.waiting.push_back(n);
        }
        again
    }

    /// One of them gave way to a request and is to be begun again: the
    /// quiet asked of the window before it doubles, to eight times
    /// [`QUIET`]. Someone at work on the open frame, a slider moved
    /// after each look, would otherwise meet a stage to wait out at
    /// each move, and the work thrown away each time; the next open
    /// starts from [`QUIET`] again.
    pub(super) fn gave_way(&mut self, n: Neighbor, round: u64) {
        if round != self.round {
            return;
        }
        self.waiting.push_front(n);
        self.quiet = (self.quiet * 2).min(QUIET * 8);
    }
}

/// How many times the network's run for the next frame is cut off before
/// it is let go for as long as the frame is open: someone at work on it
/// would pay for the card's seconds and never have the answer.
pub(super) const CUTS_MOST: u8 = 3;

/// How long the window is left alone (no develop asked for, none
/// landing) before a prefetch begins: the reduced develop's own wait
/// while a frame is open, and for its reason. A slider paused for less
/// is not met by a decode that cannot stop, nor its next move by a
/// stage to wait out and work thrown away.
#[cfg(not(any(test, feature = "testing")))]
pub(super) const QUIET: Duration = crate::reduced::IDLE;
// Under test, long enough that a loaded runner's stalls (36 ms seen on
// GitHub's Windows machines, between moves a few ms apart) stay inside
// it, and short enough that a test waiting it out stays quick.
#[cfg(any(test, feature = "testing"))]
pub(super) const QUIET: Duration = Duration::from_millis(120);

/// How long the window is left alone before the next frame of a walk is
/// begun, while the open one is only looked at: someone stepping
/// through the strip is likelier to step again than to take up a
/// slider, and a step within [`QUIET`] would find no base. Long enough
/// that a key held down or pressed again at once starts none. Only where
/// the slider would meet little ([`Neighbors::wait`]).
#[cfg(not(any(test, feature = "testing")))]
pub(super) const AFTER_A_STEP: Duration = Duration::from_millis(200);
// Under test, as much shorter than the quiet there.
#[cfg(any(test, feature = "testing"))]
pub(super) const AFTER_A_STEP: Duration = Duration::from_millis(40);

/// The longest a stage may run for a prefetch to begin so soon after a
/// step, where a slider taken up next is likeliest to meet it.
pub(super) const STAGE_MOST: Duration = Duration::from_millis(500);

/// The longest the last prefetch ran without asking whether to give
/// way, which is what a request sent meanwhile waits out; none until
/// one has been made.
#[derive(Debug, Default)]
pub(super) struct LongestStage(Option<Duration>);

impl LongestStage {
    /// A prefetch ran, its longest stage `longest`, to its base or
    /// (`gave_way`) not all of its stages: those say a machine is slow,
    /// and not that it is quick.
    pub(super) fn ran(&mut self, longest: Duration, gave_way: bool) {
        self.0 = match self.0 {
            Some(known) if gave_way => Some(known.max(longest)),
            None if gave_way => None,
            _ => Some(longest),
        };
    }

    /// Whether it is known to be no longer than [`STAGE_MOST`].
    pub(super) fn quick(&self) -> bool {
        self.0.is_some_and(|longest| longest <= STAGE_MOST)
    }
}

/// What the idle worker does about the neighbors.
#[derive(Debug)]
pub(super) enum Due {
    /// Nothing: none to make, or not now.
    Nothing,
    /// Look again after this long, the window not quiet for long enough.
    Wait(Duration),
    /// Make this one's base.
    Fetch(Box<Neighbor>),
}

/// How long the idle worker waits to look again while a reduced
/// develop is in hand.
pub(super) const BEHIND_REDUCED: Duration = Duration::from_millis(250);

/// What the worker knows of itself when it is idle, for [`due`].
pub(super) struct Idle<'a> {
    /// The generation of the last open whose develop landed.
    pub landed: Option<u64>,
    /// What the open frame's walks kept.
    pub open: Option<&'a FrameKept>,
    /// The bytes the open frame's decode costs kept beside a base
    /// ([`super::shelf::kept_bytes`]), as a prefetched base of its size
    /// carries one: none when no decode is kept.
    pub decode: u64,
    /// A save of the open frame waits on a develop still to come.
    pub waiting: bool,
    pub shelf: Option<&'a Shelf>,
    /// How long since the window last asked for a develop or one ended.
    pub idle: Duration,
    /// Nothing has touched the open frame since its open landed: no
    /// develop asked for, no control moved.
    pub untouched: bool,
    /// Masks its base asked for wait for the develops to settle
    /// (`masks::settle`): they come before a neighbor, and a develop
    /// with them after.
    pub settling: bool,
    /// A request meets no long stage of a prefetch here: the worker has
    /// a graphics card, and the last prefetch's stages were short
    /// ([`LongestStage::quick`]).
    pub quick: bool,
    /// The frame the next step reaches ([`Neighbors::next_step`]) is on
    /// a network share ([`Peeks::far`]).
    pub far: bool,
    /// The network may run for the next frame ([`super::ahead::at_rest`]).
    pub at_rest: bool,
    /// A frame is open in the editor: not culling, the grid, or none.
    pub frame_open: bool,
    /// The window's device was lost, and the worker has not yet taken
    /// that up (it does at its next job): no prefetch begins, since every
    /// one would give way to it at its first check, its decode thrown away.
    pub device_lost: bool,
}

/// What the idle worker does about the neighbors waiting in `queued`,
/// asked only when the queue holds nothing else for it (no develop, no
/// open, no export, no save, no mask). Neighbors of an open since
/// replaced are let go, as are all of them once no frame is open in the
/// editor. Those beyond the [`depth`] the shelf has room for are let
/// go, the depth and the walk's direction said when they differ from
/// the last said (`said`, the worker's); a depth of none lets them all
/// go.
pub(super) fn due(
    queued: &mut Option<Neighbors>,
    said: &mut Option<(Depth, Side)>,
    now: &Idle<'_>,
) -> Due {
    let Some(neighbors) = queued.as_mut() else {
        return Due::Nothing;
    };
    if !now.frame_open {
        *queued = None;
        return Due::Nothing;
    }
    let Some(landed) = now.landed else {
        return Due::Nothing;
    };
    // Kept for after the loss is taken up.
    if now.device_lost {
        return Due::Nothing;
    }
    if neighbors.generation < landed {
        *queued = None;
        return Due::Nothing;
    }
    // For an open still to come, or one whose develop has not landed.
    if neighbors.generation > landed || now.waiting {
        return Due::Nothing;
    }
    let (Some(open), Some(shelf)) = (now.open, now.shelf) else {
        return Due::Nothing;
    };
    if neighbors.waiting.is_empty() {
        *queued = None;
        return Due::Nothing;
    }
    let quiet = neighbors.wait(now);
    if now.idle < quiet {
        return Due::Wait(quiet - now.idle);
    }
    // The run alone is left, and is not to begin: looked at again later,
    // its frame not decoded and walked each time to find that out.
    if neighbors.only_the_run_left() && !now.at_rest {
        return Due::Wait(quiet);
    }
    // Counted in bases as a prefetch makes them, without the guide
    // plane the open frame's carries and with the decode kept beside
    // each; each put is checked at its own size besides
    // (`Shelf::pushes_out_before`).
    let room = shelf.room_for(open.picture_bytes() + now.decode);
    let deep = depth(room, neighbors.heading);
    let walking = neighbors.heading.ahead;
    if *said != Some((deep, walking)) {
        *said = Some((deep, walking));
        note(depth_line(deep, walking));
    }
    if deep.ahead == 0 {
        *queued = None;
        return Due::Nothing;
    }
    neighbors.trim(deep);
    match neighbors.waiting.pop_front() {
        Some(n) => Due::Fetch(Box::new(n)),
        None => Due::Nothing,
    }
}

/// The log's line for the prefetch's depth and the walk's direction.
fn depth_line(depth: Depth, walking: Side) -> String {
    format!(
        "prefetch: {} ahead, {} behind, walking {}",
        depth.ahead,
        depth.behind,
        walking.way()
    )
}

/// Reserve the machine against the reduced develops for a prefetch:
/// `reserve` raises the flag that holds the pool's next one back, and
/// only then is the pool asked how many it has `in_hand`, so one begun
/// meanwhile is seen. True when none is, and the prefetch may begin;
/// either way the flag stays up, so a prefetch that waits for the one
/// in hand is the next to run and not behind every one still queued.
pub fn claim(reserve: impl FnOnce(), in_hand: impl FnOnce() -> usize) -> bool {
    reserve();
    in_hand() == 0
}

/// The reservation against the reduced develops let go, and the pool
/// woken (`wake`), unless the idle worker's `due` is a prefetch about
/// to claim it again: a stand-down retries and comes back to a fetch
/// while it is still due, and anything else (the list let go, a list
/// for an open that never landed, a save waiting, a quiet still to
/// come) would otherwise hold the reduced develops for as long as it
/// lasts.
pub(super) fn settle_reservation(
    due: &Due,
    edited: &crate::edited_pictures::Edited,
    wake: impl FnOnce(),
) {
    if !matches!(due, Due::Fetch(_)) && edited.prefetching() {
        edited.set_prefetching(false);
        wake();
    }
}

/// How many reduced develops the pool may begin now and when to look
/// again: none while the worker's prefetch holds its reservation
/// (`prefetching`), looked at again in [`BEHIND_REDUCED`] (the worker
/// also wakes the pool when it lets the reservation go); `otherwise`
/// says when it does not.
pub fn behind_prefetch(
    prefetching: bool,
    otherwise: impl FnOnce() -> (usize, Option<Duration>),
) -> (usize, Option<Duration>) {
    if prefetching {
        (0, Some(BEHIND_REDUCED))
    } else {
        otherwise()
    }
}

/// A neighbor as [`read_first`] leaves it.
#[derive(Debug, PartialEq)]
pub(super) enum Peeked {
    /// Its edit, turn, and seed are its sidecar's, or were the window's.
    Ready(Box<Neighbor>),
    /// Something was asked of the worker, before or after the read.
    GaveWay,
    /// Not made, for this reason: its sidecar did not read, or has no
    /// such line.
    Skipped(String),
}

/// Neighbor `n` with the edit, the turn, and the seed an open of it
/// would send, read from its sidecar when the window sent it to be read
/// first ([`Neighbor::read_first`]); as it came otherwise. The reader is
/// the window's own (`on_disk`'s), with no Lightroom develop taken and
/// nothing written: no sidecar, no index, no XMP, so a sidecar from an
/// older build is brought up to date in memory alone. The line is the
/// cell's (its version, or the file's own), the turn the file's, and the
/// seed still to come when that line was never developed, as the
/// window's open asks once it has read the sidecar (`rows::wants_seed`).
/// `asked` is whether anything has been asked of the worker since: asked
/// before the read, and after it, before the decode that cannot stop.
/// The window's own read at the real open stays the word on the edit: a
/// sidecar changed after this read gives a base whose steps the open's
/// do not match, which the shelf does not hand out. A sidecar that would
/// not serve (not there, not readable, without the cell's version) is
/// said once and kept in `peeks`, and skipped without a word or a read
/// at every open after, until it changes. A frame whose folder is on a
/// network mount or an automount not mounted yet, as the window's check
/// says ([`Peeks::not_to_peek`]), is not touched at all: a read cannot
/// be stopped, could hold the worker for as long as the share takes to
/// answer, and would mount an automount. Said once a folder.
pub(super) fn read_first(n: &Neighbor, peeks: &mut Peeks, asked: &dyn Fn() -> bool) -> Peeked {
    let Some(first) = &n.read_first else {
        return Peeked::Ready(Box::new(n.clone()));
    };
    // Not a raw: the prefetch says so, with nothing read.
    if is_picture_path(&n.path) {
        return Peeked::Ready(Box::new(n.clone()));
    }
    let name = file_label(&n.path);
    let side = n.place();
    let gave_way = |when: &str| {
        note(format!(
            "the prefetch of the {side} frame, {name}, abandoned {when} its sidecar's read: \
             the worker was asked for something"
        ));
        Peeked::GaveWay
    };
    let skipped = |why: String| {
        note(format!(
            "the prefetch of the {side} frame, {name}, skipped: {why}"
        ));
        Peeked::Skipped(why)
    };
    if asked() {
        return gave_way("before");
    }
    // Before anything of the frame's is touched on the disk.
    match peeks.not_to_peek(&n.path) {
        Some((why, true)) => return skipped(format!("its folder is on {why}")),
        Some((why, false)) => return Peeked::Skipped(format!("its folder is on {why}")),
        None => {}
    }
    let key = UnreadKey {
        path: n.path.clone(),
        version: first.version.clone(),
        sidecar: sidecar_stat(&n.path),
    };
    if peeks.holds(&key) {
        return Peeked::Skipped("its sidecar did not serve before, and has not changed".into());
    }
    let started = Instant::now();
    touched();
    let (sidecar, trouble) = greycard_edit_io::on_disk::peek_sidecar(
        &n.path,
        &first.fresh,
        greycard_edit_io::on_disk::Lift::Read,
    );
    let why = match trouble {
        Some(greycard_edit_io::on_disk::Trouble::Missing) => {
            Some("its sidecar is not there".to_string())
        }
        Some(greycard_edit_io::on_disk::Trouble::Unreadable(e)) => {
            Some(format!("its sidecar does not read: {e}"))
        }
        None => None,
    };
    let line = sidecar.line(first.version.as_deref());
    let why = why.or_else(|| match line {
        None => Some("its sidecar has no such version".into()),
        // What is placed on it waits on a shape nothing can measure
        // (§724): no picture to make ahead of the open.
        Some(line) if line.ready().is_none() => {
            Some("nothing can measure the frame, and its masks wait on its shape".into())
        }
        Some(_) => None,
    });
    if let Some(why) = why {
        peeks.put(key);
        return skipped(why);
    }
    let line = line.expect("a line, or a reason");
    let ready = Neighbor {
        edit: line.current().clone(),
        turn: sidecar.turn,
        seed_blend: greycard_edit_io::on_disk::line_never_developed(line)
            && !greycard_core::picture::is_picture_path(&n.path),
        read_first: None,
        ..n.clone()
    };
    note(format!(
        "the {side} frame, {name}: its sidecar read first, in {:.1} ms",
        started.elapsed().as_secs_f64() * 1e3
    ));
    at_check(&n.path, "sidecar's read");
    if asked() {
        return gave_way("after");
    }
    Peeked::Ready(Box::new(ready))
}

/// A neighbor's sidecar as it stood when it did not serve a read: the
/// frame, the cell's version, and the sidecar file found for it with its
/// length and time (none when there was none).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct UnreadKey {
    path: PathBuf,
    version: Option<Arc<str>>,
    sidecar: Option<(PathBuf, u64, Option<std::time::SystemTime>)>,
}

/// The sidecar `Sidecar::find` gives for `raw`, with its length and time.
fn sidecar_stat(raw: &Path) -> Option<(PathBuf, u64, Option<std::time::SystemTime>)> {
    touched();
    let path = greycard_edit::Sidecar::find(raw)?;
    let meta = path.metadata().ok();
    Some((
        path,
        meta.as_ref().map_or(0, std::fs::Metadata::len),
        meta.and_then(|m| m.modified().ok()),
    ))
}

/// A neighbor's frame touched on the disk by [`read_first`] (its
/// sidecar looked for, or read): counted in a test, which asks
/// [`touches`].
fn touched() {
    #[cfg(test)]
    TOUCHES.with(|t| t.set(t.get() + 1));
}

#[cfg(test)]
thread_local! {
    static TOUCHES: Cell<usize> = const { Cell::new(0) };
}

/// How many times [`read_first`] has touched a frame's files on this
/// thread.
#[cfg(test)]
pub(super) fn touches() -> usize {
    TOUCHES.with(Cell::get)
}

/// Why a folder is not to be read ahead (`a network mount (nfs4)`, `an
/// automount not mounted yet`), or none for a local one: the window's
/// `mounts::not_to_peek`, handed over. It asks the system's list of
/// mounts, never the mount.
pub type RemoteFs = fn(&Path) -> Option<String>;

/// What the worker keeps between reads of the neighbors' sidecars
/// ([`read_first`]), for the session: the latest [`UNREAD_KEPT`]
/// sidecars that did not serve a read, the window's check of what a
/// folder is on, and the folders said in the log not to be read.
#[derive(Debug, Default)]
pub(super) struct Peeks {
    unread: VecDeque<UnreadKey>,
    remote: Option<RemoteFs>,
    said: std::collections::HashSet<PathBuf>,
}

/// How many sidecars [`Peeks`] keeps, the oldest let go first.
const UNREAD_KEPT: usize = 64;

impl Peeks {
    fn holds(&self, key: &UnreadKey) -> bool {
        self.unread.contains(key)
    }

    fn put(&mut self, key: UnreadKey) {
        self.unread
            .retain(|k| k.path != key.path || k.version != key.version);
        if self.unread.len() >= UNREAD_KEPT {
            self.unread.pop_front();
        }
        self.unread.push_back(key);
    }

    /// The window's check of what a folder is on, from now on; the
    /// folders said are said again.
    pub(super) fn set_remote(&mut self, check: RemoteFs) {
        self.remote = Some(check);
        self.said.clear();
    }

    /// Whether the folder of `raw` is on a network share, or may be, as
    /// the check says ([`Self::not_to_peek`]), with nothing said of it.
    /// Never asked with the queue held: the system may be slow to answer
    /// (a Windows drive letter whose mapping is being restored), and the
    /// window sends to the queue.
    pub(super) fn far(&self, raw: &Path) -> bool {
        self.remote
            .is_some_and(|check| check(raw.parent().unwrap_or(Path::new(""))).is_some())
    }

    /// Why the folder of `raw` is not to be read ahead, and whether it is
    /// the first time that is said of the folder; none for a local
    /// folder, or with no check handed over (a worker with no window).
    /// Asked of the check every time, an answer kept for nothing: the
    /// list of mounts is local and cheap to read, and a share an
    /// automount mounts since, or one unmounted, is then seen at once.
    fn not_to_peek(&mut self, raw: &Path) -> Option<(String, bool)> {
        let check = self.remote?;
        let folder = raw.parent().unwrap_or(Path::new(""));
        let why = check(folder)?;
        Some((why, self.said.insert(folder.to_path_buf())))
    }
}

/// Whether the queue holds any job the worker would take up, or any
/// change it must take up first, that a prefetch gives way to: the open
/// of its own frame among them, since this is what the read of a
/// neighbor's sidecar ([`read_first`]) asks, before the frame's edit is
/// known to compare an open with. `keeps_due` is whether a save waits
/// that is to be made now (`keep::next`): one waiting for the editor's
/// quiet is not given way to, since it would only wait on. See
/// [`others`] for what is not counted, and why.
pub(super) fn asked(q: &Queue, frame_open: bool, keeps_due: bool) -> bool {
    others(q, frame_open) || q.develop.is_some() || keeps_due
}

/// What the queue `q` holds besides a develop and a save that a prefetch
/// gives way to (see [`ahead`]): every job the worker's loop breaks to,
/// a device or a context handed over or lost, and the masks a new base
/// asked for once their settling is due (which the loop would move onto
/// `masks` were it not held here).
///
/// Not counted: the masks of frames not open (`masks_for`), which wait
/// while a frame is open in the editor, and with none open the editor
/// is left, which is counted; a Subject model to forget and models
/// arrived, which change what a later mask job loads and are taken up
/// at the loop's next pass with nothing waiting on them; edits changed
/// on files, which [`moved_under`] counts for the neighbor's own file
/// and which only let shelved bases go otherwise; and the neighbors, the
/// landed open, and the folded generations, which are the prefetch's own
/// bookkeeping.
fn others(q: &Queue, frame_open: bool) -> bool {
    !frame_open
        || q.stopping
        || q.lenses.is_some()
        || q.gpu.is_some()
        || q.context.is_some()
        || q.gpu_lost.is_some()
        || q.people
        || q.landscape
        || q.mask_picture.is_some()
        || q.edges.is_some()
        || !q.masks.is_empty()
        || super::masks::settling_left(&q.settling, Instant::now())
            .is_some_and(|left| left.is_zero())
        || !q.exports.is_empty()
        || !q.people_on.is_empty()
        || !q.merge_asks.is_empty()
}

/// What a prefetch gives way to: what the queue holds (`queued`, from
/// [`ahead`]), or the window at work on the open frame since the
/// prefetch began (`window`, a slider's preview drawn on the card this
/// shares), which asks the worker for nothing until the slider rests.
/// The open of the frame being made stays what it was.
pub(super) fn with_window(queued: Ahead, window: bool) -> Ahead {
    match queued {
        Ahead::Nothing if window => Ahead::Window,
        a => a,
    }
}

/// Whether the steps of a prefetch's list from `at` on, run as `plan`
/// says, are all cheap beside the decode, the CA, the prepare, and the
/// demosaic before them: the move into the working space and its
/// company (the blend, a picture's white and turn), and a lens
/// correction on the device. A prefetch with only these left goes on
/// to its base rather than give way to the window at work
/// ([`Ahead::Window`]): they are short beside what came before, and
/// giving way throws away everything made before them, which the
/// prefetch begun again makes anew, beside the next move of a slider.
/// Anything asked of the worker ([`Ahead::Work`]) is given way to at
/// once all the same: an open waits on the move, which at 100 MP with
/// a camera's profile is not short on the CPU, and a lost device or a
/// frame closed wants nothing more run.
pub(super) fn only_cheap_left(steps: &crate::stages::Steps, plan: &[Place], at: usize) -> bool {
    steps
        .steps
        .iter()
        .zip(plan)
        .skip(at)
        .all(|(step, place)| match step {
            Step::Op(
                Stage::IntoWorking { .. }
                | Stage::Blend { .. }
                | Stage::White { .. }
                | Stage::Orient(_),
            ) => true,
            Step::Op(Stage::Lens(_)) => *place == Place::Gpu,
            Step::Op(_) => false,
            Step::Tap(_) | Step::Keep(_) => true,
        })
}

/// What has been asked of the worker since a prefetch began.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Ahead {
    /// Nothing: the prefetch goes on.
    Nothing,
    /// The open of the frame being prefetched, and at most the saves of
    /// the frame being left: the prefetch goes on, and the open takes
    /// its base from the shelf.
    ItsOpen,
    /// Something else, which the prefetch gives way to.
    Work,
    /// Nothing asked, but the window at work on the open frame since
    /// the prefetch began ([`with_window`]), which it gives way to too.
    Window,
}

/// What the queue `q` holds that a prefetch of `n` should give way to.
/// `frame_open` is whether a frame is open in the editor: none open
/// (culling, the grid) is a prefetch no longer wanted, and while one is
/// the masks of frames not open wait in any case, so they are not
/// counted.
/// `keeps_due` is whether a save waits that is to be made now, as for
/// [`asked`]. `facts` are the frame's, and `lenses` the database its
/// list reads.
pub(super) fn ahead(
    q: &Queue,
    frame_open: bool,
    keeps_due: bool,
    n: &Neighbor,
    facts: &Facts,
    lenses: Option<&greycard_lens::Database>,
) -> Ahead {
    if others(q, frame_open) || moved_under(q, n, facts, lenses) {
        return Ahead::Work;
    }
    match &q.develop {
        None if !keeps_due => Ahead::Nothing,
        None => Ahead::Work,
        Some(Job::Open {
            path,
            edit,
            turn,
            seed_blend,
            ..
        }) if *path == n.path
            && turn % 4 == n.turn % 4
            && *seed_blend == n.seed_blend
            && crate::stages::same_base(
                edit,
                &n.edit,
                &Facts {
                    turn: n.turn % 4,
                    ..facts.clone()
                },
                lenses,
            ) =>
        {
            Ahead::ItsOpen
        }
        Some(_) => Ahead::Work,
    }
}

/// Whether the edit of neighbor `n`'s file changed since it was sent,
/// as the queue's latest word on the file says, so that the base made
/// for it is not one an open of it would take. A change after the base
/// (an exposure synced onto it) is no such change.
pub(super) fn moved_under(
    q: &Queue,
    n: &Neighbor,
    facts: &Facts,
    lenses: Option<&greycard_lens::Database>,
) -> bool {
    q.edits_changed
        .iter()
        .rev()
        .find(|(path, _)| *path == n.path)
        .is_some_and(|(_, now)| {
            !now.as_ref()
                .is_some_and(|now| now.serves(&n.edit, n.turn, facts, lenses))
        })
}

/// How a prefetch ended.
#[derive(Debug, PartialEq)]
pub(super) enum Fetched {
    /// Its base is on the shelf.
    Landed,
    /// It gave way before this stage, with what the decode said of
    /// the frame.
    Abandoned(&'static str, Box<Facts>),
    /// Not begun, or its base not made, for this reason.
    Skipped(String),
    /// Its learned denoise is not to be had ahead of its open, for this
    /// reason: its decode is kept, where the shelf has the room.
    Undenoised(String),
}

/// What making a base adds in memory where the learned denoiser is its
/// demosaic, a pixel, over [`crate::memory::COST`]'s making: the
/// network's picture beside the plain one, and a copy of it as its file
/// is written, three floats each.
pub(super) const LEARNED_MAKING: u64 = 24;

/// A prefetch's models: the learned denoiser alone, and why it had no
/// answer, which ends the walk there ([`Hold::give_way_inside`]) rather
/// than have the engine's own denoise stand in.
struct Asks<'a> {
    learned: &'a mut dyn Denoises,
    none: &'a RefCell<Option<NoLearned>>,
    near: &'a Nearness,
}

impl crate::walk::Models for Asks<'_> {
    fn can_denoise(&mut self, model: &'static greycard_ai::Model) -> Result<(), NoLearned> {
        self.learned.there(model)
    }

    fn denoise(
        &mut self,
        model: &'static greycard_ai::Model,
        frame: &greycard_core::raw::RawFrame,
        prepared: &Prepared,
    ) -> Result<Vec<f32>, NoLearned> {
        self.denoise_until(model, frame, prepared, &|| false)
    }

    fn denoises_by(&mut self, model: &'static greycard_ai::Model) -> crate::walk::DenoisedBy {
        self.learned.by(model)
    }

    fn denoise_until(
        &mut self,
        model: &'static greycard_ai::Model,
        frame: &greycard_core::raw::RawFrame,
        prepared: &Prepared,
        stop: &dyn Fn() -> bool,
    ) -> Result<Vec<f32>, NoLearned> {
        let answer = self.learned.answer(model, frame, prepared, stop, self.near);
        // Asked for something meanwhile, it is a give-way, and the frame
        // is begun again.
        if let Err(why) = &answer
            && !stop()
        {
            *self.none.borrow_mut() = Some(why.clone());
        }
        answer
    }

    fn denoise_steps(&mut self) -> crate::walk::StepTimes {
        self.learned.steps()
    }

    fn fill(
        &mut self,
        _: &greycard_edit::retouch::Patch,
        _: &greycard_core::develop::retouch::Region,
        _: &WorkingImage,
    ) -> Option<crate::ai::FillValues> {
        None
    }

    fn could_fill_more(&mut self, _: &Retouch, _: &WorkingImage) -> bool {
        false
    }

    fn rasters(
        &mut self,
        _: crate::stages::Masks,
        _: &Arc<WorkingImage>,
        _: Option<crate::walk::Patched<'_>>,
        _: &crate::walk::Meta,
    ) -> crate::walk::Rasters {
        crate::walk::Rasters::new()
    }
}

/// Why the learned denoiser had no answer, for the log.
fn no_answer(why: &NoLearned) -> String {
    match why {
        NoLearned::Missing(model) => format!("{} is not downloaded", model.name),
        NoLearned::Failed(why) | NoLearned::Short(why) => why.clone(),
    }
}

/// [`prefetch_with`] with no learned denoiser to be had.
#[cfg(test)]
pub(super) fn prefetch(
    n: &Neighbor,
    in_hand: Option<(&Path, &FrameKept)>,
    keep: &[PathBuf],
    shelf: &mut Shelf,
    gpu: &mut Option<greycard_gpu::Context>,
    lenses: Option<&greycard_lens::Database>,
    ahead: &dyn Fn(&Facts) -> Ahead,
) -> Fetched {
    let none = &mut super::ahead::NotHere;
    prefetch_with(n, in_hand, keep, shelf, gpu, lenses, none, ahead)
}

/// Make neighbor `n`'s base and put it on `shelf`, as an open of it
/// would make it under the edit it carries, unless it is not worth a
/// place: an edit asking for a learned denoiser that is not here, a
/// picture's file (whose base is its decode), a frame whose base is the
/// one in hand (`in_hand`, the open file and what its walks kept), or one already on the shelf. The base is a
/// walk of the frame's list to it ([`Purpose::Prefetch`]); `ahead` is
/// asked before each stage what has been asked of the worker since,
/// and on anything but the open of this frame the prefetch stops there
/// and nothing is kept; on that open too inside the network's run, but
/// near its end ([`Nearness`]). The CA and the lens correction run on `gpu`
/// when there is one, which holds nothing of the base after; a device
/// that declines the picture leaves this base to the CPU, and any other
/// device error lets the context go for the session, as a develop's
/// does. No base is made, or put, whose place on the shelf would push
/// out a base of a file in `keep` (the list's own and the frame just
/// left): the neighbor's size is known from its decode, and may be
/// larger than the open frame's the depth was counted in.
///
/// An edit that asks for the learned denoiser has its answer from
/// `learned`, which says whether the network may run where the disk
/// cache has none. Without an answer no base is made and none stands in:
/// the decode alone is kept for the open ([`Shelf::keep_decode`]), as it
/// is where a run gave way, so it is not decoded again.
#[allow(clippy::too_many_arguments)]
pub(super) fn prefetch_with(
    n: &Neighbor,
    in_hand: Option<(&Path, &FrameKept)>,
    keep: &[PathBuf],
    shelf: &mut Shelf,
    gpu: &mut Option<greycard_gpu::Context>,
    lenses: Option<&greycard_lens::Database>,
    learned: &mut dyn Denoises,
    ahead: &dyn Fn(&Facts) -> Ahead,
) -> Fetched {
    let name = file_label(&n.path);
    let side = n.place();
    let side = side.as_str();
    let turn = n.turn % 4;
    let skipped = |why: String| {
        note(format!(
            "the prefetch of the {side} frame, {name}, skipped: {why}"
        ));
        Fetched::Skipped(why)
    };
    // For either mosaic, which the decode will say, the Bayer one named.
    let tier = n.edit.noise.tier();
    if let Some(tier) = tier
        && let Err(why) = [true, false]
            .map(|xtrans| greycard_ai::denoiser_for(tier, xtrans))
            .into_iter()
            .flatten()
            .map(|model| learned.there(model))
            .reduce(Result::or)
            .unwrap_or_else(|| Err(NoLearned::Failed("there is no such tier".into())))
    {
        return skipped(format!(
            "its edit asks for the learned denoiser: {}",
            no_answer(&why)
        ));
    }
    if is_picture_path(&n.path) {
        return skipped("it is not a raw".into());
    }
    let Some(key) = FileKey::of(&n.path) else {
        return skipped("the file cannot be read".into());
    };
    if let Some((path, b)) = in_hand
        && path == n.path
        && b.serves(&n.edit, turn, lenses, gpu.is_some(), false)
    {
        return skipped("its base is the open frame's".into());
    }
    if shelf.holds(
        (&n.path, &key.stat),
        &n.edit,
        n.seed_blend,
        turn,
        gpu.is_some(),
        lenses,
    ) {
        return skipped("its base is on the shelf".into());
    }
    let started = Instant::now();
    let mut stages_ran = Stages::new();
    // Hashed before the decode, as the worker's open hashes them.
    let ends = Ends::of(&n.path);
    // Decoded already, where its denoise was not to be had before.
    let decoded = ends
        .as_ref()
        .and_then(|ends| shelf.decoded(&n.path, &key.stat, ends));
    let (input, metadata) = match decoded {
        Some(kept) => (kept.input, kept.metadata),
        None => match timed(&mut stages_ran, "decode", || {
            super::decode::open_for(&n.path, Opened::Background)
        }) {
            Ok((input, metadata)) => (input, Arc::new(metadata)),
            Err(e) => return skipped(format!("its decode failed: {e:#}")),
        },
    };
    if !input.is_raw() {
        return skipped("it is not a raw".into());
    }
    let walking = input.walked();
    let facts = walking.facts(turn);
    // The base and the decode kept beside it ([`Decoded`]).
    let estimate = base_estimate(&facts) + super::shelf::kept_bytes(&input);
    if let Some(out) = shelf.pushes_out_before(&key, estimate, keep) {
        return skipped(format!(
            "its base would push the base of {} off the shelf",
            file_label(&out)
        ));
    }
    // The machine asked first: the base and its making beside the open
    // frame and the shelf, the bases its put would let go let go now.
    let pixels = crate::memory::pixels(&facts);
    let kind = super::shelf::Gpu::of(gpu.as_ref());
    // The sharpen's working set, where an adjustment still holds it
    // (one whose settle the Original parked): the sizing counts it in
    // place of a making, so beside one it is counted as well.
    let sharpen = gpu.as_ref().map_or(0, |g| {
        super::shelf::Held {
            memory: 0,
            device: g.sharpen_watch().bytes(),
        }
        .charged(kind)
    });
    let making = super::shelf::COST
        .making(
            pixels,
            kind,
            super::shelf::Uses::of_frame(&n.edit, &facts).xtrans_blend,
        )
        .saturating_add(sharpen)
        .saturating_add(tier.map_or(0, |_| pixels.saturating_mul(LEARNED_MAKING)));
    let made_room = match shelf.room_to_make(&key, (estimate, making), keep) {
        Ok(gone) => gone,
        Err(short) => {
            let mb = |b: u64| b.div_ceil(1 << 20);
            return skipped(format!(
                "a {:.1} MP frame wants {} MB to make and keep, and {} MB is left",
                pixels as f64 / 1e6,
                mb(short.need),
                mb(short.room)
            ));
        }
    };
    note(format!("prefetching the {side} frame, {name}"));
    // Asked before each stage: whether to stop there, said once when
    // the open of this very frame is what came.
    struct Asked<'a> {
        path: &'a Path,
        name: &'a str,
        facts: &'a Facts,
        ahead: &'a dyn Fn(&Facts) -> Ahead,
        told: Cell<bool>,
        /// What it last gave way to, for the line.
        to: Cell<&'static str>,
        /// Only cheap stages are left ([`only_cheap_left`]): the window
        /// at work is not given way to.
        cheap_tail: Cell<bool>,
        /// Why the learned denoiser had no answer, once it had none.
        none: &'a RefCell<Option<NoLearned>>,
        /// How near its end the network's run is.
        near: &'a Nearness,
    }
    impl Hold for Asked<'_> {
        fn give_way(&self, next: &Stage) -> bool {
            let stage = next.name();
            at_check(self.path, stage);
            match (self.ahead)(self.facts) {
                Ahead::Nothing => false,
                Ahead::ItsOpen => {
                    if !self.told.replace(true) {
                        note(format!(
                            "the prefetch of {} goes on before its {stage}: \
                             it is the frame being opened",
                            self.name
                        ));
                    }
                    false
                }
                Ahead::Work => {
                    self.to.set("the worker was asked for something");
                    true
                }
                Ahead::Window if self.cheap_tail.get() => false,
                Ahead::Window => {
                    self.to.set("the window is at work on the open frame");
                    true
                }
            }
        }

        // Past the dear stages with only cheap ones left: on to the
        // base past the window at work, which giving way would throw
        // away with all made so far.
        fn give_way_at(&self, steps: &crate::stages::Steps, plan: &[Place], at: usize) -> bool {
            self.cheap_tail.set(only_cheap_left(steps, plan, at));
            match &steps.steps[at] {
                Step::Op(stage) => self.give_way(stage),
                _ => false,
            }
        }

        // Inside the highlight fill, or between the learned denoiser's
        // tiles, the same ask; and past a denoiser with no answer, the
        // walk's end.
        fn give_way_inside(&self, _stage: &Stage) -> bool {
            if self.none.borrow().is_some() {
                return true;
            }
            match (self.ahead)(self.facts) {
                Ahead::Nothing => false,
                // The user's step wins over all but the last tiles.
                Ahead::ItsOpen => {
                    let far = self.near.far();
                    if far {
                        self.to
                            .set("it is the frame being opened, and the run is not near its end");
                    }
                    far
                }
                Ahead::Work => {
                    self.to.set("the worker was asked for something");
                    true
                }
                Ahead::Window => {
                    self.to.set("the window is at work on the open frame");
                    true
                }
            }
        }

        // A neighbor nobody waits on does not cost the session its
        // device over its own failure.
        fn keeps_device(&self) -> bool {
            true
        }
    }
    let none = RefCell::new(None);
    let near = Nearness::default();
    let asked = Asked {
        path: &n.path,
        name: &name,
        facts: &facts,
        ahead,
        told: Cell::new(false),
        to: Cell::new("the worker was asked for something"),
        cheap_tail: Cell::new(false),
        none: &none,
        near: &near,
    };
    let edit = seeded(&n.edit, n.seed_blend, Some(&input));
    let purpose = Purpose::Prefetch;
    let steps = stages(&edit, &purpose, &facts, lenses);
    let places = plan(&steps, &purpose, gpu.is_some());
    // Kept with the base, so the open of this frame need not decode it;
    // or alone, where the learned denoiser had no answer.
    let decoded = ends.map(|ends| Decoded {
        input: input.clone(),
        metadata,
        ends,
    });
    let undenoised = |shelf: &mut Shelf, decoded: Option<Decoded>, why: &NoLearned| {
        let kept = decoded.is_some_and(|d| shelf.keep_decode(&key, d));
        let why = no_answer(why);
        note(format!(
            "the {side} frame, {name}, is not denoised ahead: {why}; its decode {}",
            if kept { "is kept" } else { "is not kept" }
        ));
        Fetched::Undenoised(why)
    };
    // This mosaic's own model, before the walk has another stand in.
    if let Some(why) = steps.ops().find_map(|s| match s {
        Stage::Learned(model) => learned.there(model).err(),
        _ => None,
    }) {
        return undenoised(shelf, decoded, &why);
    }
    let mut models = Asks {
        learned,
        none: &none,
        near: &near,
    };
    let mut kept = Kept::new();
    let walked = match walk(
        &steps,
        &places,
        &walking,
        &mut kept,
        &mut models,
        gpu,
        &asked,
    ) {
        Ok(walked) => walked,
        Err(Stopped::GaveWay(stage)) => {
            if let Some(why) = none.borrow().as_ref() {
                return undenoised(shelf, decoded, why);
            }
            if tier.is_some()
                && let Some(d) = decoded
            {
                shelf.keep_decode(&key, d);
            }
            note(format!(
                "the prefetch of the {side} frame, {name}, abandoned before its {stage}: {}",
                asked.to.get()
            ));
            return Fetched::Abandoned(stage, Box::new(facts));
        }
        Err(Stopped::Failed(e)) => return skipped(format!("its base failed: {e}")),
    };
    stages_ran.extend(walked.seconds.iter().cloned());
    let mut held = FrameKept::new(&facts);
    held.on_gpu = crate::walk::base_on_device(&steps, &walked.places);
    held.kept = kept;
    held.edit = edit;
    held.turn = turn;
    held.stamp = 1;
    held.meta = walked.meta;
    if let Some(image) = held.kept.picture(crate::stages::Keep::Base) {
        held.image = image.clone();
    }
    let key = key.decoded(&input);
    drop(walking);
    // As the shelf will hold it, its working copies let go.
    held.kept.shelve();
    if let Some(out) = shelf.pushes_out_of(&key, &held, decoded.as_ref(), keep) {
        return skipped(format!(
            "its base would push the base of {} off the shelf",
            file_label(&out)
        ));
    }
    // A learned frame's base is of the denoiser's own answer: none
    // stands in.
    if !shelf.put_decoded(key, held, false, decoded) {
        return skipped("its base is over the shelf's whole budget".into());
    }
    let gone = shelf.fit() + made_room;
    note(prefetched_line(
        &name,
        side,
        &stages_ran,
        started.elapsed().as_secs_f64(),
        &shelf.said(),
        gone,
    ));
    Fetched::Landed
}

/// The bytes the base of a frame of `facts` will take on the shelf: its
/// picture at the size the develop crops the sensor to, in floats.
pub(super) fn base_estimate(facts: &Facts) -> u64 {
    match &facts.input {
        crate::stages::InputKind::Raw { crop, .. } => {
            let planes = greycard_core::WorkingImage::CHANNELS;
            (crop.0 * crop.1 * planes * std::mem::size_of::<f32>()) as u64
        }
        _ => 0,
    }
}

/// The line for a prefetch landed, on the develop line's shape: the
/// frame, then each stage, its decode first, with where it ran and its
/// seconds, what went where, the total, and the shelf as it now stands.
fn prefetched_line(
    name: &str,
    side: &str,
    stages: &Stages,
    total: f64,
    shelf: &str,
    gone: usize,
) -> String {
    let parts: Vec<String> = stages.iter().map(|t| t.to_string()).collect();
    format!(
        "prefetched {name}, the {side} frame: {}; {}; the shelf: {shelf}{}",
        parts.join(", "),
        spent(stages, 0.0, total),
        if gone > 0 {
            format!(", {gone} let go")
        } else {
            String::new()
        }
    )
}

/// A line for the log; in the tests, also kept for them to read when it
/// names what one watches ([`tap`]).
pub(super) fn note(line: String) {
    tracing::info!("{line}");
    tap(&line);
}

/// In the tests, `line` kept when it names something a test watches
/// ([`watch`]), so a test can read what the worker's thread logged; a
/// line nothing watches is not kept. Nothing outside the tests.
pub(super) fn tap(line: &str) {
    #[cfg(test)]
    {
        let watched = WATCHED.lock().expect("the tap");
        if watched.iter().any(|w| line.contains(w.as_str())) {
            TAP.lock().expect("the tap").push(line.to_string());
        }
    }
    #[cfg(not(test))]
    let _ = line;
}

#[cfg(test)]
static TAP: Mutex<Vec<String>> = Mutex::new(Vec::new());
#[cfg(test)]
static WATCHED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Keep the lines that name `name` from now on, for [`said`].
#[cfg(test)]
pub(super) fn watch(name: &str) {
    WATCHED.lock().expect("the tap").push(name.to_string());
}

/// What a test has a prefetch of a file do at one of its checks between
/// stages ([`at_next_check`]).
#[cfg(test)]
pub(super) enum AtCheck {
    /// Say the stage on the first channel and wait for a word on the
    /// second before asking the queue.
    Hold(
        std::sync::mpsc::Sender<&'static str>,
        std::sync::mpsc::Receiver<()>,
    ),
    /// Panic there, as a bug in the prefetch would.
    Panic,
}

#[cfg(test)]
static CHECKS: Mutex<Vec<(PathBuf, AtCheck)>> = Mutex::new(Vec::new());

/// At the next check between the stages of a prefetch of `path`, do
/// `what`, once.
#[cfg(test)]
pub(super) fn at_next_check(path: &Path, what: AtCheck) {
    CHECKS
        .lock()
        .expect("the checks")
        .push((path.to_path_buf(), what));
}

/// A check between stages, as a test asked for it ([`at_next_check`]).
fn at_check(path: &Path, stage: &'static str) {
    #[cfg(test)]
    {
        let what = {
            let mut checks = CHECKS.lock().expect("the checks");
            checks
                .iter()
                .position(|(p, _)| p == path)
                .map(|at| checks.remove(at).1)
        };
        match what {
            Some(AtCheck::Hold(said, go)) => {
                let _ = said.send(stage);
                let _ = go.recv();
            }
            Some(AtCheck::Panic) => panic!("a prefetch of {} told to panic", path.display()),
            None => {}
        }
    }
    #[cfg(not(test))]
    let _ = (path, stage);
}

/// The lines [`note`] has written that name `name`, which a test
/// watches.
#[cfg(test)]
pub(super) fn said(name: &str) -> Vec<String> {
    TAP.lock()
        .expect("the tap")
        .iter()
        .filter(|l| l.contains(name))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::shelf::Budget;
    use super::*;

    /// The window's keep of a raw of `width` by `height` under the
    /// default edit.
    fn base(width: usize, height: usize) -> FrameKept {
        FrameKept::walked(
            &Arc::new(super::super::tests::aberrated_frame(width, height)),
            &Edit::default(),
            0,
        )
    }

    /// What the list reads of the raw [`base`] makes.
    fn facts() -> Facts {
        crate::walk::Input::Raw(Arc::new(super::super::tests::aberrated_frame(40, 30))).facts(0)
    }

    fn neighbor(path: &str, side: Side) -> Neighbor {
        Neighbor {
            path: path.into(),
            edit: Edit::default(),
            turn: 0,
            seed_blend: false,
            side,
            steps: 1,
            read_first: None,
        }
    }

    /// The worker idle with a frame open in the editor.
    fn now<'a>(
        landed: Option<u64>,
        open: Option<&'a FrameKept>,
        waiting: bool,
        shelf: Option<&'a Shelf>,
        idle: Duration,
    ) -> Idle<'a> {
        Idle {
            landed,
            open,
            decode: 0,
            waiting,
            shelf,
            idle,
            untouched: false,
            settling: false,
            quick: true,
            far: false,
            at_rest: true,
            frame_open: true,
            device_lost: false,
        }
    }

    /// After a step, the frame the next step reaches waits only
    /// [`AFTER_A_STEP`] while the open one is untouched, and the rest of
    /// the list the whole quiet. Touched, opened by a jump, or given way
    /// once, the next frame waits as the rest do.
    #[test]
    fn the_next_frame_of_a_walk_waits_less_while_the_open_one_is_untouched() {
        let open = base(40, 30);
        let shelf = Shelf::new(Budget::Bytes(size(40, 30) * 5));
        let after = |idle: Duration, untouched: bool| Idle {
            untouched,
            ..now(Some(3), Some(&open), false, Some(&shelf), idle)
        };
        let waits = |queued: &mut Option<Neighbors>, untouched: bool| match due(
            queued,
            &mut None,
            &after(Duration::ZERO, untouched),
        ) {
            Due::Wait(wait) => wait,
            other => panic!("{other:?}"),
        };

        let mut queued = both(3);
        assert_eq!(waits(&mut queued, true), AFTER_A_STEP);
        assert_eq!(waits(&mut queued, false), QUIET, "touched");
        let Due::Fetch(n) = due(&mut queued, &mut None, &after(AFTER_A_STEP, true)) else {
            panic!("due after a step");
        };
        assert_eq!(n.side, Side::Next);
        assert_eq!(waits(&mut queued, true), QUIET, "the one behind");

        // With a long stage to wait out, the open frame's masks still to
        // be made, or the next frame on a share.
        let wait = |now: Idle| match due(&mut both(3), &mut None, &now) {
            Due::Wait(wait) => wait,
            other => panic!("{other:?}"),
        };
        let slow = Idle {
            quick: false,
            ..after(Duration::ZERO, true)
        };
        assert_eq!(wait(slow), QUIET, "slow stages");
        let settling = Idle {
            settling: true,
            ..after(Duration::ZERO, true)
        };
        assert_eq!(wait(settling), QUIET, "its masks settling");
        let share = Idle {
            far: true,
            ..after(Duration::ZERO, true)
        };
        assert_eq!(wait(share), QUIET, "on a share");

        // Given way once: the doubled quiet, untouched or not.
        let round = queued.as_ref().unwrap().round;
        queued.as_mut().unwrap().gave_way(*n, round);
        assert_eq!(waits(&mut queued, true), QUIET * 2);

        // Opened by a jump, or by a step back.
        let mut queued = both(3);
        queued.as_mut().unwrap().heading.streak = 0;
        assert_eq!(waits(&mut queued, true), QUIET);

        // The second ahead, the nearest left out of the list.
        let mut queued = both(3);
        queued.as_mut().unwrap().waiting[0].steps = 2;
        assert_eq!(waits(&mut queued, true), QUIET);
    }

    /// The last prefetch made says whether the stages are short, none
    /// before the first; one given way only that they are long.
    #[test]
    fn the_last_prefetch_says_whether_the_stages_are_short() {
        let ms = Duration::from_millis;
        let mut stage = LongestStage::default();
        assert!(!stage.quick(), "none measured");
        stage.ran(ms(90), true);
        assert!(!stage.quick(), "only its first stages");
        stage.ran(ms(290), false);
        assert!(stage.quick());
        stage.ran(STAGE_MOST, false);
        assert!(stage.quick());
        stage.ran(ms(1200), true);
        assert!(!stage.quick(), "long before it gave way");
        stage.ran(ms(90), true);
        assert!(!stage.quick(), "still");
        stage.ran(ms(290), false);
        assert!(stage.quick(), "quick again");
        stage.ran(ms(700), false);
        assert!(!stage.quick());
    }

    /// While a lost device waits to be taken up no prefetch begins, and
    /// the list waits with it.
    #[test]
    fn no_prefetch_begins_while_a_lost_device_waits() {
        let open = base(40, 30);
        let shelf = Shelf::new(Budget::Bytes(size(40, 30) * 5));
        let mut queued = both(3);
        let lost = Idle {
            device_lost: true,
            ..now(Some(3), Some(&open), false, Some(&shelf), QUIET * 2)
        };
        assert!(matches!(due(&mut queued, &mut None, &lost), Due::Nothing));
        assert_eq!(queued.as_ref().map(|q| q.waiting.len()), Some(2), "kept");
        assert!(matches!(
            due(
                &mut queued,
                &mut None,
                &now(Some(3), Some(&open), false, Some(&shelf), QUIET * 2)
            ),
            Due::Fetch(_)
        ));
    }

    /// The sidecars that did not serve are kept to the latest 64, one a
    /// line of a file, the oldest let go first.
    #[test]
    fn the_unread_sidecars_are_kept_to_the_latest_64() {
        let key = |i: usize, version: Option<&str>| UnreadKey {
            path: PathBuf::from(format!("/nowhere/{i}.CR3")),
            version: version.map(Arc::from),
            sidecar: None,
        };
        let mut peeks = Peeks::default();
        for i in 0..=UNREAD_KEPT {
            peeks.put(key(i, None));
        }
        assert_eq!(peeks.unread.len(), UNREAD_KEPT);
        assert!(!peeks.holds(&key(0, None)), "the oldest let go");
        assert!(peeks.holds(&key(1, None)));
        assert!(peeks.holds(&key(UNREAD_KEPT, None)));
        // The same line again replaces its own; another version is its own.
        peeks.put(key(5, None));
        peeks.put(key(5, Some("v")));
        assert_eq!(peeks.unread.len(), UNREAD_KEPT);
        assert!(peeks.holds(&key(5, Some("v"))));
        assert!(peeks.holds(&key(5, None)));
    }

    /// The window's check is asked every time, its answer kept for
    /// nothing: an automount that mounts its share in between is seen at
    /// the next ask. Said once a folder, and again once the check is
    /// handed over anew.
    #[test]
    fn a_folder_s_mount_is_asked_every_time_and_said_once() {
        thread_local! {
            static MOUNTED: Cell<bool> = const { Cell::new(false) };
            static ASKED: Cell<usize> = const { Cell::new(0) };
        }
        fn check(folder: &Path) -> Option<String> {
            ASKED.with(|a| a.set(a.get() + 1));
            folder.starts_with("/mnt/archive").then(|| {
                if MOUNTED.with(Cell::get) {
                    "a network mount (nfs4)".to_string()
                } else {
                    "an automount not mounted yet".to_string()
                }
            })
        }
        let mut peeks = Peeks::default();
        let at = |p: &str| Path::new(p).to_path_buf();
        assert_eq!(
            peeks.not_to_peek(&at("/mnt/archive/a/1.CR3")),
            None,
            "no check"
        );
        peeks.set_remote(check);
        assert_eq!(
            peeks.not_to_peek(&at("/mnt/archive/a/1.CR3")),
            Some(("an automount not mounted yet".into(), true))
        );
        MOUNTED.with(|m| m.set(true));
        assert_eq!(
            peeks.not_to_peek(&at("/mnt/archive/a/2.CR3")),
            Some(("a network mount (nfs4)".into(), false)),
            "seen mounted at once, said already"
        );
        assert_eq!(peeks.not_to_peek(&at("/home/p/1.CR3")), None);
        assert_eq!(peeks.not_to_peek(&at("/home/p/2.CR3")), None);
        assert_eq!(ASKED.with(Cell::get), 4, "every time");
        peeks.set_remote(check);
        assert_eq!(
            peeks.not_to_peek(&at("/mnt/archive/a/1.CR3")),
            Some(("a network mount (nfs4)".into(), true)),
            "said again"
        );
    }

    fn both(generation: u64) -> Option<Neighbors> {
        Some(Neighbors::new(
            generation,
            Heading::steady(Side::Next),
            vec![
                neighbor("b.CR3", Side::Next),
                neighbor("z.CR3", Side::Previous),
            ],
        ))
    }

    /// The next frame sent back for the network's run is last in line,
    /// once, behind every other neighbor, and may run only as the last:
    /// it waits the whole quiet though a step opened the open frame, and
    /// for the editor to be at rest; one of a list since replaced is not
    /// sent back.
    #[test]
    fn the_next_frame_s_run_waits_behind_the_other_neighbors() {
        let open = base(40, 30);
        let shelf = Shelf::new(Budget::Bytes(size(40, 30) * 5));
        let at = |idle: Duration, at_rest: bool| Idle {
            untouched: true,
            at_rest,
            ..now(Some(3), Some(&open), false, Some(&shelf), idle)
        };
        let mut queued = both(3);
        let fetch = |queued: &mut Option<Neighbors>, idle, at_rest| match due(
            queued,
            &mut None,
            &at(idle, at_rest),
        ) {
            Due::Fetch(n) => Ok(*n),
            Due::Wait(wait) => Err(wait),
            Due::Nothing => panic!("due"),
        };
        let n = fetch(&mut queued, AFTER_A_STEP, true).expect("after a step");
        let list = queued.as_mut().unwrap();
        assert!(!list.may_run(), "another waits");
        let round = list.round;
        list.run_at_rest(n.clone(), round + 1);
        assert_eq!(list.waiting.len(), 1, "another list's");
        list.run_at_rest(n.clone(), round);
        assert_eq!(list.next_step(), None);
        assert_eq!(
            fetch(&mut queued, AFTER_A_STEP, true),
            Err(QUIET - AFTER_A_STEP),
            "the whole quiet"
        );
        // The other first, at rest or not.
        let other = fetch(&mut queued, QUIET, false).expect("the other");
        assert_eq!(other.path, PathBuf::from("z.CR3"));
        assert_eq!(fetch(&mut queued, QUIET, false), Err(QUIET), "not at rest");
        assert_eq!(fetch(&mut queued, QUIET, true), Ok(n.clone()));
        let list = queued.as_mut().unwrap();
        assert!(list.may_run());
        list.run_at_rest(n, round);
        assert!(list.waiting.is_empty(), "once");
    }

    /// A run cut off goes behind a neighbor that gave way meanwhile, asks
    /// twice the quiet each time, and is let go at the third cut.
    #[test]
    fn a_run_cut_off_stays_last_and_is_let_go_at_the_third() {
        let mut list = both(3).unwrap();
        let (b, z) = (
            list.waiting.pop_front().unwrap(),
            list.waiting.pop_front().unwrap(),
        );
        let round = list.round;
        assert!(list.run_cut(b.clone(), round));
        assert_eq!(list.quiet, QUIET * 2);
        list.gave_way(z.clone(), round);
        assert_eq!(list.waiting, [z, b.clone()]);
        list.waiting.clear();
        assert!(list.run_cut(b.clone(), round + 1), "another list's");
        assert!(list.waiting.is_empty());
        assert!(list.run_cut(b.clone(), round));
        list.waiting.clear();
        assert!(!list.run_cut(b, round), "the third");
        assert!(list.waiting.is_empty() && !list.may_run());
    }

    /// The bytes of a base of `width` by `height`, as the shelf counts
    /// the open frame's.
    fn size(width: usize, height: usize) -> u64 {
        base(width, height).picture_bytes()
    }

    /// Only once the open's develop has landed, no save waits on a
    /// develop, and the window has been quiet: the next, then the one
    /// before, then nothing. An open still to come keeps them; one
    /// since replaced lets them go.
    #[test]
    fn the_neighbors_are_due_only_when_the_worker_is_idle() {
        let open = base(40, 30);
        let shelf = Shelf::new(Budget::Bytes(size(40, 30) * 5));
        let idle = QUIET * 2;

        let mut queued = both(3);
        // No develop landed yet, or one of an older open.
        for landed in [None, Some(2)] {
            assert!(matches!(
                due(
                    &mut queued,
                    &mut None,
                    &now(landed, Some(&open), false, Some(&shelf), idle)
                ),
                Due::Nothing
            ));
            assert!(queued.is_some(), "kept for their open");
        }
        // A save waiting on a develop, or no base in hand.
        assert!(matches!(
            due(
                &mut queued,
                &mut None,
                &now(Some(3), Some(&open), true, Some(&shelf), idle)
            ),
            Due::Nothing
        ));
        assert!(matches!(
            due(
                &mut queued,
                &mut None,
                &now(Some(3), None, false, Some(&shelf), idle)
            ),
            Due::Nothing
        ));
        // Not quiet long enough: look again when it will have been.
        match due(
            &mut queued,
            &mut None,
            &now(Some(3), Some(&open), false, Some(&shelf), QUIET / 3),
        ) {
            Due::Wait(d) => assert!(d > Duration::ZERO && d <= QUIET),
            other => panic!("{other:?}"),
        }
        let mut order = Vec::new();
        while let Due::Fetch(n) = due(
            &mut queued,
            &mut None,
            &now(Some(3), Some(&open), false, Some(&shelf), idle),
        ) {
            order.push((n.path, n.side));
        }
        assert_eq!(
            order,
            vec![
                (PathBuf::from("b.CR3"), Side::Next),
                (PathBuf::from("z.CR3"), Side::Previous)
            ]
        );
        assert!(queued.is_none(), "done with");

        // One that gave way waits twice as long for the next quiet,
        // each time, to eight times as long.
        let mut queued = both(3);
        let Some(Due::Fetch(n)) = Some(due(
            &mut queued,
            &mut None,
            &now(Some(3), Some(&open), false, Some(&shelf), idle),
        )) else {
            panic!("due");
        };
        let round = queued.as_ref().unwrap().round;
        queued.as_mut().unwrap().gave_way(*n, round);
        assert!(matches!(
            due(
                &mut queued,
                &mut None,
                &now(Some(3), Some(&open), false, Some(&shelf), QUIET * 3 / 2)
            ),
            Due::Wait(_)
        ));
        match due(
            &mut queued,
            &mut None,
            &now(Some(3), Some(&open), false, Some(&shelf), QUIET * 2),
        ) {
            Due::Fetch(n) => assert_eq!(n.side, Side::Next, "begun again first"),
            other => panic!("{other:?}"),
        }
        for _ in 0..5 {
            let n = neighbor("b.CR3", Side::Next);
            let round = queued.as_ref().unwrap().round;
            queued.as_mut().unwrap().gave_way(n, round);
        }
        assert_eq!(queued.as_ref().unwrap().quiet, QUIET * 8);

        // One of a list since replaced is not put on the new one.
        let stale = queued.as_ref().unwrap().round;
        let mut queued = both(3);
        let before = queued.as_ref().unwrap().waiting.len();
        queued
            .as_mut()
            .unwrap()
            .gave_way(neighbor("old.CR3", Side::Next), stale);
        assert_eq!(queued.as_ref().unwrap().waiting.len(), before);
        assert_eq!(queued.as_ref().unwrap().quiet, QUIET);

        // No frame open in the editor (culling, the grid): let go.
        let mut queued = both(3);
        let away = Idle {
            frame_open: false,
            ..now(Some(3), Some(&open), false, Some(&shelf), idle)
        };
        assert!(matches!(due(&mut queued, &mut None, &away), Due::Nothing));
        assert!(queued.is_none(), "let go with the editor");

        // A later open's develop landed: these were the last frame's.
        let mut queued = both(3);
        assert!(matches!(
            due(
                &mut queued,
                &mut None,
                &now(Some(4), Some(&open), false, Some(&shelf), idle)
            ),
            Due::Nothing
        ));
        assert!(queued.is_none());
    }

    /// A prefetch that stood down for the reduced develop in hand keeps
    /// its reservation only while it is still due: an open that then
    /// fails (nothing landed), or a quiet still to come, lets it go and
    /// wakes the pool; a fetch about to claim it again keeps it.
    #[test]
    fn a_reservation_is_let_go_unless_a_prefetch_is_due() {
        let edited = crate::edited_pictures::Edited::new(Arc::new(Mutex::new(None)));
        let open = base(40, 30);
        let shelf = Shelf::new(Budget::Bytes(size(40, 30) * 5));
        let woken = Cell::new(0);
        let wake = || woken.set(woken.get() + 1);
        let stand_down = || {
            assert!(!claim(|| edited.set_prefetching(true), || 1));
            assert!(edited.prefetching(), "stood down, reserved");
        };

        // Stood down, then the open fails: nothing landed.
        stand_down();
        let mut queued = both(3);
        let due_now = due(
            &mut queued,
            &mut None,
            &now(None, Some(&open), false, Some(&shelf), QUIET * 2),
        );
        settle_reservation(&due_now, &edited, wake);
        assert!(!edited.prefetching(), "let go after a failed open");
        assert_eq!(woken.get(), 1, "the pool woken");

        // Stood down, then a quiet still to come.
        stand_down();
        let due_now = due(
            &mut queued,
            &mut None,
            &now(Some(3), Some(&open), false, Some(&shelf), QUIET / 2),
        );
        assert!(matches!(due_now, Due::Wait(_)));
        settle_reservation(&due_now, &edited, wake);
        assert!(!edited.prefetching(), "let go while it waits");

        // Stood down, then due again: kept for the claim.
        stand_down();
        let due_now = due(
            &mut queued,
            &mut None,
            &now(Some(3), Some(&open), false, Some(&shelf), QUIET * 2),
        );
        assert!(matches!(due_now, Due::Fetch(_)));
        settle_reservation(&due_now, &edited, wake);
        assert!(edited.prefetching(), "kept for the prefetch");
        assert_eq!(woken.get(), 2);
    }

    /// The frame left is the last other file opened: A, then B, then a
    /// version of B, and A is still the one left, kept by the list.
    #[test]
    fn the_frame_left_is_the_last_other_file_opened() {
        let (mut open, mut left) = (None, None);
        opened(&mut open, &mut left, "A.CR3".into());
        assert_eq!(left, None);
        opened(&mut open, &mut left, "B.CR3".into());
        assert_eq!(left, Some(PathBuf::from("A.CR3")));
        opened(&mut open, &mut left, "B.CR3".into());
        assert_eq!(left, Some(PathBuf::from("A.CR3")), "a version of B");
        assert_eq!(open, Some(PathBuf::from("B.CR3")));
        let mut list = Neighbors::new(
            1,
            Heading::steady(Side::Next),
            vec![neighbor("C.CR3", Side::Next)],
        );
        list.trim(DEEPEST);
        assert_eq!(
            keep(&list, left.as_deref()),
            vec![PathBuf::from("C.CR3"), PathBuf::from("A.CR3")]
        );
        opened(&mut open, &mut left, "C.CR3".into());
        assert_eq!(left, Some(PathBuf::from("B.CR3")));
    }

    /// The depth is the shelf's room beside the open frame: never more
    /// neighbors than it holds, one behind from room for two, the rest
    /// ahead to three.
    #[test]
    fn the_depth_is_what_the_shelf_has_room_for() {
        let d = |ahead, behind| Depth { ahead, behind };
        let steady = Heading::steady(Side::Next);
        assert_eq!(depth(0, steady), d(0, 0));
        assert_eq!(depth(1, steady), d(1, 0));
        assert_eq!(depth(2, steady), d(1, 1));
        assert_eq!(depth(3, steady), d(2, 1));
        assert_eq!(depth(4, steady), d(3, 1));
        assert_eq!(depth(7, steady), DEEPEST);
        assert_eq!(depth(u64::MAX, steady), DEEPEST);
        for room in 0..12 {
            let got = depth(room, steady);
            assert!(u64::from(got.ahead + got.behind) <= room, "{room}");
        }
    }

    /// At 45 MP (a base of 515 MB as the shelf counts it) an 8 GB
    /// machine makes the next frame only, and 16 and 32 GB three ahead
    /// and one behind.
    #[test]
    fn the_depth_per_machine() {
        const G: u64 = 1 << 30;
        let at_45_mp = 515 << 20;
        let steady = Heading::steady(Side::Next);
        let of = |ram: u64| depth(Shelf::new(Budget::of(ram)).room_for(at_45_mp), steady);
        assert_eq!(
            of(8 * G),
            Depth {
                ahead: 1,
                behind: 0
            }
        );
        assert_eq!(of(16 * G), DEEPEST);
        assert_eq!(of(32 * G), DEEPEST);
        assert_eq!(
            depth(Shelf::new(Budget::One).room_for(at_45_mp), steady).ahead,
            1
        );
        assert_eq!(
            depth(Shelf::new(Budget::Bytes(0)).room_for(at_45_mp), steady).ahead,
            0
        );
    }

    /// With room for one base, the next is made only after two steps
    /// ahead in a row: one step, a jump, or a step back makes nothing,
    /// so a compare of two frames keeps both. More room does not wait.
    #[test]
    fn room_for_one_waits_for_a_streak() {
        let at = |streak| Heading {
            ahead: Side::Next,
            streak,
        };
        let none = Depth {
            ahead: 0,
            behind: 0,
        };
        assert_eq!(depth(1, at(0)), none);
        assert_eq!(depth(1, at(1)), none);
        assert_eq!(depth(1, at(2)).ahead, 1);
        assert_eq!(depth(1, at(9)).ahead, 1);
        assert_eq!(depth(2, at(0)), depth(2, at(5)));
        assert_eq!(depth(5, at(0)), DEEPEST);
    }

    /// The four a window sends walking right, made in its order and
    /// trimmed to the depth: with room for one only the next; for two
    /// the next and the one behind; for three the second next as well;
    /// no room, none. What was last said of the depth and the walk is
    /// kept for the next list.
    #[test]
    fn the_neighbors_are_made_to_the_depth_in_the_window_s_order() {
        let open = base(40, 30);
        let idle = QUIET * 2;
        let deep = |generation, walking| {
            let n = |p: &str, side, steps| Neighbor {
                steps,
                ..neighbor(p, side)
            };
            Some(Neighbors::new(
                generation,
                Heading::steady(walking),
                vec![
                    n("n1.CR3", Side::Next, 1),
                    n("p1.CR3", Side::Previous, 1),
                    n("n2.CR3", Side::Next, 2),
                    n("n3.CR3", Side::Next, 3),
                ],
            ))
        };
        let mut said_now = None;
        for (budget, made) in [
            (Budget::Bytes(0), vec![]),
            (Budget::One, vec!["n1"]),
            (Budget::Bytes(size(40, 30) * 2 - 1), vec!["n1"]),
            (Budget::Bytes(size(40, 30) * 2), vec!["n1", "p1"]),
            (Budget::Bytes(size(40, 30) * 3), vec!["n1", "p1", "n2"]),
            (
                Budget::Bytes(size(40, 30) * 9),
                vec!["n1", "p1", "n2", "n3"],
            ),
        ] {
            let shelf = Shelf::new(budget);
            let mut queued = deep(1, Side::Next);
            let mut order = Vec::new();
            while let Due::Fetch(n) = due(
                &mut queued,
                &mut said_now,
                &now(Some(1), Some(&open), false, Some(&shelf), idle),
            ) {
                order.push(
                    n.path
                        .to_string_lossy()
                        .trim_end_matches(".CR3")
                        .to_string(),
                );
            }
            assert_eq!(order, made, "{budget:?}");
            assert!(queued.is_none(), "{budget:?}");
        }
        // Walking left, the side ahead is the previous: the one next is
        // behind, and beyond one behind is let go.
        let shelf = Shelf::new(Budget::Bytes(size(40, 30) * 9));
        let mut queued = deep(1, Side::Previous);
        let mut order = Vec::new();
        while let Due::Fetch(n) = due(
            &mut queued,
            &mut said_now,
            &now(Some(1), Some(&open), false, Some(&shelf), idle),
        ) {
            order.push(n.place());
        }
        assert_eq!(order, vec!["next", "previous"]);
        assert_eq!(said_now, Some((DEEPEST, Side::Previous)));
        assert_eq!(
            depth_line(DEEPEST, Side::Next),
            "prefetch: 3 ahead, 1 behind, walking right"
        );
        assert_eq!(
            depth_line(
                Depth {
                    ahead: 1,
                    behind: 0
                },
                Side::Previous
            ),
            "prefetch: 1 ahead, 0 behind, walking left"
        );
    }

    /// Anything asked for is something a prefetch gives way to, but
    /// the open of the frame it is making and the saves of the frame
    /// being left; the masks of frames not open wait while one is.
    #[test]
    fn a_prefetch_gives_way_to_any_request_but_its_own_frame_s_open() {
        let n = neighbor("b.CR3", Side::Next);
        let open = |path: &str, edit: Edit| Job::Open {
            path: path.into(),
            version: None,
            edit,
            generation: 9,
            seed_blend: false,
            turn: 0,
            stance_known: true,
            learned: Vec::new(),
        };
        let keep = || Job::Keep {
            frame: Frame::file("a.CR3"),
            edit: Edit::default(),
            turn: 0,
            iso: None,
            start: None,
        };
        let mut q = Queue::default();
        assert_eq!(
            ahead(&q, true, !q.keeps.is_empty(), &n, &facts(), None),
            Ahead::Nothing
        );
        q.edges = Some(Job::Edges {
            reach: Default::default(),
            generation: 1,
            again: false,
        });
        assert_eq!(
            ahead(&q, true, !q.keeps.is_empty(), &n, &facts(), None),
            Ahead::Work,
            "the open frame's corners"
        );
        q.edges = None;
        q.masks_for.push_back(Frame::file("c.CR3"));
        assert_eq!(
            ahead(&q, true, !q.keeps.is_empty(), &n, &facts(), None),
            Ahead::Nothing,
            "waits behind the open frame"
        );
        assert_eq!(
            ahead(&q, false, !q.keeps.is_empty(), &n, &facts(), None),
            Ahead::Work
        );
        q.masks_for.clear();

        q.develop = Some(open("b.CR3", Edit::default()));
        assert_eq!(
            ahead(&q, true, !q.keeps.is_empty(), &n, &facts(), None),
            Ahead::ItsOpen
        );
        q.keeps.push_back(keep());
        assert_eq!(
            ahead(&q, true, !q.keeps.is_empty(), &n, &facts(), None),
            Ahead::ItsOpen,
            "the frame left's save"
        );
        q.keeps.clear();
        q.develop = Some(open("c.CR3", Edit::default()));
        assert_eq!(
            ahead(&q, true, !q.keeps.is_empty(), &n, &facts(), None),
            Ahead::Work,
            "another frame's open"
        );
        let warmer = Edit {
            white_balance: greycard_edit::WhiteBalance::Custom {
                temperature: 6500.0,
                tint: 0.0,
            },
            ..Edit::default()
        };
        q.develop = Some(open("b.CR3", warmer));
        assert_eq!(
            ahead(&q, true, !q.keeps.is_empty(), &n, &facts(), None),
            Ahead::Work,
            "under another base"
        );
        q.develop = Some(Job::Develop {
            edit: Edit::default(),
            generation: 9,
            turn: 0,
            of: None,
        });
        assert_eq!(
            ahead(&q, true, !q.keeps.is_empty(), &n, &facts(), None),
            Ahead::Work,
            "a slider's develop"
        );
        q.develop = None;

        q.keeps.push_back(keep());
        assert_eq!(
            ahead(&q, true, !q.keeps.is_empty(), &n, &facts(), None),
            Ahead::Work,
            "a save"
        );
        q.keeps.clear();
        q.exports.push_back(Job::Landscape);
        assert_eq!(
            ahead(&q, true, !q.keeps.is_empty(), &n, &facts(), None),
            Ahead::Work,
            "an export"
        );
        q.exports.clear();
        q.people = true;
        assert_eq!(
            ahead(&q, true, !q.keeps.is_empty(), &n, &facts(), None),
            Ahead::Work
        );
        q.people = false;
        assert_eq!(
            ahead(&q, false, !q.keeps.is_empty(), &n, &facts(), None),
            Ahead::Work,
            "the editor left"
        );
        q.stopping = true;
        assert_eq!(
            ahead(&q, true, !q.keeps.is_empty(), &n, &facts(), None),
            Ahead::Work,
            "leaving"
        );
    }

    /// The landed line names the frame, each stage with where it ran
    /// and its seconds from the decode on, the total, and the shelf.
    #[test]
    fn the_prefetch_s_line_times_its_stages() {
        use crate::walk::{On, StageTime};
        let at = |name, on, seconds| StageTime {
            name,
            on,
            seconds,
            steps: Vec::new(),
        };
        let stages: Stages = vec![
            at("decode", On::Cpu, 0.25),
            at("prepare", On::Cpu, 0.19),
            at("CA", On::Gpu, 0.1),
            at("demosaic", On::Cpu, 1.14),
            at("lens", On::Gpu, 0.7),
            at("guide", On::Cpu, 0.02),
        ];
        assert_eq!(
            prefetched_line(
                "B.CR3",
                "next",
                &stages,
                2.47,
                "2 base(s), 1030 MB of 4096 MB",
                0
            ),
            "prefetched B.CR3, the next frame: decode on the CPU 0.25 s, \
             prepare on the CPU 0.19 s, CA on the GPU 0.10 s, demosaic on the CPU 1.14 s, \
             lens on the GPU 0.70 s, guide on the CPU 0.02 s; \
             1.60 s on the CPU, 0.80 s on the GPU, 0.07 s between stages, total 2.47 s; \
             the shelf: 2 base(s), 1030 MB of 4096 MB"
        );
        assert!(
            prefetched_line("C.CR3", "previous", &stages, 2.47, "x", 1).ends_with(", 1 let go")
        );
    }

    /// The window at work on the open frame is given way to as a
    /// request is, and said apart; the open of the frame being made
    /// stays what it was.
    #[test]
    fn the_window_at_work_is_given_way_to() {
        assert_eq!(with_window(Ahead::Nothing, false), Ahead::Nothing);
        assert_eq!(with_window(Ahead::Nothing, true), Ahead::Window);
        assert_eq!(with_window(Ahead::Work, true), Ahead::Work);
        assert_eq!(with_window(Ahead::ItsOpen, true), Ahead::ItsOpen);
    }

    /// Past the dear stages, only the move into the working space and
    /// its company, keeps, taps, and a lens correction on the device are
    /// cheap; a lens correction on the CPU is not, nor anything dear.
    #[test]
    fn only_the_cheap_tail_is_cheap() {
        use greycard_core::raw::Orientation;
        let into = Stage::IntoWorking {
            profile: None,
            profile_look: false,
            look_baseline: 0.0,
            gain_table: None,
            orientation: Orientation::Normal,
        };
        let steps = crate::stages::Steps {
            steps: vec![
                Step::Op(Stage::Bin(2)),
                Step::Op(into),
                Step::Op(Stage::Lens(Vec::new())),
                Step::Keep(crate::stages::Keep::Base),
            ],
            ..Default::default()
        };
        let on_device = [Place::Gpu, Place::Cpu, Place::Gpu, Place::Cpu];
        assert!(!only_cheap_left(&steps, &on_device, 0), "the bin is dear");
        assert!(only_cheap_left(&steps, &on_device, 1));
        assert!(only_cheap_left(&steps, &on_device, 3));
        let on_cpu = [Place::Gpu, Place::Cpu, Place::Cpu, Place::Cpu];
        assert!(!only_cheap_left(&steps, &on_cpu, 1), "the lens on the CPU");
        assert!(only_cheap_left(&steps, &on_cpu, 3));
    }
}
