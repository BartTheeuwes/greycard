//! Import from a card: every frame copied to the destination under
//! its new name, read back and checked against the card by a hash of
//! the whole file, then copied again to a backup folder if one is
//! asked for, and given a preset.
//!
//! Nothing here is written on the card or deleted from it, and no
//! destination or backup on the card is taken (see [`card_root`]). A
//! file is written under a temporary name of its own in its own
//! destination folder and given its name only once its copy reads back
//! the same as the card's bytes did, by a rename that never replaces a
//! file, so a stop, a full disk or a dying card never leaves a
//! half-written file under a real name. The temporary is in the
//! destination folder and not a temp directory because a rename across
//! drives is a copy (and on Windows an error). A name that is there
//! already is never written over.
//!
//! No window here: the sheet (`panel::import`) and `--import` both
//! run it on a thread of their own and hear its progress through a
//! callback.

use crate::export_name::modified_day;
use crate::naming::{self, Day, Fields};
use crate::tr;
use anyhow::{Context, Result, bail};
use greycard_edit::{Placement, Preset};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// What an import is asked to do.
#[derive(Debug, Clone)]
pub struct Options {
    /// The card's folder (its `DCIM`, or anything under it), walked
    /// whole.
    pub source: PathBuf,
    pub destination: PathBuf,
    /// The folders under the destination, a [`naming`] pattern;
    /// empty for the destination itself.
    pub subfolder: String,
    /// The file's name before its extension, a [`naming`] pattern.
    pub name: String,
    /// Laid over each frame as one history step, "Preset: X".
    pub preset: Option<Preset>,
    /// What a raw with no edit starts from by the settings: the root
    /// the preset's step goes on.
    pub fresh: greycard_edit_io::on_disk::Fresh,
    /// A second copy of every file, under the same folders and names.
    pub backup: Option<PathBuf>,
    /// The library index to ask whether a file is imported already.
    pub library: Option<PathBuf>,
    /// Compare a frame already there with the card byte for byte,
    /// rather than by its size and its first and last 64 KiB (see
    /// [`same_bytes`]). Off by default, since it reads the whole card
    /// again on a re-run.
    pub verify: bool,
    /// Where a preset's sidecar is written, as the Settings sheet
    /// says (§153); none when the run writes no sidecars, and then no
    /// preset is laid.
    pub placement: Option<Placement>,
    /// The camera profiles the profile folder holds, for the preset's
    /// fit check: a profile made for another body is left off (§162).
    pub profiles: Vec<greycard_edit::camera::Entry>,
}

/// A frame on the card and the files that go with it: a raw's XMP
/// and the camera's JPEG of the same name.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub file: PathBuf,
    pub companions: Vec<PathBuf>,
}

/// What a card holds.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scan {
    pub items: Vec<Item>,
    /// Files left on the card: ones the editor does not open (a
    /// video, the camera's own catalog) and XMPs with no frame.
    pub left: Vec<PathBuf>,
    /// Folders under the source that could not be read, and so were
    /// passed over with whatever is in them.
    pub unreadable: usize,
    /// Each frame's day: at first its file's modification time, read
    /// from the walk's own listing, and once the frame is read
    /// ([`Scan::take_read`]) the day its date folder gets. The two
    /// differ on a frame shot across a time zone or a change of clocks,
    /// or a folder copied with new times, so the second is the one an
    /// import decides by.
    pub days: HashMap<PathBuf, chrono::NaiveDate>,
    /// The frames whose day in `days` is their date folder's.
    pub dated: HashSet<PathBuf>,
    /// What [`read_frame`] read of each frame read so far, which the
    /// import names it by rather than read it again. Shared, since the
    /// sheet takes a narrowed copy of the scan at every keystroke.
    pub reads: std::sync::Arc<HashMap<PathBuf, FrameRead>>,
}

/// A frame's tokens, its `{seq}` aside, and its probe when it reads:
/// what [`probe_file`] makes of it.
pub type FrameRead = (Fields, Option<greycard_core::decode::Probe>);

/// Read `frame` as the import names it: [`probe_file`].
pub fn read_frame(frame: &Path) -> FrameRead {
    probe_file(frame, 1)
}

/// The date of a [`Day`].
fn date_of(d: &Day) -> chrono::NaiveDate {
    chrono::NaiveDate::from_ymd_opt(d.year, d.month, d.day)
        .unwrap_or_else(|| chrono::Local::now().date_naive())
}

impl Scan {
    /// Every file that would be copied, companions included.
    pub fn files(&self) -> usize {
        self.items.iter().map(|i| 1 + i.companions.len()).sum()
    }

    /// What [`read_frame`] read of `frame`: its day is its date
    /// folder's, and the import names it from this.
    pub fn take_read(&mut self, frame: &Path, read: FrameRead) {
        self.days.insert(frame.to_path_buf(), date_of(&read.0.day));
        self.dated.insert(frame.to_path_buf());
        std::sync::Arc::make_mut(&mut self.reads).insert(frame.to_path_buf(), read);
    }

    /// The frames whose day is not yet their date folder's, in order.
    pub fn undated(&self) -> Vec<PathBuf> {
        self.items
            .iter()
            .filter(|i| !self.dated.contains(&i.file))
            .map(|i| i.file.clone())
            .collect()
    }

    /// Read the day of every frame not yet dated, `each` hearing each
    /// as it goes; false when `stop` ended it first.
    pub fn date_all(
        &mut self,
        stop: &dyn Fn() -> bool,
        mut each: impl FnMut(usize, usize, &Path),
    ) -> bool {
        let undated = self.undated();
        for (i, file) in undated.iter().enumerate() {
            if stop() {
                return false;
            }
            each(i, undated.len(), file);
            self.take_read(file, read_frame(file));
        }
        true
    }

    /// The day `item` is listed under: its file's, today for one whose
    /// time could not be read, as [`modified_day`] takes it.
    pub fn day_of(&self, item: &Item) -> chrono::NaiveDate {
        self.days
            .get(&item.file)
            .copied()
            .unwrap_or_else(|| chrono::Local::now().date_naive())
    }

    /// The days the frames of `kinds` were taken on, each with its
    /// count of frames, the earliest first.
    pub fn days(&self, kinds: Kinds) -> Vec<(chrono::NaiveDate, usize)> {
        let mut days: BTreeMap<chrono::NaiveDate, usize> = BTreeMap::new();
        for item in self.items.iter().filter(|i| kinds.takes(&i.file)) {
            *days.entry(self.day_of(item)).or_default() += 1;
        }
        days.into_iter().collect()
    }

    /// What `choice` takes of the scan: the frames of its kinds and
    /// days, with only their companions of its kinds. What it leaves
    /// joins [`Scan::left`], so the counts, the duplicate check, the
    /// total and the copy all see the one list. A raw and its JPEG are
    /// one frame on one day (the raw's), never split by the day.
    pub fn chosen(&self, choice: &Choice) -> Scan {
        let mut out = Scan {
            items: Vec::with_capacity(self.items.len()),
            left: self.left.clone(),
            unreadable: self.unreadable,
            days: self.days.clone(),
            dated: self.dated.clone(),
            reads: self.reads.clone(),
        };
        for item in &self.items {
            if !choice.kinds.takes(&item.file) || choice.days_out.contains(&self.day_of(item)) {
                out.left.push(item.file.clone());
                out.left.extend(item.companions.iter().cloned());
                continue;
            }
            let (taken, left): (Vec<PathBuf>, Vec<PathBuf>) = item
                .companions
                .iter()
                .cloned()
                .partition(|c| choice.kinds.takes_companion(c));
            out.left.extend(left);
            out.items.push(Item {
                file: item.file.clone(),
                companions: taken,
            });
        }
        out.left.sort();
        out
    }
}

/// Which files of the card an import takes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Kinds {
    /// Every frame, a raw's JPEG with it.
    #[default]
    All,
    /// The raws, with their XMPs; the camera's JPEGs and a JPEG-only
    /// frame stay on the card.
    Raws,
}

impl Kinds {
    /// The sheet's and the settings' keys for them.
    pub const ALL: &str = "All";
    pub const RAWS: &str = "Raws";

    /// The kinds a key names; All for any other.
    pub fn from_key(key: &str) -> Self {
        if key == Self::RAWS {
            Self::Raws
        } else {
            Self::All
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::All => Self::ALL,
            Self::Raws => Self::RAWS,
        }
    }

    /// Whether a frame of this file is taken.
    pub fn takes(self, frame: &Path) -> bool {
        match self {
            Self::All => true,
            Self::Raws => greycard_core::decode::is_raw_path(frame),
        }
    }

    /// Whether a companion of a taken frame goes with it: with Raws,
    /// not the camera's JPEG, nor the XMP written for that JPEG
    /// (`IMG.JPG.xmp`), which would land with no picture beside it.
    pub fn takes_companion(self, companion: &Path) -> bool {
        match self {
            Self::All => true,
            Self::Raws => {
                let of_picture = |p: &Path| greycard_core::picture::is_picture_path(p);
                !of_picture(companion)
                    && !(extension_is(companion, "xmp")
                        && of_picture(&companion.with_extension("")))
            }
        }
    }
}

/// What the sheet asks an import to take of a card: its kinds, and the
/// days left out.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Choice {
    pub kinds: Kinds,
    pub days_out: std::collections::BTreeSet<chrono::NaiveDate>,
}

fn extension_is(p: &Path, want: &str) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(want))
}

fn name_of(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn stem_of(p: &Path) -> String {
    p.file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Every file under `dir`, walked depth first, hidden files and
/// folders left out (the Mac's `._` shadows, a `.greycard` folder).
/// A symbolic link is not followed, to a folder or to a file: a link
/// out of the destination would make the card's own files look
/// imported, and a link back up a card's tree would list its frames
/// over and over. A camera writes none. A folder reached twice (a
/// bind mount, a Windows junction) is walked once, by its canonical
/// path. A folder under `dir` that cannot be read is passed over and
/// counted, the count returned; `dir` itself not read is the error.
/// Each file goes to `file` with its listing's entry.
fn walk(dir: &Path, file: &mut dyn FnMut(PathBuf, &std::fs::DirEntry)) -> std::io::Result<usize> {
    let mut w = Walker::new(&|| false);
    w.walk(dir, file)?;
    Ok(w.unreadable)
}

/// One walk of [`walk`]'s, which `stop` ends between any two entries:
/// a share that answers each folder in a second must not hold Stop up
/// for the whole tree.
struct Walker<'a> {
    stop: &'a dyn Fn() -> bool,
    seen: HashSet<PathBuf>,
    unreadable: usize,
    /// Folders read, and files handed over.
    folders: usize,
    files: usize,
    /// Whether `stop` ended it.
    stopped: bool,
    /// What to name in the log while it goes, and when it last spoke.
    say: Option<(PathBuf, std::time::Instant)>,
}

/// How often a walk that is still going says so in the log.
const WALK_SAYS_EVERY: std::time::Duration = std::time::Duration::from_secs(5);

impl<'a> Walker<'a> {
    fn new(stop: &'a dyn Fn() -> bool) -> Self {
        Self {
            stop,
            seen: HashSet::new(),
            unreadable: 0,
            folders: 0,
            files: 0,
            stopped: false,
            say: None,
        }
    }

    /// Each file under `dir` to `file`, with its listing's entry: on
    /// Windows its size came with the listing, so asking it costs no
    /// trip to a share. Only `dir` is made canonical; a folder under it
    /// is its parent's canonical path and its name, links not being
    /// followed, so no folder costs a second round trip.
    fn walk(
        &mut self,
        dir: &Path,
        file: &mut dyn FnMut(PathBuf, &std::fs::DirEntry),
    ) -> std::io::Result<()> {
        let canonical = dunce::canonicalize(dir)?;
        self.walk_from(dir, canonical, file)
    }

    fn walk_from(
        &mut self,
        dir: &Path,
        canonical: PathBuf,
        file: &mut dyn FnMut(PathBuf, &std::fs::DirEntry),
    ) -> std::io::Result<()> {
        if !self.seen.insert(canonical.clone()) || self.halted() {
            return Ok(());
        }
        let mut entries = Vec::new();
        for e in std::fs::read_dir(dir)? {
            if self.halted() {
                return Ok(());
            }
            if let Ok(e) = e
                && !e.file_name().to_string_lossy().starts_with('.')
            {
                entries.push(e);
            }
        }
        self.folders += 1;
        self.tell();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            if self.halted() {
                return Ok(());
            }
            let path = e.path();
            match e.file_type() {
                Ok(t) if t.is_symlink() => {
                    tracing::debug!("import: {} is a link, not followed", path.display());
                }
                // Another program's package (an Apple Photos library on
                // the disk) holds that program's pictures, not frames to
                // take.
                Ok(t) if t.is_dir() && greycard_core::decode::is_package(&path) => {
                    tracing::debug!("import: {} is a package, not gone into", path.display());
                }
                Ok(t) if t.is_dir() => {
                    let below = canonical.join(e.file_name());
                    if let Err(e) = self.walk_from(&path, below, file) {
                        tracing::warn!("import: {} not read: {e}", path.display());
                        self.unreadable += 1;
                    }
                }
                Ok(t) if t.is_file() => {
                    self.files += 1;
                    file(path, &e);
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Whether `stop` asked, noted once it has.
    fn halted(&mut self) -> bool {
        self.stopped = self.stopped || (self.stop)();
        self.stopped
    }

    /// A line in the log every [`WALK_SAYS_EVERY`] while it goes.
    fn tell(&mut self) {
        if let Some((root, last)) = &mut self.say
            && last.elapsed() >= WALK_SAYS_EVERY
        {
            *last = std::time::Instant::now();
            tracing::info!(
                "import: looking over {}: {} folders, {} files so far",
                root.display(),
                self.folders,
                self.files
            );
        }
    }
}

/// How many folders are under `dir`, at any depth, as [`walk`] goes
/// through them: hidden ones, packages, and links left out, a folder reached
/// twice counted once. One that cannot be read counts, and nothing
/// under it.
pub fn subfolders(dir: &Path) -> usize {
    fn count(dir: &Path, seen: &mut HashSet<PathBuf>) -> usize {
        let Ok(canonical) = dunce::canonicalize(dir) else {
            return 0;
        };
        if !seen.insert(canonical) {
            return 0;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return 0;
        };
        entries
            .filter_map(|e| e.ok())
            .filter(|e| !greycard_core::decode::is_passed_over(Path::new(&e.file_name())))
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| 1 + count(&e.path(), seen))
            .sum()
    }
    count(dir, &mut HashSet::new())
}

/// The frames under `source`, in the order the camera numbered them
/// (by path: `100CANON` before `101CANON`, `IMG_0001` before
/// `IMG_0002`), each raw with its companions. A picture with a raw of
/// the same name in its folder is the camera's JPEG of that raw and
/// goes along with it; a picture with no raw is a frame of its own,
/// as a JPEG-only camera writes them. An XMP goes with the frame it
/// names, `IMG.xmp` or `IMG.CR3.xmp` (or `IMG.JPG.xmp`, with the JPEG
/// or the raw that takes it), and is left when there is none.
/// Two raws of one stem in one folder (`DSCF0001.RAF` and a
/// `DSCF0001.DNG` made from it) are two frames, and the companions of
/// that stem go with the one the browser pairs the camera's JPEG with
/// (`greycard_library::pairs`): the camera's own format before a DNG.
pub fn scan(source: &Path) -> Result<Scan> {
    anyhow::ensure!(source.is_dir(), tr!("{} is not a folder", source.display()));
    let mut files = Vec::new();
    // Each file's time from its listing as the walk goes: a stat of an
    // entry already listed (on Windows, the listing's own), no read of
    // the file and no second walk.
    let mut modified: HashMap<PathBuf, std::time::SystemTime> = HashMap::new();
    let unreadable = walk(source, &mut |path, entry| {
        if let Ok(t) = entry.metadata().and_then(|m| m.modified()) {
            modified.insert(path.clone(), t);
        }
        files.push(path);
    })
    .with_context(|| tr!("reading {}", source.display()))?;
    files.sort();
    let key = |p: &Path| (p.parent().map(Path::to_path_buf), stem_of(p).to_lowercase());
    let whole = |p: &Path| (p.parent().map(Path::to_path_buf), name_of(p).to_lowercase());
    // The raws by folder and stem: they take the companions. The
    // frames, a lone picture's too, by their whole names: an XMP that
    // names one (`P1.ORI.xmp` beside `P1.ORF`) is that frame's.
    let mut raws: HashMap<(Option<PathBuf>, String), usize> = HashMap::new();
    let mut by_name: HashMap<(Option<PathBuf>, String), usize> = HashMap::new();
    let mut items: Vec<Item> = Vec::new();
    for f in files
        .iter()
        .filter(|f| greycard_core::decode::is_raw_path(f))
    {
        let at = items.len();
        by_name.insert(whole(f), at);
        // An `.ORI` takes nothing by its stem: the JPEG and the short
        // XMP are its `.ORF`'s, or not a raw's.
        if !greycard_core::decode::always_yields(f) {
            raws.entry(key(f))
                .and_modify(|best| {
                    let rank = greycard_library::pairs::raw_rank;
                    if rank(f) < rank(&items[*best].file) {
                        *best = at;
                    }
                })
                .or_insert(at);
        }
        items.push(Item {
            file: f.clone(),
            companions: Vec::new(),
        });
    }
    let mut left = Vec::new();
    let mut xmps = Vec::new();
    for f in &files {
        if greycard_core::decode::is_raw_path(f) {
            continue;
        }
        if extension_is(f, "xmp") {
            xmps.push(f);
            continue;
        }
        match raws.get(&key(f)).copied() {
            Some(i) if greycard_core::picture::is_picture_path(f) => {
                items[i].companions.push(f.clone())
            }
            None if greycard_core::picture::is_picture_path(f) => {
                by_name.insert(whole(f), items.len());
                items.push(Item {
                    file: f.clone(),
                    companions: Vec::new(),
                });
            }
            _ => left.push(f.clone()),
        }
    }
    // An XMP goes with the frame its whole name names (`IMG.CR3.xmp`,
    // a lone `IMG.JPG.xmp`), else with its stem's raw: `IMG.xmp`; the
    // `IMG.JPG.xmp` darktable writes for a raw's JPEG, which goes where
    // the JPEG goes; and one named for a raw that is not there
    // (`X.CR2.xmp` beside `X.DNG`).
    for f in xmps {
        let inner = f.with_extension("");
        let owner = by_name.get(&whole(&inner)).copied().or_else(|| {
            let named = greycard_core::picture::is_picture_path(&inner)
                || greycard_core::decode::is_raw_path(&inner);
            raws.get(&key(if named { &inner } else { f })).copied()
        });
        match owner {
            Some(i) => items[i].companions.push(f.clone()),
            None => left.push(f.clone()),
        }
    }
    // In the order they were found, the path's.
    for item in &mut items {
        item.companions.sort();
    }
    left.sort();
    // Lone pictures joined the list after the raws; the camera's order
    // is the path's.
    items.sort_by(|a, b| a.file.cmp(&b.file));
    let days = items
        .iter()
        .filter_map(|i| {
            let when: chrono::DateTime<chrono::Local> = (*modified.get(&i.file)?).into();
            Some((i.file.clone(), when.date_naive()))
        })
        .collect();
    Ok(Scan {
        items,
        left,
        unreadable,
        days,
        dated: HashSet::new(),
        reads: Default::default(),
    })
}

/// The tokens' values for `file`, the `seq`th frame of the run: the
/// day and the camera from its EXIF, the day from its modification
/// time when the EXIF has none. A file the probe cannot read (or that
/// makes the decoder give up) is named from its modification time and
/// no camera, and still imported.
pub fn fields_of(file: &Path, seq: usize) -> Fields {
    probe_file(file, seq).0
}

/// The files [`probe_file`] read, for a test that counts its own.
#[cfg(test)]
static PROBED: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// How many files under `dir` [`probe_file`] has read.
#[cfg(test)]
fn probed_under(dir: &Path) -> usize {
    PROBED
        .lock()
        .unwrap()
        .iter()
        .filter(|p| p.starts_with(dir))
        .count()
}

/// [`fields_of`], and the probe when the file reads, for the preset's
/// camera-profile check.
pub fn probe_file(file: &Path, seq: usize) -> (Fields, Option<greycard_core::decode::Probe>) {
    #[cfg(test)]
    PROBED.lock().unwrap().push(file.to_path_buf());
    let probed = std::panic::catch_unwind(|| {
        if greycard_core::picture::is_picture_path(file) {
            greycard_core::picture::probe_path(file)
        } else {
            // From the pieces of the file its metadata is in, as the
            // library's index reads them, the same answers as the whole
            // file's: under 300 KB a raw of the samples (an ORF's 1.2
            // MB), where the whole was 17 to 107 MB; so the sheet can
            // read a card's days without reading the card.
            greycard_core::decode::probe_pieces_counted(file).map(|(p, _)| p)
        }
    });
    let (taken, milliseconds, camera, body) = match probed {
        Ok(Ok(p)) => (
            p.taken.as_deref().and_then(Day::from_exif),
            p.milliseconds.unwrap_or(0),
            greycard_core::raw::camera_name(&p.make, &p.model),
            Some(p),
        ),
        _ => (None, 0, String::new(), None),
    };
    let day = taken.unwrap_or_else(|| modified_day(file));
    let fields = Fields {
        day,
        milliseconds: if taken.is_some() { milliseconds } else { 0 },
        name: stem_of(file),
        camera,
        seq,
        total: 0,
        date_seq: 1,
        folder: String::new(),
        title: String::new(),
    };
    (fields, body)
}

/// The global counter file: it belongs to greycard on this computer,
/// not to a destination, so another import job or destination continues
/// the same count for a capture date.
/// Under greycard's data folder as the library finds its own
/// ([`greycard_library::Library::data_dir`]).
fn date_sequence_path() -> Result<PathBuf> {
    let data = greycard_library::Library::data_dir().context("finding greycard's data folder")?;
    Ok(data.join("import-sequences").join("counters.json"))
}

/// A capture date's key excludes the time, so every frame from the
/// same day shares one counter.
fn date_key(day: Day) -> String {
    format!("{:04}-{:02}-{:02}", day.year, day.month, day.day)
}

/// Lock a separate, stable file: replacing the counter file itself
/// must not let another process acquire a lock on its replacement.
fn with_sequence_lock<T>(path: &Path, work: impl FnOnce() -> Result<T>) -> Result<T> {
    let parent = path
        .parent()
        .context("the sequence file has no parent folder")?;
    std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    let lock_path = path.with_extension("json.lock");
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .with_context(|| format!("opening {}", lock_path.display()))?;
    lock.lock()
        .with_context(|| format!("locking {}", lock_path.display()))?;
    work()
}

/// A missing file starts fresh; an unreadable or malformed file must
/// stop the import rather than reuse numbers.
fn read_date_sequences(path: &Path) -> Result<BTreeMap<String, u64>> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .with_context(|| format!("reading date sequences from {}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

/// Replace the counters whole ([`greycard_edit::replace_synced`]): a
/// crash leaves the old file or the new one, never half of one.
fn write_date_sequences(path: &Path, sequences: &BTreeMap<String, u64>) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(sequences).context("encoding date sequences")?;
    greycard_edit::replace_synced(path, &bytes)
        .with_context(|| format!("replacing {}", path.display()))
}

/// The value after `day`'s last one in `sequences`.
fn next_date_sequence_in(sequences: &BTreeMap<String, u64>, day: Day) -> Result<u64> {
    sequences
        .get(&date_key(day))
        .copied()
        .unwrap_or_default()
        .checked_add(1)
        .context("the date sequence is exhausted")
}

/// Reserve the next value under the lock, or look at it without
/// reserving for a preview. A preview can change before import starts.
fn date_sequence_at(path: &Path, day: Day, reserve: bool) -> Result<u64> {
    if !reserve {
        // The file is only ever replaced whole, so a read without the
        // lock sees the counters before a reservation or after it,
        // never half of one, and the preview never waits on another
        // greycard's import.
        return next_date_sequence_in(&read_date_sequences(path)?, day);
    }
    with_sequence_lock(path, || {
        let mut sequences = read_date_sequences(path)?;
        let next = next_date_sequence_in(&sequences, day)?;
        sequences.insert(date_key(day), next);
        write_date_sequences(path, &sequences)?;
        Ok(next)
    })
}

/// The test path isolates counters; an ordinary import uses the
/// computer's shared counters. What went wrong, the file and the step,
/// goes to the log; the import's line says only that the count failed.
fn reserve_date_sequence(path: Option<&Path>, day: Day) -> Result<u64> {
    let reserved = match path {
        Some(path) => date_sequence_at(path, day, true),
        None => date_sequence_path().and_then(|path| date_sequence_at(&path, day, true)),
    };
    reserved.map_err(|e| {
        tracing::warn!("import: the date sequence for {}: {e:#}", date_key(day));
        anyhow::anyhow!(tr!("the date sequence counter could not be read or saved"))
    })
}

/// The next global `{date-seq}` value for the preview, not a reservation.
pub fn next_date_sequence(day: Day) -> Result<u64> {
    date_sequence_at(&date_sequence_path()?, day, false)
}

/// Where a frame goes, relative to the destination: its folders and
/// its name. The folder part is the backup's as well.
pub fn relative(opts: &Options, file: &Path, fields: &Fields) -> Result<PathBuf> {
    relative_within(opts, file, fields, 0)
}

/// [`relative`], the name leaving `reserve` bytes free for a companion's
/// longer tail (see [`naming::file_name_within`]).
fn relative_within(
    opts: &Options,
    file: &Path,
    fields: &Fields,
    reserve: usize,
) -> Result<PathBuf> {
    let folders = naming::folders(&opts.subfolder, fields)?;
    let extension = file
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_default();
    let name = naming::file_name_within(&opts.name, fields, &extension, reserve)?;
    let mut rel = PathBuf::new();
    for f in folders {
        rel.push(f);
    }
    rel.push(name);
    Ok(rel)
}

/// What a companion is called beside its frame's new name: the new
/// stem and whatever followed the old stem, so `IMG_0001.JPG` beside
/// `IMG_0001.CR3` renamed `2026-0001.CR3` is `2026-0001.JPG`, and
/// `IMG_0001.CR3.xmp` is `2026-0001.CR3.xmp`.
pub fn companion_name(frame: &Path, new_frame: &Path, companion: &Path) -> String {
    let old_stem = stem_of(frame);
    let new_stem = stem_of(new_frame);
    let name = name_of(companion);
    let tail = name.get(old_stem.len()..).unwrap_or_default();
    naming::with_tail(&new_stem, tail)
}

/// How many bytes longer than the frame's own extension its longest
/// companion's tail is (`.CR3.xmp` against `.CR3`): room kept free in
/// the frame's name so the companion's name keeps the frame's stem.
fn companion_reserve(item: &Item) -> usize {
    let stem = stem_of(&item.file).len();
    let own = item
        .file
        .extension()
        .map_or(0, |e| e.to_string_lossy().len() + 1);
    item.companions
        .iter()
        .map(|c| name_of(c).len().saturating_sub(stem))
        .max()
        .unwrap_or(0)
        .saturating_sub(own)
}

/// `path` with `-n` before its extension, the name kept within
/// [`naming::LONGEST`] less `reserve` however long it was.
fn numbered(path: &Path, n: usize, reserve: usize) -> PathBuf {
    let tail = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let suffix = format!("-{n}");
    let room = naming::LONGEST.saturating_sub(tail.len() + suffix.len() + reserve);
    let stem = naming::with_tail(&stem_of(path), "");
    let mut cut = room.min(stem.len());
    while !stem.is_char_boundary(cut) {
        cut -= 1;
    }
    path.with_file_name(format!("{}{suffix}{tail}", &stem[..cut]))
}

/// A stop heard while a frame was checked against what is there,
/// before any of it was copied: the run stops rather than fails.
#[derive(Debug)]
struct Stopped;

impl std::fmt::Display for Stopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("import stopped")
    }
}

impl std::error::Error for Stopped {}

/// Stop after the frame in hand.
#[derive(Debug, Default)]
pub struct Job {
    canceled: AtomicBool,
}

impl Job {
    pub fn cancel(&self) {
        self.canceled.store(true, Ordering::SeqCst);
    }
    pub fn is_canceled(&self) -> bool {
        self.canceled.load(Ordering::SeqCst)
    }
}

/// What an import came to.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Report {
    /// Frames on the card.
    pub total: usize,
    /// Frames copied and verified.
    pub frames: usize,
    /// Files copied and verified, companions included; and their bytes.
    pub files: usize,
    pub bytes: u64,
    /// Files copied to the backup and verified there.
    pub backed_up: usize,
    /// Frames already imported: the same bytes under the destination,
    /// or a file the library holds with the same bytes.
    pub already: usize,
    /// Frames whose name was another file's, given `-1` instead.
    pub renamed: usize,
    /// Companions not copied because their name was another file's.
    pub companions_left: usize,
    /// Frames given the preset, and frames the preset's camera
    /// profile was left off because it was made for another body.
    pub preset: usize,
    pub profile_left_off: usize,
    /// Frames whose edit came from the Lightroom XMP beside them.
    pub lightroom: usize,
    /// Of them, those whose crop reaches past the picture's edge with
    /// Past the edge on, as Lightroom had it: black there on export.
    pub past_edge: usize,
    /// The stop was asked for before the last frame.
    pub canceled: bool,
    /// The file that stopped the import, and why.
    pub error: Option<(PathBuf, String)>,
    pub seconds: f64,
    /// The folders written to and how many frames each took, in the
    /// order they were first written.
    pub folders: Vec<(PathBuf, usize)>,
    /// Folders under the source the scan could not read: frames there
    /// were not reached, so the import is not whole however the rest
    /// went (`Scan::unreadable`).
    pub unreadable: usize,
    /// The frames the days left out, said when the days read as the
    /// import began moved a frame into a day left out or out of one, so
    /// the count pressed was not the count taken.
    pub left_by_day: Option<usize>,
}

impl Report {
    /// The folder that took the most frames: the one to open.
    pub fn main_folder(&self) -> Option<&Path> {
        let most = self.folders.iter().map(|(_, n)| *n).max()?;
        self.folders
            .iter()
            .find(|(_, n)| *n == most)
            .map(|(f, _)| f.as_path())
    }

    fn landed_in(&mut self, folder: &Path) {
        match self.folders.iter_mut().find(|(f, _)| f == folder) {
            Some((_, n)) => *n += 1,
            None => self.folders.push((folder.to_path_buf(), 1)),
        }
    }

    /// Megabytes a second read off the card and written.
    pub fn rate(&self) -> f64 {
        if self.seconds > 0.0 {
            self.bytes as f64 / 1e6 / self.seconds
        } else {
            0.0
        }
    }

    /// The status line's words once it is done.
    pub fn line(&self, destination: &Path) -> String {
        let mut s = if self.canceled {
            tr!(
                "import stopped: {done} of {n} frame imported"
                    | "import stopped: {done} of {n} frames imported" % self.total,
                done = self.frames
            )
        } else if self.error.is_some() {
            tr!(
                "import failed after {done} of {n} frame"
                    | "import failed after {done} of {n} frames" % self.total,
                done = self.frames
            )
        } else {
            tr!("imported {n} frame" | "imported {n} frames" % self.frames)
        };
        s.push_str(&tr!(" to {}", destination.display()));
        if self.bytes > 0 {
            s.push_str(&tr!(
                " ({} MB at {} MB/s)",
                format!("{:.0}", self.bytes as f64 / 1e6),
                format!("{:.0}", self.rate())
            ));
        }
        if self.backed_up > 0 {
            s.push_str(&tr!(", {} backed up", self.backed_up));
        }
        if self.already > 0 {
            s.push_str(&tr!(", {} already there", self.already));
        }
        if self.lightroom > 0 {
            s.push_str(&tr!(", {} with a Lightroom edit", self.lightroom));
        }
        if self.past_edge > 0 {
            s.push_str(&tr!(", {n} crop reaches past the picture's edge"
                | ", {n} crops reach past the picture's edge" % self.past_edge));
        }
        if let Some(n) = self.left_by_day {
            s.push_str(&tr!(
                ", {n} frame left out by its day" | ", {n} frames left out by their days" % n
            ));
        }
        if self.renamed > 0 {
            s.push_str(&tr!(
                ", {} renamed with -1 (the name was another file's)",
                self.renamed
            ));
        }
        if self.companions_left > 0 {
            s.push_str(&tr!(
                ", {} JPEG or XMP not copied (the name was another file's)",
                self.companions_left
            ));
        }
        if self.profile_left_off > 0 {
            s.push_str(&tr!(
                ", the preset's camera profile left off {n} frame (made for another camera)"
                    | ", the preset's camera profile left off {n} frames (made for another camera)"
                        % self.profile_left_off
            ));
        }
        if self.unreadable > 0 {
            s.push_str(&tr!(
                "; {n} folder could not be read, its frames not imported"
                    | "; {n} folders could not be read, their frames not imported"
                        % self.unreadable
            ));
        }
        if let Some((file, why)) = &self.error {
            s.push_str(&format!(": {}: {why}", name_of(file)));
        }
        s
    }

    /// Whether every frame under the source was reached and the run
    /// went through: no error, no stop, no folder unread.
    pub fn whole(&self) -> bool {
        self.error.is_none() && !self.canceled && self.unreadable == 0
    }
}

/// The import's record in the log: from where to where, what came of
/// it, and what was left. A warning when anything did not go, so a
/// command-line run says it without -v.
pub fn log_report(opts: &Options, scan: &Scan, report: &Report) {
    let line = format!(
        "import: {} to {}: {} of {} imported ({} files, {} bytes in {:.2} s, {:.1} MB/s), \
         {} backed up{}, {} already there, {} renamed, {} companions not copied, \
         {} given {}, profile left off {}, {} with a Lightroom edit ({} past the edge), \
         {} left on the card, \
         {} folders unread{}{}",
        opts.source.display(),
        opts.destination.display(),
        report.frames,
        frames(report.total),
        report.files,
        report.bytes,
        report.seconds,
        report.rate(),
        report.backed_up,
        opts.backup
            .as_deref()
            .map(|b| format!(" to {}", b.display()))
            .unwrap_or_default(),
        report.already,
        report.renamed,
        report.companions_left,
        report.preset,
        opts.preset
            .as_ref()
            .map_or_else(|| "no preset".to_string(), |p| format!("\"{}\"", p.name)),
        report.profile_left_off,
        report.lightroom,
        report.past_edge,
        scan.left.len(),
        report.unreadable,
        if report.canceled { "; stopped" } else { "" },
        report
            .error
            .as_ref()
            .map(|(f, why)| format!("; failed on {}: {why}", f.display()))
            .unwrap_or_default(),
    );
    if !report.whole() || report.renamed > 0 || report.companions_left > 0 {
        tracing::warn!("{line}");
    } else {
        tracing::info!("{line}");
    }
    for f in &scan.left {
        tracing::debug!("import: left on the card: {}", f.display());
    }
}

/// "1 frame", "3 frames", in English, for the log.
pub fn frames(n: usize) -> String {
    format!("{n} frame{}", if n == 1 { "" } else { "s" })
}

/// The status line while frame `index` (from zero) is copied.
pub fn progress_line(index: usize, total: usize, name: &str) -> String {
    tr!(
        "importing {} of {total}: {name}",
        index + 1,
        total = total,
        name = name
    )
}

/// A preflight check or the subsequent import of a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress<'a> {
    Indexing,
    /// A frame's day read before the choice is taken (the sheet's
    /// reading had not reached it).
    Reading(usize, usize, &'a str),
    Checking(usize, usize, &'a str),
    Importing(usize, usize, &'a str),
}

impl Progress<'_> {
    /// The frame in hand, or empty while the destination is indexed.
    pub fn name(&self) -> &str {
        match self {
            Self::Indexing => "",
            Self::Reading(_, _, name)
            | Self::Checking(_, _, name)
            | Self::Importing(_, _, name) => name,
        }
    }

    /// A status line for this phase, with frame indices shown from one.
    pub fn line(&self) -> String {
        match self {
            Self::Indexing => tr!("checking the destination for existing frames"),
            Self::Reading(_, _, name) => tr!("reading {}...", name),
            Self::Checking(index, total, name) => tr!(
                "checking {} of {total}: {name}",
                index + 1,
                total = total,
                name = name
            ),
            Self::Importing(index, total, name) => progress_line(*index, *total, name),
        }
    }
}

/// One read of a copy, or of a hash: a beat goes after each. A share
/// on a slow link took up to 4.8 s over a 1 MB read, so a read is a
/// quarter of that; on a local disk the two read and hash alike.
const CHUNK: usize = 256 << 10;

/// How much of a copy to a network mount is written between syncs, at
/// first. A share's client takes the writes into its cache at once and
/// sends them at the sync, so a copy synced once at its end says
/// nothing for as long as the whole file takes over the link (41 s for
/// 100 MB from a laptop); synced in steps, it beats after each. The
/// step follows the link ([`next_step`]): a second or so a sync, from
/// [`STEP_LEAST`] to [`STEP_MOST`]. Local copies sync once: stepped,
/// they wrote two to four times slower on an SSD.
const STEP_FIRST: u64 = 1 << 20;
const STEP_LEAST: u64 = 256 << 10;
const STEP_MOST: u64 = 2 << 20;

/// The step after a stepped sync of `step` bytes that took `took`:
/// half when it took over 3 s, twice when under 1 s, within the
/// bounds. 256 KB is about 9 s at 0.25 Mbit/s, inside a copy's wait;
/// 2 MB, under a second at 20 Mbit/s, is still one step inside the
/// wait if the link drops fifteenfold in the middle of a file.
fn next_step(step: u64, took: Duration) -> u64 {
    if took > Duration::from_secs(3) {
        (step / 2).max(STEP_LEAST)
    } else if took < Duration::from_secs(1) {
        (step * 2).min(STEP_MOST)
    } else {
        step
    }
}

/// BLAKE3 over every byte of a file. The index's hash is the head and
/// the size, which is enough to know a file again but cannot see a
/// copy whose tail never landed; the verify has to read it all.
pub fn hash_whole(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    hash_reader(&mut file).map(|(h, _)| h)
}

/// Hash every byte as [`hash_whole`] does. During preflight and its
/// subsequent duplicate checks, check for cancellation between chunk
/// reads; without a job, keep the single-pass import's behavior.
fn hash_for_plan(path: &Path, job: Option<&Job>) -> std::io::Result<String> {
    if job.is_none() {
        return hash_whole(path);
    }
    struct Checked<'a> {
        file: std::fs::File,
        job: Option<&'a Job>,
    }
    impl Read for Checked<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.job.is_some_and(Job::is_canceled) {
                return Err(std::io::Error::other("import stopped"));
            }
            self.file.read(buf)
        }
    }
    let mut file = Checked {
        file: std::fs::File::open(path)?,
        job,
    };
    hash_reader(&mut file).map(|(h, _)| h)
}

/// [`hash_whole`], calling `beat` at every chunk read, with how many
/// bytes were read.
pub fn hash_whole_beating(path: &Path, beat: &dyn Fn()) -> std::io::Result<(String, u64)> {
    let mut file = std::fs::File::open(path)?;
    hash_reader_beating(&mut file, beat)
}

fn hash_reader(r: &mut dyn Read) -> std::io::Result<(String, u64)> {
    hash_reader_beating(r, &|| {})
}

/// [`hash_reader`], calling `beat` at every chunk read: a reader on a
/// share is told from one that stopped answering by it.
fn hash_reader_beating(r: &mut dyn Read, beat: &dyn Fn()) -> std::io::Result<(String, u64)> {
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; CHUNK];
    let mut n = 0u64;
    loop {
        match r.read(&mut buf) {
            Ok(0) => break,
            Ok(k) => {
                hasher.update(&buf[..k]);
                n += k as u64;
                beat();
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok((hasher.finalize().to_hex().to_string(), n))
}

/// The ending every temporary this program writes has.
const TEMPORARY: &str = ".greycard-import";

/// A temporary name for a file on its way to `to`, beside it:
/// `.~NAME.PID-N.greycard-import`, hidden on Linux and macOS, never a
/// camera's name nor AppleDouble's `._` (a staged write's start,
/// [`greycard_edit::STAGED`]), and this process's own (its id and a
/// counter), so two imports never share one.
#[cfg(test)]
pub fn temporary(to: &Path) -> PathBuf {
    temporary_ending(to, TEMPORARY)
}

/// [`temporary`] with an ending of the caller's: a backup's temporaries
/// are its own, and its sweep never takes an import's.
pub fn temporary_ending(to: &Path, ending: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let name = name_of(to);
    to.with_file_name(format!(
        "{}{name}.{}-{n}{ending}",
        greycard_edit::STAGED,
        std::process::id()
    ))
}

/// The process id a temporary's name carries, `.~NAME.PID-N.greycard-import`,
/// or `.NAME.PID-N.greycard-import` as 0.14 and before named it.
fn temporary_pid(name: &str) -> Option<u32> {
    temporary_pid_ending(name, TEMPORARY)
}

/// [`temporary_pid`] for a temporary with `ending`.
pub fn temporary_pid_ending(name: &str, ending: &str) -> Option<u32> {
    let rest = name.strip_suffix(ending)?;
    let (_, last) = rest.rsplit_once('.')?;
    last.split_once('-')?.0.parse().ok()
}

/// Whether process `pid` is running. Unix asks with signal 0; elsewhere
/// it cannot be told cheaply and a temporary is judged by its age alone.
pub fn alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        if pid == std::process::id() {
            return true;
        }
        let Ok(pid) = libc::pid_t::try_from(pid) else {
            return false;
        };
        // SAFETY: signal 0 sends nothing; it only asks whether the
        // process is there.
        let r = unsafe { libc::kill(pid, 0) };
        r == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(not(unix))]
    {
        pid == std::process::id()
    }
}

/// Remove this program's temporaries in `folder` last written more than
/// a day ago by a process no longer running: what a process killed
/// mid-file leaves. The card's time is put on a file only after it has
/// its name, so a temporary's time is when it was written; the day and
/// the process check each keep another import's temporary, being
/// written this moment, from being taken.
pub fn sweep(folder: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    let day = std::time::Duration::from_secs(24 * 60 * 60);
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !(name.starts_with('.') && name.ends_with(TEMPORARY)) {
            continue;
        }
        if temporary_pid(&name).is_some_and(alive) {
            continue;
        }
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|m| m.elapsed().ok())
            .is_some_and(|age| age > day);
        if old && e.file_type().is_ok_and(|t| t.is_file()) {
            match std::fs::remove_file(e.path()) {
                Ok(()) => tracing::info!("import: removed a stale {}", e.path().display()),
                Err(err) => tracing::warn!("import: {}: {err}", e.path().display()),
            }
        }
    }
}

pub use greycard_edit::rename_noreplace;

/// Ask the system to let go of what it holds in memory of `file`, so
/// that a read after it comes from the drive and not from the pages
/// just written. Linux only; the macOS read turns its cache off
/// instead ([`open_uncached`]), and Windows offers nothing short of
/// unbuffered reads in sector-sized pieces, so there the read-back
/// checks the file system's copy.
fn drop_cached(file: &std::fs::File) {
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: the descriptor is open for as long as `file` is, and
        // the call only advises the kernel.
        unsafe {
            libc::posix_fadvise(file.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED);
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = file;
}

/// `path` opened for a read that bypasses the cache where the system
/// allows it per file (macOS's `F_NOCACHE`).
fn open_uncached(path: &Path) -> std::io::Result<std::fs::File> {
    let file = std::fs::File::open(path)?;
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: the descriptor is open for as long as `file` is.
        unsafe {
            libc::fcntl(file.as_raw_fd(), libc::F_NOCACHE, 1);
        }
    }
    Ok(file)
}

/// Copy `from` to `to` through a [`temporary`], and name it only once
/// it reads back with the hash its bytes had going in; that hash is
/// returned with the byte count. `want` is the hash the bytes must
/// have (a backup is made from the destination's copy and checked
/// against the card's hash). The file keeps `from`'s modification
/// time. On any failure the temporary is gone and `to` untouched.
pub fn land(from: &Path, to: &Path, want: Option<&str>) -> Result<(String, u64)> {
    let mut src = std::fs::File::open(from).context(tr!("reading it"))?;
    let meta = src.metadata().context(tr!("reading it"))?;
    land_from(&mut src, meta.modified().ok(), Some(meta.len()), to, want)
}

/// [`land`] from any reader, so a read that fails halfway is tested.
/// `length`, when given, is how many bytes the file says it has: a read
/// that ends short of it is an error, not a smaller file.
pub fn land_from(
    src: &mut dyn Read,
    modified: Option<std::time::SystemTime>,
    length: Option<u64>,
    to: &Path,
    want: Option<&str>,
) -> Result<(String, u64)> {
    land_with(src, modified, length, to, want, &Landing::default())
}

/// How [`land_with`] lands a file beyond the import's way.
pub struct Landing<'a> {
    /// The temporary's ending: [`TEMPORARY`] for an import.
    pub ending: &'a str,
    /// Go over a file already at the name (a backup's older sidecar);
    /// otherwise one there is an error and left.
    pub replace: bool,
    /// Called at every chunk written or read back, and after each sync.
    pub beat: &'a dyn Fn(),
    /// Counts the bytes written, for a bar.
    pub bytes: Option<&'a AtomicU64>,
    /// The copy goes to a network mount: synced in steps as it is
    /// written ([`next_step`]), a beat after each.
    pub far: bool,
    /// A test's hand on the temporary once written, before it is read
    /// back.
    #[cfg(test)]
    pub tamper: Option<&'a dyn Fn(&Path)>,
    /// A test's hand before each sync, with the bytes written since the
    /// last: a share's slow upload. What it returns, when anything, is
    /// how long the sync is taken to have been, in place of the clock.
    #[cfg(test)]
    pub on_sync: Option<&'a dyn Fn(u64) -> Option<Duration>>,
    /// A test's stand-in for the volume's full flush: what it returns
    /// is taken as the flush's answer, a share's refusal for one.
    #[cfg(test)]
    pub full_sync: Option<&'a dyn Fn() -> std::io::Result<()>>,
}

impl Default for Landing<'_> {
    fn default() -> Self {
        Landing {
            ending: TEMPORARY,
            replace: false,
            beat: &|| {},
            bytes: None,
            far: false,
            #[cfg(test)]
            tamper: None,
            #[cfg(test)]
            on_sync: None,
            #[cfg(test)]
            full_sync: None,
        }
    }
}

/// `out` flushed to the disk, its metadata too with `all`, by the
/// fullest flush the volume has: a share that refuses the full one
/// (macOS's `F_FULLFSYNC` on SMB) gets the plain one, and any other
/// error fails the copy. Off Apple's systems std's flush is already
/// the plain one, so a refusal there falls back to no flush; the copy
/// is still read back before it is named. `path` is `out`'s.
fn flush(out: &std::fs::File, path: &Path, all: bool, how: &Landing<'_>) -> std::io::Result<()> {
    #[cfg(test)]
    if let Some(full) = how.full_sync {
        return greycard_core::fs::sync_or_plain(full(), path, || {
            greycard_core::fs::plain_sync(out)
        });
    }
    let _ = how;
    greycard_core::fs::sync_file(out, path, all)
}

/// [`land_from`], the one copy the import and a backup share: a
/// temporary beside `to`, the bytes hashed as they stream, the
/// temporary read back past the cache and hashed again, and named `to`
/// only when the two agree; `to` takes `modified`.
pub fn land_with(
    src: &mut dyn Read,
    modified: Option<std::time::SystemTime>,
    length: Option<u64>,
    to: &Path,
    want: Option<&str>,
    how: &Landing<'_>,
) -> Result<(String, u64)> {
    let folder = to.parent().context(tr!("no folder to write in"))?;
    std::fs::create_dir_all(folder).with_context(|| tr!("making {}", folder.display()))?;
    let tmp = temporary_ending(to, how.ending);
    // Removes the temporary on an error and on a panic's unwind alike.
    let mut made = Temporary {
        path: &tmp,
        made: false,
    };
    let result = (|| -> Result<(String, u64)> {
        // Made new, so a file or a link already at the name is an
        // error rather than something followed and cut short.
        let mut out = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .context(tr!("writing the copy"))?;
        made.made = true;
        let mut hasher = blake3::Hasher::new();
        let mut buf = vec![0u8; CHUNK];
        let mut bytes = 0u64;
        let mut unsynced = 0u64;
        let mut step = STEP_FIRST;
        // Each test's hand gets the bytes a sync has to send, and may
        // say how long it took.
        #[cfg(test)]
        let before_sync = |n: u64| how.on_sync.and_then(|hand| hand(n));
        #[cfg(not(test))]
        let before_sync = |_: u64| None::<Duration>;
        loop {
            let k = match src.read(&mut buf) {
                Ok(0) => break,
                Ok(k) => k,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(anyhow::Error::new(e).context(tr!("reading it"))),
            };
            hasher.update(&buf[..k]);
            out.write_all(&buf[..k]).context(tr!("writing the copy"))?;
            bytes += k as u64;
            unsynced += k as u64;
            if let Some(counted) = how.bytes {
                counted.fetch_add(k as u64, Ordering::Relaxed);
            }
            (how.beat)();
            // Only pushes the bytes along: the sync that makes the
            // file whole on the disk is the one below. The beat after
            // it says the sync is over before the next read begins.
            if how.far && unsynced >= step {
                let began = Instant::now();
                let said = before_sync(unsynced);
                flush(&out, &tmp, false, how).context(tr!("writing the copy"))?;
                step = next_step(step, said.unwrap_or_else(|| began.elapsed()));
                unsynced = 0;
                (how.beat)();
            }
        }
        if let Some(length) = length
            && bytes != length
        {
            bail!(tr!(
                "read {bytes} bytes of the {length} it has",
                bytes = bytes,
                length = length
            ));
        }
        // On the disk before it is read back and named: what a copy
        // that has landed means.
        let _ = before_sync(unsynced);
        flush(&out, &tmp, true, how).context(tr!("writing the copy"))?;
        (how.beat)();
        drop_cached(&out);
        drop(out);
        let hash = hasher.finalize().to_hex().to_string();
        if let Some(want) = want
            && want != hash
        {
            bail!(tr!("the copy it was made from no longer matches the card"));
        }
        #[cfg(test)]
        if let Some(tamper) = how.tamper {
            tamper(&tmp);
        }
        let (back, _) = open_uncached(&tmp)
            .and_then(|mut f| hash_reader_beating(&mut f, how.beat))
            .context(tr!("reading the copy back"))?;
        if back != hash {
            bail!(tr!("the copy does not read back the same"));
        }
        if how.replace {
            std::fs::rename(&tmp, to).context(tr!("naming the copy"))?;
        } else {
            let how = rename_noreplace(&tmp, to).map_err(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    anyhow::anyhow!(tr!("{} appeared while it was copied", to.display()))
                } else {
                    anyhow::Error::new(e).context(tr!("naming the copy"))
                }
            })?;
            say_rename(how);
        }
        // The card's time, now that the file has its name: on the
        // temporary it would make a file being written look days old
        // to another import's sweep.
        if let Some(when) = modified
            && let Ok(file) = std::fs::File::options().write(true).open(to)
        {
            let _ = file.set_modified(when);
        }
        Ok((hash, bytes))
    })();
    if result.is_ok() {
        made.made = false;
    }
    result
}

/// A temporary [`land_with`] made, removed when it drops still marked
/// made: after an error, or while a panic unwinds through the copy.
struct Temporary<'a> {
    path: &'a Path,
    made: bool,
}

impl Drop for Temporary<'_> {
    fn drop(&mut self) {
        if self.made {
            let _ = std::fs::remove_file(self.path);
        }
    }
}

/// The hash of a file's last 64 KiB (all of it, when it is shorter)
/// and its size: with the head hash, what a frame already there is
/// known by. The tail catches a copy preallocated and never finished,
/// and one whose last bytes changed.
pub fn hash_tail(path: &Path) -> std::io::Result<String> {
    use std::io::{Seek, SeekFrom};
    let mut file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    let n = size.min(greycard_library::hash::HEAD as u64);
    file.seek(SeekFrom::Start(size - n))?;
    let mut tail = vec![0u8; n as usize];
    file.read_exact(&mut tail)?;
    Ok(greycard_library::hash::hash_bytes(&tail, size))
}

/// Whether `copy` holds `card`'s bytes, as a frame already there is
/// judged: the same size, head and tail (64 KiB each), or with
/// `verify`, every byte. A re-run over a card imported before reads
/// 128 KiB a frame off the card rather than the whole card; a
/// corruption in the middle of a file that was verified when it was
/// first imported is what `verify` is for, not what a re-run looks for.
pub fn same_bytes(card: &Path, copy: &Path, verify: bool) -> std::io::Result<bool> {
    let size = |p: &Path| std::fs::metadata(p).map(|m| m.len());
    if size(card)? != size(copy)? {
        return Ok(false);
    }
    if greycard_library::hash_file(card)? != greycard_library::hash_file(copy)? {
        return Ok(false);
    }
    Ok(if verify {
        hash_whole(card)? == hash_whole(copy)?
    } else {
        hash_tail(card)? == hash_tail(copy)?
    })
}

/// Log the rename a copy took, once a process for each kind.
fn say_rename(how: &'static str) {
    static SAID: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    if !said.contains(&how) {
        said.push(how);
        tracing::info!("import: files are named by {how}");
    }
}

/// A frame on the card, its hashes read at most once each: the head's
/// (the index's key, 64 KiB and the size), the tail's, and the whole
/// file's, which a frame already there needs only with `verify`.
struct CardFile<'a> {
    path: &'a Path,
    size: u64,
    head: Option<String>,
    tail: Option<String>,
    whole: Option<String>,
}

impl<'a> CardFile<'a> {
    fn new(path: &'a Path, size: u64) -> Self {
        Self {
            path,
            size,
            head: None,
            tail: None,
            whole: None,
        }
    }

    fn tail(&mut self) -> Result<String> {
        if self.tail.is_none() {
            self.tail = Some(hash_tail(self.path).context(tr!("reading it"))?);
        }
        Ok(self.tail.clone().unwrap_or_default())
    }

    /// The rest of the comparison once the head matched: the tail, or
    /// with `verify` the whole file, against `copy`'s. A preflight
    /// reports a copy it cannot read instead of treating it as different.
    fn rest_matches(&mut self, copy: &Path, verify: bool, job: Option<&Job>) -> Result<bool> {
        let other = if verify {
            hash_for_plan(copy, job)
        } else {
            hash_tail(copy)
        };
        let ours = if verify {
            self.whole(job)?
        } else {
            self.tail()?
        };
        let other = match other {
            Ok(hash) => hash,
            Err(e) if job.is_some() => {
                return Err(e).with_context(|| format!("reading {}", copy.display()));
            }
            Err(_) => return Ok(false),
        };
        Ok(other == ours)
    }

    fn head(&mut self) -> Result<String> {
        if self.head.is_none() {
            self.head = Some(greycard_library::hash_file(self.path).context(tr!("reading it"))?);
        }
        Ok(self.head.clone().unwrap_or_default())
    }

    /// Cache the whole-file hash, allowing cancellation when planning.
    fn whole(&mut self, job: Option<&Job>) -> Result<String> {
        if self.whole.is_none() {
            self.whole = Some(hash_for_plan(self.path, job).context(tr!("reading it"))?);
        }
        Ok(self.whole.clone().unwrap_or_default())
    }
}

/// What is under the destination already, by size, so a frame is only
/// hashed against the files that could be it: first by the head, which
/// reads 64 KiB, and only on a head that matches by the tail (or with
/// `verify` the whole file). Each file's hashes are read at most once.
struct Existing {
    by_size: HashMap<u64, Vec<PathBuf>>,
    heads: HashMap<PathBuf, String>,
    wholes: HashMap<PathBuf, String>,
    by_head: HashMap<u64, HashMap<String, Vec<PathBuf>>>,
    checked: HashMap<PathBuf, (u64, std::time::SystemTime)>,
    planned: bool,
    verify: bool,
    /// Folders the look read, and whether a stop cut it short.
    folders: usize,
    stopped: bool,
}

impl Existing {
    /// The files under `root` by size, sized as the listing gave them.
    /// `stop` ends the walk early, the map then partial and `stopped`
    /// set: a run asked to stop uses none of it.
    fn under(root: &Path, stop: &dyn Fn() -> bool) -> Self {
        let mut by_size: HashMap<u64, Vec<PathBuf>> = HashMap::new();
        let mut w = Walker::new(stop);
        w.say = Some((root.to_path_buf(), std::time::Instant::now()));
        if root.is_dir()
            && let Err(e) = w.walk(root, &mut |path, entry| {
                if let Ok(m) = entry.metadata() {
                    by_size.entry(m.len()).or_default().push(path);
                }
            })
        {
            tracing::warn!("import: {}: {e}", root.display());
        }
        Self {
            by_size,
            heads: HashMap::new(),
            wholes: HashMap::new(),
            by_head: HashMap::new(),
            checked: HashMap::new(),
            planned: false,
            verify: false,
            folders: w.folders,
            stopped: w.stopped,
        }
    }

    /// Index the destination for a total-bearing import. As in
    /// [`Self::under`], a folder or file under it that cannot be read
    /// is logged and passed over (`lost+found` at a drive's root); the
    /// check and the copy share this one index, so the total agrees
    /// with what is copied. A stop, or `root` itself not read, fails
    /// the check. A missing destination is empty, as it will be made
    /// when the import writes to it.
    fn under_for_plan(root: &Path, job: &Job) -> Result<Self> {
        let stop = || job.is_canceled();
        let mut w = Walker::new(&stop);
        w.say = Some((root.to_path_buf(), std::time::Instant::now()));
        let mut by_size: HashMap<u64, Vec<PathBuf>> = HashMap::new();
        match std::fs::metadata(root) {
            Ok(metadata) if metadata.is_dir() => {
                w.walk(root, &mut |path, entry| match entry.metadata() {
                    Ok(metadata) => {
                        by_size.entry(metadata.len()).or_default().push(path);
                    }
                    Err(e) => {
                        tracing::warn!("import: {} not read: {e}", path.display());
                    }
                })
                .with_context(|| format!("reading {}", root.display()))?;
            }
            Ok(_) => bail!("{} is not a folder", root.display()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("reading {}", root.display())),
        }
        if w.stopped {
            bail!("import stopped");
        }
        Ok(Self {
            by_size,
            heads: HashMap::new(),
            wholes: HashMap::new(),
            by_head: HashMap::new(),
            checked: HashMap::new(),
            planned: false,
            verify: false,
            folders: w.folders,
            stopped: w.stopped,
        })
    }

    fn files(&self) -> usize {
        self.by_size.values().map(Vec::len).sum()
    }

    /// Build a head-hash index for this size on its first use, then
    /// return only matching heads for the tail or whole-file check.
    /// Record sizes and modification times for later change detection.
    fn candidates_for_plan(&mut self, card: &mut CardFile<'_>, job: &Job) -> Result<Vec<PathBuf>> {
        let Some(files) = self.by_size.get(&card.size) else {
            return Ok(Vec::new());
        };
        if !self.by_head.contains_key(&card.size) {
            let mut heads: HashMap<String, Vec<PathBuf>> = HashMap::new();
            for file in files {
                if job.is_canceled() {
                    bail!("import stopped");
                }
                let metadata = std::fs::metadata(file)
                    .with_context(|| format!("reading {}", file.display()))?;
                anyhow::ensure!(
                    metadata.len() == card.size,
                    tr!("an existing file changed after checking; start the import again")
                );
                let head = greycard_library::hash_file(file)
                    .with_context(|| format!("reading {}", file.display()))?;
                self.checked
                    .insert(file.clone(), (metadata.len(), metadata.modified()?));
                self.heads.insert(file.clone(), head.clone());
                heads.entry(head).or_default().push(file.clone());
            }
            self.by_head.insert(card.size, heads);
        }
        let head = card.head()?;
        Ok(self.by_head[&card.size]
            .get(&head)
            .cloned()
            .unwrap_or_default())
    }

    /// A file here with the card file's bytes, if any. With a job,
    /// failures stop planning and previously checked candidates are
    /// checked for size or modification-time changes during copying.
    fn holds(&mut self, card: &mut CardFile<'_>, job: Option<&Job>) -> Result<Option<PathBuf>> {
        let candidates = match job {
            Some(job) => self.candidates_for_plan(card, job)?,
            None => self.by_size.get(&card.size).cloned().unwrap_or_default(),
        };
        for f in candidates {
            if job.is_some_and(Job::is_canceled) {
                bail!("import stopped");
            }
            if job.is_some() && (!self.checked.contains_key(&f) || self.planned) {
                let metadata =
                    std::fs::metadata(&f).with_context(|| format!("reading {}", f.display()))?;
                let current = (metadata.len(), metadata.modified()?);
                if let Some(before) = self.checked.get(&f) {
                    anyhow::ensure!(
                        *before == current,
                        tr!("an existing file changed after checking; start the import again")
                    );
                } else {
                    self.checked.insert(f.clone(), current);
                }
            }
            let head = match self.heads.get(&f) {
                Some(h) => h.clone(),
                None => match greycard_library::hash_file(&f) {
                    Ok(h) => {
                        self.heads.insert(f.clone(), h.clone());
                        h
                    }
                    Err(e) if job.is_some() => {
                        return Err(e).with_context(|| format!("reading {}", f.display()));
                    }
                    Err(_) => continue,
                },
            };
            if head != card.head()? {
                continue;
            }
            if !self.verify {
                if card.rest_matches(&f, false, job)? {
                    return Ok(Some(f));
                }
                continue;
            }
            let whole = match self.wholes.get(&f) {
                Some(h) => h.clone(),
                None => match hash_for_plan(&f, job) {
                    Ok(h) => {
                        self.wholes.insert(f.clone(), h.clone());
                        h
                    }
                    Err(e) if job.is_some() => {
                        return Err(e).with_context(|| format!("reading {}", f.display()));
                    }
                    Err(_) => continue,
                },
            };
            if whole == card.whole(job)? {
                return Ok(Some(f));
            }
        }
        Ok(None)
    }

    /// Add a landed file to the size index and, when that size's head
    /// index has already been built, to the head index as well.
    fn add(&mut self, path: PathBuf, size: u64, whole: String, head: Option<String>) {
        self.by_size.entry(size).or_default().push(path.clone());
        if let Some(head) = head {
            self.by_head
                .entry(size)
                .or_default()
                .entry(head)
                .or_default()
                .push(path.clone());
        }
        self.wholes.insert(path, whole);
    }
}

/// `p` as the file system has it: absolute, its nearest ancestor that
/// is there made canonical (links and `..` resolved, no Windows `\\?\`
/// prefix) and the part that is not there yet put back after it. So a
/// destination that does not exist yet is compared with the card the
/// same way as one that does.
pub fn resolve(p: &Path) -> PathBuf {
    let absolute = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|d| d.join(p))
            .unwrap_or_else(|_| p.to_path_buf())
    };
    let mut missing = Vec::new();
    let mut at = absolute.as_path();
    loop {
        if let Ok(mut there) = dunce::canonicalize(at) {
            for name in missing.iter().rev() {
                there.push(name);
            }
            return there;
        }
        match (at.parent(), at.file_name()) {
            (Some(parent), Some(name)) => {
                missing.push(name.to_os_string());
                at = parent;
            }
            // A `..` after a folder that is not there: nothing on disk
            // to resolve it by, so it is taken as written.
            _ => {
                let plain = lexical(&absolute);
                return if plain == absolute {
                    absolute
                } else {
                    resolve(&plain)
                };
            }
        }
    }
}

/// `p` with `.` dropped and each `..` taking the folder before it, by
/// the letters alone.
fn lexical(p: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// What of the source's disk the import keeps from: the card, the
/// nearest folder at or above the source that holds a `DCIM` folder (a
/// camera card's root, so a destination beside `DCIM` is on the card as
/// much as one under it); with none, the source folder itself. The
/// search stops at the mount point the source is on, and never looks
/// at the home folder or above it: a phone-sync tool's `~/DCIM` must
/// not make everything under home a card. A folder of pictures on a
/// data drive or an external SSD is not a card, and a destination
/// beside it on the same drive is taken.
pub fn card_root(source: &Path) -> PathBuf {
    let source = resolve(source);
    let home = dirs::home_dir().map(|h| resolve(&h));
    dcim_root(&source, home.as_deref()).unwrap_or(source)
}

/// The nearest folder at or above `p` holding a `DCIM` folder, looking
/// no higher than `p`'s mount point and never at `home` or above it.
pub fn dcim_root(p: &Path, home: Option<&Path>) -> Option<PathBuf> {
    for a in p.ancestors() {
        if home.is_some_and(|h| h.starts_with(a)) {
            return None;
        }
        if a.join("DCIM").is_dir() {
            return Some(a.to_path_buf());
        }
        if is_mount_point(a) {
            return None;
        }
    }
    None
}

/// Whether `a` is where a file system is mounted: its device differs
/// from its parent's (the root of a drive on Windows).
#[cfg(unix)]
pub fn is_mount_point(a: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let dev = |p: &Path| std::fs::metadata(p).map(|m| m.dev()).ok();
    match a.parent() {
        None => true,
        Some(parent) => dev(a) != dev(parent),
    }
}

#[cfg(not(unix))]
pub fn is_mount_point(a: &Path) -> bool {
    a.parent().is_none()
}

/// Whether `p` is a file on a camera card, whichever card.
fn on_a_card(p: &Path) -> bool {
    let home = dirs::home_dir().map(|h| resolve(&h));
    p.parent()
        .is_some_and(|parent| dcim_root(parent, home.as_deref()).is_some())
}

/// Whether `a` and `b` (or the nearest folders above them that are
/// there) are on one drive: a backup there is no backup when the drive
/// fails. None when it cannot be told.
pub fn same_device(a: &Path, b: &Path) -> Option<bool> {
    let there = |p: &Path| {
        let p = resolve(p);
        p.ancestors().find(|a| a.exists()).map(Path::to_path_buf)
    };
    let (a, b) = (there(a)?, there(b)?);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let dev = |p: &Path| std::fs::metadata(p).ok().map(|m| m.dev());
        Some(dev(&a)? == dev(&b)?)
    }
    #[cfg(not(unix))]
    {
        let root = |p: &Path| {
            p.components()
                .next()
                .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
        };
        Some(root(&a)? == root(&b)?)
    }
}

/// Refuse what would write on the card or into the source, and a
/// pattern that makes no name. Nothing is made or written by it.
pub fn check(opts: &Options) -> Result<()> {
    anyhow::ensure!(
        opts.source.is_dir(),
        tr!("the source {} is not a folder", opts.source.display())
    );
    anyhow::ensure!(
        !opts.destination.as_os_str().is_empty(),
        tr!("no destination is chosen")
    );
    let card = card_root(&opts.source);
    let source = resolve(&opts.source);
    // The destination, then the backup: each sentence whole, a place
    // a case.
    let mut places = vec![(false, resolve(&opts.destination))];
    if let Some(b) = &opts.backup {
        places.push((true, resolve(b)));
    }
    for (backup, place) in &places {
        anyhow::ensure!(
            !source.starts_with(place),
            if *backup {
                tr!(
                    "the backup {} holds the source {}",
                    place.display(),
                    source.display()
                )
            } else {
                tr!(
                    "the destination {} holds the source {}",
                    place.display(),
                    source.display()
                )
            }
        );
        anyhow::ensure!(
            !place.starts_with(&card),
            if *backup {
                tr!(
                    "the backup {} is on the card ({})",
                    place.display(),
                    card.display()
                )
            } else {
                tr!(
                    "the destination {} is on the card ({})",
                    place.display(),
                    card.display()
                )
            }
        );
    }
    if let [(_, dest), (_, backup)] = places.as_slice() {
        anyhow::ensure!(
            !backup.starts_with(dest) && !dest.starts_with(backup),
            tr!("the backup is the destination, or inside it")
        );
    }
    naming::folders(&opts.subfolder, &sample())?;
    naming::file_name(&opts.name, &sample(), "CR3")?;
    Ok(())
}

fn sample() -> Fields {
    Fields {
        day: Day {
            year: 2026,
            month: 1,
            day: 1,
            hour: 0,
            minute: 0,
            second: 0,
        },
        milliseconds: 0,
        name: "IMG_0001".into(),
        camera: String::new(),
        seq: 1,
        total: 0,
        date_seq: 1,
        folder: "100CANON".into(),
        title: String::new(),
    }
}

fn uses_date_sequence(opts: &Options) -> bool {
    opts.name.contains("{date-seq}") || opts.subfolder.contains("{date-seq}")
}

/// What a run keeps between frames.
struct Run<'a> {
    opts: &'a Options,
    card: PathBuf,
    existing: Existing,
    library: Option<greycard_library::Library>,
    date_sequence_path: Option<PathBuf>,
    /// The names this run has given, case-blind as two of the three
    /// platforms' file systems are, so two frames never meet.
    given: HashSet<String>,
    /// The folders this run has swept of stale temporaries.
    swept: HashSet<PathBuf>,
    /// The frames read already, named from what was read
    /// ([`Scan::reads`]) and not read again.
    reads: &'a HashMap<PathBuf, FrameRead>,
}

fn key(p: &Path) -> String {
    p.to_string_lossy().to_lowercase()
}

impl Run<'_> {
    /// [`land`], the folder swept of stale temporaries first.
    fn land(&mut self, from: &Path, to: &Path, want: Option<&str>) -> Result<(String, u64)> {
        if let Some(folder) = to.parent()
            && self.swept.insert(folder.to_path_buf())
        {
            sweep(folder);
        }
        land(from, to, want)
    }

    /// `planned`, or `-1`, `-2` after it until the name is neither
    /// on disk nor given in this run; and whether a file that was on
    /// disk before this run moved it. A name with a sidecar and no
    /// picture is taken when the library knows that another picture had
    /// it: the frame would open with that one's edit and rating. When it
    /// does not know, the sidecar may be the frame's own, restored
    /// without its picture, and the name is free.
    fn free_name(
        &mut self,
        planned: &Path,
        reserve: usize,
        card: &mut CardFile<'_>,
    ) -> (PathBuf, bool) {
        let mut out = planned.to_path_buf();
        let mut n = 1;
        let mut moved = false;
        loop {
            let on_disk = std::fs::symlink_metadata(&out).is_ok();
            let ours = self.given.contains(&key(&out));
            // One this run brought in (an XMP beside the frame it came
            // with) is no deleted frame's.
            let leftover = (!on_disk && !ours)
                .then(|| crate::archive::sidecar_there(&out))
                .flatten()
                .filter(|s| !self.given.contains(&key(s)) && self.was_anothers(card, &out));
            if let Some(sidecar) = &leftover {
                tracing::warn!(
                    "import: {} is another picture's; its name is not given to {}",
                    sidecar.display(),
                    card.path.display()
                );
            }
            if !on_disk && !ours && leftover.is_none() {
                break;
            }
            // A name this run gave another frame is not "another
            // file's"; one that was there before it is.
            moved |= (on_disk || leftover.is_some()) && !ours;
            out = numbered(planned, n, reserve);
            n += 1;
        }
        self.given.insert(key(&out));
        (out, moved)
    }

    /// Whether the library's row at `path` is of another picture than the
    /// card file, by its size and its head's hash. Not with no library,
    /// no row, or no answer.
    fn was_anothers(&self, card: &mut CardFile<'_>, path: &Path) -> bool {
        let Some(Ok(Some(row))) = self.library.as_ref().map(|lib| lib.by_path(path)) else {
            return false;
        };
        row.size != card.size || card.head().is_ok_and(|head| head != row.hash)
    }

    /// The library's copy of the card file, if it holds one with the
    /// same bytes: found by the head hash, then compared by the tail
    /// (or with `verify` the whole file), so a copy cut short or changed
    /// at its end is not taken for the frame. A row on a camera card (this one, or the
    /// other slot of a two-slot body, browsed in the editor) is not an
    /// import. With a job, query and comparison errors stop planning
    /// rather than leaving a duplicate out of the total.
    fn in_library(
        &mut self,
        card: &mut CardFile<'_>,
        job: Option<&Job>,
    ) -> Result<Option<PathBuf>> {
        let Some(lib) = &self.library else {
            return Ok(None);
        };
        let rows = match lib.by_hash(&card.head()?) {
            Ok(rows) => rows,
            Err(e) if job.is_some() => return Err(e.into()),
            Err(_) => Vec::new(),
        };
        for row in rows {
            if job.is_some_and(Job::is_canceled) {
                bail!("import stopped");
            }
            if row.missing || row.size != card.size || !row.path.is_file() {
                continue;
            }
            let path = resolve(&row.path);
            if path.starts_with(&self.card) || on_a_card(&path) {
                continue;
            }
            if card.rest_matches(&path, self.opts.verify, job)? {
                return Ok(Some(path));
            }
        }
        Ok(None)
    }
}

/// A frame's preflight result and cached hashes, kept for the copy pass
/// to check its size, modification time, and duplicate result again.
struct Planned<'a> {
    card: CardFile<'a>,
    modified: std::time::SystemTime,
    new: bool,
}

/// Delay hashing a size seen once; index its comparison keys when
/// another source file of that size is encountered.
enum EarlierSize {
    One(PathBuf),
    Keys(HashSet<(String, String)>),
}

/// Source files of a given size only need hashes once a second file
/// has that size. Keying both comparisons avoids a quadratic walk on
/// cards whose files all have the same size or header. Compare the head
/// and tail, or the head and whole file with Verify, as the destination
/// check does; return whether an earlier source file matched.
fn seen_on_card(
    earlier: &mut HashMap<u64, EarlierSize>,
    card: &mut CardFile<'_>,
    verify: bool,
    job: &Job,
) -> Result<bool> {
    /// The two hashes used to identify a same-sized file.
    fn key(card: &mut CardFile<'_>, verify: bool, job: &Job) -> Result<(String, String)> {
        let head = card.head()?;
        let rest = if verify {
            card.whole(Some(job))?
        } else {
            card.tail()?
        };
        Ok((head, rest))
    }

    use std::collections::hash_map::Entry;
    match earlier.entry(card.size) {
        Entry::Vacant(entry) => {
            entry.insert(EarlierSize::One(card.path.to_path_buf()));
            Ok(false)
        }
        Entry::Occupied(mut entry) => {
            if let EarlierSize::One(path) = entry.get() {
                let mut first = CardFile::new(path, card.size);
                let first = key(&mut first, verify, job)?;
                entry.insert(EarlierSize::Keys(HashSet::from([first])));
            }
            let EarlierSize::Keys(keys) = entry.get_mut() else {
                unreachable!("the first candidate was indexed");
            };
            Ok(!keys.insert(key(card, verify, job)?))
        }
    }
}

/// Plan the frames the normal import would copy, including matches
/// against earlier new frames and companions that could be copied,
/// without writing anything. Keep each result and its hashes for the
/// copy pass; the caller counts new frames to fix `{total}`.
fn plan<'a>(
    run: &mut Run<'_>,
    scan: &'a Scan,
    job: &Job,
    progress: &mut impl FnMut(Progress<'_>),
) -> Result<Vec<Planned<'a>>> {
    let mut earlier = HashMap::new();
    let mut planned = Vec::with_capacity(scan.items.len());
    for (i, item) in scan.items.iter().enumerate() {
        if job.is_canceled() {
            bail!("import stopped");
        }
        progress(Progress::Checking(
            i,
            scan.items.len(),
            &name_of(&item.file),
        ));
        if job.is_canceled() {
            bail!("import stopped");
        }
        let frame = (|| -> Result<Planned<'a>> {
            let metadata = std::fs::metadata(&item.file).context(tr!("reading it"))?;
            let mut card = CardFile::new(&item.file, metadata.len());
            let there = match run.existing.holds(&mut card, Some(job))? {
                Some(path) => Some(path),
                None => run.in_library(&mut card, Some(job))?,
            };
            let new =
                there.is_none() && !seen_on_card(&mut earlier, &mut card, run.opts.verify, job)?;
            // Companions copied beside a frame are also candidates for
            // later frames, just as they are in the single-pass import.
            if there
                .as_ref()
                .is_none_or(|path| path.starts_with(&run.opts.destination))
            {
                for companion in &item.companions {
                    if let Some(frame) = &there {
                        let dest =
                            frame.with_file_name(companion_name(&item.file, frame, companion));
                        if std::fs::symlink_metadata(dest).is_ok() {
                            continue;
                        }
                    }
                    let size = std::fs::metadata(companion)
                        .with_context(|| format!("reading {}", companion.display()))?
                        .len();
                    let mut file = CardFile::new(companion, size);
                    seen_on_card(&mut earlier, &mut file, run.opts.verify, job)?;
                }
            }
            Ok(Planned {
                card,
                modified: metadata.modified().context(tr!("reading it"))?,
                new,
            })
        })()
        .with_context(|| format!("checking {}", item.file.display()))?;
        planned.push(frame);
    }
    Ok(planned)
}

/// Run the import over `scan`'s frames. When a pattern uses `{total}`,
/// check duplicates first; otherwise retain the single-pass path.
/// `progress` hears the check and each frame as it begins. Stops at the
/// first error, which the report names; a cancel stops the preflight, or
/// the duplicate check of a frame, or takes effect before the next frame
/// during copying.
pub fn run(opts: &Options, scan: &Scan, job: &Job, progress: impl FnMut(Progress<'_>)) -> Report {
    run_with_sequence_path(opts, scan, job, progress, None)
}

/// Import what `choice` takes of `card`, as the sheet does: the frames
/// whose day was not read yet read first, so the choice goes by the
/// days their date folders get and never by the files' times. When
/// that moves a frame into a day left out or out of one, the count the
/// sheet showed was not the count taken, and the report says how many
/// frames the days left out. The scan imported comes back with it.
pub fn run_chosen(
    opts: &Options,
    mut card: Scan,
    choice: &Choice,
    job: &Job,
    mut progress: impl FnMut(Progress<'_>),
) -> (Scan, Report) {
    let files = |s: &Scan| -> HashSet<PathBuf> { s.items.iter().map(|i| i.file.clone()).collect() };
    let shown = files(&card.chosen(choice));
    let started = Instant::now();
    let undated = card.undated().len();
    let read = card.date_all(&|| job.is_canceled(), |i, n, file| {
        progress(Progress::Reading(i, n, &name_of(file)))
    });
    if undated > 0 {
        tracing::info!(
            "import: {undated} frames' days read in {:.2} s",
            started.elapsed().as_secs_f64()
        );
    }
    if !read {
        let report = Report {
            total: shown.len(),
            canceled: true,
            unreadable: card.unreadable,
            ..Report::default()
        };
        return (Scan::default(), report);
    }
    let scan = card.chosen(choice);
    let mut report = run(opts, &scan, job, &mut progress);
    if files(&scan) != shown {
        let by_day = card
            .items
            .iter()
            .filter(|i| choice.kinds.takes(&i.file) && choice.days_out.contains(&card.day_of(i)))
            .count();
        tracing::info!(
            "import: the days read moved frames: {} counted, {} taken, {by_day} left out by day",
            shown.len(),
            scan.items.len()
        );
        report.left_by_day = Some(by_day);
    }
    (scan, report)
}

fn run_with_sequence_path(
    opts: &Options,
    scan: &Scan,
    job: &Job,
    mut progress: impl FnMut(Progress<'_>),
    date_sequence_path: Option<PathBuf>,
) -> Report {
    let started = std::time::Instant::now();
    let total = scan.items.len();
    let mut report = Report {
        total,
        unreadable: scan.unreadable,
        ..Report::default()
    };
    // Compared as the file system has them from here on: a library
    // row's path is canonical.
    let mut opts = opts.clone();
    opts.destination = resolve(&opts.destination);
    opts.backup = opts.backup.as_deref().map(resolve);
    let needs_total = opts.name.contains("{total}") || opts.subfolder.contains("{total}");
    let looked = std::time::Instant::now();
    if needs_total {
        progress(Progress::Indexing);
    }
    let mut existing = if needs_total {
        match Existing::under_for_plan(&opts.destination, job) {
            Ok(existing) => existing,
            Err(e) => {
                if job.is_canceled() {
                    report.canceled = true;
                } else {
                    report.error = Some((opts.destination.clone(), format!("{e:#}")));
                }
                return report;
            }
        }
    } else {
        Existing::under(&opts.destination, &|| job.is_canceled())
    };
    existing.verify = opts.verify;
    tracing::info!(
        "import: {} files under {} looked over in {:.2} s",
        existing.files(),
        opts.destination.display(),
        looked.elapsed().as_secs_f64()
    );
    if existing.stopped {
        tracing::info!(
            "import: stopped while looking over {} ({} folders read)",
            opts.destination.display(),
            existing.folders
        );
        report.canceled = true;
        report.seconds = started.elapsed().as_secs_f64();
        return report;
    }
    let library_path = match opts.library.as_deref() {
        Some(path) if needs_total => match path.try_exists() {
            Ok(true) => Some(path),
            Ok(false) => None,
            Err(e) => {
                report.error = Some((path.to_path_buf(), format!("{e:#}")));
                return report;
            }
        },
        Some(path) if path.exists() => Some(path),
        _ => None,
    };
    let library = match library_path {
        Some(path) => match greycard_library::Library::open_read_only(path) {
            Ok(lib) => Some(lib),
            Err(e) if needs_total => {
                report.error = Some((path.to_path_buf(), format!("{e:#}")));
                return report;
            }
            Err(e) => {
                tracing::warn!("import: the library at {}: {e}", path.display());
                None
            }
        },
        None => None,
    };
    let mut run = Run {
        opts: &opts,
        card: card_root(&opts.source),
        existing,
        library,
        date_sequence_path,
        given: HashSet::new(),
        swept: HashSet::new(),
        reads: &scan.reads,
    };
    let planned = if needs_total {
        match plan(&mut run, scan, job, &mut progress) {
            Ok(planned) => Some(planned),
            Err(e) => {
                if job.is_canceled() {
                    report.canceled = true;
                } else {
                    report.error = Some((opts.source.clone(), format!("{e:#}")));
                }
                return report;
            }
        }
    } else {
        None
    };
    let new_total = planned.as_ref().map(|p| p.iter().filter(|p| p.new).count());
    run.existing.planned = needs_total;
    let mut planned = planned.map(Vec::into_iter);
    for (i, item) in scan.items.iter().enumerate() {
        if job.is_canceled() {
            report.canceled = true;
            break;
        }
        progress(Progress::Importing(i, total, &name_of(&item.file)));
        let plan = planned.as_mut().and_then(Iterator::next);
        if let Err(e) = import_one(&mut run, item, i + 1, new_total, plan, job, &mut report) {
            if e.is::<Stopped>() {
                report.canceled = true;
                break;
            }
            report.error = Some((item.file.clone(), format!("{e:#}")));
            break;
        }
    }
    report.seconds = started.elapsed().as_secs_f64();
    report
}

/// Import one frame and its companions. With a preflight result, refuse
/// a changed source size, modification time, or duplicate result rather
/// than write a name with the wrong total; otherwise use one pass.
fn import_one(
    run: &mut Run<'_>,
    item: &Item,
    seq: usize,
    total: Option<usize>,
    plan: Option<Planned<'_>>,
    job: &Job,
    report: &mut Report,
) -> Result<()> {
    let opts = run.opts;
    let reserve = companion_reserve(item);
    let metadata = std::fs::metadata(&item.file).context(tr!("reading it"))?;
    let (mut card, expected) = match plan {
        Some(plan) => {
            anyhow::ensure!(
                metadata.len() == plan.card.size && metadata.modified()? == plan.modified,
                tr!("the source changed after checking; start the import again")
            );
            (plan.card, Some(plan.new))
        }
        None => (CardFile::new(&item.file, metadata.len()), None),
    };

    // Imported before: the same bytes under the destination, under any
    // name, or a copy the library knows of elsewhere. Asked before the
    // probe, which reads the metadata's pieces: a frame already there
    // costs its head and tail off the card and nothing more.
    let checking = total.map(|_| job);
    let there = match run.existing.holds(&mut card, checking) {
        Ok(Some(p)) => Ok(Some(p)),
        Ok(None) => run.in_library(&mut card, checking),
        Err(e) => Err(e),
    };
    // A stop heard in the check, before copying; an error once the copy
    // begins is the error, Stop pressed or not.
    let there = there.map_err(|e| {
        if job.is_canceled() {
            anyhow::Error::new(Stopped)
        } else {
            e
        }
    })?;
    if let Some(expected) = expected {
        anyhow::ensure!(
            expected == there.is_none(),
            tr!("the duplicate check changed; start the import again")
        );
    }
    let (frame, hash, body) = match there {
        Some(there) => {
            tracing::info!(
                "import: {} is there already as {}",
                item.file.display(),
                there.display()
            );
            report.already += 1;
            if !there.starts_with(&opts.destination) {
                // Somewhere this import does not write: its JPEG, its
                // XMP and its backup are that copy's business.
                return Ok(());
            }
            run.given.insert(key(&there));
            // A backup made from it is checked against the card's hash
            // when Verify read the card whole, else against its own
            // bytes as they are read; nothing is read here for it.
            (there, card.whole.clone(), None)
        }
        None => {
            let (mut fields, body) = match run.reads.get(&item.file) {
                Some((fields, body)) => (
                    Fields {
                        seq,
                        ..fields.clone()
                    },
                    body.clone(),
                ),
                None => probe_file(&item.file, seq),
            };
            fields.total = total.unwrap_or(0);
            fields.folder = naming::folder_under(&opts.source, &item.file);
            if uses_date_sequence(opts) {
                fields.date_seq =
                    reserve_date_sequence(run.date_sequence_path.as_deref(), fields.day)?;
            }
            let rel = relative_within(opts, &item.file, &fields, reserve)?;
            let planned = opts.destination.join(&rel);
            let (to, moved) = run.free_name(&planned, reserve, &mut card);
            if moved {
                tracing::warn!(
                    "import: {} is another file; {} goes in as {}",
                    planned.display(),
                    item.file.display(),
                    name_of(&to)
                );
                report.renamed += 1;
            }
            let head = if total.is_some() && run.existing.by_head.contains_key(&card.size) {
                Some(card.head()?)
            } else {
                None
            };
            let (hash, bytes) = run.land(&item.file, &to, None)?;
            if (total.is_some() && bytes != card.size)
                || card.whole.as_ref().is_some_and(|before| *before != hash)
            {
                // Read twice and different: the card is not giving the
                // same bytes back.
                let _ = std::fs::remove_file(&to);
                bail!(tr!("the card read differently twice"));
            }
            run.existing.add(to.clone(), bytes, hash.clone(), head);
            report.files += 1;
            report.bytes += bytes;
            (to, Some(hash), Some(body))
        }
    };
    // What the backup takes: the frame, and each companion that is
    // there now with the card's bytes.
    let mut copies = vec![(frame.clone(), hash)];

    for companion in &item.companions {
        let c_to = frame.with_file_name(companion_name(&item.file, &frame, companion));
        if std::fs::symlink_metadata(&c_to).is_ok() {
            if same_bytes(companion, &c_to, opts.verify).unwrap_or(false) {
                copies.push((c_to, None));
            } else {
                tracing::warn!(
                    "import: {} not copied: {} is another file",
                    companion.display(),
                    c_to.display()
                );
                report.companions_left += 1;
            }
            continue;
        }
        if !run.given.insert(key(&c_to)) {
            report.companions_left += 1;
            continue;
        }
        let (h, b) = run
            .land(companion, &c_to, None)
            .with_context(|| tr!("{} (with {})", name_of(companion), name_of(&item.file)))?;
        let head = if total.is_some() && run.existing.by_head.contains_key(&b) {
            Some(
                greycard_library::hash_file(&c_to)
                    .with_context(|| format!("reading {}", c_to.display()))?,
            )
        } else {
            None
        };
        run.existing.add(c_to.clone(), b, h.clone(), head);
        report.files += 1;
        report.bytes += b;
        copies.push((c_to, Some(h)));
    }

    if let Some(backup) = &opts.backup {
        back_up(run, backup, &copies, reserve, report)?;
    }

    // A frame new to the destination, and its probe.
    let Some(body) = body else {
        return Ok(());
    };
    // A Lightroom develop in the XMP that came with it, taken before the
    // preset, which goes over it.
    if let Some(placement) = opts.placement {
        let mut sidecar = greycard_edit::Sidecar::load_as_file(&frame)
            .ok()
            .flatten()
            .unwrap_or_default();
        // A first `.gcd` keeps the camera's stars, laid here as read.
        greycard_edit_io::on_disk::camera_stars_on_first(&frame, &mut sidecar);
        if let Some(taken) =
            greycard_edit_io::lightroom::beside::take_and_save(&frame, &mut sidecar, placement)
                .filter(|t| t.saved)
        {
            report.lightroom += 1;
            report.past_edge += usize::from(taken.cropped.past_edge());
        }
    }
    if let (Some(preset), Some(placement)) = (&opts.preset, opts.placement) {
        let (preset, left_off) =
            crate::preset_fit::preset_fitted(preset, &opts.profiles, || body.clone());
        if left_off {
            tracing::warn!(
                "import: {}: the preset's camera profile was made for another camera, left off",
                name_of(&frame)
            );
            report.profile_left_off += 1;
        }
        // A `.gcd` that will not read is never written over, nor a newer
        // build's (§724): the preset is not laid on it.
        // Read as an open would read it, so the step's root is the start
        // the frame would have opened at: the settings', with its lift.
        use greycard_edit_io::on_disk::{Lift, fresh_sidecar, lift_unrecorded};
        // The start whole, the plain one under a default preset's in it.
        let fresh = fresh_sidecar(&frame, &opts.fresh);
        match greycard_edit::Sidecar::load(&frame, &fresh.start) {
            Ok(sidecar) => {
                let mut sidecar = sidecar.unwrap_or(fresh);
                lift_unrecorded(&frame, &mut sidecar, Lift::Read);
                greycard_edit_io::on_disk::camera_stars_on_first(&frame, &mut sidecar);
                crate::preset_fit::preset_at_start(
                    &mut sidecar,
                    None,
                    &frame,
                    &preset,
                    Some(placement),
                );
                if sidecar.current_label().is_some() && !sidecar.read_only() {
                    report.preset += 1;
                }
            }
            Err(e) => {
                tracing::warn!(
                    "import: {}: sidecar: {e}; the preset is not laid",
                    name_of(&frame)
                );
            }
        }
    }
    report.frames += 1;
    if let Some(folder) = frame.parent() {
        report.landed_in(folder);
    }
    Ok(())
}

/// The frame and its companions (`copies`, the frame first, each with
/// the card's hash when it is known) copied to the backup under the
/// same folders and names, from the destination's copies: the card is
/// the slow disk and may be the dying one. A name the backup already
/// holds with these bytes (by size, head and tail, or every byte with
/// Verify) is done; one holding other bytes moves the frame on to
/// `-1`, `-2`, stopping at the first that is free or holds these
/// bytes, so a re-run never makes another copy. The companions follow
/// the frame's backup name, as they follow its name in the destination.
fn back_up(
    run: &mut Run<'_>,
    backup: &Path,
    copies: &[(PathBuf, Option<String>)],
    reserve: usize,
    report: &mut Report,
) -> Result<()> {
    let opts = run.opts;
    let Some((frame, frame_hash)) = copies.first() else {
        return Ok(());
    };
    let rel = frame.strip_prefix(&opts.destination).unwrap_or(frame);
    let planned = backup.join(rel);
    let mut b_frame = planned.clone();
    let mut n = 1;
    let held = loop {
        if std::fs::symlink_metadata(&b_frame).is_err() {
            break false;
        }
        if same_bytes(frame, &b_frame, opts.verify).unwrap_or(false) {
            break true;
        }
        b_frame = numbered(&planned, n, reserve);
        n += 1;
    };
    if b_frame != planned {
        tracing::warn!(
            "import: the backup's {} is another file; {} is backed up as {}",
            planned.display(),
            name_of(frame),
            name_of(&b_frame)
        );
    }
    if !held {
        run.land(frame, &b_frame, frame_hash.as_deref())
            .context(tr!("the backup copy"))?;
        report.backed_up += 1;
    }
    for (file, hash) in &copies[1..] {
        let b_to = b_frame.with_file_name(companion_name(frame, &b_frame, file));
        if std::fs::symlink_metadata(&b_to).is_ok() {
            if !same_bytes(file, &b_to, opts.verify).unwrap_or(false) {
                tracing::warn!(
                    "import: the backup's {} is another file; {} is not backed up",
                    b_to.display(),
                    name_of(file)
                );
                report.companions_left += 1;
            }
            continue;
        }
        run.land(file, &b_to, hash.as_deref())
            .context(tr!("the backup copy"))?;
        report.backed_up += 1;
    }
    Ok(())
}

/// The folders a mounted volume may be under, as each desktop mounts
/// them. On Windows each drive is a volume of its own.
/// `GREYCARD_MOUNTS`, a list of folders in the platform's `PATH`
/// form, is looked under instead when it is set: a card for a test
/// or a snapshot, with nothing mounted.
pub fn volumes() -> Vec<PathBuf> {
    if let Some(list) = std::env::var_os("GREYCARD_MOUNTS") {
        return std::env::split_paths(&list)
            .flat_map(|p| volumes_under(&p))
            .collect();
    }
    let mut out = Vec::new();
    #[cfg(windows)]
    {
        // A and B are floppies, and asking one that is not there can
        // wait on the drive.
        for letter in b'C'..=b'Z' {
            out.push(PathBuf::from(format!("{}:\\", letter as char)));
        }
    }
    #[cfg(not(windows))]
    {
        let mut parents = Vec::new();
        if cfg!(target_os = "macos") {
            parents.push(PathBuf::from("/Volumes"));
        } else {
            if let Some(user) = std::env::var_os("USER") {
                parents.push(Path::new("/run/media").join(&user));
                parents.push(Path::new("/media").join(&user));
            }
            parents.push(PathBuf::from("/media"));
        }
        for parent in parents {
            out.extend(volumes_under(&parent));
        }
    }
    out
}

/// The folders in `parent`, sorted: the volumes mounted there.
pub fn volumes_under(parent: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(parent)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// The first of `volumes` with a camera's `DCIM` folder on it, that
/// folder. Each check is a stat or two, but a stat of a sleeping or
/// network drive can wait: never call this on the window's thread.
pub fn find_card(volumes: &[PathBuf]) -> Option<PathBuf> {
    volumes.iter().find_map(|v| {
        let dcim = v.join("DCIM");
        dcim.is_dir().then_some(dcim)
    })
}

#[cfg(test)]
mod tests;
