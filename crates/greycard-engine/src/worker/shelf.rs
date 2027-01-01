//! The bases of the frames left behind, kept for a return to them.
//!
//! A base is the develop before its detail and sharpen: the decode's
//! mosaic prepared, demosaiced, and finished, and the lens applied. It
//! is most of an open's develop (two seconds and more at 45 MP), and
//! the same every time a frame is opened under the same edit at the
//! same turn. So when another frame is opened the base in hand is
//! shelved rather than dropped, and an open of a frame whose base is
//! on the shelf takes it back: its develop is then the detail, the
//! sharpen, and the picture's upload.
//!
//! A base on the shelf is keyed by its file ([`FileKey`]: its path,
//! what the file system says of it when it was opened, and what its
//! decode said of the frame, so a file written since is another file)
//! and by what it was made under: the steps of the frame's list to it,
//! which say the edit's base and the frame's quarter turns. The frame
//! keeps the retouch's patched picture when it has one, so the fills
//! are not made again ([`crate::walk::Kept::shelve`]). The learned
//! denoiser's pair the base was blended from, two pictures the size of
//! the base, goes with it while the shelf has room (not where the
//! frame was left with its denoiser off), and is the first
//! thing let go when it has not, the oldest frame's first, before any
//! base: a move of the strength after a return without it makes the
//! pair again, from the denoiser's answer in its disk cache while that
//! is there, and by a run of the network when it is not. It
//! lets go of everything on the GPU (the picture before the sharpen,
//! the patched picture's upload, and the dehaze's reduced copy), which
//! the device would have to hold for frames not on screen, and of the
//! masks' detail bands, which are made again beside the develop and
//! would cost the shelf as much as the base.
//!
//! A raw's decode is kept beside its base ([`Decoded`]) and counted
//! with it: an open of the same file, as the file system still says it
//! is, takes it rather than decoding the file again ([`Shelf::decoded`]).
//! The key's word from the decode is then the kept decode's own, so
//! the file's stat and a hash of its first and last 64 KB ([`Ends`])
//! say the bytes are the same: where the stat is the length and the
//! modification time alone (not Unix), the hash is what sees a tag
//! written in place by a tool that keeps both. A rewrite between the
//! two blocks that keeps both is not seen there.
//!
//! What is held is held under a budget of bytes ([`Budget::user`]),
//! the least recently left going first. The base of the open frame is
//! not on the shelf and is never counted against it: a base is taken
//! off before the shelf is brought back under its budget. The budget is
//! worked out again at each open ([`Shelf::size_for`]): what the open
//! frame holds and what making a base costs come off the machine's
//! memory first ([`crate::memory`]), so a large frame leaves the shelf less.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use greycard_core::raw::Orientation;

use super::let_go::LetGo;
use super::*;
pub(super) use crate::memory::{COST, Gpu, Held, Machine, Uses};
use crate::stages::Facts;
use crate::walk::DroppedPair;

/// The most the shelf holds, however much memory the machine has: at
/// 45 MP seven bases, fewer with a retouch.
const MOST: u64 = 4 << 30;

/// The memory left out of the shelf's share for the editor itself, its
/// models, the open frame, and the system.
const RESERVE: u64 = 4 << 30;

/// How much the shelf may hold.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Budget {
    /// So many bytes of pictures.
    Bytes(u64),
    /// The machine's memory is not known: one base, whatever its size,
    /// which is about what holding the open one and the one before it
    /// cost when each open made a new base while the last was still in
    /// hand.
    One,
}

impl Budget {
    /// The most the budget is on this machine ([`Budget::from_setting`]),
    /// with `GREYCARD_SHELF_MB` read from the environment here, the one
    /// place it is read: once a session, when the worker's first open
    /// makes the shelf. With it, the machine's memory to size the
    /// shelf on at each open ([`Shelf::size_for`]): none when a setting
    /// gave the budget or the memory is not known.
    pub(super) fn user() -> (Self, Option<u64>) {
        let setting = std::env::var("GREYCARD_SHELF_MB").ok();
        let ram = greycard_ai::ram::physical();
        let set = setting
            .as_deref()
            .is_some_and(|v| v.trim().parse::<u64>().is_ok());
        (
            Self::from_setting(setting.as_deref(), ram),
            ram.filter(|_| !set),
        )
    }

    /// The budget for a machine of `ram` bytes, unless `setting` (the
    /// value of `GREYCARD_SHELF_MB`, for measuring) is a whole number
    /// of megabytes, 0 turning the shelf off. A setting that is not a
    /// number is ignored. With no setting and the memory unknown, one
    /// base.
    pub(super) fn from_setting(setting: Option<&str>, ram: Option<u64>) -> Self {
        if let Some(mb) = setting.and_then(|v| v.trim().parse::<u64>().ok()) {
            return Self::Bytes(mb.saturating_mul(1 << 20));
        }
        ram.map_or(Self::One, Self::of)
    }

    /// The budget for a machine of `ram` bytes: a quarter of the
    /// memory past the first 4 GB, at most 4 GB. An 8 GB machine keeps
    /// a 45 MP base (540 MB), a 16 GB one five, and 32 GB and more
    /// seven.
    pub(super) fn of(ram: u64) -> Self {
        Self::Bytes((ram.saturating_sub(RESERVE) / 4).min(MOST))
    }

    fn holds(self, count: usize, bytes: u64) -> bool {
        match self {
            Self::Bytes(most) => bytes <= most,
            Self::One => count <= 1,
        }
    }
}

/// What a base made for the shelf needs that is not there, for the
/// log: the bytes it needs and the room left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Short {
    pub need: u64,
    pub room: u64,
}

/// What the file system says of a file: its length and modification
/// time and, on Unix, its change time and inode, which a rewrite in
/// place that keeps the first two (a tool that restores the time it
/// found) still moves.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Stat {
    pub len: u64,
    /// Nanoseconds since the epoch.
    pub modified: u64,
    /// The change time, seconds and nanoseconds; `None` where there is
    /// none to read.
    pub changed: Option<(i64, i64)>,
    pub inode: Option<u64>,
}

impl Stat {
    fn of(path: &Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos() as u64);
        #[cfg(unix)]
        let (changed, inode) = {
            use std::os::unix::fs::MetadataExt;
            (Some((meta.ctime(), meta.ctime_nsec())), Some(meta.ino()))
        };
        #[cfg(not(unix))]
        let (changed, inode) = (None, None);
        Some(Self {
            len: meta.len(),
            modified,
            changed,
            inode,
        })
    }
}

/// What a raw's decode said of its frame: the body, the sensor's size,
/// and the orientation its tag gives. An edit of the file's tags in
/// place that keeps its length and its times still changes these.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct FrameId {
    pub make: String,
    pub model: String,
    pub width: usize,
    pub height: usize,
    pub orientation: Orientation,
}

/// A file as a base on the shelf knows it: where it is, what the file
/// system said of it before it was read ([`Stat`]), and what its
/// decode said of the frame ([`FrameId`]).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct FileKey {
    pub path: PathBuf,
    pub stat: Stat,
    pub frame: Option<FrameId>,
}

impl FileKey {
    /// The file at `path` as it is on the disk now, before its decode;
    /// `None` when it cannot be read, and then nothing of it is shelved
    /// or taken.
    pub(super) fn of(path: &Path) -> Option<Self> {
        Some(Self {
            path: path.to_path_buf(),
            stat: Stat::of(path)?,
            frame: None,
        })
    }

    /// Whether the file is still as it was before its decode: a rewrite
    /// in place since (another app's save past the hashed head) moves
    /// its stat, and what was decoded is of bytes that are gone.
    pub(super) fn unchanged(&self) -> bool {
        Stat::of(&self.path).as_ref() == Some(&self.stat)
    }

    /// This key with what the decode of the file, `input`, said of its
    /// frame. A picture that is not a raw says nothing here, and its
    /// base is not shelved ([`Shelf::put`]).
    pub(super) fn decoded(self, input: &Input) -> Self {
        let frame = match input {
            Input::Raw(f) => Some(FrameId {
                make: f.make.clone(),
                model: f.model.clone(),
                width: f.width,
                height: f.height,
                orientation: f.orientation,
            }),
            Input::Picture { .. } => None,
        };
        Self { frame, ..self }
    }
}

/// How much of a file's head, and of its tail, [`Ends`] hashes: the
/// head the content hash reads.
const END: usize = greycard_library::hash::HEAD;

/// A hash of a file's first and last 64 KB and its length, where a
/// raw's tags are: in its head for most, and at its end for a DNG
/// whose first directory is written after its pixels, as the ones
/// greycard writes are. A tag written in place moves it whatever the
/// file system says of the file after.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Ends(blake3::Hash);

impl Ends {
    /// The hash of the file at `path` as it is on the disk now; `None`
    /// when it cannot be read, and then no decode of it is kept or
    /// taken.
    pub(super) fn of(path: &Path) -> Option<Self> {
        use std::io::{Read, Seek, SeekFrom};
        let mut file = std::fs::File::open(path).ok()?;
        let len = file.metadata().ok()?.len();
        let mut hasher = blake3::Hasher::new();
        hasher.update(&len.to_le_bytes());
        let mut block = vec![0u8; END];
        let head = usize::try_from(len).map_or(END, |l| l.min(END));
        file.read_exact(&mut block[..head]).ok()?;
        hasher.update(&block[..head]);
        // The last block, less what the first held of it. A `usize` is
        // at most 64 bits on every target greycard builds for, so the
        // widenings lose nothing.
        let from = len.saturating_sub(END as u64).max(head as u64);
        let tail = usize::try_from(len - from).ok()?;
        if tail > 0 {
            file.seek(SeekFrom::Start(from)).ok()?;
            file.read_exact(&mut block[..tail]).ok()?;
            hasher.update(&block[..tail]);
        }
        Some(Self(hasher.finalize()))
    }
}

/// What a raw's decode gave, kept beside its base: an open of the same
/// file, as the file system and the file's ends still say it is, takes
/// it rather than decoding the file again ([`Shelf::decoded`]).
#[derive(Clone)]
pub(super) struct Decoded {
    pub input: Input,
    pub metadata: Arc<greycard_core::decode::RawMetadata>,
    /// The file's ends as they were read just before its decode.
    pub ends: Ends,
}

impl Decoded {
    fn bytes(&self) -> u64 {
        kept_bytes(&self.input)
    }
}

/// The bytes the shelf counts for `input` kept beside a base: a raw's
/// samples. A picture's decode is not kept.
pub(super) fn kept_bytes(input: &Input) -> u64 {
    match input {
        // A `usize` length is at most 64 bits on every target greycard
        // builds for, so the widening loses nothing.
        Input::Raw(f) => match &f.samples {
            greycard_core::raw::Samples::U16(v) => v.len() as u64 * 2,
            greycard_core::raw::Samples::F32(v) => v.len() as u64 * 4,
        },
        Input::Picture { .. } => 0,
    }
}

/// What a frame left behind kept.
pub(super) struct Shelved {
    file: FileKey,
    held: FrameKept,
    /// The decode the base was made from, when it was kept with it.
    decoded: Option<Decoded>,
    /// Everything counted, the pair among it.
    bytes: u64,
    /// The bytes the learned pair holds past the rest: none once let
    /// go, or when there is no pair.
    pair: u64,
}

impl Shelved {
    fn new(file: FileKey, held: FrameKept, decoded: Option<Decoded>) -> Self {
        let bytes = held.bytes() + decoded.as_ref().map_or(0, Decoded::bytes);
        let pair = held.kept.pair_bytes();
        Self {
            file,
            held,
            decoded,
            bytes,
            pair,
        }
    }

    /// The bytes without the pair: what the frame holds once its pair
    /// is let go.
    fn bare(&self) -> u64 {
        self.bytes - self.pair
    }

    /// Let go of the learned pair, freed here; the bytes that went.
    fn drop_pair(&mut self) -> u64 {
        let freed = self.pair;
        drop(self.take_pair());
        freed
    }

    /// The learned pair taken off the frame, to be freed where the
    /// caller lets it go; none when there is no pair.
    fn take_pair(&mut self) -> Option<DroppedPair> {
        if self.pair == 0 {
            return None;
        }
        self.bytes -= self.pair;
        self.pair = 0;
        Some(self.held.kept.drop_pair())
    }
}

/// What the shelf lets go of on a step, freed off the worker
/// ([`LetGo`]).
// Each holds what it names only to be dropped off the worker.
#[allow(dead_code)]
pub(super) enum Gone {
    /// A frame left behind, its decode with it.
    Frame(Box<Shelved>),
    /// A frame's learned pair.
    Pair(DroppedPair),
    /// A decode kept with no base.
    Decode(Box<Decoded>),
    /// What a frame left behind kept, not put on the shelf.
    Held(Box<FrameKept>),
}

/// What a file holds now, as the window has it after its edit changed
/// without an open of it: every edit its sidecar holds, its versions'
/// among them, and its quarter turns.
#[derive(Clone, Debug)]
pub struct FileNow {
    pub edits: Vec<Edit>,
    pub turn: u8,
}

impl FileNow {
    /// Whether a base made under `edit` at `turn` of the frame `facts`
    /// describes is still one an open of the file would take: the same
    /// turn, and one of its edits with the same steps to the base. A
    /// base made under no learned tier does not depend on the learned
    /// strength, which a frame never developed seeds at its open and
    /// not in its sidecar, so a strength alone keeps it there; a base
    /// made under a tier is kept only at the strength the sidecar says,
    /// so one shelved from a seeded frame never saved goes on the next
    /// save of the file (a base made again, never a wrong one).
    pub(super) fn serves(
        &self,
        edit: &Edit,
        turn: u8,
        facts: &Facts,
        lenses: Option<&greycard_lens::Database>,
    ) -> bool {
        let facts = Facts {
            turn: turn % 4,
            ..facts.clone()
        };
        self.turn % 4 == turn % 4
            && self.edits.iter().any(|now| {
                let mut as_made = now.clone();
                if now.noise.tier().is_none() && edit.noise.tier().is_none() {
                    as_made.noise.learned_strength = edit.noise.learned_strength;
                    as_made.noise.learned_chroma_strength = edit.noise.learned_chroma_strength;
                }
                crate::stages::same_base(edit, &as_made, &facts, lenses)
            })
    }
}

/// A neighbor's decode kept with no base beside it: its edit asks for
/// the learned denoiser, whose answer was not to be had ahead of its
/// open ([`Shelf::keep_decode`]).
struct Alone {
    path: PathBuf,
    stat: Stat,
    decoded: Decoded,
}

/// The most decodes kept with no base: the neighbors of one open.
const ALONE_KEPT: usize =
    (super::prefetch::DEEPEST.ahead + super::prefetch::DEEPEST.behind) as usize;

/// The bases left behind, the most recently left first.
pub(super) struct Shelf {
    /// The budget now, within `cap`.
    budget: Budget,
    /// The most the budget is, whatever the open frame: the machine's
    /// ([`Budget::of`]), or the one a setting or a test gave.
    cap: Budget,
    /// The machine the budget is worked out on at each open; none when
    /// its memory is not known or a setting gave the budget, which is
    /// then the cap.
    machine: Option<Machine>,
    /// What the open frame holds at the last sizing, as the machine's
    /// memory counts it.
    open: u64,
    /// The cap and the budget a merge's hold took the place of
    /// ([`Shelf::hold_to_what_is_left`]), none with no such hold.
    held_from: Option<(Budget, Budget)>,
    /// What a model holds beside the open frame between its runs, on
    /// unified memory: the remove's sessions after a fill
    /// ([`Shelf::set_beside`]). A prefetch makes no base into it.
    beside: u64,
    held: VecDeque<Shelved>,
    /// Decodes with no base beside them, the newest first. Counted with
    /// the rest, and let go after the pairs and before any base.
    alone: VecDeque<Alone>,
    /// Where what a step lets go of is freed: off the worker, on a
    /// thread of its own, for the shelf the worker makes.
    let_go: LetGo<Gone>,
}

impl Shelf {
    pub(super) fn new(budget: Budget) -> Self {
        Self {
            budget,
            cap: budget,
            machine: None,
            open: 0,
            held_from: None,
            beside: 0,
            held: VecDeque::new(),
            alone: VecDeque::new(),
            let_go: LetGo::here(),
        }
    }

    /// A shelf under `cap`, sized on `machine` at each open.
    pub(super) fn on(cap: Budget, machine: Machine) -> Self {
        Self {
            machine: Some(machine),
            ..Self::new(cap)
        }
    }

    /// The shelf for this machine's budget ([`Budget::user`]), said in
    /// the log as it is made: sized on the machine's memory at each
    /// open, unless `GREYCARD_SHELF_MB` set the budget.
    pub(super) fn user() -> Self {
        let (cap, ram) = Budget::user();
        let mut shelf = match ram {
            Some(ram) => Self::on(cap, Machine::of(ram)),
            None => Self::new(cap),
        };
        shelf.let_go = LetGo::spawn();
        tracing::info!("the shelf of frames left: {}", shelf.said());
        shelf
    }

    /// The budget worked out again for an open frame of `pixels` whose
    /// develop runs where `gpu` says, under an edit that `uses` so much:
    /// the machine's allowance less what the frame holds and the room
    /// kept for what comes and goes beside it ([`COST`]), within the
    /// cap. The shelf is brought under it, the least recently left going
    /// first; how many went. A shelf with no machine keeps its cap.
    pub(super) fn size_for(&mut self, pixels: u64, gpu: Gpu, uses: Uses) -> usize {
        let Some(machine) = self.machine else {
            return 0;
        };
        let (held, making) = COST.charged(pixels, gpu, uses);
        self.open = held;
        let room = machine
            .allowance
            .saturating_sub(held.saturating_add(making));
        let budget = match self.cap {
            Budget::Bytes(most) => Budget::Bytes(most.min(room)),
            Budget::One => Budget::One,
        };
        if budget == self.budget {
            return 0;
        }
        self.budget = budget;
        // Freed here: the budget shrank because the open frame needs
        // the machine's room now.
        let (gone, out) = self.fit_out();
        drop(out);
        tracing::info!(
            "the shelf of frames left: {} beside a {:.1} MP frame {}{}",
            self.said(),
            pixels as f64 / 1e6,
            gpu.said(),
            if gone > 0 {
                format!(", {gone} let go")
            } else {
                String::new()
            }
        );
        gone
    }

    /// Whether a learned pair of `pair` bytes may stay with the open
    /// frame of `pixels` while its denoiser is off: only in what the
    /// machine has over everything it may be asked for, the frame and
    /// the room beside it ([`COST`]), a neighbor's base made under the
    /// learned denoiser, what a model holds, and the shelf's whole
    /// budget. So the pair is the first thing let go when memory is
    /// short, and never costs a neighbor its base. As on the shelf, none
    /// stays where the machine's memory is not known, and a budget given
    /// by a setting asks nothing of the machine.
    pub(super) fn has_room_for_rested(&self, pair: u64, pixels: u64, gpu: Gpu, uses: Uses) -> bool {
        let Some(machine) = self.machine else {
            return self.cap != Budget::One;
        };
        let Budget::Bytes(budget) = self.budget else {
            return false;
        };
        let (held, making) = COST.charged(pixels, gpu, uses);
        let learned = pixels.saturating_mul(super::prefetch::LEARNED_MAKING);
        [held, making, learned, self.beside, budget, pair]
            .into_iter()
            .fold(0u64, u64::saturating_add)
            <= machine.allowance
    }

    /// What this shelf lets go of given to `let_go`, a test's.
    #[cfg(test)]
    pub(super) fn let_go_by_test(&mut self, let_go: LetGo<Gone>) {
        self.let_go = let_go;
    }

    /// Let go of the learned pair `held`, the open frame, keeps while its
    /// denoiser is off, freed where the shelf frees what a step lets go
    /// of ([`LetGo`]), a little after this. Whether there was one. Not
    /// for a caller that reads the memory free next, which drops it in
    /// place.
    pub(super) fn let_go_rested(&self, held: &mut FrameKept) -> bool {
        let Some(pair) = held.kept.drop_rested_pair() else {
            return false;
        };
        self.let_go.give(Gone::Pair(pair));
        true
    }

    /// Room on the machine for a base of `bytes` of the file `file`,
    /// made at a cost of `making`, beside the open frame (as the last
    /// sizing counted it) and the shelf. Where there is not, the bases
    /// a put and a fit would let go anyway are let go now, before the
    /// making, the least recently left first, unless the next to go is
    /// a base of a file in `keep` other than `file`'s. How many went,
    /// or the bytes needed and the room there was. A shelf with no
    /// machine always has room.
    pub(super) fn room_to_make(
        &mut self,
        file: &FileKey,
        (bytes, making): (u64, u64),
        keep: &[PathBuf],
    ) -> Result<usize, Short> {
        let Some(machine) = self.machine else {
            return Ok(0);
        };
        let need = bytes.saturating_add(making);
        let open = self.open.saturating_add(self.beside);
        let room = |on: u64| machine.allowance.saturating_sub(open.saturating_add(on));
        let mut on = self.bytes();
        let short = Short {
            need,
            room: room(on),
        };
        // The pairs first, the oldest frame's first, then the decodes
        // with no base, then the bases.
        let mut pairs = 0;
        for s in self.held.iter().rev() {
            if need <= room(on) {
                break;
            }
            on -= s.pair;
            pairs += 1;
        }
        let mut alone = 0;
        for a in self.alone.iter().rev() {
            if need <= room(on) {
                break;
            }
            on -= a.decoded.bytes();
            alone += 1;
        }
        let mut going = 0;
        for s in self.held.iter().rev() {
            if need <= room(on) {
                break;
            }
            if s.file.path != file.path && keep.contains(&s.file.path) {
                return Err(short);
            }
            on -= s.bare();
            going += 1;
        }
        if need > room(on) {
            return Err(short);
        }
        for s in self.held.iter_mut().rev().take(pairs) {
            s.drop_pair();
        }
        self.alone.truncate(self.alone.len() - alone);
        self.held.truncate(self.held.len() - going);
        Ok(going)
    }

    /// The learned pairs and then the least recently left bases let go
    /// until `bytes` have gone or none is left to go, the oldest frame's
    /// pair first, never a pair or a base of the file at `keep` (the
    /// open frame's): how many bases went and the bytes of all that
    /// went. The budget stays, so a prefetch at rest may make them
    /// again.
    pub(super) fn let_go_oldest(
        &mut self,
        bytes: u64,
        keep: Option<&std::path::Path>,
    ) -> (usize, u64) {
        let (mut went, mut freed) = (0, 0);
        for s in self.held.iter_mut().rev() {
            if freed >= bytes {
                break;
            }
            if keep.is_none_or(|k| s.file.path != k) {
                freed += s.drop_pair();
            }
        }
        while freed < bytes
            && let Some(a) = self.alone.pop_back()
        {
            freed += a.decoded.bytes();
        }
        while freed < bytes {
            let Some(at) = self
                .held
                .iter()
                .rposition(|s| keep.is_none_or(|k| s.file.path != k))
            else {
                break;
            };
            let gone = self.held.remove(at).expect("found above");
            freed += gone.bytes;
            went += 1;
        }
        (went, freed)
    }

    /// Hold no more than is on the shelf now, whatever is opened, until
    /// [`Shelf::hold_no_more`]: a merge was let have the rest. One base at
    /// most stays that.
    pub(super) fn hold_to_what_is_left(&mut self) {
        if self.cap == Budget::One {
            return;
        }
        self.held_from.get_or_insert((self.cap, self.budget));
        self.cap = Budget::Bytes(self.bytes());
        self.budget = self.cap;
    }

    /// The merge is over: the budget is what it was, and worked out
    /// again at the next sizing.
    pub(super) fn hold_no_more(&mut self) {
        if let Some((cap, budget)) = self.held_from.take() {
            self.cap = cap;
            self.budget = budget;
        }
    }

    /// The bases on the shelf.
    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.held.len()
    }

    /// The learned pairs on the shelf.
    pub(super) fn pairs(&self) -> usize {
        self.held.iter().filter(|s| s.pair > 0).count()
    }

    /// The bytes of pictures the shelf holds.
    pub(super) fn bytes(&self) -> u64 {
        self.held.iter().map(|s| s.bytes).sum::<u64>() + self.alone_bytes()
    }

    /// The bytes of the decodes kept with no base.
    fn alone_bytes(&self) -> u64 {
        self.alone.iter().map(|a| a.decoded.bytes()).sum()
    }

    /// The bytes of the bases [`Shelf::let_go_oldest`] may let go: all
    /// but those of the file at `keep`.
    pub(super) fn bytes_but(&self, keep: Option<&std::path::Path>) -> u64 {
        self.held
            .iter()
            .filter(|s| keep.is_none_or(|k| s.file.path != k))
            .map(|s| s.bytes)
            .sum::<u64>()
            + self.alone_bytes()
    }

    /// What a model holds beside the open frame between its runs, which
    /// a prefetch's room counts ([`Shelf::room_to_make`]): the remove's
    /// sessions on unified memory, none once let go and off it.
    pub(super) fn set_beside(&mut self, bytes: u64) {
        self.beside = bytes;
    }

    /// Whether `base` is worth a place: a raw's (a picture's base is
    /// its decode, which an open makes again whatever is kept). One
    /// the engine's own path made standing in for a learned denoiser
    /// is, while the model is still not to be had (`stands_in`), and is
    /// taken back only while that lasts ([`Shelf::take`]). One that
    /// stood in with the model there (the card short, a run failed) is
    /// not: the walk back runs the model, so it would never be taken,
    /// and would hold the shelf's budget against the bases that are.
    fn takes(held: &FrameKept, stands_in: bool) -> bool {
        held.meta.source != greycard_render::finish::Source::Display
            && (held.meta.stood_in.is_none() || stands_in)
            && held.kept.picture(crate::stages::Keep::Base).is_some()
    }

    /// Put what the frame `file` kept on the shelf ([`crate::walk::Kept::shelve`]);
    /// the shelf is not brought under its budget until [`Shelf::fit`].
    /// The caller lets the ops' working textures go. A frame over the
    /// whole budget on its own is not put at all, so it cannot push out
    /// the bases that fit. A base already there for the same file and
    /// the same steps at the same turn is the older of two and goes, as
    /// does one of the same path made from what the file was before.
    /// `stands_in` says whether the learned denoiser the frame's edit
    /// asks for is still not to be had ([`Shelf::takes`]). Whether the
    /// base was put.
    #[cfg(test)]
    pub(super) fn put(&mut self, file: FileKey, held: FrameKept, stands_in: bool) -> bool {
        self.put_decoded(file, held, stands_in, None)
    }

    /// [`Shelf::put`], with the decode the base was made from kept
    /// beside it and counted against the budget. A decode is kept only
    /// for a raw whose key holds what its decode said. The learned pair
    /// goes on with the base when the frame with it fits the budget on
    /// its own; [`Shelf::fit`] lets it go before any base. Where the
    /// machine's memory is not known ([`Budget::One`]) no pair is kept.
    pub(super) fn put_decoded(
        &mut self,
        file: FileKey,
        mut held: FrameKept,
        stands_in: bool,
        decoded: Option<Decoded>,
    ) -> bool {
        if !Self::takes(&held, stands_in) {
            // What it holds on the device goes here, as a frame put does
            // at its shelve: before the next develop asks the card for
            // room, not when the let-go thread gets to it.
            held.kept.forget_device();
            self.let_go.give(Gone::Held(Box::new(held)));
            return false;
        }
        // Freed off the worker, before the shelve would free it here.
        self.let_go_rested(&mut held);
        held.kept.shelve();
        held.planes = None;
        held.printed = None;
        held.edges = None;
        held.for_edges = None;
        held.from_shelf = false;
        let decoded = decoded.filter(|d| matches!(d.input, Input::Raw(_)) && file.frame.is_some());
        let mut put = Shelved::new(file, held, decoded);
        if (self.budget == Budget::One || !self.budget.holds(1, put.bytes))
            && let Some(pair) = put.take_pair()
        {
            self.let_go.give(Gone::Pair(pair));
        }
        if !self.budget.holds(1, put.bytes) {
            self.let_go.give(Gone::Frame(Box::new(put)));
            return false;
        }
        self.alone.retain(|a| a.path != put.file.path);
        let (replaced, kept) = std::mem::take(&mut self.held)
            .into_iter()
            .partition(|s| Self::replaced(s, &put.file, &put.held));
        self.held = kept;
        self.give_frames(replaced);
        self.held.push_front(put);
        true
    }

    /// Keep `decoded`, the decode of the file `file`, with no base: a
    /// neighbor whose learned denoise is not to be had ahead of its open,
    /// which then need not decode it. In place of the file's last such,
    /// the oldest let go past [`ALONE_KEPT`]; not kept where the bases
    /// would have to go for it, nor under the one-base budget of a
    /// machine whose memory is not known. Whether it was.
    pub(super) fn keep_decode(&mut self, file: &FileKey, decoded: Decoded) -> bool {
        self.alone.retain(|a| a.path != file.path);
        if !matches!(decoded.input, Input::Raw(_)) {
            return false;
        }
        let Budget::Bytes(most) = self.budget else {
            return false;
        };
        self.alone.truncate(ALONE_KEPT - 1);
        let bases: u64 = self.held.iter().map(Shelved::bare).sum();
        while bases + self.alone_bytes() + decoded.bytes() > most {
            if self.alone.pop_back().is_none() {
                return false;
            }
        }
        self.alone.push_front(Alone {
            path: file.path.clone(),
            stat: file.stat.clone(),
            decoded,
        });
        self.fit();
        true
    }

    /// The decode kept beside a base of the file at `path`, or alone
    /// ([`Shelf::keep_decode`]), made when
    /// the file system said of it what it says now (`stat`) and its
    /// ends hashed as they hash now (`ends`): the same bytes, so an
    /// open takes it rather than decoding them again.
    pub(super) fn decoded(&self, path: &Path, stat: &Stat, ends: &Ends) -> Option<Decoded> {
        self.held
            .iter()
            .filter(|s| s.file.path == path && s.file.stat == *stat)
            .filter_map(|s| s.decoded.as_ref())
            .chain(
                self.alone
                    .iter()
                    .filter(|a| a.path == path && a.stat == *stat)
                    .map(|a| &a.decoded),
            )
            .find(|d| d.ends == *ends)
            .cloned()
    }

    /// What the frame `file` kept, taken off the shelf, when a walk of
    /// `edit` at `turn` starts from its base: with `has_gpu` false (no
    /// device), only a base whose CA and lens were not the GPU's; with
    /// `stands_in` (the learned denoiser the edit asks for is not to be
    /// had now), only one the engine's own path made in its place, and
    /// without, never one ([`FrameKept::serves`]). A base of the same
    /// path from before the file changed is dropped on the way.
    pub(super) fn take(
        &mut self,
        file: &FileKey,
        edit: &Edit,
        turn: u8,
        (has_gpu, stands_in): (bool, bool),
        lenses: Option<&greycard_lens::Database>,
    ) -> Option<FrameKept> {
        // Opened: its decode is the worker's now.
        self.alone.retain(|a| a.path != file.path);
        let (stale, kept) = std::mem::take(&mut self.held)
            .into_iter()
            .partition(|s| s.file.path == file.path && s.file != *file);
        self.held = kept;
        self.give_frames(stale);
        let at = self.held.iter().position(|s| {
            s.file == *file && s.held.serves(edit, turn, lenses, has_gpu, stands_in)
        })?;
        let Shelved { mut held, .. } = self.held.remove(at)?;
        held.from_shelf = true;
        Some(held)
    }

    /// Whether a base of the file at `path`, as the file system now
    /// says it is (`stat`), that a walk of `edit` at `turn` starts
    /// from, is on the shelf for an open to take: [`Shelf::take`]'s test
    /// without the decode's word on the frame, which a prefetch asks
    /// before it decodes. With `seeded`, the edit's learned blend is
    /// still to be seeded from the frame's ISO, so the strength of the
    /// base found is taken for the edit's: the edits are otherwise the
    /// same, and a base made without a learned tier does not depend on
    /// it. A base standing in for the learned denoiser is not counted:
    /// a prefetch makes a learned frame's base from the denoiser's own
    /// answer or not at all.
    pub(super) fn holds(
        &self,
        (path, stat): (&Path, &Stat),
        edit: &Edit,
        seeded: bool,
        turn: u8,
        has_gpu: bool,
        lenses: Option<&greycard_lens::Database>,
    ) -> bool {
        self.held.iter().any(|s| {
            let edit_as_made = seeded.then(|| {
                let mut e = edit.clone();
                e.noise.learned_strength = s.held.edit.noise.learned_strength;
                e
            });
            s.file.path == path
                && s.file.stat == *stat
                && s.held.serves(
                    edit_as_made.as_ref().unwrap_or(edit),
                    turn,
                    lenses,
                    has_gpu,
                    false,
                )
        })
    }

    /// The bases of the file at `path` that no open will take any more,
    /// let go: its edit changed under them without an open of it (a
    /// sync, a paste, a sidecar written by another hand), and what it
    /// holds `now` serves none of them ([`FileNow::serves`]). With
    /// nothing at hand, every base of the file goes. How many went.
    pub(super) fn drop_changed(
        &mut self,
        path: &Path,
        now: Option<&FileNow>,
        lenses: Option<&greycard_lens::Database>,
    ) -> usize {
        let before = self.held.len();
        self.held.retain(|s| {
            s.file.path != path
                || now.is_some_and(|n| n.serves(&s.held.edit, s.held.turn, &s.held.facts, lenses))
        });
        before - self.held.len()
    }

    /// How many bases of `bytes` each the budget holds: at least one
    /// when the machine's memory is not known ([`Budget::One`]).
    pub(super) fn room_for(&self, bytes: u64) -> u64 {
        match self.budget {
            Budget::Bytes(most) => most.checked_div(bytes).unwrap_or(0),
            Budget::One => 1,
        }
    }

    /// Whether the put of `held` for `file` replaces the shelved `s`:
    /// one of the same path made from what the file was before, or the
    /// same file's base at the same turn for the same steps, or, where
    /// one of the two stood in for the learned denoiser and the other
    /// did not, under the same noise section and the same steps but for
    /// the learned denoiser, the lens's as walked among them: the
    /// learned denoiser came or went between them, and the newer is the
    /// one an open would take now.
    fn replaced(s: &Shelved, file: &FileKey, held: &FrameKept) -> bool {
        let stood_in = |h: &FrameKept| h.meta.stood_in.is_some();
        s.file.path == file.path
            && (s.file != *file
                || (s.held.turn == held.turn
                    && (s.held.kept.same_base(&held.kept)
                        || (stood_in(&s.held) != stood_in(held)
                            && s.held.edit.noise == held.edit.noise
                            && s.held.kept.same_base_but_learned(&held.kept)))))
    }

    /// The file of a base in `keep` that putting the base `held` for
    /// `file` and bringing the shelf under its budget would let go, the
    /// least recently left first, as [`Shelf::put`] and [`Shelf::fit`]
    /// would.
    pub(super) fn pushes_out_of(
        &self,
        file: &FileKey,
        held: &FrameKept,
        decoded: Option<&Decoded>,
        keep: &[PathBuf],
    ) -> Option<PathBuf> {
        self.pushes_out_where(
            |s| Self::replaced(s, file, held),
            &file.path,
            held.bytes() + decoded.map_or(0, Decoded::bytes),
            keep,
        )
    }

    /// [`Shelf::pushes_out_of`] before the base is made, for one of
    /// `bytes` of the file at `file` as the file system says it is now:
    /// the bases of the file as it was before go with the put; those of
    /// the file as it is, at another turn or under another base, are
    /// counted as staying, which they may.
    pub(super) fn pushes_out_before(
        &self,
        file: &FileKey,
        bytes: u64,
        keep: &[PathBuf],
    ) -> Option<PathBuf> {
        self.pushes_out_where(
            |s| s.file.path == file.path && s.file.stat != file.stat,
            &file.path,
            bytes,
            keep,
        )
    }

    /// The file of a base in `keep`, other than one of `own`, that a put
    /// of `bytes` replacing the bases `replaced` says, then a fit, would
    /// let go; a base over the whole budget is not put, and pushes
    /// nothing out. A fit lets every pair go before a base, so a base
    /// goes only when the bases alone are over the budget.
    fn pushes_out_where(
        &self,
        replaced: impl Fn(&Shelved) -> bool,
        own: &Path,
        bytes: u64,
        keep: &[PathBuf],
    ) -> Option<PathBuf> {
        if !self.budget.holds(1, bytes) {
            return None;
        }
        let mut staying: Vec<&Shelved> = self.held.iter().filter(|s| !replaced(s)).collect();
        let mut total = bytes + staying.iter().map(|s| s.bare()).sum::<u64>();
        while !self.budget.holds(staying.len() + 1, total) {
            let out = staying.pop()?;
            if out.file.path != own && keep.contains(&out.file.path) {
                return Some(out.file.path.clone());
            }
            total -= out.bare();
        }
        None
    }

    /// The bases of the files in `named` brought to the front, as if
    /// just left, their order among themselves kept: what a list of
    /// neighbors names is not the first to go when another is made.
    pub(super) fn bring_forward(&mut self, named: &[PathBuf]) {
        let (mut wanted, rest): (VecDeque<Shelved>, VecDeque<Shelved>) =
            std::mem::take(&mut self.held)
                .into_iter()
                .partition(|s| named.contains(&s.file.path));
        wanted.extend(rest);
        self.held = wanted;
    }

    /// Let the learned pairs go, the least recently left frame's first,
    /// and then the least recently left frames, until the shelf is
    /// within its budget; how many frames went. A frame goes only when
    /// the bases alone are over the budget, so the shelf holds as many
    /// frames as it would with no pair on it.
    /// What goes is freed off the worker ([`LetGo`]).
    pub(super) fn fit(&mut self) -> usize {
        let (gone, out) = self.fit_out();
        for g in out {
            self.let_go.give(g);
        }
        gone
    }

    /// [`Shelf::fit`], handing back what went rather than letting it go.
    fn fit_out(&mut self) -> (usize, Vec<Gone>) {
        let mut out = Vec::new();
        for at in (0..self.held.len()).rev() {
            if self.budget.holds(self.held.len(), self.bytes()) {
                break;
            }
            out.extend(self.held[at].take_pair().map(Gone::Pair));
        }
        while !self.budget.holds(self.held.len(), self.bytes())
            && let Some(a) = self.alone.pop_back()
        {
            out.push(Gone::Decode(Box::new(a.decoded)));
        }
        let mut gone = 0;
        while !self.budget.holds(self.held.len(), self.bytes())
            && let Some(s) = self.held.pop_back()
        {
            out.push(Gone::Frame(Box::new(s)));
            gone += 1;
        }
        (gone, out)
    }

    /// The frames in `gone` freed off the worker ([`LetGo`]).
    fn give_frames(&self, gone: VecDeque<Shelved>) {
        for s in gone {
            self.let_go.give(Gone::Frame(Box::new(s)));
        }
    }

    /// Everything on the shelf let go: what it was made under has
    /// changed (the lens database).
    pub(super) fn clear(&mut self) {
        self.held.clear();
        self.alone.clear();
    }

    /// The budget's line for the log.
    pub(super) fn said(&self) -> String {
        let mb = |b: u64| b.div_ceil(1 << 20);
        let pairs = match self.pairs() {
            0 => String::new(),
            n => format!(", {n} learned pair(s)"),
        };
        let pairs = match self.alone.len() {
            0 => pairs,
            n => format!("{pairs}, {n} decode(s) alone"),
        };
        match self.budget {
            Budget::Bytes(most) => format!(
                "{} base(s){pairs}, {} MB of {} MB",
                self.held.len(),
                mb(self.bytes()),
                mb(most)
            ),
            Budget::One => format!(
                "{} base(s){pairs}, {} MB, one at most",
                self.held.len(),
                mb(self.bytes())
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::engine::{forget_bases, swap_base};
    use super::*;
    use crate::stages::{Keep, Masks, Stage};
    use crate::walk::{Meta, Models, NoLearned, Patched, Rasters};

    /// A raw of `width` by `height`.
    fn raw(width: usize, height: usize) -> Arc<RawFrame> {
        Arc::new(super::super::tests::aberrated_frame(width, height))
    }

    /// What the window's walk of a raw of `width` by `height` keeps under
    /// `edit` at `turn`.
    fn base(edit: &Edit, turn: u8, width: usize, height: usize) -> FrameKept {
        cpu_points(FrameKept::walked(&raw(width, height), edit, turn))
    }

    /// `held` without the developed picture a walk on the CPU keeps,
    /// which no frame left behind takes to the shelf: the sizes the
    /// tests count are the shelf's.
    fn cpu_points(mut held: FrameKept) -> FrameKept {
        held.kept.take_working(Keep::Developed);
        held
    }

    fn file(name: &str) -> FileKey {
        FileKey {
            path: PathBuf::from(name),
            stat: Stat {
                len: 1000,
                modified: 7,
                changed: Some((7, 0)),
                inode: Some(42),
            },
            frame: Some(FrameId {
                make: "Canon".into(),
                model: "Canon EOS R5".into(),
                width: 8352,
                height: 5586,
                orientation: Orientation::Normal,
            }),
        }
    }

    fn warmer() -> Edit {
        Edit {
            white_balance: greycard_edit::WhiteBalance::Custom {
                temperature: 6500.0,
                tint: 0.0,
            },
            ..Edit::default()
        }
    }

    /// The corners past the edge and the picture they are made of are
    /// counted while the frame is open, and stay behind as it is shelved.
    #[test]
    fn a_frame_leaves_its_corners_as_it_is_shelved() {
        let mut held = base(&Edit::default(), 0, 32, 24);
        let bare = held.bytes();
        let picture = greycard_core::image::WorkingImage::new(32, 24);
        held.for_edges = Some(Arc::new(greycard_render::halves::Halves::from_image(
            &picture, None,
        )));
        assert_eq!(held.bytes(), bare + 32 * 24 * 8);
        held.edges = Some((Default::default(), Err(crate::ai::NoFill::Later)));
        let mut shelf = Shelf::new(Budget::Bytes(1 << 30));
        shelf.put(file("a.CR3"), held, false);
        let kept = shelf
            .take(&file("a.CR3"), &Edit::default(), 0, (false, false), None)
            .expect("shelved");
        assert!(kept.edges.is_none() && kept.for_edges.is_none());
    }

    /// The learned denoiser as the plain demosaic, for a pair to be had
    /// without a model.
    struct Network;

    impl Models for Network {
        fn can_denoise(&mut self, _: &'static greycard_ai::Model) -> Result<(), NoLearned> {
            Ok(())
        }

        fn denoise(
            &mut self,
            _: &'static greycard_ai::Model,
            _: &RawFrame,
            prepared: &Prepared,
        ) -> Result<Vec<f32>, NoLearned> {
            greycard_core::develop::demosaic_prepared(prepared, &DevelopSettings::default())
                .map(|(rgb, _, _)| rgb)
                .map_err(|e| NoLearned::Failed(e.to_string()))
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
            _: Masks,
            _: &Arc<WorkingImage>,
            _: Option<Patched<'_>>,
            _: &Meta,
        ) -> Rasters {
            Rasters::new()
        }
    }

    /// An edit with the learned denoiser at `strength`.
    fn learned(strength: f32) -> Edit {
        let mut edit = Edit::default();
        edit.noise.enabled = true;
        edit.noise.learned = greycard_edit::Learned::Fast;
        edit.noise.learned_strength = strength;
        edit
    }

    /// A raw's develop under the learned denoiser at `strength`, its
    /// pair kept.
    fn paired(strength: f32) -> FrameKept {
        cpu_points(FrameKept::walked_with(
            &crate::walk::Input::Raw(raw(32, 24)),
            &learned(strength),
            0,
            &mut Network,
        ))
    }

    /// A base shelved is taken back for its file under an edit with
    /// the same base at the same turn, the very picture it was, said
    /// to be from the shelf; the masks' bands are not on the shelf with
    /// it, and it is off the shelf once taken.
    #[test]
    fn a_base_shelved_is_taken_back_for_the_same_edit_and_turn() {
        let edit = Edit::default();
        let mut shelf = Shelf::new(Budget::Bytes(1 << 30));
        let b = base(&edit, 1, 40, 30);
        let image = b.image.clone();
        let bytes = b.bytes();
        shelf.put(file("a.CR3"), b, false);
        assert_eq!(shelf.len(), 1);
        assert_eq!(shelf.bytes(), bytes);

        // A move after the base (the sharpen and the light) is the same base.
        let mut later = edit.clone();
        later.sharpen.enabled = !later.sharpen.enabled;
        later.light.exposure += 1.0;
        let b = shelf
            .take(&file("a.CR3"), &later, 1, (true, false), None)
            .expect("taken back");
        assert!(Arc::ptr_eq(b.kept.picture(Keep::Base).unwrap(), &image));
        assert!(b.from_shelf);
        assert!(!b.kept.holds(Keep::Pair));
        assert!(b.planes.is_none());
        assert_eq!(shelf.len(), 0);
        assert!(
            shelf
                .take(&file("a.CR3"), &edit, 1, (true, false), None)
                .is_none()
        );
    }

    /// Not taken back under an edit whose base differs, at another
    /// turn, for another file, for the same path written since, or,
    /// with no GPU, for a base whose CA was the GPU's; the one written
    /// since is let go on the way.
    #[test]
    fn a_base_is_not_taken_back_when_anything_it_was_made_from_differs() {
        let edit = Edit::default();
        let mut shelf = Shelf::new(Budget::Bytes(1 << 30));
        shelf.put(file("a.CR3"), base(&edit, 0, 32, 24), false);
        assert!(
            shelf
                .take(&file("a.CR3"), &warmer(), 0, (true, false), None)
                .is_none()
        );
        assert!(
            shelf
                .take(&file("a.CR3"), &edit, 1, (true, false), None)
                .is_none()
        );
        assert!(
            shelf
                .take(&file("b.CR3"), &edit, 0, (true, false), None)
                .is_none()
        );
        assert_eq!(shelf.len(), 1, "still there for its own edit and turn");

        let mut gpu_ca = base(&edit, 0, 32, 24);
        gpu_ca.kept.as_if_on_device(|s| matches!(s, Stage::Ca(_)));
        shelf.put(file("c.CR3"), gpu_ca, false);
        assert!(
            shelf
                .take(&file("c.CR3"), &edit, 0, (false, false), None)
                .is_none()
        );
        assert!(
            shelf
                .take(&file("c.CR3"), &edit, 0, (true, false), None)
                .is_some()
        );

        let mut written = file("a.CR3");
        written.stat.modified += 1;
        assert!(
            shelf
                .take(&written, &edit, 0, (true, false), None)
                .is_none()
        );
        assert_eq!(shelf.len(), 0, "the base of the file as it was is gone");
    }

    /// A rewrite in place that keeps the file's length and its
    /// modification time is still another file: its orientation tag
    /// edited, or its change time or inode moved. None of them is
    /// taken back for it, and the base of the file as it was goes.
    #[test]
    fn a_file_rewritten_under_the_same_size_and_time_is_not_taken_back() {
        let edit = Edit::default();
        let rewrites: [fn(&mut FileKey); 3] = [
            |k| k.frame.as_mut().unwrap().orientation = Orientation::Rotate90,
            |k| k.stat.changed = Some((8, 0)),
            |k| k.stat.inode = Some(43),
        ];
        for rewrite in rewrites {
            let mut shelf = Shelf::new(Budget::Bytes(1 << 30));
            shelf.put(file("a.CR3"), base(&edit, 0, 32, 24), false);
            let mut rewritten = file("a.CR3");
            rewrite(&mut rewritten);
            assert_eq!(
                (rewritten.stat.len, rewritten.stat.modified),
                (file("a.CR3").stat.len, file("a.CR3").stat.modified)
            );
            assert!(
                shelf
                    .take(&rewritten, &edit, 0, (true, false), None)
                    .is_none()
            );
            assert_eq!(shelf.len(), 0);
        }
    }

    /// The key of a file on disk: read before the decode with nothing
    /// of the frame, then given the decoded frame's body, size, and
    /// orientation.
    /// The hash of a file's ends moves with a byte of its first 64 KB
    /// or of its last, whatever the file's length, and not with one
    /// between the two.
    #[test]
    fn the_ends_hash_moves_with_the_head_and_the_tail_alone() {
        let dir = crate::testing::scratch_dir("shelf-ends");
        let path = dir.join("ends.bin");
        let moved = |len: usize, at: usize| {
            let mut bytes: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
            std::fs::write(&path, &bytes).expect("the file written");
            let before = Ends::of(&path).expect("its ends");
            bytes[at] ^= 0xff;
            std::fs::write(&path, &bytes).expect("the file written again");
            Ends::of(&path).expect("its ends") != before
        };
        // Shorter than a block, and shorter than two.
        assert!(moved(1000, 0) && moved(1000, 999));
        assert!(moved(END + 1000, END - 1) && moved(END + 1000, END));
        // Longer than two: the blocks' edges, and the bytes between.
        let len = 3 * END;
        assert!(moved(len, 0) && moved(len, END - 1));
        assert!(moved(len, len - END) && moved(len, len - 1));
        assert!(!moved(len, END) && !moved(len, len - END - 1));
        assert!(Ends::of(&dir.join("none.bin")).is_none());
        crate::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_key_takes_the_decoded_frame() {
        let dir = std::env::temp_dir().join(format!("greycard-shelf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.raw");
        std::fs::write(&path, b"not a raw").unwrap();
        let key = FileKey::of(&path).expect("the file is there");
        crate::testing::remove_dir_retry(&dir);
        assert_eq!(key.stat.len, 9);
        assert!(key.frame.is_none());
        #[cfg(unix)]
        assert!(key.stat.changed.is_some() && key.stat.inode.is_some());
        let mut frame = super::super::tests::aberrated_frame(16, 12);
        frame.orientation = Orientation::Rotate270;
        let key = key.decoded(&Input::Raw(Arc::new(frame)));
        let id = key.frame.expect("a raw's frame");
        assert_eq!((id.width, id.height), (16, 12));
        assert_eq!(id.orientation, Orientation::Rotate270);
        assert_eq!((id.make.as_str(), id.model.as_str()), ("Test", "Cam"));
        assert!(FileKey::of(&dir.join("gone")).is_none());
    }

    /// Two versions of one file keep a base each; the same file, steps,
    /// and turn shelved again replaces the older.
    #[test]
    fn a_file_keeps_a_base_per_edit_and_the_newer_of_two_the_same() {
        let mut shelf = Shelf::new(Budget::Bytes(1 << 30));
        shelf.put(file("a.CR3"), base(&Edit::default(), 0, 32, 24), false);
        shelf.put(file("a.CR3"), base(&warmer(), 0, 32, 24), false);
        assert_eq!(shelf.len(), 2);
        let newer = base(&Edit::default(), 0, 32, 24);
        let image = newer.image.clone();
        shelf.put(file("a.CR3"), newer, false);
        assert_eq!(shelf.len(), 2);
        let b = shelf
            .take(&file("a.CR3"), &Edit::default(), 0, (true, false), None)
            .unwrap();
        assert!(Arc::ptr_eq(&b.image, &image));
    }

    /// Over its budget the shelf lets the least recently left go
    /// first. With the machine's memory unknown it keeps one.
    #[test]
    fn the_shelf_lets_the_least_recently_left_go_over_its_budget() {
        let edit = Edit::default();
        let one = base(&edit, 0, 32, 24).bytes();
        let mut shelf = Shelf::new(Budget::Bytes(2 * one));
        for name in ["a", "b", "c"] {
            shelf.put(file(name), base(&edit, 0, 32, 24), false);
        }
        assert_eq!(shelf.fit(), 1);
        assert_eq!(shelf.len(), 2);
        assert!(
            shelf
                .take(&file("a"), &edit, 0, (true, false), None)
                .is_none()
        );
        assert!(
            shelf
                .take(&file("b"), &edit, 0, (true, false), None)
                .is_some()
        );
        assert!(
            shelf
                .take(&file("c"), &edit, 0, (true, false), None)
                .is_some()
        );

        let mut one = Shelf::new(Budget::One);
        one.put(file("a"), base(&edit, 0, 64, 48), false);
        assert_eq!(one.fit(), 0);
        one.put(file("b"), base(&edit, 0, 32, 24), false);
        assert_eq!(one.fit(), 1);
        assert!(
            one.take(&file("b"), &edit, 0, (true, false), None)
                .is_some()
        );
    }

    /// For a removal short of room the oldest bases go, as many as cover
    /// the shortfall and no more, never one of the open frame's file;
    /// nothing is asked, nothing goes.
    #[test]
    fn the_oldest_bases_go_for_a_shortfall() {
        let edit = Edit::default();
        let one = base(&edit, 0, 32, 24).bytes();
        let full = || {
            let mut shelf = Shelf::new(Budget::Bytes(8 * one));
            for name in ["a", "b", "c", "d"] {
                shelf.put(file(name), base(&edit, 0, 32, 24), false);
            }
            assert_eq!(shelf.fit(), 0);
            shelf
        };
        let mut shelf = full();
        assert_eq!(shelf.let_go_oldest(0, None), (0, 0));
        assert_eq!(shelf.let_go_oldest(one + 1, None), (2, 2 * one));
        assert_eq!(shelf.len(), 2);
        assert!(
            shelf
                .take(&file("a"), &edit, 0, (true, false), None)
                .is_none()
        );
        assert!(
            shelf
                .take(&file("c"), &edit, 0, (true, false), None)
                .is_some()
        );
        // The open frame's own base stays, however short.
        let mut shelf = full();
        let open = file("a").path;
        assert_eq!(shelf.let_go_oldest(64 * one, Some(&open)), (3, 3 * one));
        assert_eq!(shelf.len(), 1);
        assert!(
            shelf
                .take(&file("a"), &edit, 0, (true, false), None)
                .is_some()
        );
    }

    /// What a put would push out is said before it is made: a base
    /// four times the open frame's size on a shelf for three of them
    /// pushes out the two before it, and names the first of them it is
    /// asked to keep; a base over the whole budget pushes nothing out.
    #[test]
    fn the_shelf_says_what_a_put_would_push_out() {
        let edit = Edit::default();
        let one = base(&edit, 0, 32, 24).bytes();
        let big = base(&edit, 0, 64, 48).bytes();
        assert!(big >= 3 * one, "{big} against {one}");
        let mut shelf = Shelf::new(Budget::Bytes(big + one));
        shelf.put(file("left"), base(&edit, 0, 32, 24), false);
        shelf.put(file("named"), base(&edit, 0, 32, 24), false);
        let keep = |names: &[&str]| names.iter().map(PathBuf::from).collect::<Vec<_>>();
        // A small one fits beside both.
        assert_eq!(
            shelf.pushes_out_before(&file("n"), one, &keep(&["left"])),
            None
        );
        // A big one pushes out "left", the least recently put.
        assert_eq!(
            shelf.pushes_out_before(&file("n"), big, &keep(&["left", "named"])),
            Some(PathBuf::from("left"))
        );
        assert_eq!(
            shelf.pushes_out_before(&file("n"), big, &keep(&["named"])),
            None,
            "only left goes, which is not kept"
        );
        // A file's own base going is no loss to it.
        assert_eq!(
            shelf.pushes_out_before(&file("left"), big, &keep(&["left", "named"])),
            None
        );
        assert_eq!(
            shelf.pushes_out_before(&file("n"), 2 * big, &keep(&["left"])),
            None,
            "not put at all"
        );
        // One base at most: anything put pushes out what is there.
        let mut alone = Shelf::new(Budget::One);
        alone.put(file("left"), base(&edit, 0, 32, 24), false);
        assert_eq!(
            alone.pushes_out_before(&file("n"), one, &keep(&["left"])),
            Some(PathBuf::from("left"))
        );
    }

    /// A decode kept with no base is found for its file as one beside a
    /// base is, counted, kept once a file and [`ALONE_KEPT`] in all, and
    /// let go after the pairs and before any base: a put, a fit, a
    /// prefetch's making, and a removal's let-go. It pushes no base out,
    /// and goes with an open of its file or a base of it.
    #[test]
    fn a_decode_alone_goes_before_any_base() {
        let ends = Ends(blake3::hash(b"ends"));
        let decode = |w: usize, h: usize| Decoded {
            input: Input::Raw(raw(w, h)),
            metadata: Arc::default(),
            ends: ends.clone(),
        };
        let bytes = decode(32, 24).bytes();
        assert!(bytes > 0);
        let sample = paired(0.5);
        let (bare, pair) = (
            sample.bytes() - sample.kept.pair_bytes(),
            sample.kept.pair_bytes(),
        );
        let has = |s: &Shelf, name: &str| {
            s.decoded(Path::new(name), &file(name).stat, &ends)
                .is_some()
        };

        let mut shelf = Shelf::new(Budget::Bytes(1 << 30));
        for i in 0..=ALONE_KEPT {
            assert!(shelf.keep_decode(&file(&format!("{i}")), decode(32, 24)));
        }
        assert!(shelf.keep_decode(&file("1"), decode(32, 24)));
        assert_eq!(shelf.bytes(), ALONE_KEPT as u64 * bytes, "each once");
        assert!(!has(&shelf, "0") && has(&shelf, "1") && has(&shelf, "2"));
        let edit = Edit::default();
        shelf.put(file("1"), base(&edit, 0, 32, 24), false);
        assert!(!has(&shelf, "1"), "a base of it, put with no decode");
        assert!(
            shelf
                .take(&file("2"), &edit, 0, (true, false), None)
                .is_none()
        );
        assert!(!has(&shelf, "2"), "its open");

        // The pair goes for it, and it goes for a second base.
        let mut shelf = Shelf::new(Budget::Bytes(bare + pair));
        shelf.put(file("a"), paired(0.5), false);
        assert!(shelf.keep_decode(&file("n"), decode(32, 24)));
        assert_eq!((shelf.pairs(), shelf.bytes()), (0, bare + bytes));
        let mut tight = Shelf::new(Budget::Bytes(bare + bytes - 1));
        tight.put(file("a"), paired(0.5), false);
        assert!(!tight.keep_decode(&file("n"), decode(32, 24)));
        assert_eq!(
            (tight.len(), has(&tight, "n")),
            (1, false),
            "the base stays"
        );
        assert!(!Shelf::new(Budget::One).keep_decode(&file("n"), decode(32, 24)));

        let mut shelf = Shelf::new(Budget::Bytes(2 * bare));
        shelf.put(file("a"), paired(0.5), false);
        shelf.keep_decode(&file("n"), decode(32, 24));
        shelf.put(file("b"), paired(0.5), false);
        assert_eq!(shelf.fit(), 0, "no base for it");
        assert_eq!((shelf.len(), has(&shelf, "n")), (2, false));

        shelf.budget = Budget::Bytes(1 << 30);
        shelf.keep_decode(&file("n"), decode(32, 24));
        assert_eq!(shelf.let_go_oldest(1, None), (0, bytes));

        let mut shelf = Shelf::on(
            Budget::Bytes(1 << 30),
            Machine {
                allowance: bare + bytes,
            },
        );
        shelf.put(file("a"), base(&edit, 0, 32, 24), false);
        shelf.keep_decode(&file("n"), decode(32, 24));
        let room = shelf.machine.unwrap().allowance - shelf.bytes();
        assert_eq!(shelf.room_to_make(&file("b"), (room + 1, 0), &[]), Ok(0));
        assert_eq!((shelf.len(), has(&shelf, "n")), (1, false));
    }

    /// The file's own base at another turn stays on a put, as `put`
    /// keeps it, and is counted: the base it leaves no room for goes.
    /// At the same turn under the same base it is replaced, and room is
    /// left.
    #[test]
    fn a_put_counts_the_file_s_own_base_that_stays() {
        let edit = Edit::default();
        let one = base(&edit, 0, 32, 24).bytes();
        let big = base(&edit, 0, 64, 48).bytes();
        let mut shelf = Shelf::new(Budget::Bytes(big + one));
        shelf.put(file("named"), base(&edit, 0, 32, 24), false);
        shelf.put(file("own"), base(&edit, 0, 32, 24), false);
        let keep = vec![PathBuf::from("named")];
        let mut turned = base(&edit, 1, 64, 48);
        turned.kept.shelve();
        assert_eq!(
            shelf.pushes_out_of(&file("own"), &turned, None, &keep),
            Some(PathBuf::from("named"))
        );
        let mut same = base(&edit, 0, 64, 48);
        same.kept.shelve();
        assert_eq!(shelf.pushes_out_of(&file("own"), &same, None, &keep), None);
        assert_eq!(
            shelf.pushes_out_before(&file("own"), big, &keep),
            Some(PathBuf::from("named"))
        );
    }

    /// The bases a list names brought to the front go last: the others
    /// are let go before them, the order among them kept.
    #[test]
    fn the_bases_a_list_names_are_brought_forward() {
        let edit = Edit::default();
        let one = base(&edit, 0, 32, 24).bytes();
        let mut shelf = Shelf::new(Budget::Bytes(3 * one));
        for name in ["a", "b", "c"] {
            shelf.put(file(name), base(&edit, 0, 32, 24), false);
        }
        // The front is c, b, a: a goes first.
        shelf.bring_forward(&[PathBuf::from("a"), PathBuf::from("b")]);
        let order: Vec<_> = shelf.held.iter().map(|s| s.file.path.clone()).collect();
        assert_eq!(order, ["b", "a", "c"].map(PathBuf::from));
        shelf.put(file("d"), base(&edit, 0, 32, 24), false);
        assert_eq!(shelf.fit(), 1);
        assert!(
            shelf
                .take(&file("c"), &edit, 0, (true, false), None)
                .is_none()
        );
        assert!(
            shelf
                .take(&file("a"), &edit, 0, (true, false), None)
                .is_some()
        );
    }

    /// A base over the whole budget on its own is not kept, and does
    /// not push out an older base that fits on its way off.
    #[test]
    fn a_base_over_the_whole_budget_leaves_the_others_where_they_are() {
        let edit = Edit::default();
        let small = base(&edit, 0, 32, 24);
        let mut shelf = Shelf::new(Budget::Bytes(2 * small.bytes()));
        assert!(shelf.put(file("small"), small, false));
        assert!(
            !shelf.put(file("big"), base(&edit, 0, 96, 72), false),
            "said not put"
        );
        assert_eq!(shelf.fit(), 0);
        assert_eq!(shelf.len(), 1);
        assert!(
            shelf
                .take(&file("big"), &edit, 0, (true, false), None)
                .is_none()
        );
        assert!(
            shelf
                .take(&file("small"), &edit, 0, (true, false), None)
                .is_some()
        );

        // A shelf turned off keeps nothing.
        let mut off = Shelf::new(Budget::Bytes(0));
        assert!(!off.put(file("a"), base(&edit, 0, 32, 24), false));
        assert_eq!(off.len(), 0);
    }

    /// `holds` answers as `take` would before the decode has said what
    /// the frame is: the path and the stat, the steps to the base, the
    /// turn, and a GPU-CA base only with a GPU. A learned strength is
    /// part of the base only under a tier; with the seed still to come,
    /// the strength of the base found stands for the edit's.
    #[test]
    fn the_shelf_says_what_it_holds_before_a_decode() {
        let edit = Edit::default();
        let mut shelf = Shelf::new(Budget::Bytes(1 << 30));
        let a = file("a");
        let mut strength = edit.clone();
        strength.noise.learned_strength = 0.4;
        assert!(shelf.put(a.clone(), base(&strength, 1, 32, 24), false));
        let holds = |shelf: &Shelf, edit: &Edit, seed: bool, turn: u8, has_gpu: bool| {
            shelf.holds((&a.path, &a.stat), edit, seed, turn, has_gpu, None)
        };
        assert!(holds(&shelf, &strength, false, 1, true));
        assert!(
            holds(&shelf, &strength, false, 1, false),
            "a CPU-CA base either way"
        );
        assert!(holds(&shelf, &edit, false, 1, true), "no tier reads it");
        assert!(!holds(&shelf, &strength, false, 0, true), "another turn");
        assert!(!holds(&shelf, &warmer(), true, 1, true), "another base");
        let other = Stat {
            modified: 8,
            ..a.stat.clone()
        };
        assert!(!shelf.holds((&a.path, &other), &strength, false, 1, true, None));
        assert!(!shelf.holds((Path::new("b"), &a.stat), &strength, false, 1, true, None));

        let mut gpu = base(&edit, 0, 32, 24);
        gpu.kept.as_if_on_device(|s| matches!(s, Stage::Ca(_)));
        assert!(shelf.put(file("g"), gpu, false));
        let g = file("g");
        assert!(shelf.holds((&g.path, &g.stat), &edit, false, 0, true, None));
        assert!(!shelf.holds((&g.path, &g.stat), &edit, false, 0, false, None));

        // Under a tier the strength is the base's blend.
        let mut shelf = Shelf::new(Budget::Bytes(1 << 30));
        assert!(shelf.put(a.clone(), paired(0.4), false));
        assert!(holds(&shelf, &learned(0.4), false, 0, true));
        assert!(!holds(&shelf, &learned(0.35), false, 0, true), "as made");
        assert!(
            holds(&shelf, &learned(0.35), true, 0, true),
            "still to seed"
        );
    }

    /// How many bases of a size the budget holds: none for a shelf
    /// turned off, one when the memory is not known.
    #[test]
    fn the_shelf_says_how_many_bases_of_a_size_it_has_room_for() {
        let one = 1200;
        assert_eq!(Shelf::new(Budget::Bytes(5 * one)).room_for(one), 5);
        assert_eq!(Shelf::new(Budget::Bytes(5 * one - 1)).room_for(one), 4);
        assert_eq!(Shelf::new(Budget::Bytes(0)).room_for(one), 0);
        assert_eq!(Shelf::new(Budget::Bytes(one)).room_for(0), 0);
        assert_eq!(Shelf::new(Budget::One).room_for(one), 1);
    }

    /// The base taken back on an open is the open frame's and never the
    /// shelf's to let go: a return to A with B in hand, on a shelf
    /// that holds one base of A's size, takes A and keeps it in hand,
    /// and B, over the budget alone, is not shelved. A frame opened
    /// again finds the base it was just in hand as.
    #[test]
    fn the_open_frame_s_base_is_never_let_go_by_the_shelf() {
        let edit = Edit::default();
        let a = base(&edit, 0, 32, 24);
        let mut shelf = Shelf::new(Budget::Bytes(a.bytes()));
        let a_image = a.image.clone();
        shelf.put(file("a"), a, false);
        let mut held = Some(base(&edit, 0, 64, 48));
        let opened = Input::Raw(raw(32, 24));
        swap_base(
            &mut held,
            &mut shelf,
            (Some(file("b")), Some((&file("a"), &opened))),
            (&edit, 0, &|_, _| false),
            None,
            None,
        );
        let b = held.as_ref().expect("A in hand");
        assert!(Arc::ptr_eq(&b.image, &a_image) && b.from_shelf);
        assert_eq!(shelf.len(), 0, "B alone was over the budget");

        // A opened again, as another version of it would be.
        swap_base(
            &mut held,
            &mut shelf,
            (Some(file("a")), Some((&file("a"), &opened))),
            (&edit, 0, &|_, _| false),
            None,
            None,
        );
        assert!(Arc::ptr_eq(&held.as_ref().unwrap().image, &a_image));

        // A file that cannot be read for its stat is neither shelved
        // nor taken.
        swap_base(
            &mut held,
            &mut shelf,
            (None, None),
            (&edit, 0, &|_, _| false),
            None,
            None,
        );
        assert!(held.is_none());
        assert_eq!(shelf.len(), 0);
    }

    /// A new lens database takes the base in hand and every base on
    /// the shelf with it; before any open there is no shelf to empty.
    #[test]
    fn a_new_lens_database_empties_the_shelf() {
        let edit = Edit::default();
        let mut shelf = Shelf::new(Budget::Bytes(1 << 30));
        shelf.put(file("a"), base(&edit, 0, 32, 24), false);
        shelf.put(file("b"), base(&edit, 0, 32, 24), false);
        let mut shelf = Some(shelf);
        let mut held = Some(base(&edit, 0, 32, 24));
        forget_bases(&mut held, &mut shelf, None);
        assert!(held.is_none());
        let shelf = shelf.as_mut().expect("still made");
        assert_eq!(shelf.len(), 0);
        assert!(
            shelf
                .take(&file("a"), &edit, 0, (true, false), None)
                .is_none()
        );

        let mut none = None;
        forget_bases(&mut held, &mut none, None);
        assert!(none.is_none(), "not made by the change");
    }

    /// A file whose edit changed without an open: its bases that none
    /// of its edits now would take go, and only its; one whose base is
    /// still one of them stays, whatever changed after the base or in a
    /// learned strength no tier uses; a base kept for a version stays
    /// beside it; a turn changed drops it; with nothing at hand, all of
    /// the file's go.
    #[test]
    fn a_base_whose_edit_changed_under_it_is_dropped() {
        let edit = Edit::default();
        let mut shelf = Shelf::new(Budget::Bytes(1 << 30));
        shelf.put(file("a"), base(&edit, 0, 32, 24), false);
        shelf.put(file("a"), base(&warmer(), 0, 32, 24), false);
        shelf.put(file("b"), base(&edit, 0, 32, 24), false);
        assert_eq!(shelf.len(), 3);

        let mut after = edit.clone();
        after.light.exposure += 1.0;
        after.noise.learned_strength += 0.25;
        let now = |edits: Vec<Edit>, turn: u8| FileNow { edits, turn };
        assert_eq!(
            shelf.drop_changed(
                Path::new("a"),
                Some(&now(vec![after.clone(), warmer()], 4)),
                None
            ),
            0,
            "the main line's base and the version's both still taken"
        );
        assert_eq!(
            shelf.drop_changed(Path::new("a"), Some(&now(vec![after.clone()], 0)), None),
            1
        );
        assert!(
            shelf
                .take(&file("a"), &warmer(), 0, (true, false), None)
                .is_none()
        );
        assert!(shelf.holds(
            (Path::new("a"), &file("a").stat),
            &edit,
            false,
            0,
            true,
            None
        ));
        // Turned by a paste: no open takes the unturned base.
        assert_eq!(
            shelf.drop_changed(Path::new("a"), Some(&now(vec![after], 1)), None),
            1
        );
        shelf.put(file("a"), base(&edit, 0, 32, 24), false);
        assert_eq!(shelf.drop_changed(Path::new("a"), None, None), 1);
        assert_eq!(shelf.len(), 1);
        assert!(
            shelf
                .take(&file("b"), &edit, 0, (true, false), None)
                .is_some(),
            "b's own"
        );
    }

    /// The walk of a move of the learned strength to `strength` on a
    /// frame taken back from the shelf: where it started from, and
    /// whether its base is the one a develop at that strength makes.
    fn move_strength(b: &mut FrameKept, input: &crate::walk::Input, strength: f32) -> Option<Keep> {
        let moved = learned(strength);
        let (steps, plan) = window_steps(&moved, &b.facts_at(0), None, false);
        let again = crate::walk::walk(
            &steps,
            &plan,
            input,
            &mut b.kept,
            &mut Network,
            &mut None,
            &crate::walk::NoHold,
        )
        .expect("the walk");
        assert!(b.kept.holds(Keep::Pair), "kept, for the next move");
        let fresh = cpu_points(FrameKept::walked_with(input, &moved, 0, &mut Network));
        assert_eq!(
            b.kept.picture(Keep::Base).unwrap().data,
            fresh.image.data,
            "the base of the strength moved to"
        );
        again.from
    }

    /// A base blended from the learned pair goes on the shelf with the
    /// pair while the frame with it fits the budget, counted as the
    /// three pictures it is, and comes back with it: the first move of
    /// the strength after the return is a blend of the pair. Where the
    /// pair does not fit beside the base, the base goes on alone,
    /// counted as the one picture it is, and that move starts from the
    /// decode and makes the pair again. Both make the base a develop at
    /// that strength makes.
    #[test]
    fn a_learned_base_is_shelved_with_its_pair_while_it_fits() {
        let input = crate::walk::Input::Raw(raw(32, 24));
        let walked =
            |edit: &Edit| cpu_points(FrameKept::walked_with(&input, edit, 0, &mut Network));
        let b = walked(&learned(0.5));
        let one = b.image.data.len() as u64 * 4;
        let guide = b.bytes() - b.kept.bytes();
        assert_eq!(b.kept.bytes(), 3 * one, "the pair and the base");
        assert_eq!(b.kept.pair_bytes(), 2 * one);

        let mut shelf = Shelf::new(Budget::Bytes(3 * one + guide));
        shelf.put(file("a"), b, false);
        assert_eq!(shelf.fit(), 0);
        assert_eq!(shelf.bytes(), 3 * one + guide, "the base and its pair");
        assert_eq!(shelf.pairs(), 1);
        let mut b = shelf
            .take(&file("a"), &learned(0.5), 0, (true, false), None)
            .unwrap();
        assert!(b.kept.holds(Keep::Pair), "the pair came back");
        assert_eq!(
            move_strength(&mut b, &input, 0.3),
            Some(Keep::Pair),
            "a blend of the pair"
        );

        // A byte short of the pair: the base alone.
        let mut shelf = Shelf::new(Budget::Bytes(3 * one + guide - 1));
        shelf.put(file("a"), walked(&learned(0.5)), false);
        assert_eq!(shelf.fit(), 0);
        assert_eq!(shelf.bytes(), one + guide, "the base alone");
        assert_eq!(shelf.pairs(), 0);
        let mut b = shelf
            .take(&file("a"), &learned(0.5), 0, (true, false), None)
            .unwrap();
        assert!(b.kept.holds(Keep::Base));
        assert!(!b.kept.holds(Keep::Pair), "the pair stayed behind");
        assert_eq!(move_strength(&mut b, &input, 0.3), None, "from the decode");

        // At the end of the strength the base is the network's picture:
        // the pair adds one picture to it, and alone it is one.
        let b = paired(1.0);
        assert_eq!(b.kept.bytes(), 2 * one, "the pair, the base one of it");
        assert_eq!(b.kept.pair_bytes(), one);
        let mut roomy = Shelf::new(Budget::Bytes(1 << 30));
        roomy.put(file("b"), b, false);
        let b = roomy
            .take(&file("b"), &learned(1.0), 0, (true, false), None)
            .unwrap();
        assert_eq!(b.kept.bytes(), 2 * one);
        shelf.put(file("b"), paired(1.0), false);
        shelf.held[0].drop_pair();
        let b = shelf
            .take(&file("b"), &learned(1.0), 0, (true, false), None)
            .unwrap();
        assert_eq!(b.kept.bytes(), one);

        // Where the machine's memory is not known, one base and no pair.
        let mut one_base = Shelf::new(Budget::One);
        one_base.put(file("c"), paired(0.5), false);
        assert_eq!(one_base.pairs(), 0);
    }

    /// The pair in use let go for a removal short of room on unified
    /// memory: its bytes go, the base the round starts from stays the
    /// very picture it was, and a move of the strength after makes the
    /// base a develop at that strength makes. With room, on a card, with
    /// no removal in the edit or its retouch off, nothing goes. With the
    /// denoiser's stand-in, so it runs without ONNX Runtime, where the
    /// worker's own test of it does not.
    #[test]
    fn a_pair_let_go_for_a_removal_leaves_the_base_as_it_was() {
        use super::super::unified::{Here, let_go_pair};
        use crate::memory::{Beside, Gpu, Uses};
        use greycard_edit::retouch::{Method, Patch, Retouch};
        let input = crate::walk::Input::Raw(raw(32, 24));
        let mut removal = learned(0.5);
        removal.retouch = Retouch {
            enabled: true,
            patches: vec![Patch {
                id: 1,
                method: Method::Fill,
                points: vec![[0.5, 0.5]],
                radius: 0.1,
                remove: true,
                ..Default::default()
            }],
        };
        let mut lama = removal.clone();
        lama.retouch.patches[0].remove = false;
        let mut off = removal.clone();
        off.retouch.enabled = false;
        for (what, gib, unified, edit, goes) in [
            ("short", 8, true, &removal, true),
            ("room", 64, true, &removal, false),
            ("card", 8, false, &removal, false),
            // LaMa is smaller: room at 8 GiB, short at 6.
            ("lama", 8, true, &lama, false),
            ("lama short", 6, true, &lama, true),
            ("retouch off", 8, true, &off, false),
        ] {
            let mut b = cpu_points(FrameKept::walked_with(
                &input,
                &learned(0.5),
                0,
                &mut Network,
            ));
            let base = b.kept.picture(Keep::Base).unwrap().clone();
            let (held, pair) = (b.kept.bytes(), b.kept.pair_bytes());
            assert_eq!(pair, 2 * base.data.len() as u64 * 4);
            let here = Here {
                ram: Some(gib << 30),
                unified: Some(unified),
            };
            let beside = Beside::of(gib << 30, 32 * 24, Gpu::Unified, Uses::NONE, 0, 0);
            let went = let_go_pair(Some(&mut b), edit, here, Some(beside));
            assert_eq!(went, if goes { pair } else { 0 }, "{what}");
            assert_eq!(b.kept.bytes(), held - went, "{what}");
            assert_eq!(b.kept.holds(Keep::Pair), !goes, "{what}");
            assert!(
                Arc::ptr_eq(b.kept.picture(Keep::Base).unwrap(), &base),
                "{what}"
            );
            let from = move_strength(&mut b, &input, 0.3);
            assert_eq!(from, (!goes).then_some(Keep::Pair), "{what}");
        }
    }

    /// The pair lent for a learned mask goes only once a model about to
    /// run is short of the room beside it. A mask kept from before, which
    /// runs none, has it back however short the machine is, and so has
    /// one with the room, the very pair: a move of the strength after
    /// starts from it. On a card, and for a mask no model makes, nothing
    /// is lent.
    #[test]
    fn a_mask_lets_the_pair_go_only_where_its_model_is_short() {
        use super::super::unified::{Here, lend_mask_room, take_mask_room};
        use crate::ai::{Ai, MaskModel, SharedMachine};
        use crate::memory::Beside;
        let input = crate::walk::Input::Raw(raw(32, 24));
        let subject = Some(MaskModel::Subject);
        // Subject wants 6 GiB: 3.3 free at 8, 14 at 24.
        for (what, gib, unified, learned, runs, goes) in [
            ("short", 8, true, true, subject, true),
            ("kept from before", 8, true, true, None, false),
            (
                "a smaller model",
                8,
                true,
                true,
                Some(MaskModel::Sky),
                false,
            ),
            ("room", 24, true, true, subject, false),
            ("no model's", 8, true, false, None, false),
            ("card", 8, false, true, subject, false),
        ] {
            let edit = self::learned(0.5);
            let mut b = cpu_points(FrameKept::walked_with(&input, &edit, 0, &mut Network));
            let (held, pair) = (b.kept.bytes(), b.kept.pair_bytes());
            assert!(pair > 0);
            let mut ai = Ai::for_test(
                greycard_ai::Store::at("no-store"),
                vec![greycard_ai::Provider::WebGpu, greycard_ai::Provider::Cpu],
            );
            let here = Here {
                ram: Some(gib << 30),
                unified: Some(unified),
            };
            ai.machine_by_test = here.fitted_ram().map(|ram| SharedMachine {
                ram,
                available: None,
                apple: true,
            });
            let mut shelf = Some(Shelf::new(Budget::Bytes(1 << 30)));
            let mut lent = lend_mask_room(
                &mut ai,
                &mut shelf,
                Some(&mut b),
                learned,
                (here, None),
                None,
            );
            let lends = unified && learned;
            assert_eq!(lent.is_some(), lends, "{what}");
            assert_eq!(b.kept.holds(Keep::Pair), !lends, "{what}");
            let whole = Beside::of(
                gib << 30,
                32 * 24,
                crate::memory::Gpu::of(None),
                crate::memory::Uses::of(&edit),
                0,
                0,
            );
            let rooms: Vec<u64> = ai.rooms_lent_by_test.iter().map(|r| r.room).collect();
            let counted = [whole.room - pair];
            assert_eq!(rooms, counted[..usize::from(lends)], "{what}");
            if let Some(model) = runs {
                assert_eq!(ai.mask_room(model), Ok(()), "{what}");
            }
            take_mask_room(&mut ai, &mut lent, &mut shelf, Some(&mut b));
            assert!(shelf.is_some() && ai.take_pair().is_none(), "{what}");
            assert_eq!(b.kept.holds(Keep::Pair), !goes, "{what}");
            let left = if goes { held - pair } else { held };
            assert_eq!(b.kept.bytes(), left, "{what}");
            let from = move_strength(&mut b, &input, 0.3);
            assert_eq!(from, (!goes).then_some(Keep::Pair), "{what}");
        }
    }

    /// A frame left with its denoiser off goes on the shelf without the
    /// pair it kept for the switch back on, however much room there is.
    #[test]
    fn a_frame_left_with_its_denoiser_off_leaves_its_pair() {
        let input = crate::walk::Input::Raw(raw(32, 24));
        let on = learned(0.5);
        let mut off = on.clone();
        off.noise.enabled = false;
        let mut b = cpu_points(FrameKept::walked_with(&input, &on, 0, &mut Network));
        let (steps, plan) = window_steps(&off, &b.facts_at(0), None, false);
        crate::walk::walk(
            &steps,
            &plan,
            &input,
            &mut b.kept,
            &mut Network,
            &mut None,
            &crate::walk::NoHold,
        )
        .expect("the walk");
        b.edit = off.clone();
        assert!(b.kept.rested_pair_bytes() > 0);
        let mut shelf = Shelf::new(Budget::Bytes(1 << 30));
        assert!(shelf.put(file("a"), b, false));
        assert_eq!(shelf.pairs(), 0);
        let b = shelf
            .take(&file("a"), &off, 0, (true, false), None)
            .expect("its base");
        assert!(!b.kept.holds(Keep::Pair));
    }

    /// The pair of an open frame whose denoiser is off stays only in
    /// what the machine has over the frame, what is made beside it, and
    /// the shelf's whole budget: a 45 MP frame's on 16 GB with a card,
    /// not on 8 GB nor beside what a model holds, and none where the
    /// memory is not known.
    #[test]
    fn a_resting_pair_stays_only_in_room_nothing_else_may_ask_for() {
        const G: u64 = 1 << 30;
        let pixels = 45_000_000;
        let pair = pixels * 24;
        let stays = |ram: u64, gpu: Gpu, beside: u64| {
            let mut shelf = Shelf::on(Budget::of(ram), Machine::of(ram));
            shelf.size_for(pixels, gpu, Uses::NONE);
            shelf.set_beside(beside);
            shelf.has_room_for_rested(pair, pixels, gpu, Uses::NONE)
        };
        assert!(stays(16 * G, Gpu::Discrete, 0));
        assert!(!stays(16 * G, Gpu::Discrete, 4 * G));
        assert!(!stays(8 * G, Gpu::Discrete, 0));
        assert!(!stays(16 * G, Gpu::Unified, 0));
        assert!(stays(32 * G, Gpu::Unified, 0));
        let asks = |cap| Shelf::new(cap).has_room_for_rested(pair, pixels, Gpu::None, Uses::NONE);
        assert!(!asks(Budget::One));
        assert!(asks(Budget::Bytes(0)));
    }

    /// Whether the frame of `name` holds its learned pair on `shelf`.
    fn has_pair(shelf: &Shelf, name: &str) -> bool {
        shelf
            .held
            .iter()
            .find(|s| s.file.path == Path::new(name))
            .expect("on the shelf")
            .held
            .kept
            .holds(Keep::Pair)
    }

    /// What every frame on `shelf` holds, counted again from what it
    /// keeps: the shelf's own count must be this.
    fn counted(shelf: &Shelf) -> u64 {
        shelf
            .held
            .iter()
            .map(|s| s.held.bytes() + s.decoded.as_ref().map_or(0, Decoded::bytes))
            .sum()
    }

    /// When the shelf needs room, the pairs go before any frame, the
    /// least recently left frame's first, so the newest keeps its own;
    /// only once none is left do frames go. The bytes are what is kept.
    #[test]
    fn pairs_go_before_frames_the_oldest_first() {
        let sample = paired(0.5);
        let pair = sample.kept.pair_bytes();
        let bare = sample.bytes() - pair;
        assert!(bare <= pair, "{bare} against {pair}");
        let mut shelf = Shelf::new(Budget::Bytes(2 * (bare + pair)));
        for name in ["a", "b"] {
            shelf.put(file(name), paired(0.5), false);
            assert_eq!(shelf.fit(), 0);
        }
        assert_eq!(shelf.pairs(), 2);
        assert_eq!(shelf.bytes(), 2 * (bare + pair));
        // A third: the two older pairs go, the newest keeps its own.
        shelf.put(file("c"), paired(0.5), false);
        assert_eq!(shelf.fit(), 0, "no frame goes");
        assert_eq!(shelf.len(), 3);
        assert!(!has_pair(&shelf, "a") && !has_pair(&shelf, "b"));
        assert!(has_pair(&shelf, "c"));
        assert_eq!(shelf.bytes(), 3 * bare + pair);
        assert_eq!(shelf.bytes(), counted(&shelf));
        assert!(shelf.said().contains("3 base(s), 1 learned pair(s)"));
        // A fourth: every pair goes, and still no frame.
        shelf.put(file("d"), paired(0.5), false);
        assert_eq!(shelf.fit(), 0);
        assert_eq!((shelf.len(), shelf.pairs()), (4, 0));
        assert_eq!(shelf.bytes(), 4 * bare);
        assert_eq!(shelf.bytes(), counted(&shelf));

        // Only the oldest's pair, when that is room enough.
        let mut shelf = Shelf::new(Budget::Bytes(3 * (bare + pair) - 1));
        for name in ["a", "b", "c"] {
            shelf.put(file(name), paired(0.5), false);
        }
        assert_eq!(shelf.fit(), 0);
        assert!(!has_pair(&shelf, "a"));
        assert!(has_pair(&shelf, "b") && has_pair(&shelf, "c"));
        assert_eq!(shelf.bytes(), 3 * bare + 2 * pair);
        assert_eq!(shelf.bytes(), counted(&shelf));
    }

    /// What a step lets go of, a pair or a frame, is handed to the let-go
    /// thread rather than freed on the worker: a pair a put cannot keep,
    /// a frame over the whole budget, and a frame the fit pushes out.
    #[test]
    fn a_step_hands_what_it_lets_go_to_the_let_go_thread() {
        let sample = paired(0.5);
        let bare = sample.bytes() - sample.kept.pair_bytes();
        let kinds = |given: &std::sync::Mutex<Vec<Gone>>| {
            given
                .lock()
                .expect("given")
                .iter()
                .map(|g| match g {
                    Gone::Frame(_) => "frame",
                    Gone::Pair(_) => "pair",
                    Gone::Decode(_) => "decode",
                    Gone::Held(_) => "held",
                })
                .collect::<Vec<_>>()
        };
        let mut shelf = Shelf::new(Budget::Bytes(bare));
        let (let_go, given) = LetGo::keeping();
        shelf.let_go = let_go;
        assert!(shelf.put(file("a"), paired(0.5), false));
        assert_eq!(shelf.fit(), 0);
        assert_eq!(kinds(&given), ["pair"], "a's pair, which does not fit");
        assert!(shelf.put(file("b"), paired(0.5), false));
        assert_eq!(shelf.fit(), 1);
        assert_eq!(kinds(&given), ["pair", "pair", "frame"], "then b's, and a");
        assert_eq!((shelf.len(), shelf.bytes()), (1, bare));

        let mut shelf = Shelf::new(Budget::Bytes(bare - 1));
        let (let_go, given) = LetGo::keeping();
        shelf.let_go = let_go;
        assert!(!shelf.put(file("a"), paired(0.5), false));
        assert_eq!(kinds(&given), ["pair", "frame"], "a frame over the budget");
    }

    /// A frame the shelf declines lets go of what it holds on the device
    /// on the worker, in the put, as a frame put does at its shelve; only
    /// what is in memory goes to the let-go thread.
    #[test]
    fn a_declined_frame_lets_its_device_go_on_the_worker() {
        let Some(ctx) = greycard_gpu::Context::own().ok() else {
            super::super::tests::skipped("the declined frame's device");
            return;
        };
        let frame = raw(400, 320);
        let mut gpu = Some(ctx);
        let mut base = None;
        super::super::tests::develop_once(&frame, &mut base, &mut gpu);
        let mut held = base.expect("developed");
        let uploaded = held.kept.upload().expect("uploaded").clone();
        // Stood in for a learned denoiser that is to be had now: declined.
        held.meta.stood_in = Some(NoLearned::Failed("declined".into()));
        let mut shelf = Shelf::new(Budget::Bytes(1 << 30));
        let (let_go, given) = LetGo::keeping();
        shelf.let_go = let_go;
        assert!(!shelf.put(file("a"), held, false));
        assert_eq!((shelf.len(), shelf.bytes()), (0, 0));
        let given = given.lock().expect("given");
        let [Gone::Held(h)] = given.as_slice() else {
            panic!("the frame handed to the let-go thread");
        };
        assert!(h.kept.upload().is_none(), "its upload let go");
        assert_eq!(Arc::strong_count(&uploaded), 1, "and freed in the put");
        assert!(
            h.kept.picture(Keep::Base).is_some(),
            "its base to the thread"
        );
    }

    /// For a removal short of room, and for a base to be made, the
    /// pairs go first, the oldest frame's first, and no base while a
    /// pair covers it; the open frame's pair stays.
    #[test]
    fn a_shortfall_takes_the_pairs_first() {
        let sample = paired(0.5);
        let pair = sample.kept.pair_bytes();
        let bare = sample.bytes() - pair;
        let full = || {
            let mut shelf = Shelf::new(Budget::Bytes(1 << 30));
            for name in ["a", "b", "c"] {
                shelf.put(file(name), paired(0.5), false);
            }
            shelf
        };
        let mut shelf = full();
        assert_eq!(shelf.let_go_oldest(1, None), (0, pair));
        assert!(!has_pair(&shelf, "a") && has_pair(&shelf, "b"));
        assert_eq!(
            shelf.let_go_oldest(2 * pair + 1, None),
            (1, 2 * pair + bare)
        );
        assert_eq!((shelf.len(), shelf.pairs()), (2, 0));
        assert_eq!(shelf.bytes(), counted(&shelf));
        // The open frame's pair stays.
        let mut shelf = full();
        let open = file("c").path;
        assert_eq!(
            shelf.let_go_oldest(2 * pair + 1, Some(&open)),
            (1, 2 * pair + bare)
        );
        assert!(has_pair(&shelf, "c"));

        let open = 100_000;
        let (held, _) = COST.charged(open, Gpu::Unified, Uses::NONE);
        let mut shelf = Shelf::on(
            Budget::Bytes(G),
            Machine {
                allowance: held + 3 * (bare + pair),
            },
        );
        shelf.size_for(open, Gpu::Unified, Uses::NONE);
        shelf.budget = Budget::Bytes(G);
        for name in ["a", "b", "c"] {
            shelf.put(file(name), paired(0.5), false);
        }
        // Room for a base of `pair` bytes made at no cost: a's pair goes.
        assert_eq!(shelf.room_to_make(&file("n"), (pair, 0), &[]), Ok(0));
        assert_eq!((shelf.len(), shelf.pairs()), (3, 2));
        assert!(!has_pair(&shelf, "a"));
        // More than the pairs: both go, and then a base.
        assert_eq!(
            shelf.room_to_make(&file("n"), (3 * pair + 1, 0), &[]),
            Ok(1)
        );
        assert_eq!((shelf.len(), shelf.pairs()), (2, 0));
        assert_eq!(shelf.bytes(), counted(&shelf));
        // A base a fit keeps once the pairs go is not said to be pushed out.
        let mut shelf = full();
        shelf.budget = Budget::Bytes(4 * bare);
        let keep = vec![PathBuf::from("a")];
        assert_eq!(shelf.pushes_out_before(&file("n"), bare, &keep), None);
        assert_eq!(
            shelf.pushes_out_before(&file("n"), bare + 1, &keep),
            Some(PathBuf::from("a"))
        );
    }

    /// Room past the pairs is counted in frames without them: with the
    /// three pairs gone, a frame lets go of its bare bytes alone, so a
    /// byte more than one of those takes the two oldest frames.
    #[test]
    fn a_shortfall_past_the_pairs_counts_the_frames_bare() {
        let sample = paired(0.5);
        let pair = sample.kept.pair_bytes();
        let bare = sample.bytes() - pair;
        let open = 100_000;
        let (held, _) = COST.charged(open, Gpu::Unified, Uses::NONE);
        let mut shelf = Shelf::on(
            Budget::Bytes(G),
            Machine {
                allowance: held + 3 * (bare + pair),
            },
        );
        shelf.size_for(open, Gpu::Unified, Uses::NONE);
        shelf.budget = Budget::Bytes(G);
        for name in ["a", "b", "c"] {
            shelf.put(file(name), paired(0.5), false);
        }
        assert_eq!((shelf.len(), shelf.pairs()), (3, 3));
        assert_eq!(
            shelf.room_to_make(&file("n"), (3 * pair + bare + 1, 0), &[]),
            Ok(2)
        );
        assert_eq!((shelf.len(), shelf.pairs()), (1, 0));
        assert_eq!(shelf.held[0].file.path, file("c").path, "the newest stays");
        assert_eq!(shelf.bytes(), counted(&shelf));
    }

    /// A frame with a pair that goes before a kept one makes only its
    /// bare bytes of room: a budget one byte short of the new frame and
    /// the kept one still pushes the kept one out.
    #[test]
    fn a_pair_pushed_out_makes_no_room_for_a_kept_frame() {
        let sample = paired(0.5);
        let bare = sample.bytes() - sample.kept.pair_bytes();
        let mut shelf = Shelf::new(Budget::Bytes(G));
        for name in ["a", "b"] {
            shelf.put(file(name), paired(0.5), false);
        }
        assert!(has_pair(&shelf, "a"));
        let keep = vec![file("b").path];
        shelf.budget = Budget::Bytes(2 * bare);
        assert_eq!(shelf.pushes_out_before(&file("n"), bare, &keep), None);
        shelf.budget = Budget::Bytes(2 * bare - 1);
        assert_eq!(
            shelf.pushes_out_before(&file("n"), bare, &keep),
            Some(file("b").path)
        );
    }

    /// Under any budget, after each put and fit, the shelf holds the
    /// very frames it would hold with no pair at all, the newest with
    /// its pair wherever that and every base fit.
    #[test]
    fn pairs_never_cost_a_frame() {
        let sample = paired(0.5);
        let pair = sample.kept.pair_bytes();
        let bare = sample.bytes() - pair;
        let names = ["a", "b", "c", "d", "e", "f", "g"];
        let mut kept_one = false;
        for budget in (bare..=6 * (bare + pair)).step_by((bare / 3).max(1) as usize) {
            let mut with = Shelf::new(Budget::Bytes(budget));
            let mut without = Shelf::new(Budget::Bytes(budget));
            for name in names {
                with.put(file(name), paired(0.5), false);
                with.fit();
                let mut b = paired(0.5);
                drop(b.kept.drop_pair());
                without.put(file(name), b, false);
                without.fit();
                let files = |s: &Shelf| {
                    s.held
                        .iter()
                        .map(|s| s.file.path.clone())
                        .collect::<Vec<_>>()
                };
                assert_eq!(files(&with), files(&without), "under {budget}");
                assert_eq!(with.bytes(), counted(&with));
                let fits = without.bytes() + pair <= budget;
                assert_eq!(has_pair(&with, name), fits, "{name} under {budget}");
                kept_one |= fits;
            }
        }
        assert!(kept_one);
    }

    /// A base standing in for a missing denoiser is shelved,
    /// and taken back only while the denoiser is still not to be had: a
    /// walk with the model would run it. Shelved beside it, the learned
    /// base of the same file under the same edit replaces it, and the
    /// stand-in made again replaces that. One that stood in with the
    /// model there (the card short, a run failed), and a picture's, are
    /// not shelved.
    #[test]
    fn a_stand_in_is_shelved_while_it_stands_in() {
        let mut shelf = Shelf::new(Budget::Bytes(1 << 30));
        let stand_in = base(&learned(0.5), 0, 32, 24);
        assert!(stand_in.meta.stood_in.is_some());
        let image = stand_in.image.clone();
        assert!(shelf.put(file("s"), stand_in, true));
        let now = |shelf: &mut Shelf, stands_in| {
            shelf.take(&file("s"), &learned(0.5), 0, (true, stands_in), None)
        };
        assert!(now(&mut shelf, false).is_none(), "the model is there now");
        let b = now(&mut shelf, true).expect("still not to be had");
        assert!(Arc::ptr_eq(&b.image, &image));
        assert!(b.kept.holds(Keep::Base));

        // The model came: its base replaces the stand-in's, and the
        // stand-in made again when it went replaces that.
        assert!(shelf.put(file("s"), b, true));
        assert!(shelf.put(file("s"), paired(0.5), false));
        assert_eq!(shelf.len(), 1, "one base of the file under the edit");
        assert!(now(&mut shelf, true).is_none());
        let learned_base = now(&mut shelf, false).expect("the learned base");
        assert!(learned_base.meta.stood_in.is_none());
        assert!(shelf.put(file("s"), learned_base, false));
        assert!(shelf.put(file("s"), base(&learned(0.5), 0, 32, 24), true));
        assert_eq!(shelf.len(), 1);
        assert!(now(&mut shelf, true).is_some());

        // A stand-in with the model there (the card short, or a run
        // that failed) is not shelved: the walk back runs the model,
        // so it would only hold the budget. Nor is a missing model's
        // once the model has come.
        for why in [
            NoLearned::Short("short".into()),
            NoLearned::Failed("failed".into()),
        ] {
            let mut stood = base(&learned(0.5), 0, 32, 24);
            stood.meta.stood_in = Some(why);
            assert!(!shelf.put(file("t"), stood, false));
        }
        assert!(!shelf.put(file("t"), base(&learned(0.5), 0, 32, 24), false));
        assert_eq!(shelf.len(), 0);
        let picture = FrameKept::walked_with(
            &crate::walk::Input::Picture {
                image: Arc::new(WorkingImage::new(32, 24)),
                meta: Arc::new(greycard_core::picture::Picture {
                    image: WorkingImage::new(0, 0),
                    make: String::new(),
                    model: String::new(),
                    shot: Default::default(),
                    metadata: Default::default(),
                    space: "sRGB".into(),
                    bits: 16,
                    white: greycard_core::illuminant::D65,
                }),
            },
            &Edit::for_picture(),
            0,
            &mut crate::walk::NoModels,
        );
        assert!(!shelf.put(file("p.tif"), picture, false));
        assert_eq!(shelf.len(), 0);
    }

    /// The refined masks' picture goes on the shelf with its base,
    /// counted, and serves the frame's edit again when it comes back.
    #[test]
    fn the_refined_masks_picture_travels_with_its_base() {
        let mut edit = Edit::default();
        edit.adjustments.push(greycard_edit::Adjustment {
            id: 3,
            mask: greycard_edit::mask::Mask {
                components: vec![greycard_edit::mask::Component::default()],
                refine: 0.2,
                ..Default::default()
            },
            ..Default::default()
        });
        // The walk on the CPU tapped it; the develop keeps it beside
        // the base as well, counted once.
        let mut b = base(&edit, 0, 32, 24);
        let picture = b.kept.mask_picture().expect("tapped").clone();
        let with = b.bytes();
        let size = picture.bytes();
        assert!(size > 0);
        b.mask_picture = Some(super::super::KeptMaskPicture {
            patched: b.patched_picture(),
            picture: picture.clone(),
        });
        assert_eq!(b.bytes(), with, "counted once");
        let mut shelf = Shelf::new(Budget::Bytes(1 << 30));
        shelf.put(file("a"), b, false);
        assert_eq!(shelf.bytes(), with, "still counted, with the base");
        let b = shelf
            .take(&file("a"), &edit, 0, (true, false), None)
            .unwrap();
        let kept = b.mask_picture.as_ref().expect("kept").picture.clone();
        assert!(Arc::ptr_eq(&kept, &picture));
    }

    /// A retouch's patched picture stays with its base and counts.
    #[test]
    fn the_patched_picture_stays_with_its_base() {
        let mut edit = Edit::default();
        edit.retouch.patches.push(greycard_edit::retouch::Patch {
            id: 3,
            points: vec![[0.5, 0.5]],
            radius: 0.1,
            ..Default::default()
        });
        let b = base(&edit, 0, 32, 24);
        let patched = b.kept.patched().expect("a retouch").image.clone();
        let one = b.image.data.len() as u64 * 4;
        let guide = b.bytes() - b.kept.bytes();
        let mut shelf = Shelf::new(Budget::Bytes(1 << 30));
        shelf.put(file("a"), b, false);
        assert_eq!(shelf.bytes(), 2 * one + guide);
        let b = shelf
            .take(&file("a"), &edit, 0, (true, false), None)
            .unwrap();
        assert!(Arc::ptr_eq(b.kept.patched().unwrap().image, &patched));
    }

    /// A quarter of the memory past the first 4 GB, at most 4 GB.
    #[test]
    fn the_budget_is_a_quarter_of_the_memory_past_four_gigabytes() {
        const G: u64 = 1 << 30;
        assert_eq!(Budget::of(G), Budget::Bytes(0));
        assert_eq!(Budget::of(4 * G), Budget::Bytes(0));
        assert_eq!(Budget::of(8 * G), Budget::Bytes(G));
        assert_eq!(Budget::of(16 * G), Budget::Bytes(3 * G));
        assert_eq!(Budget::of(64 * G), Budget::Bytes(4 * G));
    }

    /// `GREYCARD_SHELF_MB`: a whole number of megabytes is the budget,
    /// 0 turns the shelf off, a value too large for bytes is as much as
    /// there is, and anything else is ignored for the machine's own.
    /// Without it, the machine's, or one base when that is unknown.
    #[test]
    fn the_shelf_s_variable_sets_the_budget_or_is_ignored() {
        const G: u64 = 1 << 30;
        let ram = Some(64 * G);
        let of = |v: Option<&str>| Budget::from_setting(v, ram);
        assert_eq!(of(Some("0")), Budget::Bytes(0));
        assert_eq!(of(Some(" 512 ")), Budget::Bytes(512 << 20));
        assert_eq!(of(Some(&u64::MAX.to_string())), Budget::Bytes(u64::MAX));
        for bad in ["", "lots", "-1", "1.5", "2G"] {
            assert_eq!(of(Some(bad)), Budget::of(64 * G), "{bad:?}");
        }
        assert_eq!(of(None), Budget::Bytes(4 * G));
        assert_eq!(Budget::from_setting(None, None), Budget::One);
        assert_eq!(Budget::from_setting(Some("lots"), None), Budget::One);
    }

    const G: u64 = 1 << 30;

    /// The bases of a frame of `pixels` a shelf on a machine of `ram`
    /// keeps beside it, its develop where `gpu` says under an edit that
    /// `uses` so much; and, before this sizing, under the session's
    /// budget alone.
    fn kept(ram: u64, pixels: u64, gpu: Gpu, uses: Uses) -> (u64, u64) {
        let base = pixels * 12;
        let today = Shelf::new(Budget::of(ram)).room_for(base);
        let mut shelf = Shelf::on(Budget::of(ram), Machine::of(ram));
        shelf.size_for(pixels, gpu, uses);
        (shelf.room_for(base), today)
    }

    /// The way a removal runs on a unified machine of each size beside a
    /// frame of each size, the shelf full beside it under the default
    /// edit, against the machine's own way, which the remove took before
    /// the room was asked: a code a way (`R` all three kept, `W` the
    /// UNet kept and the decoder whole, `T` the UNet kept and the decoder
    /// in tiles, `O` one at a time and in tiles), with how many of the
    /// shelf's bases are let go for what it is still short of. Best and
    /// Fast choose alike: the room is all the choice reads, and the
    /// 4-step UNet is the same graph's size. No cell is refused, the
    /// UNet is let go only at 102 MP on 24 GB, which fits no other way
    /// (16 GB, whose own way runs the decoder in tiles, keeps it), no cell
    /// whose way fits the room changes, and none is ever more than the
    /// machine's way. A discrete card's way is the machine's whatever
    /// the room. A run at 512 lets no more go than one at 1024, cell by
    /// cell.
    #[test]
    fn the_fill_s_way_per_machine_and_frame() {
        use greycard_ai::remove::{MAX, Machine as Ram, Memory, Vae, Way, fitted, policy};
        let code = |w: Way| match (w.memory, w.vae) {
            (Memory::Resident, _) => 'R',
            (Memory::UnetResident, Vae::Whole) => 'W',
            (Memory::UnetResident, Vae::Tiled) => 'T',
            (Memory::OneAtATime, _) => 'O',
        };
        let frames: [u64; 5] = [
            4256 * 2832,
            6000 * 4000,
            8192 * 5464,
            9504 * 6336,
            8736 * 11648,
        ];
        let machine_way = |ram: u64, unified: bool| {
            let p = policy(
                Some(Ram {
                    memory: Some(ram),
                    unified: Some(unified),
                    source: None,
                }),
                None,
                None,
            );
            Way {
                memory: p.memory,
                vae: p.vae,
            }
        };
        let of_size = |size: usize| {
            let mut table = Vec::new();
            let mut went_at = Vec::new();
            for gib in [8, 16, 24, 32, 48, 64] {
                let ram = gib * G;
                let master = machine_way(ram, true);
                let mut row = format!("{gib:>2} GB {}:", code(master));
                for pixels in frames {
                    let mut shelf = Shelf::on(Budget::of(ram), Machine::of(ram));
                    shelf.size_for(pixels, Gpu::Unified, Uses::NONE);
                    let full = shelf.room_for(pixels * 12) * pixels * 12;
                    let beside = crate::memory::Beside::of(
                        ram,
                        pixels,
                        Gpu::Unified,
                        Uses::NONE,
                        full,
                        full,
                    );
                    let room = (beside.room + beside.shelf).saturating_sub(beside.during);
                    let now = fitted(master, true, false, Some(room), size);
                    assert!(Way::LADDER.contains(&now));
                    let at = |w| Way::LADDER.iter().position(|&l| l == w).unwrap();
                    assert!(at(now) >= at(master));
                    // The way is the machine's wherever the shelf covers it,
                    // and where the machine's is the floor.
                    let floor = if master.vae == Vae::Whole {
                        Way::FRUGAL
                    } else {
                        master
                    };
                    assert_eq!(
                        now == master,
                        master.peak(size) <= room || master == floor,
                        "{gib} GB, {pixels} px"
                    );
                    // The shelf's oldest bases let go for what is still short.
                    let short = (now.peak(size) + beside.during).saturating_sub(beside.room);
                    let base = pixels * 12;
                    let went = short.div_ceil(base).min(full / base);
                    went_at.push(went);
                    row.push_str(&format!(" {}{went}", code(now)));
                    // A discrete card's way stays its own.
                    let card = machine_way(ram, false);
                    assert_eq!(fitted(card, false, false, Some(beside.room), size), card);
                }
                table.push(row);
            }
            (table, went_at)
        };
        let (table, at_1024) = of_size(MAX);
        let (at_512, went_512) = of_size(512);
        for (small, large) in went_512.iter().zip(&at_1024) {
            assert!(small <= large, "{at_512:?}");
        }
        // Columns: 12, 24, 45, 61, and 102 MP. The open frame at 53 a
        // pixel since its upload is three planes (57 when the branch was
        // written) lets one base fewer go at 12 and 24 MP on 24 GB and
        // at 102 MP on 32 GB; no way changed then.
        assert_eq!(
            table,
            [
                " 8 GB O: O7 O3 O0 O0 O0",
                "16 GB T: T22 T11 T5 T4 T0",
                "24 GB W: W3 W4 W5 W5 O3",
                "32 GB R: R0 R0 R0 R0 R2",
                "48 GB R: R0 R0 R0 R0 R0",
                "64 GB R: R0 R0 R0 R0 R0",
            ]
        );
        // At 512, each way's peak there ([`Way::peak`]): 24 GB keeps its
        // shelf but at 61 and 102 MP; 16 GB lets fewer go at 12 and 24
        // MP; 8 GB the same, its 5.8 GiB past the whole allowance.
        assert_eq!(
            at_512,
            [
                " 8 GB O: O7 O3 O0 O0 O0",
                "16 GB T: T14 T10 T5 T4 T0",
                "24 GB W: W0 W0 W0 W1 W3",
                "32 GB R: R0 R0 R0 R0 R0",
                "48 GB R: R0 R0 R0 R0 R0",
                "64 GB R: R0 R0 R0 R0 R0",
            ]
        );
    }

    /// A frame that leaves the machine room keeps as many bases as the
    /// session's budget alone kept, on every kind of GPU: 24 MP on
    /// 16 GB, 45 MP on 32 GB, 102 MP on 64 GB beside a 16 GB card, and
    /// smaller frames on larger machines. 102 MP on the owner's 24 GB
    /// of unified memory keeps three under the default edit, and two
    /// with Clarity and Dehaze on (one while the pictures in full floats
    /// were four channels); smaller unified machines keep fewer
    /// for large frames. The peak assertion is a guard over the
    /// constants, not a measurement: what a prefetch beside a full shelf
    /// holds by the account (what the editor holds besides its pictures,
    /// the open frame, the making, and as many bases as the shelf keeps,
    /// one of them the new one, the oldest let go first).
    #[test]
    fn the_budget_per_machine_and_frame() {
        const MP_24: u64 = 6000 * 4000;
        const MP_45: u64 = 8192 * 5464;
        const MP_61: u64 = 9504 * 6336;
        const MP_102: u64 = 8736 * 11648;
        let all = [Gpu::Unified, Gpu::Discrete, Gpu::None];
        let roomy = [
            (16 * G, MP_24, all.as_slice()),
            (32 * G, MP_24, &all),
            (32 * G, MP_45, &all),
            (64 * G, MP_45, &all),
            (64 * G, MP_102, &[Gpu::Discrete, Gpu::None]),
            (128 * G, MP_102, &all),
        ];
        for (ram, pixels, gpus) in roomy {
            for &gpu in gpus {
                let (now, today) = kept(ram, pixels, gpu, Uses::NONE);
                assert_eq!(now, today, "{} GiB, {pixels} px, {gpu:?}", ram / G);
                assert!(today > 0);
            }
        }
        let detail = Uses {
            local_contrast: true,
            dehaze: true,
            ..Uses::NONE
        };
        // The owner's case: 102 MP on a 24 GB Mac.
        assert_eq!(kept(24 * G, MP_102, Gpu::Unified, Uses::NONE), (3, 3));
        assert_eq!(kept(24 * G, MP_102, Gpu::Unified, detail), (2, 3));
        assert_eq!(kept(24 * G, MP_102, Gpu::Discrete, detail), (3, 3));
        // On the CPU the Detail section keeps nothing more in memory
        // ([`the_cpu_keeps_no_more_for_the_detail_section`]).
        assert_eq!(
            kept(24 * G, MP_102, Gpu::None, detail),
            kept(24 * G, MP_102, Gpu::None, Uses::NONE)
        );
        // Smaller machines on unified memory.
        assert_eq!(kept(16 * G, MP_102, Gpu::Unified, Uses::NONE), (0, 2));
        assert_eq!(kept(16 * G, MP_61, Gpu::Unified, Uses::NONE), (4, 4));
        assert_eq!(kept(16 * G, MP_61, Gpu::Unified, detail), (2, 4));
        assert_eq!(kept(8 * G, MP_24, Gpu::Unified, Uses::NONE), (3, 3));
        assert_eq!(kept(8 * G, MP_45, Gpu::Unified, Uses::NONE), (0, 1));
        let (held, room) = COST.charged(MP_102, Gpu::Unified, Uses::NONE);
        let peak = crate::memory::BESIDE + held + room + 3 * MP_102 * 12;
        assert!(peak <= 16 * G, "{:.1} GiB", peak as f64 / G as f64);
        // A machine whose memory is not known keeps one; a shelf with no
        // machine keeps its budget whatever the frame.
        let mut one = Shelf::new(Budget::One);
        assert_eq!(one.size_for(MP_102, Gpu::Unified, Uses::NONE), 0);
        assert_eq!(one.room_for(MP_102 * 12), 1);
        let mut set = Shelf::new(Budget::Bytes(4 * G));
        set.size_for(MP_102, Gpu::Unified, Uses::NONE);
        assert_eq!(set.room_for(MP_102 * 12), 3);
    }

    /// On the CPU the window keeps the base and its developed picture,
    /// three floats a pixel each ([`super::base::window_steps`] keeps no
    /// picture before the sharpen without a device): what `COST`'s CPU
    /// figure counts, the developed picture its own under the default
    /// sharpen. Clarity and Dehaze make it its own as well, with the
    /// sharpen off or on, and keep nothing more.
    #[test]
    fn the_cpu_keeps_no_more_for_the_detail_section() {
        let frame = Arc::new(super::super::tests::aberrated_frame(200, 150));
        let px = 200 * 150;
        let kept = |clarity: f32, dehaze: f32, sharpen: bool| {
            let mut e = Edit::default();
            e.detail.clarity = clarity;
            e.detail.dehaze = dehaze;
            e.sharpen.enabled = sharpen;
            FrameKept::walked(&frame, &e, 0).kept.bytes()
        };
        let two = 2 * 12 * px;
        assert_eq!(kept(0.0, 0.0, true), two, "the default edit");
        for sharpen in [true, false] {
            assert_eq!(kept(0.3, 0.0, sharpen), two, "Clarity");
            assert_eq!(kept(0.0, 0.3, sharpen), two, "Dehaze");
            assert_eq!(kept(0.3, 0.3, sharpen), two, "both");
        }
        assert_eq!(kept(0.0, 0.0, false), 12 * px, "the base alone");
    }

    /// The budget shrunk below what the shelf holds lets the least
    /// recently left go first; grown again, nothing comes back, and
    /// the next frame left is kept.
    #[test]
    fn a_budget_shrunk_at_an_open_lets_the_oldest_go() {
        let edit = Edit::default();
        // A base as the shelf holds it, its working copies let go.
        let mut measure = Shelf::new(Budget::Bytes(G));
        measure.put(file("m"), base(&edit, 0, 32, 24), false);
        let one = measure.bytes();
        let small = 32 * 24;
        let (held, making) = COST.charged(small, Gpu::None, Uses::NONE);
        let machine = Machine {
            allowance: held + making + 3 * one,
        };
        let mut shelf = Shelf::on(Budget::Bytes(G), machine);
        assert_eq!(shelf.size_for(small, Gpu::None, Uses::NONE), 0);
        for name in ["a", "b", "c"] {
            shelf.put(file(name), base(&edit, 0, 32, 24), false);
        }
        assert_eq!(shelf.fit(), 0);
        // A frame the more by two bases' worth of cost.
        let larger = small + 2 * one / (COST.held_cpu + COST.making_cpu);
        assert_eq!(shelf.size_for(larger, Gpu::None, Uses::NONE), 2);
        let order: Vec<_> = shelf.held.iter().map(|s| s.file.path.clone()).collect();
        assert_eq!(order, [PathBuf::from("c")]);
        assert_eq!(shelf.size_for(small, Gpu::None, Uses::NONE), 0);
        assert_eq!(shelf.len(), 1);
        shelf.put(file("d"), base(&edit, 0, 32, 24), false);
        assert_eq!(shelf.fit(), 0);
        assert_eq!(shelf.len(), 2);
    }

    /// A base to be made asks the machine first: it is made where the
    /// open frame, the shelf, the base, and its making fit; where they
    /// do not, the bases a put would let go anyway go first, the least
    /// recently left first, but never one of a file kept; and where
    /// even that leaves too little, it is not made. A shelf with no
    /// machine always has room.
    #[test]
    fn a_base_to_be_made_asks_for_room_first() {
        let edit = Edit::default();
        let one = base(&edit, 0, 32, 24).bytes();
        let open = 100_000;
        let (held, _) = COST.charged(open, Gpu::Unified, Uses::NONE);
        let machine = Machine {
            allowance: held + 4 * one,
        };
        let mut shelf = Shelf::on(Budget::Bytes(G), machine);
        shelf.size_for(open, Gpu::Unified, Uses::NONE);
        shelf.budget = Budget::Bytes(G);
        let keep = |names: &[&str]| names.iter().map(PathBuf::from).collect::<Vec<_>>();
        // Room for four: one and its making of two fit beside nothing.
        assert_eq!(shelf.room_to_make(&file("n"), (one, 2 * one), &[]), Ok(0));
        shelf.put(file("a"), base(&edit, 0, 32, 24), false);
        shelf.put(file("b"), base(&edit, 0, 32, 24), false);
        // Beside two, a let go first.
        assert_eq!(
            shelf.room_to_make(&file("n"), (one, 2 * one), &keep(&["a"])),
            Err(Short {
                need: 3 * one,
                room: 2 * one
            }),
            "a is kept"
        );
        assert_eq!(shelf.len(), 2);
        assert_eq!(
            shelf.room_to_make(&file("n"), (one, 2 * one), &keep(&["b"])),
            Ok(1)
        );
        let order: Vec<_> = shelf.held.iter().map(|s| s.file.path.clone()).collect();
        assert_eq!(order, [PathBuf::from("b")]);
        // A file's own base going is no loss to it.
        assert_eq!(
            shelf.room_to_make(&file("b"), (one, 3 * one), &keep(&["b"])),
            Ok(1)
        );
        // More than the whole room is not made, and lets nothing go.
        shelf.put(file("c"), base(&edit, 0, 32, 24), false);
        assert_eq!(
            shelf.room_to_make(&file("n"), (one, 4 * one), &[]),
            Err(Short {
                need: 5 * one,
                room: 3 * one
            })
        );
        assert_eq!(shelf.len(), 1);
        let mut roomy = Shelf::new(Budget::Bytes(G));
        assert_eq!(roomy.room_to_make(&file("n"), (G, G), &[]), Ok(0));
    }

    /// While the remove's sessions are held beside the open frame on
    /// unified memory, a prefetch with no room left beside them makes
    /// nothing; once they are let go it makes again. Off unified memory
    /// what the remove holds is never counted.
    #[test]
    fn a_prefetch_makes_nothing_into_the_remove_s_held_memory() {
        let edit = Edit::default();
        let one = base(&edit, 0, 32, 24).bytes();
        let open = 100_000;
        let (held, _) = COST.charged(open, Gpu::Unified, Uses::NONE);
        let mut shelf = Shelf::on(
            Budget::Bytes(G),
            Machine {
                allowance: held + 4 * one,
            },
        );
        shelf.size_for(open, Gpu::Unified, Uses::NONE);
        let mut ai = crate::ai::Ai::for_test(greycard_ai::Store::at("no-store"), Vec::new());
        let mac = greycard_ai::remove::Machine {
            memory: Some(24 * G),
            unified: Some(true),
            source: None,
        };
        ai.set_remove_by_test(greycard_ai::Remove::for_test(Some(mac), true));
        assert_eq!(ai.held_beside(true), 0);
        ai.set_removes_ran_by_test(true);
        let remove = ai.held_beside(true);
        assert!(remove > 4 * one);
        // Off unified memory nothing is counted.
        assert_eq!(ai.held_beside(false), 0);
        shelf.set_beside(remove);
        assert!(shelf.room_to_make(&file("n"), (one, 2 * one), &[]).is_err());
        ai.set_removes_ran_by_test(false);
        shelf.set_beside(ai.held_beside(true));
        assert_eq!(shelf.room_to_make(&file("n"), (one, 2 * one), &[]), Ok(0));
    }

    /// A merge short of memory has the open frame's learned pair first,
    /// as a fill short of shared memory does, then the shelf's pairs and
    /// its bases, the oldest first, then the models' sessions; each only
    /// while it is still short. The open frame's base stays, and a move
    /// of the strength makes the pair again. A session on a card of its
    /// own stays, and what goes without coming free is not followed by
    /// the rest of the shelf.
    #[test]
    fn a_merge_lets_go_in_the_policy_s_order_and_no_more_than_it_is_short() {
        use super::super::merge_memory::{Ask, Held, Went, answer};
        use crate::ai::Ai;
        let input = crate::walk::Input::Raw(raw(32, 24));
        const HELD: u64 = 1 << 20;
        // The shelf's older frame with a pair of its own, and one without.
        let pair = paired(0.5).kept.pair_bytes();
        let plain = {
            let mut s = Shelf::new(Budget::Bytes(1 << 30));
            s.put(file("plain"), base(&warmer(), 0, 32, 24), false);
            s.bytes()
        };
        let whole = {
            let mut s = Shelf::new(Budget::Bytes(1 << 30));
            s.put(file("old"), paired(0.5), false);
            s.bytes()
        };
        let (old, all) = (whole - pair, pair + whole + plain);
        assert!(pair > 0 && old > 0 && plain > 0);
        let is = |pair, bases, shelf, sessions| Went {
            pair,
            bases,
            shelf,
            sessions,
        };
        for (what, short, moves, shared, want) in [
            ("fits", 0, true, true, is(0, 0, 0, false)),
            ("a byte", 1, true, true, is(pair, 0, 0, false)),
            ("the pair", pair, true, true, is(pair, 0, 0, false)),
            ("over it", pair + 1, true, true, is(pair, 0, pair, false)),
            (
                "over the pairs",
                2 * pair + 1,
                true,
                true,
                is(pair, 1, whole, false),
            ),
            ("all", all, true, true, is(pair, 2, whole + plain, false)),
            (
                "over all",
                all + 1,
                true,
                true,
                is(pair, 2, whole + plain, true),
            ),
            (
                "on a card",
                all + 1,
                true,
                false,
                is(pair, 2, whole + plain, false),
            ),
            (
                "kept by the allocator",
                1,
                false,
                false,
                is(pair, 0, pair, false),
            ),
        ] {
            let mut open = cpu_points(FrameKept::walked_with(
                &input,
                &learned(0.5),
                0,
                &mut Network,
            ));
            let image = open.image.clone();
            let mut shelf = Shelf::new(Budget::Bytes(1 << 30));
            shelf.put(file("old"), paired(0.5), false);
            shelf.put(file("plain"), base(&warmer(), 0, 32, 24), false);
            let mut ai = Ai::for_test(
                greycard_ai::Store::at("no-store"),
                vec![greycard_ai::Provider::WebGpu, greycard_ai::Provider::Cpu],
            );
            ai.freed_by_test = HELD;
            let (mut a, mut b, mut c) = (None, None, None);
            let needs = 10 * HELD;
            let (ask, heard) = Ask::by_test(needs, 1, move |went| {
                Some(needs - short + if moves { went } else { 0 })
            });
            answer(
                ask,
                Held {
                    base: Some(&mut open),
                    shelf: Some(&mut shelf),
                    open: Some(std::path::Path::new("open")),
                    models: Some((&mut ai, [&mut a, &mut b, &mut c])),
                    shared,
                },
            );
            assert_eq!(heard.try_recv(), Ok(want), "{what}");
            assert_eq!(shelf.bytes(), whole + plain - want.shelf, "{what}");
            assert_eq!(ai.freed_by_test, if want.sessions { 0 } else { HELD });
            // The open frame draws from the same base.
            assert!(open.kept.holds(Keep::Base), "{what}");
            assert!(Arc::ptr_eq(&open.image, &image), "{what}");
            assert_eq!(open.kept.holds(Keep::Pair), want.pair == 0, "{what}");
            move_strength(&mut open, &input, 0.3);
            // Held to what is left until the merge is over.
            assert!(!shelf.put(file("more"), base(&Edit::default(), 0, 96, 64), false));
            shelf.hold_no_more();
            assert!(shelf.put(file("more"), base(&Edit::default(), 0, 96, 64), false));
        }
    }

    /// Where the allocator keeps what is freed, the shelf goes only as far
    /// as shows it. A system that says what is free in coarse steps, as a
    /// Mac does, is not taken for one: the shelf goes on until it shows.
    #[test]
    fn a_merge_does_not_empty_the_shelf_where_nothing_comes_free() {
        use super::super::merge_memory::{Ask, Held, answer};
        let one = {
            let mut s = Shelf::new(Budget::Bytes(1 << 30));
            s.put(file("0"), base(&warmer(), 0, 32, 24), false);
            s.bytes()
        };
        let coarse = |went: u64| went / (one * 3 / 2) * (one * 3 / 2);
        let needs = 100 * one;
        type Seen<'a> = &'a (dyn Fn(u64) -> u64 + Sync);
        let nothing: Seen = &|_| 0;
        let all: Seen = &|went| went;
        let steps: Seen = &coarse;
        for (what, short, seen, goes) in [
            ("kept", 4 * one, nothing, 2),
            ("kept, little short", 1, nothing, 2),
            ("comes free", 4 * one, all, 4),
            ("in steps", one, steps, 2),
            ("in steps, more short", 3 * one, steps, 4),
        ] {
            let mut shelf = Shelf::new(Budget::Bytes(1 << 30));
            for k in 0..5 {
                shelf.put(file(&k.to_string()), base(&warmer(), 0, 32, 24), false);
            }
            let says: Vec<u64> = (0..=5).map(|k| needs - short + seen(k * one)).collect();
            let (ask, heard) = Ask::by_test(needs, 2 * one, move |went| {
                Some(says[(went / one) as usize])
            });
            answer(
                ask,
                Held {
                    base: None,
                    shelf: Some(&mut shelf),
                    open: None,
                    models: None,
                    shared: false,
                },
            );
            assert_eq!(heard.try_recv().unwrap().bases, goes, "{what}");
            assert_eq!(shelf.len(), 5 - goes, "{what}");
        }
    }
}
