//! A Lightroom Classic catalog brought across: the metadata exactly,
//! the develop settings as an approximation, the collections and their
//! sets, the smart collections whose rules the filter language has,
//! and the root folders as the library's roots.
//!
//! An `.lrcat` is a SQLite database, opened here read-only and never
//! written; Lightroom locks it while it runs, so the import refuses a
//! catalog with Lightroom's `.lock` beside it and is meant for a copy.
//! Lightroom keeps it in write-ahead mode, the newest changes in the
//! `-wal` beside it until it quits: with a log that holds changes the
//! two are read together, and without one the catalog is opened
//! immutable, so a dry run makes no file beside it ([`Wal`]).
//! The tables have barely moved in years, but a schema this import was
//! not tested against is refused by its number ([`KNOWN`]) rather than
//! read on a guess.
//!
//! **Where each piece lands.** The rating, the pick flag, the color
//! label, the keywords (a keyword under others as the slash path the
//! meta keeps, `Places/Scotland/Skye`), the title and the caption go
//! to the sidecar's meta as the catalog has them. The develop settings
//! are the catalog's Lua table of Camera Raw keys, mapped by
//! [`greycard_edit_io::lightroom::read_table`] and recorded as one named
//! state over the frame's starting edit, for the user to see and
//! redo, the crop with them where the file says its size
//! ([`greycard_edit_io::lightroom::crop`]); what the mapper has no place
//! for is counted by name. A
//! virtual copy becomes a version of its file under the copy's name;
//! the meta is the file's, so a copy rated or labeled apart from its
//! master keeps the master's, and is counted. Collections and sets go
//! to the collections file under a set named for the catalog, a smart
//! collection when every rule has a term in the filter language (a
//! rule on the camera or the lens asked of the names the catalog's and
//! the library's cameras and lenses go by), and anything else is named
//! in the report with why; Lightroom's six stock smart collections, as
//! every catalog has them, are counted and left out. Stacks go to the
//! stacks' files beside the collections, a virtual copy in one as its
//! version.
//!
//! **Where the files are now.** A root folder's path is the one it had
//! on the machine the catalog lived on, so each is mapped to where it
//! is now (`--root A:/Photos=/photos`, the catalog's path or a folder
//! above it, or the root's name), and a mapping is taken only when
//! some of the catalog's files are found under it. A root not mapped
//! is looked for where the catalog says it is, then in a folder of its
//! name beside the catalog or under the library's roots.
//!
//! **A dry run first.** [`import`] without `write` reads everything,
//! looks at the disk and the sidecars already there, and reports what
//! a write would do; it writes nothing. With `write`, the sidecars are
//! written through the sidecar's own save, the collections through
//! theirs, and the roots through the roots file's; a frame whose
//! sidecar already holds history, versions or meta is left alone
//! unless `force`.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use greycard_edit::meta::{Flag, Label, Meta, STARS};
use greycard_edit::{Edit, Placement, Sidecar};
use greycard_edit_io::lightroom::{self, PROCESS_2012, Value};
use greycard_edit_io::on_disk::starting_of;
use rusqlite::{Connection, OpenFlags};

use greycard_edit_io::lightroom::crop::Crop;

use crate::collections::{self, Collection, Reference, Smart};
use crate::filter::{Filter, Saved};
use crate::roots::{self, Roots};
use crate::stacks::{self, Stack};

#[cfg(test)]
mod bench;
mod listing;
mod sheet;
pub use sheet::Sheet;

/// The catalog schemas this import was tested against: the number
/// the catalog's `Adobe_DBVersion` holds, and which Lightroom wrote the
/// catalogs it was tested on.
pub const KNOWN: [(i64, &str); 2] = [
    (1_500_000, "Lightroom Classic 15.2 and 15.3"),
    (1_504_001, "Lightroom Classic 15.4 to 16.0"),
];

/// How many of a root's first files are looked for to take a mapping,
/// beside a sample spread through them ([`GUESS_CHECKED`]).
const CHECKED: usize = 5;

/// Why a catalog could not be imported.
#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("{path}: {source}")]
    Open {
        path: PathBuf,
        source: rusqlite::Error,
    },
    #[error("{0}: Lightroom has it open (the .lock beside it); quit Lightroom, or import a copy")]
    Locked(PathBuf),
    #[error("{0} is not a Lightroom catalog: it has no Adobe_DBVersion")]
    NotACatalog(PathBuf),
    #[error(
        "{path} is catalog schema {found}, which this import was not tested against; \
         it knows {known}"
    )]
    Unknown {
        path: PathBuf,
        found: i64,
        known: String,
    },
    #[error("reading the catalog: {0}")]
    Db(#[from] rusqlite::Error),
    /// SQLite found the catalog's file corrupt, or we did, reading it.
    #[error("this catalog is damaged")]
    Damaged,
    /// Past SQLite's limits, or ours, on what one catalog may hold.
    #[error("this catalog is too large to read")]
    TooLarge,
    #[error("--root {0}: {1}")]
    Root(String, String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    /// Told to stop before it wrote anything: [`import_until`].
    #[error("stopped before it was done")]
    Stopped,
}

impl ImportError {
    /// An error of reading the catalog at `path` as an import says it: a
    /// damaged catalog and one too large in our words, SQLite's own kept
    /// for the log.
    fn plain(self, path: &Path) -> Self {
        use rusqlite::ErrorCode;
        let (Self::Open { source, .. } | Self::Db(source)) = &self else {
            return self;
        };
        let plain = match source.sqlite_error_code() {
            Some(ErrorCode::DatabaseCorrupt) => Self::Damaged,
            Some(ErrorCode::TooBig) => Self::TooLarge,
            _ => return self,
        };
        log::warn!("reading the catalog {}: {source}", crate::tilde(path));
        plain
    }
}

/// What the import is asked to do.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Where the catalog's roots are now: a root's path as the catalog
    /// has it, a folder above it, or its name, and the folder here.
    pub roots: Vec<(String, PathBuf)>,
    /// Write; without it, a dry run.
    pub write: bool,
    /// Write over a sidecar that has history, versions or meta.
    pub force: bool,
    /// The set the collections go under; none for the catalog's name,
    /// an empty one for none at all.
    pub set: Option<String>,
    /// The library: the roots file and the collections are beside it.
    pub library: PathBuf,
    /// The editor's setting for where a new sidecar goes: under the
    /// folder's `.greycard` rather than beside the file. A folder that
    /// has a `.greycard` already gets its new sidecars there either way.
    pub sidecars_in_folder: bool,
    /// Leave out the books, prints, slideshows and web pages; without
    /// it, each comes as a collection of its frames.
    pub no_creations: bool,
    /// Whether a folder, as the index keys it, is on this machine's own
    /// disks with no share below it: asked, once the catalog's roots are
    /// found, of each one's folder and of the library's, and where all
    /// are, more files are written at once ([`Writers`]). To say no when
    /// it cannot be told. With nobody to ask, all are taken for a
    /// share's.
    pub on_own_disks: Option<fn(&Path) -> bool>,
}

/// How far a long import has come, for a caller that shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    /// The catalog read; its roots' folders being looked for, the
    /// `done`th of `of` under way. Each is looked for where the catalog
    /// says, beside the catalog and three deep under the library's
    /// roots, which over a network share is the slow part.
    Mapping { done: usize, of: usize },
    /// The roots' folders found; their files being looked for, and their
    /// sidecars read.
    Looking { done: usize, of: usize },
    /// The sidecars being written, a file at a time.
    Writing { done: usize, of: usize },
    /// The collections, the stacks and the roots being written.
    Finishing,
}

/// How far the import has come, as the sheet, the status line and the
/// command say it.
impl fmt::Display for Progress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let n = crate::grouped;
        match *self {
            Progress::Mapping { done, of } => {
                write!(
                    f,
                    "looking for the catalog's folders, {} of {}",
                    n(done),
                    n(of)
                )
            }
            Progress::Looking { done, of } => {
                write!(
                    f,
                    "looking for the catalog's files, {} of {}",
                    n(done),
                    n(of)
                )
            }
            Progress::Writing { done, of } => write!(f, "writing {} of {} frames", n(done), n(of)),
            Progress::Finishing => f.write_str("the collections, the stacks and the roots"),
        }
    }
}

impl Progress {
    /// The status line's and the command's line for how far the import
    /// has come.
    pub fn line(&self) -> String {
        format!("importing the catalog: {self}")
    }
}

/// Which of the import's steps a terminal or a log says: a line a
/// second at most through a step's counts, but each of the catalog's
/// folders (each slow to look for over a share), a step's first count
/// and its last, and the finish always. The sheet's throttle, at a
/// pace a person reads rather than a window redraws.
#[derive(Debug, Default)]
pub struct Pace {
    last: Option<(std::time::Instant, std::mem::Discriminant<Progress>)>,
}

impl Pace {
    /// Whether `p`, heard at `now`, is said.
    pub fn due(&mut self, p: Progress, now: std::time::Instant) -> bool {
        let kind = std::mem::discriminant(&p);
        let ends = match p {
            Progress::Mapping { .. } | Progress::Finishing => true,
            Progress::Looking { done, of } | Progress::Writing { done, of } => done >= of,
        };
        let due = match self.last {
            None => true,
            Some((at, was)) => {
                ends || was != kind || now.duration_since(at) >= std::time::Duration::from_secs(1)
            }
        };
        if due {
            self.last = Some((now, kind));
        }
        due
    }
}

/// What the catalog keeps of a file's frame, which its crop is laid
/// over: its size before any turn, Lightroom's orientation code, and
/// the focal length as 35 mm film would have it, which the Transform's
/// tilt sliders go by.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shape {
    pub size: Option<(f64, f64)>,
    pub orientation: Option<String>,
    pub focal35: Option<f64>,
}

/// A stack of the catalog: its images, the top first.
#[derive(Debug, Clone)]
pub(crate) struct CatalogStack {
    pub(crate) images: Vec<i64>,
    pub(crate) collapsed: bool,
}

/// A root folder of the catalog.
#[derive(Debug, Clone)]
pub(crate) struct CatalogRoot {
    pub(crate) id: i64,
    /// As the catalog has it: absolute, on the machine it lived on.
    pub(crate) path: String,
    pub(crate) name: String,
}

/// One image of the catalog: a file's own, or a virtual copy of it.
#[derive(Debug, Clone)]
pub(crate) struct Image {
    pub(crate) id: i64,
    pub(crate) file: i64,
    pub(crate) root: i64,
    /// The file's folder under its root, and its name: each one string
    /// for all the images that have it ([`Image::relative`]).
    pub(crate) folder: Arc<str>,
    pub(crate) name: Arc<str>,
    /// The image it is a virtual copy of.
    pub(crate) master: Option<i64>,
    pub(crate) copy_name: Option<String>,
    /// What it says but for its keywords, which are one string each for
    /// all the images that have them ([`Image::meta`]).
    pub(crate) said: Meta,
    pub(crate) keywords: Vec<Arc<str>>,
    /// The catalog states a rating, 0 included; a NULL says nothing of
    /// it.
    pub(crate) rated: bool,
    /// A label whose text is no color's (a renamed label set).
    pub(crate) odd_label: Option<String>,
    pub(crate) develop: Option<String>,
    pub(crate) process: Option<String>,
    pub(crate) edited: bool,
    pub(crate) shape: Shape,
    /// The file's size in bytes when it was imported, as the catalog's
    /// `importHash` ends with it.
    pub(crate) size: Option<u64>,
    /// `Adobe_images.captureTime`: Lightroom's capture time for the
    /// image, local with no zone (`2022-11-02T09:05:33`), which differs
    /// from the file's own when the time was corrected there.
    pub(crate) captured: Option<String>,
}

impl Image {
    /// The file under its root, slash-separated.
    pub(crate) fn relative(&self) -> String {
        join_relative(&self.folder, &self.name)
    }

    /// Its meta whole, with a copy of its keywords.
    pub(crate) fn meta(&self) -> Meta {
        let mut meta = self.said.clone();
        meta.set_keywords(self.keywords.iter().map(|k| k.to_string()).collect());
        meta
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Kind {
    Plain,
    Smart(String),
    Set,
    /// A book, print, slideshow or web page: its frames are a
    /// collection's, its layout is not carried.
    Creation(String),
}

#[derive(Debug, Clone)]
struct Node {
    id: i64,
    name: String,
    parent: Option<i64>,
    kind: Kind,
    system: bool,
    members: Vec<i64>,
}

/// The catalog as read.
pub(crate) struct Catalog {
    pub(crate) schema: i64,
    pub(crate) written_by: &'static str,
    pub(crate) roots: Vec<CatalogRoot>,
    pub(crate) images: Vec<Image>,
    nodes: Vec<Node>,
    pub(crate) stacks: Vec<CatalogStack>,
    pub(crate) wal: Wal,
    /// The cameras and the lenses its images name, as Lightroom spells
    /// them (the files' EXIF), and which image names which.
    pub(crate) cameras: Vec<String>,
    pub(crate) lenses: Vec<String>,
    pub(crate) exif: Vec<ExifNames>,
}

/// The camera and the lens an image of the catalog names.
#[derive(Debug, Clone)]
pub(crate) struct ExifNames {
    pub(crate) image: i64,
    pub(crate) camera: Option<Arc<str>>,
    pub(crate) lens: Option<Arc<str>>,
}

/// How a root's folder here was found.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Found {
    /// Not found, and not mapped.
    #[default]
    Not,
    /// A mapping said so.
    Given,
    /// Where the catalog says.
    AsCatalogSays,
    /// A folder of the root's name beside the catalog, or the catalog's
    /// own folder by that name.
    BesideCatalog,
    /// A folder of the root's name under this root of the library.
    UnderRoot(PathBuf),
}

/// One root of the catalog: where it is now and what was found there.
#[derive(Debug, Clone, PartialEq)]
pub struct RootReport {
    /// As the catalog has it.
    pub catalog: String,
    pub name: String,
    /// Where it was looked for, and how that was found.
    pub local: Option<PathBuf>,
    pub how: Found,
    /// Of the first few files looked for, how many were there.
    pub checked: usize,
    pub checked_found: usize,
    /// Whether the mapping was taken: some of its files are there.
    pub confirmed: bool,
    pub files: usize,
    pub found: usize,
    /// The nearest a guess came when it took nothing: a folder of the
    /// root's name holding some of the sample, short of all but one or
    /// at other sizes.
    pub near_miss: Option<NearMiss>,
}

/// A folder of a root's name a guess did not take, and why.
#[derive(Debug, Clone, PartialEq)]
pub struct NearMiss {
    pub dir: PathBuf,
    /// Of the files looked for, how many it holds.
    pub there: usize,
    pub looked_for: usize,
    /// Most of those whose size the catalog keeps are at another size.
    pub other_sizes: bool,
}

impl NearMiss {
    /// What a report says of it, a folder chosen being taken on any file.
    pub fn said(&self, voice: Voice) -> String {
        let take = match voice {
            Voice::Command => "--root it to take it",
            Voice::Sheet => "choose it to take it",
        };
        if self.other_sizes {
            format!(
                "{} holds {} of {} looked for, most at other sizes than the catalog's, \
                 another shoot's files of the same names it may be; {take}",
                self.dir.display(),
                self.there,
                self.looked_for
            )
        } else {
            format!(
                "{} holds {} of {} looked for; {take}",
                self.dir.display(),
                self.there,
                self.looked_for
            )
        }
    }
}

/// What a write did with one of the catalog's roots found here.
#[derive(Debug, Clone, PartialEq)]
pub enum Rooted {
    Added,
    /// Added, taking in this many roots under it.
    Absorbed(usize),
    Already,
    /// Under this root of the library already.
    Under(PathBuf),
    NotAdded(String),
}

impl Rooted {
    /// Whether the library has a new root for it.
    pub fn added(&self) -> bool {
        matches!(self, Rooted::Added | Rooted::Absorbed(_))
    }

    /// What a report says of it, its paths said through `path`.
    pub fn said(&self, path: &dyn Fn(&Path) -> String) -> String {
        match self {
            Rooted::Added => "added".to_string(),
            Rooted::Absorbed(n) => format!("added, taking in {n} roots under it"),
            Rooted::Already => "a root already".to_string(),
            Rooted::Under(by) => format!("under {}", path(by)),
            Rooted::NotAdded(e) => format!("not added: {e}"),
        }
    }
}

/// A collection as it is to land.
#[derive(Debug, Clone, PartialEq)]
pub struct CollectionReport {
    /// Its name with the sets it is in, as typed (`Sets/Name`).
    pub name: String,
    pub frames: usize,
    pub found: usize,
    /// A book, print, slideshow or web page's kind, for one of those.
    pub creation: Option<String>,
}

/// What was written, with `write`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Written {
    pub sidecars: usize,
    /// Of them, those under their folder's `.greycard`.
    pub in_folder: usize,
    pub left_alone: usize,
    /// Of the sidecars, those written over with `force`: their frame's
    /// sidecar held history, versions or meta, or would not read.
    pub written_over: usize,
    pub failed: Vec<(PathBuf, String)>,
    /// Each root found, and what became of it in the library's roots.
    pub roots: Vec<(PathBuf, Rooted)>,
    pub collections: usize,
    /// Collections of the same name there already: frames added to
    /// them, or all there and the file left as it was.
    pub joined: usize,
    pub collections_there: usize,
    pub smart: usize,
    pub smart_there: usize,
    /// A virtual copy in a collection whose version is not in the
    /// sidecar (left alone without one): the frame's own taken instead.
    pub copies_as_own: usize,
    /// Crops carried, those drawn in to stay on the turned picture, and
    /// those not carried by why.
    pub crops: usize,
    pub crops_drawn_in: usize,
    pub crops_not_carried: BTreeMap<String, usize>,
    /// Frames whose crop reaches past the picture's edge with Past the
    /// edge on, as Lightroom had it: a crop carried so, or the whole
    /// frame under a Transform with no crop ([`Cropped::past_edge`]).
    pub crops_past_edge: usize,
    /// Lightroom's Transforms (an Upright, the sliders, or both)
    /// carried as a turn, tilts, a stretch and a shear, and those not
    /// carried by why.
    pub transforms: usize,
    pub transforms_not_carried: BTreeMap<String, usize>,
    /// Frames turned in Lightroom whose turn was carried; those Flipped
    /// there, whose mirror is not; and orientation codes not read.
    pub turned: usize,
    pub flips: usize,
    pub orientations_unread: BTreeMap<String, usize>,
    /// The raws whose sidecars were written, as the import found them.
    pub frames: Vec<PathBuf>,
    /// Stacks written, there already, and not written by why.
    pub stacks: usize,
    pub stacks_there: usize,
    pub stacks_not_written: BTreeMap<String, usize>,
    /// Frames given the shift that carries the capture time corrected
    /// in Lightroom, and those with a Lightroom time whose file's own
    /// could not be read to compare it with.
    pub time_shifted: usize,
    pub time_unread: usize,
    /// Bytes of the raws read for their probes and stances, for the log.
    pub read: u64,
}

/// What the report says of `n` crops let past the picture's edge
/// ([`Written::crops_past_edge`]), `n` written as `said`: in the
/// command's lines and the sheet's alike.
fn past_edge_line(n: usize, said: &str) -> String {
    if n == 1 {
        format!("{said} reaches past the picture's edge")
    } else {
        format!("{said} reach past the picture's edge")
    }
}

impl Written {
    /// What one frame's write counted, added to these: the counts the
    /// frame's sidecar and its crops and turns make.
    fn absorb(&mut self, frame: Written) {
        self.crops += frame.crops;
        self.crops_drawn_in += frame.crops_drawn_in;
        for (why, n) in frame.crops_not_carried {
            *self.crops_not_carried.entry(why).or_default() += n;
        }
        self.crops_past_edge += frame.crops_past_edge;
        self.transforms += frame.transforms;
        for (why, n) in frame.transforms_not_carried {
            *self.transforms_not_carried.entry(why).or_default() += n;
        }
        self.turned += frame.turned;
        self.flips += frame.flips;
        for (code, n) in frame.orientations_unread {
            *self.orientations_unread.entry(code).or_default() += n;
        }
        self.time_shifted += frame.time_shifted;
        self.time_unread += frame.time_unread;
        self.read += frame.read;
    }
}

/// What an import found, and what it would do or did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Report {
    pub catalog: PathBuf,
    pub schema: i64,
    pub written_by: String,
    pub roots: Vec<RootReport>,
    pub images: usize,
    pub files: usize,
    pub copies: usize,
    pub found: usize,
    pub missing: usize,
    pub with_edits: usize,
    /// Of them, those whose file was found: what a write carries.
    pub with_edits_found: usize,
    /// What the develop settings held that has no place here, by name,
    /// and on how many images.
    pub not_carried: BTreeMap<String, usize>,
    pub unreadable_develop: usize,
    /// Edits on the 2003 or 2010 process, further from Lightroom's.
    pub old_process: usize,
    pub with_meta: usize,
    pub with_meta_found: usize,
    pub odd_labels: BTreeMap<String, usize>,
    pub copies_found: usize,
    /// Copies whose meta differs from their master's.
    pub copies_apart: usize,
    pub keywords: usize,
    pub keyworded: usize,
    /// The developed images with a crop, and those whose file was found:
    /// each carried where the file says its size.
    pub crops: usize,
    pub crops_found: usize,
    /// The developed images whose Transform (an Upright, the sliders,
    /// or both) the perspective's sliders reach, and those whose file
    /// was found.
    pub transforms: usize,
    pub transforms_found: usize,
    /// The images with Lightroom's orientation; those whose orientation
    /// there is mirrored (a Flip), and those found; codes not read.
    pub oriented: usize,
    pub flipped: usize,
    pub flipped_found: usize,
    pub orientations_unread: BTreeMap<String, usize>,
    pub stacks: usize,
    /// Stacks with at least two of their images' files found: what a
    /// write can carry.
    pub stacks_found: usize,
    pub sets: usize,
    pub collections: Vec<CollectionReport>,
    /// Each smart collection translated, as typed, with its filter.
    pub smart: Vec<(String, String)>,
    /// Each one not, with why.
    pub smart_skipped: Vec<(String, String)>,
    /// Lightroom's own six as every catalog has them, left out.
    pub smart_stock: usize,
    /// The smart collections with a rule on a camera or a lens:
    /// translated, and skipped for whatever reason (a rule matching no
    /// camera or lens known, one matching several, or any other rule of
    /// the collection with no term).
    pub exif_rules: usize,
    pub exif_rules_skipped: usize,
    /// The books, prints, slideshows and web pages left out, by name.
    pub creations_left: Vec<String>,
    /// Where a new sidecar goes, as the setting says.
    pub sidecars_in_folder: bool,
    /// What the catalog's write-ahead log says of how it was read.
    pub wal: Wal,
    /// Frames whose sidecar has history, versions or meta already.
    pub already: usize,
    pub unreadable_sidecars: Vec<(PathBuf, String)>,
    pub written: Option<Written>,
}

/// How the catalog's write-ahead log stood when it was read. Lightroom
/// keeps its catalogs in SQLite's write-ahead mode: the newest changes
/// sit in `<catalog>-wal` until Lightroom quits, so a catalog copied
/// without it while Lightroom ran is missing them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Wal {
    /// Not in write-ahead mode, or its log there and empty: all of it is
    /// in the catalog.
    #[default]
    Whole,
    /// In write-ahead mode with no log beside it: whole when Lightroom
    /// had quit before it was copied, else missing the newest changes.
    Absent,
    /// [`Wal::Absent`] where Lightroom last had the catalog: most likely
    /// whole, Lightroom having taken in its log and removed it as it
    /// quit. Nothing in the file tells that clean close from a copy made
    /// while Lightroom ran and put back at the same path, so it is still
    /// said, as something the import can go ahead past.
    InPlace,
    /// Its log beside it with changes in it, read with them.
    Read,
}

/// Read the catalog at `path` and report what importing it would do;
/// with `options.write`, do it.
pub fn import(path: &Path, options: &Options) -> Result<Report, ImportError> {
    import_with(path, options, &mut |_| {})
}

/// [`import`], saying how far it has come to `progress` as it goes.
pub fn import_with(
    path: &Path,
    options: &Options,
    progress: &mut dyn FnMut(Progress),
) -> Result<Report, ImportError> {
    import_until(path, options, progress, &AtomicBool::new(false))
}

/// [`import_with`], ending in [`ImportError::Stopped`] soon after `stop`
/// is set: between one folder or file looked at and the next. A write
/// heeds it until its first sidecar is written and goes to its end
/// after, so a stop never leaves it half done.
pub fn import_until(
    path: &Path,
    options: &Options,
    progress: &mut dyn FnMut(Progress),
    stop: &AtomicBool,
) -> Result<Report, ImportError> {
    import_looked(path, options, None, progress, stop, None).map(|(report, _)| report)
}

/// [`import_until`] writing `threads` files at once.
#[cfg(test)]
fn import_on(
    path: &Path,
    options: &Options,
    told: &mut dyn FnMut(Progress),
    stop: &AtomicBool,
    threads: usize,
) -> Result<Report, ImportError> {
    import_looked(path, options, None, told, stop, Some(threads)).map(|(report, _)| report)
}

/// [`import_until`] with the [`Look`] of an import of the same catalog
/// before it, a dry run's for its write: where the folders and files
/// are and what each sidecar held is taken from it, and the disk is
/// not asked again. Over a share the look is a round trip a folder and
/// one a sidecar, and a sheet that checks and then writes paid it
/// three times. The look given back is the one used, for the next.
///
/// `options.roots` must be what the look was made with, or what it
/// took from them: they are not read again. A look of a catalog that
/// has changed since, or of another library, is passed over and made
/// afresh. What changed on the disk since the look: a file gone fails
/// at its write and is named; one that came is not seen; and each
/// sidecar is read again by its frame's write, which weighs it as the
/// look would have where the two differ.
pub fn import_from(
    path: &Path,
    options: &Options,
    look: Option<Look>,
    progress: &mut dyn FnMut(Progress),
    stop: &AtomicBool,
) -> Result<(Report, Look), ImportError> {
    import_looked(path, options, look, progress, stop, None)
}

/// How a catalog's file stood when it was read: its length and when it
/// was last written, and its log's beside it.
type Stamp = [Option<(u64, std::time::SystemTime)>; 2];

fn stamp_of(catalog: &Path) -> Stamp {
    let of = |p: &Path| {
        let m = std::fs::metadata(p).ok()?;
        Some((m.len(), m.modified().ok()?))
    };
    let mut log = catalog.as_os_str().to_owned();
    log.push("-wal");
    [of(catalog), of(Path::new(&log))]
}

/// What an import found on the disk before it wrote anything: where
/// the catalog's folders and files are, and what the sidecars there
/// held. Given to the next import of the catalog ([`import_from`]), it
/// is not looked for again.
#[derive(Debug, Clone)]
pub struct Look {
    catalog: PathBuf,
    stamp: Stamp,
    library: PathBuf,
    /// Each root as [`map_roots`] reported it, its files not yet
    /// counted.
    roots: Vec<RootReport>,
    local_roots: HashMap<i64, PathBuf>,
    /// Where each image's file is, when its root is mapped and it is
    /// there.
    at: HashMap<i64, PathBuf>,
    /// How many files were looked for, and how many of them were not
    /// there.
    files: usize,
    missing: usize,
    /// The files whose sidecars hold edits of their own, or would not
    /// read.
    kept: HashMap<i64, bool>,
    /// Those that are Lightroom's alone, by the save they were looked at
    /// in: replaced by the first image written to the file, and only
    /// while no write of this run has saved over them.
    lightroom_alone: HashMap<i64, u64>,
    already: usize,
    unreadable_sidecars: Vec<(PathBuf, String)>,
}

impl Look {
    /// Whether it found every folder and every file of the catalog.
    /// One that did not is worth making again when asked: the folder
    /// may have been mounted since, or the files copied in.
    pub fn whole(&self) -> bool {
        self.missing == 0 && self.roots.iter().all(|r| r.confirmed)
    }

    /// Whether this is a look of the catalog at `path` as it stands
    /// now, for the library of `options`.
    fn fits(&self, path: &Path, stamp: &Stamp, options: &Options) -> bool {
        self.catalog == path && self.stamp == *stamp && self.library == options.library
    }

    /// The look itself: each root's folder found, each file looked for
    /// in its folder's listing, and each sidecar a listing does not
    /// rule out read.
    fn of(
        path: &Path,
        stamp: Stamp,
        catalog: &Catalog,
        options: &Options,
        progress: &mut dyn FnMut(Progress),
        stop: &AtomicBool,
    ) -> Result<Look, ImportError> {
        let stopped = || {
            if stop.load(Ordering::Relaxed) {
                Err(ImportError::Stopped)
            } else {
                Ok(())
            }
        };
        let near = Near::of(path, &options.library);
        let (roots, local_roots) = map_roots(catalog, &options.roots, &near, progress, stop)?;
        // A stop during the last root's search left its candidates short.
        stopped()?;
        // Looking for each file, then reading each one's sidecar.
        let looking =
            catalog.images.len() + catalog.images.iter().filter(|i| i.master.is_none()).count();
        let mut looked = 0;
        // Where each image's file is, when its root is mapped and it is
        // there.
        let mut at: HashMap<i64, PathBuf> = HashMap::new();
        let mut files: HashMap<i64, bool> = HashMap::new();
        // Each folder listed once, for both looks.
        let mut listings = listing::Listings::default();
        for image in &catalog.images {
            stopped()?;
            looked += 1;
            if looked % 25 == 0 {
                progress(Progress::Looking {
                    done: looked,
                    of: looking,
                });
            }
            let Some(local) = local_roots.get(&image.root) else {
                files.entry(image.file).or_insert(false);
                continue;
            };
            let Some(path) = under(local, &image.relative()) else {
                files.entry(image.file).or_insert(false);
                continue;
            };
            let there = *files
                .entry(image.file)
                .or_insert_with(|| listings.is_file(&path));
            if there {
                at.insert(image.id, path);
            }
        }
        let mut already = 0;
        let mut unreadable_sidecars = Vec::new();
        // The sidecars there already, a frame's own image standing for
        // its file.
        let mut kept: HashMap<i64, bool> = HashMap::new();
        // Those that are Lightroom's alone, by the save they were looked at
        // in: replaced by the first image written to the file, and only
        // while no write of this run has saved over them.
        let mut lightroom_alone: HashMap<i64, u64> = HashMap::new();
        for image in catalog.images.iter().filter(|i| i.master.is_none()) {
            stopped()?;
            looked += 1;
            if looked % 25 == 0 {
                progress(Progress::Looking {
                    done: looked,
                    of: looking,
                });
            }
            let Some(raw) = at.get(&image.id) else {
                continue;
            };
            if !listings.may_have_sidecar(raw) {
                continue;
            }
            match Sidecar::load_as_file(raw) {
                Ok(Some(s)) if has_content(&s) => {
                    already += 1;
                    kept.insert(image.file, true);
                }
                Ok(Some(s)) if lightroom_only(&s) => {
                    lightroom_alone.insert(image.file, s.saved);
                }
                Ok(_) => {}
                Err(e) => {
                    unreadable_sidecars.push((raw.clone(), e.to_string()));
                    kept.insert(image.file, true);
                }
            }
        }
        progress(Progress::Looking {
            done: looked,
            of: looking,
        });
        Ok(Look {
            catalog: path.to_path_buf(),
            stamp,
            library: options.library.clone(),
            roots,
            local_roots,
            at,
            files: files.len(),
            missing: files.values().filter(|there| !**there).count(),
            kept,
            lightroom_alone,
            already,
            unreadable_sidecars,
        })
    }
}

/// [`import_until`], on the look of an import before it where one
/// fits ([`import_from`]), and the look it used; writing `threads`
/// files at once, or as many as its folders' disks take well
/// ([`Writers`]).
fn import_looked(
    path: &Path,
    options: &Options,
    look: Option<Look>,
    told: &mut dyn FnMut(Progress),
    stop: &AtomicBool,
    threads: Option<usize>,
) -> Result<(Report, Look), ImportError> {
    let stopped = || {
        if stop.load(Ordering::Relaxed) {
            Err(ImportError::Stopped)
        } else {
            Ok(())
        }
    };
    // The log hears what the sheet and the command say, at a line a
    // second: a night's write over a share is otherwise silent in it.
    let mut pace = Pace::default();
    let progress: &mut dyn FnMut(Progress) = &mut |p| {
        if pace.due(p, std::time::Instant::now()) {
            log::info!("{}", p.line());
        }
        told(p);
    };
    // Before the read, so a catalog written during it is not taken for
    // the one read.
    let stamp = stamp_of(path);
    let catalog = read_until(path, stop);
    stopped()?;
    let catalog = catalog.map_err(|e| e.plain(path))?;
    log::info!(
        "importing the catalog {} ({}, schema {}), {}: {} roots, {} images, {} files",
        crate::tilde(path),
        catalog.written_by,
        catalog.schema,
        match (options.write, options.force) {
            (false, _) => "a dry run",
            (true, false) => "a write",
            (true, true) => "a forced write",
        },
        catalog.roots.len(),
        catalog.images.len(),
        catalog.images.iter().filter(|i| i.master.is_none()).count(),
    );
    let reused = look.as_ref().is_some_and(|l| l.fits(path, &stamp, options));
    let look = match look {
        Some(look) if reused => {
            log::info!("the catalog's folders, files and sidecars as the look before found them");
            look
        }
        _ => Look::of(path, stamp, &catalog, options, progress, stop)?,
    };
    let Look {
        roots,
        local_roots,
        at,
        kept,
        lightroom_alone,
        ..
    } = &look;
    let mut report = Report {
        catalog: path.to_path_buf(),
        schema: catalog.schema,
        written_by: catalog.written_by.to_string(),
        images: catalog.images.len(),
        stacks: catalog.stacks.len(),
        sidecars_in_folder: options.sidecars_in_folder,
        wal: catalog.wal,
        ..Report::default()
    };
    report.roots = roots
        .iter()
        .cloned()
        .map(|mut r| {
            let id = catalog
                .roots
                .iter()
                .find(|c| c.path == r.catalog)
                .map(|c| c.id);
            let of_root = catalog
                .images
                .iter()
                .filter(|i| Some(i.root) == id && i.master.is_none());
            r.files = of_root.clone().count();
            r.found = of_root.filter(|i| at.contains_key(&i.id)).count();
            r
        })
        .collect();
    report.files = look.files;
    report.already = look.already;
    report.unreadable_sidecars = look.unreadable_sidecars.clone();
    report.copies = catalog.images.iter().filter(|i| i.master.is_some()).count();
    report.found = at.len();
    report.missing = report.images - report.found;
    let by_id: HashMap<i64, &Image> = catalog.images.iter().map(|i| (i.id, i)).collect();
    // Each by where its one string is, looked at once below.
    let mut keywords: HashSet<*const str> = HashSet::new();
    for image in &catalog.images {
        let found = at.contains_key(&image.id);
        if image.edited {
            report.with_edits += 1;
            report.with_edits_found += usize::from(found);
            if image
                .process
                .as_deref()
                .and_then(|p| p.trim().parse::<f32>().ok())
                .is_some_and(|p| p < PROCESS_2012)
            {
                report.old_process += 1;
            }
        }
        if let Some(code) = image.shape.orientation.as_deref().map(str::trim) {
            report.oriented += 1;
            match lightroom::crop::orientation_of(code) {
                Some(o) if lightroom::crop::mirrors(o) => {
                    report.flipped += 1;
                    report.flipped_found += usize::from(found);
                }
                Some(_) => {}
                None => {
                    *report
                        .orientations_unread
                        .entry(code.to_string())
                        .or_default() += 1
                }
            }
        }
        if let Some(label) = &image.odd_label {
            *report.odd_labels.entry(label.clone()).or_default() += 1;
        }
        match image.master.and_then(|m| by_id.get(&m)) {
            Some(master) => {
                report.copies_found += usize::from(found);
                if master.said != image.said || master.keywords != image.keywords {
                    report.copies_apart += 1;
                }
            }
            None => {
                if !image.said.is_empty() || !image.keywords.is_empty() {
                    report.with_meta += 1;
                    report.with_meta_found += usize::from(found);
                }
                if !image.keywords.is_empty() {
                    report.keyworded += 1;
                }
                keywords.extend(image.keywords.iter().map(Arc::as_ptr));
            }
        }
    }
    let held = catalog.images.iter().flat_map(|i| &i.keywords);
    let words: HashSet<String> = held
        .filter(|k| keywords.remove(&Arc::as_ptr(k)))
        .map(|k| k.to_lowercase())
        .collect();
    report.keywords = words.len();
    let develops = Develops::of(&catalog.images, at);
    report.transforms = develops.transforms;
    report.transforms_found = develops.transforms_found;
    report.crops = develops.crops;
    report.crops_found = develops.crops_found;
    report.unreadable_develop = develops.unreadable;
    report.not_carried = develops.not_carried;

    // The collections, under the set named for the catalog.
    let top = match &options.set {
        Some(set) => set.trim().trim_matches('/').to_string(),
        None => path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default(),
    };
    // A smart collection's scope is a root as the roots file keeps it:
    // canonical, or the editor's view of it would not match.
    let one_root = (local_roots.len() == 1 && catalog.roots.len() == 1)
        .then(|| local_roots.values().next())
        .flatten()
        .map(|p| crate::canonical(p).unwrap_or_else(|_| p.clone()));
    let mut plain: Vec<(&Node, String)> = Vec::new();
    let mut smart: Vec<(String, Saved)> = Vec::new();
    let known = Known::of(&catalog, &options.library, at);
    let nodes = nodes_by_id(&catalog.nodes);
    let mut cut = 0;
    for node in &catalog.nodes {
        let quick = node.system && node.kind == Kind::Plain;
        let own = if quick {
            "Quick Collection".to_string()
        } else {
            node.name.replace('/', "-")
        };
        let name = collections::full_name(&set_of(&nodes, node, &top, &mut cut), &own);
        match &node.kind {
            Kind::Set => report.sets += 1,
            Kind::Creation(_) if options.no_creations => report.creations_left.push(name),
            Kind::Plain | Kind::Creation(_) => {
                if quick && node.members.is_empty() {
                    continue;
                }
                report.collections.push(CollectionReport {
                    name: name.clone(),
                    frames: node.members.len(),
                    found: node.members.iter().filter(|m| at.contains_key(m)).count(),
                    creation: match &node.kind {
                        Kind::Creation(k) => Some(k.clone()),
                        _ => None,
                    },
                });
                plain.push((node, name));
            }
            Kind::Smart(rules) if is_stock(&node.name, rules) => report.smart_stock += 1,
            Kind::Smart(rules) => match translate(rules, &known) {
                Ok(text) => {
                    report.exif_rules += usize::from(asks_exif(rules));
                    report.smart.push((name.clone(), text.clone()));
                    smart.push((
                        name,
                        Saved {
                            text,
                            ..Saved::default()
                        },
                    ));
                }
                Err(why) => {
                    report.exif_rules_skipped += usize::from(asks_exif(rules));
                    report.smart_skipped.push((name, why));
                }
            },
        }
    }
    say_cut("collections and sets", cut);
    report.stacks_found = catalog
        .stacks
        .iter()
        .filter(|st| st.images.iter().filter(|i| at.contains_key(i)).count() >= 2)
        .count();

    log::info!(
        "the catalog read: {} of {} images found, {} roots found, {} with edits, \
         {} collections, {} smart, {} stacks, {} sidecars there already",
        report.found,
        report.images,
        report.roots.iter().filter(|r| r.confirmed).count(),
        report.with_edits_found,
        report.collections.len(),
        report.smart.len(),
        report.stacks_found,
        report.already,
    );
    if !options.write {
        return Ok((report, look));
    }
    // The last word a stop has: from here the write goes to its end.
    stopped()?;
    let mut written = Written::default();

    // The sidecars: each file once, its own image and its copies.
    let mut copies_of: HashMap<i64, Vec<&Image>> = HashMap::new();
    for c in &catalog.images {
        if let Some(master) = c.master {
            copies_of.entry(master).or_default().push(c);
        }
    }
    let frames: Vec<Frame<'_>> = catalog
        .images
        .iter()
        .filter(|i| i.master.is_none())
        .filter_map(|image| {
            Some(Frame {
                raw: at.get(&image.id)?,
                image,
                copies: copies_of.get(&image.id).map_or(&[], Vec::as_slice),
                held: kept.get(&image.file).copied().unwrap_or(false),
                lightroom: lightroom_alone.get(&image.file).copied(),
            })
        })
        .collect();
    let writers = match threads {
        Some(n) => Writers {
            sidecars: n,
            files: n,
        },
        None => Writers::of(options, local_roots),
    };
    log::info!(
        "the catalog's write: {} sidecars at once, {} collections and stacks",
        writers.sidecars,
        writers.files
    );
    let started = std::time::Instant::now();
    let done = write_frames(&frames, options, writers.sidecars, progress);
    // In the catalog's order, as one frame after another would have.
    let mut versions: HashMap<i64, Option<String>> = HashMap::new();
    // Each file's content hash, for the collections and the stacks: from
    // the frame's read where it had the bytes, else read when asked.
    let mut hashes: HashMap<PathBuf, Option<String>> = HashMap::new();
    for (frame, done) in frames.iter().zip(done) {
        match done {
            Wrote::LeftAlone(found) => {
                written.left_alone += 1;
                versions.extend(found);
            }
            Wrote::Frame(Ok((wrote, made, hash)), counted) => {
                written.absorb(*counted);
                if let Some(hash) = hash {
                    hashes.insert(frame.raw.clone(), Some(hash));
                }
                if let Some(placement) = wrote {
                    written.sidecars += 1;
                    // Held and not forced, it was written only because
                    // the sidecar the look saw was gone: over nothing.
                    if frame.held && options.force {
                        written.written_over += 1;
                    }
                    written.frames.push(frame.raw.clone());
                    if placement == Placement::Folder {
                        written.in_folder += 1;
                    }
                }
                for (id, version) in made {
                    versions.insert(id, Some(version));
                }
            }
            Wrote::Frame(Err(e), counted) => {
                written.absorb(*counted);
                // The error alone: a tester pastes the log, and the
                // report names the frames.
                log::warn!(
                    "a frame not written ({} so far): {e}",
                    written.failed.len() + 1
                );
                written.failed.push((frame.raw.clone(), e));
            }
        }
    }
    log::info!(
        "the catalog's sidecars: {} frames in {:.1} s, {:.1} MB of raws read",
        frames.len(),
        started.elapsed().as_secs_f64(),
        written.read as f64 / 1e6
    );

    progress(Progress::Finishing);
    // The collections, joined to one of the same name already there.
    let dir = collections::dir_beside(&options.library);
    let mut there = collections::read_folder(&dir, collections::VERSION);
    let mut keys = crate::KeyPaths::default();
    // Those made or added to, by their places in the list, each written
    // once when all are gathered.
    let mut to_write: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
    for (node, name) in plain {
        let mut frames: Vec<collections::Frame> = Vec::new();
        for member in &node.members {
            let Some(image) = by_id.get(member) else {
                continue;
            };
            let own = image.master.unwrap_or(image.id);
            let Some(raw) = at.get(&own) else {
                continue;
            };
            let hash = hashes
                .entry(raw.clone())
                .or_insert_with(|| crate::hash_file(raw).ok())
                .clone();
            let Some(hash) = hash else {
                continue;
            };
            let version = if image.master.is_some() {
                let v = versions.get(&image.id).cloned().flatten();
                if v.is_none() {
                    written.copies_as_own += 1;
                }
                v
            } else {
                None
            };
            frames.push((hash, keys.of(raw), version));
        }
        // One of the same name there already, or made earlier in this
        // run (two of one name in the catalog), is joined.
        let (set, bare) = collections::split_name(&name);
        match there
            .list
            .iter_mut()
            .enumerate()
            .find(|(_, c)| c.set == set && c.name == bare)
        {
            Some((i, c)) => {
                let added = c.add(&frames);
                // One there already with every frame is left as it is.
                if added.added + added.moved > 0 {
                    to_write.insert(i);
                    written.joined += 1;
                } else {
                    written.collections_there += 1;
                }
            }
            None => {
                let mut c = Collection::new(&name);
                c.add(&frames);
                to_write.insert(there.list.len());
                there.list.push(c);
                written.collections += 1;
            }
        }
    }
    let to_write: Vec<&Collection> = to_write.iter().map(|&i| &there.list[i]).collect();
    side_by_side(&to_write, writers.files, |c| c.write(&dir).map(drop))?;
    for (name, filter) in smart {
        let (set, bare) = collections::split_name(&name);
        if there.smart.iter().any(|s| s.set == set && s.name == bare) {
            written.smart_there += 1;
            continue;
        }
        let s = Smart::new(&name, filter, one_root.clone());
        s.write(&dir)?;
        there.smart.push(s);
        written.smart += 1;
    }

    write_stacks(
        &catalog,
        at,
        &versions,
        (&mut hashes, &mut keys),
        (&dir, writers.files),
        &mut written,
    )?;

    // The roots, through the library's list.
    let confirmed: Vec<PathBuf> = report
        .roots
        .iter()
        .filter(|r| r.confirmed)
        .filter_map(|r| r.local.clone())
        .collect();
    let roots_file = Roots::path_beside(&options.library);
    let canonical: Vec<PathBuf> = confirmed
        .iter()
        .map(|dir| crate::canonical(dir).unwrap_or_else(|_| dir.clone()))
        .collect();
    // Every one a root already, or under one: the file is not written.
    let list = Roots::load(&roots_file)?;
    if canonical.iter().all(|d| list.root_of(d).is_some()) {
        written.roots = canonical
            .iter()
            .filter_map(|d| {
                let by = list.root_of(d)?;
                let said = if by == d {
                    Rooted::Already
                } else {
                    Rooted::Under(by.to_path_buf())
                };
                Some((d.clone(), said))
            })
            .collect();
    } else {
        let (_, added) = Roots::edit(&roots_file, |list| {
            canonical
                .iter()
                .map(|dir| {
                    let dir = dir.clone();
                    let said = match list.add(&dir) {
                        Ok(roots::Added::New(_)) => Rooted::Added,
                        Ok(roots::Added::Covered(by)) if by == dir => Rooted::Already,
                        Ok(roots::Added::Covered(by)) => Rooted::Under(by),
                        Ok(roots::Added::Absorbed(_, under)) => Rooted::Absorbed(under.len()),
                        Err(e) => Rooted::NotAdded(e.to_string()),
                    };
                    (dir, said)
                })
                .collect::<Vec<_>>()
        })?;
        written.roots = added;
    }
    // The frames found in another program's package below the root that
    // holds them (a catalog's root inside an Apple Photos library, or a
    // library root above one): the walks do not go in, so they are never
    // rows. Said in the log only, for now.
    let packaged = in_packages(
        catalog.images.iter().map(|i| (i.id, i.root)),
        at,
        local_roots,
        &written.roots,
    );
    if packaged > 0 {
        log::info!(
            "the catalog: {packaged} frames found inside another program's package below \
             a root, which the library's walks do not go into; not indexed"
        );
    }
    log::info!(
        "the catalog written: {} sidecars ({} written over), {} left alone, {} failed; \
         {} collections, {} joined, {} smart, {} stacks",
        written.sidecars,
        written.written_over,
        written.left_alone,
        written.failed.len(),
        written.collections,
        written.joined,
        written.smart,
        written.stacks,
    );
    report.written = Some(written);
    Ok((report, look))
}

/// What the report counts of the images' develop settings: what each
/// would carry, and by name what it would not.
#[derive(Debug, Default, PartialEq)]
struct Develops {
    transforms: usize,
    transforms_found: usize,
    crops: usize,
    crops_found: usize,
    unreadable: usize,
    not_carried: BTreeMap<String, usize>,
}

/// The images one thread counts at a time ([`Develops::of`]).
const COUNTED_AT_ONCE: usize = 256;

impl Develops {
    /// The counts over `images`, each found when it is in `at`. Every
    /// image's settings are read as the write will read them, some
    /// kilobytes of text each, which is most of a dry run's work: so on
    /// a few threads, whose counts are sums and add up in any order.
    fn of(images: &[Image], at: &HashMap<i64, PathBuf>) -> Develops {
        use std::sync::atomic::AtomicUsize;
        let parts: Vec<&[Image]> = images.chunks(COUNTED_AT_ONCE).collect();
        let threads = std::thread::available_parallelism()
            .map_or(1, |n| n.get())
            .min(8)
            .min(parts.len());
        let next = AtomicUsize::new(0);
        let count = || {
            let mut counts = Develops::default();
            while let Some(part) = parts.get(next.fetch_add(1, Ordering::Relaxed)) {
                for image in *part {
                    counts.count(image, at.contains_key(&image.id));
                }
            }
            counts
        };
        std::thread::scope(|s| {
            let running: Vec<_> = (0..threads).map(|_| s.spawn(count)).collect();
            running
                .into_iter()
                .map(|t| t.join().unwrap_or_else(|p| std::panic::resume_unwind(p)))
                .fold(Develops::default(), Develops::and)
        })
    }

    fn and(mut self, other: Develops) -> Develops {
        self.transforms += other.transforms;
        self.transforms_found += other.transforms_found;
        self.crops += other.crops;
        self.crops_found += other.crops_found;
        self.unreadable += other.unreadable;
        for (name, n) in other.not_carried {
            *self.not_carried.entry(name).or_default() += n;
        }
        self
    }

    fn count(&mut self, image: &Image, found: bool) {
        if image.edited {
            match image
                .develop
                .as_deref()
                .map(|t| lightroom::read_table(t, ""))
            {
                Some(Ok(imported)) => {
                    // The crop is the frame's, carried beside the
                    // mapper's preset where the file says its size; one
                    // that does not read is not, and stays named. A
                    // Transform is carried with it where a turn and
                    // tilts come near, and stays named where none do.
                    let words = image
                        .develop
                        .as_deref()
                        .map(crate::lightroom_exports::words)
                        .unwrap_or_default();
                    let unread = Crop::unreadable(&words);
                    let transformed = would_carry(&words, &image.shape) == Transformed::Carried;
                    if transformed {
                        self.transforms += 1;
                        self.transforms_found += usize::from(found);
                    }
                    for name in imported
                        .unmapped
                        .into_iter()
                        .filter(|n| n != "crop" || unread)
                        .filter(|n| !transformed || !lightroom::transform::is_transform_key(n))
                    {
                        *self.not_carried.entry(name).or_default() += 1;
                    }
                }
                _ => self.unreadable += 1,
            }
        } else if let Some(settings) = image.develop.as_deref() {
            // Only cropped ([`crop_of`]): counted as the write lays it
            // ([`developed`]), the crop and the Transform it was drawn
            // over, and named as an edit's are where not carried.
            let words = crate::lightroom_exports::words(settings);
            let unread = Crop::unreadable(&words);
            if Crop::of(&words).is_some() || unread {
                if unread {
                    *self.not_carried.entry("crop".into()).or_default() += 1;
                }
                if would_carry(&words, &image.shape) == Transformed::Carried {
                    self.transforms += 1;
                    self.transforms_found += usize::from(found);
                } else if let Ok(imported) = lightroom::read_table(settings, "") {
                    for name in imported
                        .unmapped
                        .into_iter()
                        .filter(|n| lightroom::transform::is_transform_key(n))
                    {
                        *self.not_carried.entry(name).or_default() += 1;
                    }
                }
            }
        }
        // A frame Lightroom counts as undeveloped may still be cropped
        // ([`crop_of`]).
        if crop_of(image).is_some() {
            self.crops += 1;
            self.crops_found += usize::from(found);
        }
    }
}

/// How many of the images found (`at`), each its id and its catalog
/// root's, lie in another program's package below the root that holds
/// them: below their catalog root's local folder, or with that folder
/// itself in a package below the library root it was found under
/// (`rooted`).
fn in_packages(
    images: impl Iterator<Item = (i64, i64)>,
    at: &HashMap<i64, PathBuf>,
    local_roots: &HashMap<i64, PathBuf>,
    rooted: &[(PathBuf, Rooted)],
) -> usize {
    use greycard_core::decode::is_in_package;
    let covered_in_package = |local: &Path| {
        let canonical = crate::canonical(local).unwrap_or_else(|_| local.to_path_buf());
        rooted.iter().any(|(dir, said)| {
            *dir == canonical
                && matches!(said, Rooted::Under(by)
                    if canonical.strip_prefix(by).is_ok_and(is_in_package))
        })
    };
    let whole: HashMap<i64, bool> = local_roots
        .iter()
        .map(|(id, local)| (*id, covered_in_package(local)))
        .collect();
    images
        .filter(|(id, root)| {
            let (Some(path), Some(local)) = (at.get(id), local_roots.get(root)) else {
                return false;
            };
            whole.get(root).copied().unwrap_or(false)
                || path.strip_prefix(local).is_ok_and(is_in_package)
        })
        .count()
}

/// Whether a sidecar holds anything an import would write over: one
/// that is Lightroom's alone ([`lightroom_only`]) holds nothing.
fn has_content(s: &Sidecar) -> bool {
    (!s.history.is_empty() || !s.versions.is_empty() || !s.meta.is_empty()) && !lightroom_only(s)
}

/// Whether a sidecar's edit is Lightroom's and nothing since: its
/// history the one state "Imported from Lightroom" over where it
/// started (an XMP beside the frame taken, or an import before this
/// one), with no step after it, and no snapshot, version, export, or hand-over.
/// Judged on the history and the state alone: the meta is judged field
/// by field when the import replaces it ([`greycard_edit::meta::Laid`]).
/// An import replaces such a sidecar without being forced: an XMP
/// Lightroom wrote long ago is as likely as not older than the catalog.
pub(crate) fn lightroom_only(s: &Sidecar) -> bool {
    let label = greycard_edit::history::import_label("Lightroom");
    let line = &s.line;
    s.versions.is_empty()
        && line.snapshots.is_empty()
        && line.history.len() == 1
        && line.history[0].label().is_none()
        && line.history[0].exports.is_empty()
        && line.history[0].handed.is_empty()
        && line.current_label() == Some(label.as_str())
        && line.current_exports.is_empty()
        && line.current_handed.is_empty()
        && line.last_export.is_none()
}

/// A virtual copy's name as its version takes it.
fn copy_name(image: &Image) -> String {
    image
        .copy_name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or("Copy")
        .to_string()
}

/// The edit a frame nobody has developed starts from, and the body
/// that shot it as the library names one (none for a picture, or a
/// file that will not probe), which the Lightroom mapper's offset is
/// for; another importer takes the edit alone. From the file's ends
/// where its format allows.
pub(crate) fn starting_edit(raw: &Path) -> (Edit, Option<String>) {
    if greycard_core::picture::is_picture_path(raw) {
        return (Edit::for_picture(), None);
    }
    starting_of(greycard_core::decode::probe_ends_path(raw).ok().as_ref())
}

/// What an import wants of a frame's file, from one read of it: the
/// edit it starts from and its body ([`starting_edit`]), its own
/// capture time (EXIF's form), and how it stands, which its turn and
/// its crop are laid over. A raw's probe and stance come from one
/// decoder on its two ends where its format allows
/// ([`greycard_core::decode::probe_and_stance_counted`]), not the whole
/// file once for the probe and again for every stance asked.
struct FrameRead {
    starting: Edit,
    camera: Option<String>,
    /// The stops the file's own `BaselineExposure` puts its start over
    /// its body's (`baseline::file_lift`), which the Lightroom mapper's
    /// offset takes off ([`lightroom::frame_offset`]).
    file_lift: Option<f32>,
    taken: Option<String>,
    stance: Option<greycard_core::decode::Stance>,
    /// Bytes of a raw read for it; none counted for a picture.
    bytes: u64,
    /// The file's content hash ([`crate::hash_file`]) from the bytes the
    /// read had in hand, so the collections and the stacks after the
    /// write need not open the file again; none when it had not them.
    hash: Option<String>,
}

impl FrameRead {
    fn of(raw: &Path) -> FrameRead {
        Self::read(raw).0
    }

    /// [`FrameRead::of`], and the error that reaching the file gave when
    /// it is not there to read: gone since the look, say, which a write
    /// fails by name rather than lay a sidecar beside nothing. A file
    /// that is there and does not read is read as nothing, as before.
    fn read(raw: &Path) -> (FrameRead, Option<std::io::Error>) {
        let gone = || std::fs::metadata(raw).err();
        if greycard_core::picture::is_picture_path(raw) {
            // A picture's probe is its head; its stance, the whole of it.
            let probe = greycard_core::picture::probe_path(raw).ok();
            let stance = greycard_core::decode::stance_path(raw).ok();
            let missing = (probe.is_none() || stance.is_none()).then(gone).flatten();
            let read = FrameRead {
                starting: Edit::for_picture(),
                camera: None,
                file_lift: None,
                taken: probe.and_then(|p| p.taken),
                stance,
                bytes: 0,
                hash: None,
            };
            return (read, missing);
        }
        // A clip or a layered file in the catalog is no raw: nothing of
        // it read, as the probes' errors left it before; only whether it
        // is there asked.
        let mut missing = None;
        let read = greycard_core::decode::is_raw_path(raw).then(|| {
            #[cfg(test)]
            if bench::the_old_way(raw) {
                return greycard_core::decode::probe_and_stance_without_pieces(raw)
                    .map(|(probe, stance, read)| (probe, stance, read, None));
            }
            greycard_core::decode::probe_and_stance_head(raw)
        });
        let (probe, stance, bytes, hash) = match read {
            Some(Ok((probe, stance, bytes, head))) => (
                Some(probe),
                Some(stance),
                bytes,
                head.map(|(head, len)| crate::hash_bytes(&head, len)),
            ),
            Some(Err(e)) => {
                log::debug!("{}: {e}", raw.display());
                missing = gone();
                (None, None, 0, None)
            }
            None => {
                missing = gone();
                (None, None, 0, None)
            }
        };
        let (starting, camera) = starting_of(probe.as_ref());
        let read = FrameRead {
            starting,
            camera,
            file_lift: greycard_edit_io::on_disk::file_lift_of(probe.as_ref()),
            taken: probe.and_then(|p| p.taken),
            stance,
            bytes,
            hash,
        };
        (read, missing)
    }
}

/// The shift in seconds that takes a file's own capture time to the one
/// Lightroom holds for it: none when either does not read as a date,
/// when they agree to within a second (Lightroom rounds), or when they
/// are further apart than a shift can be (two dates that were never
/// the same moment).
fn catalog_shift(catalog: &str, file: &str) -> Option<i64> {
    let by = greycard_core::exif::seconds_of(catalog)?
        .checked_sub(greycard_core::exif::seconds_of(file)?)?;
    (by.abs() >= 2 && by.abs() <= greycard_edit::meta::SHIFT_LIMIT).then_some(by)
}

/// The crop an image's develop settings hold, and whether Lightroom
/// held it to its shape; none when they hold none. We take it developed
/// or not: Lightroom does not count a crop as a develop adjustment, and a frame
/// only cropped keeps `hasDevelopAdjustmentsEx` at -1 with the crop in
/// its settings.
fn crop_of(image: &Image) -> Option<(Crop, bool)> {
    crop_in(image.develop.as_deref()?)
}

/// The crop develop settings hold, and whether Lightroom held it to its
/// shape (`CropConstrainAspectRatio`).
fn crop_in(settings: &str) -> Option<(Crop, bool)> {
    let words = crate::lightroom_exports::words(settings);
    let constrained = words
        .get("CropConstrainAspectRatio")
        .is_some_and(|v| v.eq_ignore_ascii_case("true"));
    Crop::of(&words).map(|c| (c, constrained))
}

/// What would become of the Transform `words` hold on a file of the
/// catalog's `shape`, before the file is read: the fit asked of the
/// catalog's own size, which the file's differs from by a border at
/// most, and at 3:2 where the catalog keeps none (a tilt's fit is by
/// the frame's shape, not its size). The file is taken as untagged and
/// stood as Lightroom's orientation says, as the write stands it: a
/// frame Lightroom mirrors is refused here as it is there, a file's
/// own tag being never a mirror, as the report's flipped count takes
/// it.
fn would_carry(words: &BTreeMap<String, String>, shape: &Shape) -> Transformed {
    let (w, h) = shape.size.unwrap_or((3000.0, 2000.0));
    let stance = greycard_core::decode::Stance {
        orientation: greycard_core::raw::Orientation::Normal,
        size: Some((w.round() as u32, h.round() as u32)),
        mosaic: None,
    };
    let mut edit = Edit::default();
    lightroom::crop::crop_and_transform_onto(
        &mut edit,
        Some(&stance),
        words,
        Some((w, h)),
        shape
            .orientation
            .as_deref()
            .and_then(lightroom::crop::orientation_of),
        shape.focal35,
        0,
    )
    .1
}

pub use greycard_edit_io::lightroom::crop::{Cropped, Turned};
pub use greycard_edit_io::lightroom::transform::Transformed;

/// The catalog's crop and its Transform laid onto `edit`'s geometry,
/// for the file that stands as `stance` says (none when it would not
/// say), its frame turned `turn` quarters over its tag: the settings'
/// crop placed in the frame as the decoder reads its size and its tag,
/// against the catalog's own size and orientation in `shape`, through
/// the Upright and the Transform sliders it was drawn over when there
/// are any.
pub fn crop_and_transform_onto(
    edit: &mut Edit,
    stance: Option<&greycard_core::decode::Stance>,
    settings: &str,
    shape: &Shape,
    turn: u8,
) -> (Cropped, Transformed) {
    lightroom::crop::crop_and_transform_onto(
        edit,
        stance,
        &crate::lightroom_exports::words(settings),
        shape.size,
        shape
            .orientation
            .as_deref()
            .and_then(lightroom::crop::orientation_of),
        shape.focal35,
        turn,
    )
}

/// Lightroom's orientation of the image laid onto `edit`'s quarter
/// turns, for the file that stands as `stance` says (none when it would
/// not say) turned `turn` quarters over its tag: every frame written
/// takes its turn in Lightroom, cropped or not.
pub fn turn_onto(
    edit: &mut Edit,
    stance: Option<&greycard_core::decode::Stance>,
    shape: &Shape,
    turn: u8,
) -> Turned {
    let Some(code) = shape.orientation.as_deref().map(str::trim) else {
        return Turned::Same;
    };
    let Some(lightroom) = lightroom::crop::orientation_of(code) else {
        return Turned::Unread(code.to_string());
    };
    lightroom::crop::turn_onto(edit, stance, lightroom, turn)
}

/// The catalog's develop settings for `image` laid over `base`, its
/// crop, its Transform and its turn in Lightroom with them, for the
/// file standing as `stance` says turned `turn` over its tag; and what
/// became of the crop, the Transform and the turn. An image never
/// developed takes only its turn and its crop, when it has them (a
/// crop is no develop adjustment to Lightroom: [`crop_of`]); there is
/// no edit when it has neither or the settings will not read. `offset`
/// is the Exposure slider's for an edit at the frame's start, whose
/// lift is `start` stops ([`lightroom::frame_offset`]); over a base
/// with another lift (an edit made before the frame's start had one)
/// the slider takes the difference too, so the import lands at the
/// same stops over the scene whatever it is laid on.
fn developed(
    image: &Image,
    base: &Edit,
    stance: Option<&greycard_core::decode::Stance>,
    (offset, start): (f32, f32),
    turn: u8,
) -> (Option<Edit>, Cropped, Transformed, Turned) {
    let offset = offset + start - base.lift_stops();
    let mut edit = base.clone();
    if !image.edited {
        let turned = turn_onto(&mut edit, stance, &image.shape, turn);
        let (cropped, transformed) = match image.develop.as_deref() {
            Some(settings) => {
                let words = crate::lightroom_exports::words(settings);
                if Crop::of(&words).is_some() || Crop::unreadable(&words) {
                    lightroom::crop::crop_and_transform_onto(
                        &mut edit,
                        stance,
                        &words,
                        image.shape.size,
                        image
                            .shape
                            .orientation
                            .as_deref()
                            .and_then(lightroom::crop::orientation_of),
                        image.shape.focal35,
                        turn,
                    )
                } else {
                    (Cropped::None, Transformed::None)
                }
            }
            None => (Cropped::None, Transformed::None),
        };
        let laid = turned == Turned::Turned
            || matches!(cropped, Cropped::Carried { .. })
            || transformed == Transformed::Carried;
        return (laid.then_some(edit), cropped, transformed, turned);
    }
    let Some(imported) = image
        .develop
        .as_deref()
        .and_then(|s| lightroom::read_table_with(s, "", &lightroom::Scales::DEFAULT, offset).ok())
    else {
        return (None, Cropped::None, Transformed::None, Turned::Same);
    };
    let settings = image.develop.as_deref().unwrap_or_default();
    let mut edit = imported.preset.applied(base);
    let turned = turn_onto(&mut edit, stance, &image.shape, turn);
    let (cropped, transformed) =
        crop_and_transform_onto(&mut edit, stance, settings, &image.shape, turn);
    (Some(edit), cropped, transformed, turned)
}

/// What [`imported_edit`] gives: the edit, what the mapper had no
/// place for, the body the offset was looked up for and the offset
/// applied.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameEdit {
    pub edit: Edit,
    pub unmapped: Vec<String>,
    /// The body as the library names it, none when the file would not
    /// probe.
    pub camera: Option<String>,
    /// The stops added to the Exposure slider for the body
    /// ([`lightroom::body_offset`]).
    pub offset: f32,
}

/// The edit an import writes for the raw at `raw` from the develop
/// settings `settings` (a catalog's Lua table) when the frame has no
/// sidecar yet: the settings mapped for the frame's body and laid over
/// the frame's starting edit, and with `shape` (the catalog's size and
/// orientation of the file) its crop. Beside it, what the mapper had
/// no place for, the crop and the Transform among them when they were
/// not carried. Without `shape` both are left off and named, for a
/// caller that cuts Lightroom's crop itself.
pub fn imported_edit(
    raw: &Path,
    settings: &str,
    shape: Option<&Shape>,
) -> greycard_edit::Result<FrameEdit> {
    imported_edit_with(raw, settings, shape, &lightroom::Scales::DEFAULT)
}

/// [`imported_edit`] under `scales` rather than the shipped ones: the
/// measurement's way to read an edit as an earlier or a proposed
/// mapper would.
pub fn imported_edit_with(
    raw: &Path,
    settings: &str,
    shape: Option<&Shape>,
    scales: &lightroom::Scales,
) -> greycard_edit::Result<FrameEdit> {
    let FrameRead {
        starting,
        camera,
        file_lift,
        stance,
        ..
    } = FrameRead::of(raw);
    let offset = lightroom::frame_offset(camera.as_deref(), file_lift);
    let imported = lightroom::read_table_with(settings, "", scales, offset)?;
    let mut edit = imported.preset.applied(&starting);
    let mut unmapped = imported.unmapped;
    if let Some(shape) = shape {
        turn_onto(&mut edit, stance.as_ref(), shape, 0);
        let (cropped, transformed) =
            crop_and_transform_onto(&mut edit, stance.as_ref(), settings, shape, 0);
        if let Cropped::Carried { .. } = cropped {
            unmapped.retain(|n| n != "crop");
        }
        if transformed == Transformed::Carried {
            unmapped.retain(|n| !lightroom::transform::is_transform_key(n));
        }
    }
    Ok(FrameEdit {
        edit,
        unmapped,
        camera,
        offset: imported.offset,
    })
}

/// Where a frame's sidecar goes: where it is, when it has one; else
/// under the folder's `.greycard` when the folder has one, so a shoot
/// whose sidecars live there keeps them together; else as the editor's
/// setting says.
pub(crate) fn placement_for(raw: &Path, in_folder: bool) -> Placement {
    match Sidecar::find(raw) {
        Some(at) => Placement::at(&at),
        None => placement_for_new(raw, in_folder),
    }
}

/// [`placement_for`] a frame with no sidecar.
fn placement_for_new(raw: &Path, in_folder: bool) -> Placement {
    if in_folder || raw.with_file_name(greycard_edit::SIDECAR_FOLDER).is_dir() {
        Placement::Folder
    } else {
        Placement::Beside
    }
}

/// Where a frame's sidecar was written, none when nothing was, each
/// virtual copy's version id by the copy's image, and the file's content
/// hash when its read had the bytes for it ([`FrameRead::hash`]).
type FrameWritten = (Option<Placement>, Vec<(i64, String)>, Option<String>);

/// How many files a write has in flight at once: the frames, each with
/// its sidecar, and after them the collections' and the stacks' files,
/// which are in the library's folder. [`LOCAL_THREADS`] where all of
/// their folders are on this machine's own disks, by the word of
/// [`Options::on_own_disks`], and else [`WRITE_THREADS`]; both
/// `GREYCARD_IMPORT_THREADS` when that is set, for measuring.
struct Writers {
    sidecars: usize,
    files: usize,
}

impl Writers {
    /// For the folders the look found the catalog's roots at, not those
    /// the import was given: it may have found one more. None found is
    /// not taken for our own.
    fn of(options: &Options, local_roots: &HashMap<i64, PathBuf>) -> Writers {
        let set = std::env::var("GREYCARD_IMPORT_THREADS")
            .ok()
            .and_then(|n| n.parse::<usize>().ok())
            .filter(|n| *n > 0);
        if let Some(n) = set {
            return Writers {
                sidecars: n,
                files: n,
            };
        }
        let at_once = |folders: &mut dyn Iterator<Item = &Path>| {
            let mut folders = folders.peekable();
            let ours = folders.peek().is_some()
                && options
                    .on_own_disks
                    .is_some_and(|ours| folders.all(|f| ours(&crate::key_folder(f))));
            if ours { LOCAL_THREADS } else { WRITE_THREADS }
        };
        let library = collections::dir_beside(&options.library);
        Writers {
            sidecars: at_once(&mut local_roots.values().map(PathBuf::as_path)),
            files: at_once(&mut std::iter::once(library.as_path())),
        }
    }
}

/// Frames written at once. Each frame's reads and its sidecar's write
/// are a run of round trips, and on a share it is their latency that
/// counts, so a few frames are in flight at a time; a share on one
/// spinning disk gains nothing from more, since the reads then wait on
/// its seeks.
const WRITE_THREADS: usize = 4;

/// Frames written at once on this machine's own disks. A write is
/// nearly all the wait for its sidecar's flush, and the filesystem
/// flushes those that wait together in little more than the time of
/// one, so the more that wait the less each costs. The raws are still
/// read one at a time ([`READING`]): sixteen is as many as keep up with
/// that reader, and each more holds on to memory a raw's pieces took.
const LOCAL_THREADS: usize = 16;

/// The one permit to read a raw during a write: see [`write_frame`].
static READING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A file the write takes: its own image, its copies, and whether its
/// sidecar holds something already.
struct Frame<'a> {
    raw: &'a PathBuf,
    image: &'a Image,
    copies: &'a [&'a Image],
    held: bool,
    /// The sidecar was Lightroom's alone when looked at
    /// ([`lightroom_only`]), at this save count.
    lightroom: Option<u64>,
}

/// What became of a frame.
enum Wrote {
    /// Left alone, its sidecar holding something already: the version
    /// each copy found by its name there, as a re-import made it.
    LeftAlone(Vec<(i64, Option<String>)>),
    /// Written, or failed, and what the frame counted.
    Frame(Result<FrameWritten, String>, Box<Written>),
}

/// Each frame written on `threads` scoped threads, and what became of
/// each in `frames`' order. `progress` hears a count of the frames done
/// as they finish, on the calling thread, one more each time.
///
/// Frames whose files are one file here (two roots on one folder, or
/// names apart only in case on a volume that does not tell case) are
/// one job, written one after another in the catalog's order, as the
/// write one frame at a time had them: side by side, both would load no
/// sidecar and the last rename would win, its copies' versions lost to
/// the collections that name them. Names are told apart without case,
/// which costs a volume that does tell case nothing but the overlap.
fn write_frames(
    frames: &[Frame<'_>],
    options: &Options,
    threads: usize,
    progress: &mut dyn FnMut(Progress),
) -> Vec<Wrote> {
    use std::sync::atomic::AtomicUsize;
    let of = frames.len();
    if of == 0 {
        return Vec::new();
    }
    let mut jobs: Vec<Vec<usize>> = Vec::new();
    let mut job_of: HashMap<String, usize> = HashMap::new();
    for (i, frame) in frames.iter().enumerate() {
        let key = frame.raw.to_string_lossy().to_lowercase();
        let at = *job_of.entry(key).or_insert_with(|| {
            jobs.push(Vec::new());
            jobs.len() - 1
        });
        jobs[at].push(i);
    }
    progress(Progress::Writing { done: 0, of });
    let next = AtomicUsize::new(0);
    let (tx, rx) = std::sync::mpsc::channel::<(usize, Wrote)>();
    let mut out: Vec<Option<Wrote>> = std::iter::repeat_with(|| None).take(of).collect();
    std::thread::scope(|s| {
        for _ in 0..threads.clamp(1, jobs.len()) {
            let tx = tx.clone();
            let (next, jobs) = (&next, &jobs);
            s.spawn(move || {
                loop {
                    let Some(job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) else {
                        return;
                    };
                    // Whether a frame before this one on the file saved
                    // a sidecar: a later one's find is then that write.
                    let mut saved = false;
                    for &i in job {
                        let wrote = write_one(&frames[i], options, !saved);
                        saved |= matches!(wrote, Wrote::Frame(Ok((Some(_), ..)), _));
                        if tx.send((i, wrote)).is_err() {
                            return;
                        }
                    }
                }
            });
        }
        drop(tx);
        // Ends when every worker has: done, or gone in a panic, which
        // the scope's end carries on.
        for (done, (i, wrote)) in rx.iter().enumerate() {
            out[i] = Some(wrote);
            progress(Progress::Writing { done: done + 1, of });
        }
    });
    out.into_iter()
        .map(|w| w.expect("every frame written"))
        .collect()
}

/// One frame: left alone when its sidecar holds something and the
/// write is not forced, else written. `unwritten`: no frame before it
/// on the file has saved a sidecar there in this run.
fn write_one(frame: &Frame<'_>, options: &Options, unwritten: bool) -> Wrote {
    // Held when looked at, and until a frame of this run has saved a
    // sidecar there: that happens only where the one the look saw was
    // gone by the write (below), and a later frame's find is that write.
    let mut held = frame.held && unwritten;
    if held && !options.force {
        let found = match Sidecar::load_as_file(frame.raw) {
            Ok(Some(s)) => Some(versions_of(&s, frame.copies)),
            // Gone since the look, which may be a sheet's of a while
            // ago ([`import_from`]): written as a frame that had none.
            Ok(None) => None,
            Err(_) => Some(Vec::new()),
        };
        match found {
            Some(found) => return Wrote::LeftAlone(found),
            None => held = false,
        }
    }
    let mut counted = Written::default();
    let looked = Looked {
        lightroom: frame.lightroom,
        // The look saw no sidecar of the file: what the write finds is
        // weighed as the look would have, until a frame of this run has
        // saved one there (a later one's find is that write).
        unseen: unwritten && !held && frame.lightroom.is_none(),
        unwritten,
        force: options.force,
    };
    match write_frame(
        frame.raw,
        frame.image,
        frame.copies,
        options.sidecars_in_folder,
        looked,
        &mut counted,
    ) {
        Ok(Done::LeftAlone(found)) => Wrote::LeftAlone(found),
        Ok(Done::Written(wrote)) => Wrote::Frame(Ok(wrote), Box::new(counted)),
        Err(e) => Wrote::Frame(Err(e), Box::new(counted)),
    }
}

/// A re-import's copies are the versions it made last time, found by
/// their names in the sidecar `s`.
fn versions_of(s: &Sidecar, copies: &[&Image]) -> Vec<(i64, Option<String>)> {
    copies
        .iter()
        .map(|c| {
            let name = copy_name(c);
            (
                c.id,
                s.versions
                    .iter()
                    .find(|v| v.name == name)
                    .map(|v| v.id.clone()),
            )
        })
        .collect()
}

/// What the look before the write made of a frame's sidecar.
#[derive(Debug, Clone, Copy)]
struct Looked {
    /// Lightroom's alone, at this save count ([`lightroom_only`]).
    lightroom: Option<u64>,
    /// None was seen: the look's folder listing was sure there was
    /// none, which a sidecar made since, or a name the volume folds
    /// otherwise, can make wrong. The write's own find decides.
    unseen: bool,
    /// No frame before this one on the file has saved a sidecar there
    /// in this run: what is there is not this run's own write.
    unwritten: bool,
    /// The write goes over a sidecar holding edits of its own.
    force: bool,
}

/// What [`write_frame`] did.
enum Done {
    Written(FrameWritten),
    /// Left alone: the sidecar holds edits of the user's own that the
    /// look did not see, there was none then or it was Lightroom's
    /// alone. Each copy's version found by its name there.
    LeftAlone(Vec<(i64, Option<String>)>),
}

/// One file's sidecar written: the meta, the develop as a named state,
/// each copy as a version. Where it was written when it was, and each
/// copy's version id.
fn write_frame(
    raw: &Path,
    image: &Image,
    copies: &[&Image],
    in_folder: bool,
    looked: Looked,
    written: &mut Written,
) -> Result<Done, String> {
    // A catalog silent on the rating (NULL: never rated in Lightroom)
    // leaves the first `.gcd` the camera's stars, as an open would lay
    // them; a 0 it states is a rating, and stays. They are in the raw's
    // pieces the read below brings in, kept for them
    // ([`greycard_core::kept`]) rather than the raw opened again: kept
    // where the look saw no sidecar, which is where they are asked for
    // but for a sidecar gone since.
    let may_want_stars = !image.rated && looked.unseen;
    let mut kept = greycard_core::kept::Kept::for_rating();
    let (
        FrameRead {
            starting,
            camera,
            file_lift,
            taken,
            stance,
            bytes,
            hash,
        },
        missing,
    ) = {
        // One frame's raw read at a time: on a share that waits on its
        // disk's seeks, readers side by side are slower than one; the
        // threads win on the sidecars' writes, a run of round trips.
        let _one = READING.lock().unwrap_or_else(|e| e.into_inner());
        if may_want_stars {
            kept.keep(|| FrameRead::read(raw))
        } else {
            FrameRead::read(raw)
        }
    };
    // Gone since the look: failed by name, no sidecar laid beside it.
    if let Some(e) = missing {
        return Err(e.to_string());
    }
    // Held for the stars, not counted against a reader waiting on the
    // buffers a file's length.
    kept.set_aside();
    written.read += bytes;
    // Found once: for the load, for where the save goes
    // ([`placement_for`]), and for whether the camera's stars are asked.
    let found_at = Sidecar::find(raw);
    let wants_stars = !image.rated && found_at.is_none();
    // Started where a frame with no sidecar starts (§724), so a line
    // nobody developed builds on the same start either way.
    let found = found_at
        .as_deref()
        .map(|at| Sidecar::read(at, &starting))
        .transpose()
        .map_err(|e| e.to_string())?;
    // The sidecar as it is now is weighed here as the look weighs one,
    // whatever the look said of it: the look may be a sheet's of a
    // while ago ([`import_from`]), and a sidecar made or edited since
    // is the user's. Holding edits of the user's own, it is left alone
    // unless the write is forced; Lightroom's alone, it is replaced.
    // Not one a frame of this run saved: that is the write's own.
    let mut lightroom_alone = looked.lightroom;
    if looked.unwritten
        && let Some(f) = &found
    {
        if has_content(f) && !looked.force {
            return Ok(Done::LeftAlone(versions_of(f, copies)));
        } else if lightroom_only(f) {
            lightroom_alone = Some(f.saved);
        }
    }
    // Lightroom's alone as looked at, and not saved since by an image
    // before this one on the same file.
    let lightroom = found
        .as_ref()
        .is_some_and(|f| Some(f.saved) == lightroom_alone && lightroom_only(f));
    let stance = stance.as_ref();
    // A line nobody developed holds no state (§724): an import of the
    // meta alone records none, and one of a develop records the start as
    // its root under the import's step.
    let mut sidecar = found.unwrap_or_else(|| Sidecar::starting_at(&starting));
    // A sidecar from before schema 4 does not know which way up an
    // `Original` crop goes until the frame says, as `presets` asks.
    if sidecar.needs_frame()
        && let Some((w, h)) = stance.and_then(|s| s.shown_size(sidecar.turn))
    {
        sidecar.frame_known(w as f32 / h as f32);
    }
    let mut changed = false;
    // The catalog's meta over the sidecar's, but for the capture time's
    // shift. A catalog time that differs from the file's own is the
    // shift, and wins over the sidecar's, since a forced import asks for
    // Lightroom's state. A catalog with no corrected time (none held,
    // the same as the file's, or the file's not readable) has no shift
    // to say, and one set here stays.
    let from_catalog = match (&image.captured, &taken) {
        (Some(catalog), Some(file)) => catalog_shift(catalog, file),
        (Some(_), None) => {
            written.time_unread += 1;
            None
        }
        _ => None,
    };
    written.time_shifted += usize::from(from_catalog.is_some());
    let catalog_meta = Meta {
        time_shift: sidecar.meta.time_shift,
        ..image.meta()
    };
    // Lightroom's alone: the catalog's meta only where the frame's is
    // Lightroom's (laid by an import and not changed since) or says
    // nothing; every other field is ours and kept. Otherwise the
    // catalog's whole, and what it laid recorded for the next import.
    let (mut meta, laid) = if lightroom {
        sidecar.lightroom.over(&sidecar.meta, &catalog_meta)
    } else {
        let laid = greycard_edit::meta::Laid::between(&sidecar.meta, &catalog_meta)
            .then(&sidecar.lightroom);
        (catalog_meta, laid)
    };
    if let Some(by) = from_catalog {
        meta.set_time_shift(by);
    }
    if sidecar.meta != meta || sidecar.lightroom != laid {
        sidecar.meta = meta;
        sidecar.lightroom = laid;
        changed = true;
    }
    // The camera's stars, from the raw's pieces kept. No `.gcd` by this
    // write's own find: not looked for again.
    if wants_stars {
        kept.keep(|| greycard_edit_io::on_disk::camera_stars_on_new(raw, &mut sidecar));
    }
    drop(kept);
    let label = greycard_edit::history::import_label("Lightroom");
    let turn = sidecar.turn;
    let at_start = (
        lightroom::frame_offset(camera.as_deref(), file_lift),
        starting.lift_stops(),
    );
    let mut tally = |cropped: Cropped, transformed: Transformed, turned: Turned| {
        written.crops_past_edge += usize::from(cropped.past_edge());
        match cropped {
            Cropped::None | Cropped::WholePastEdge => {}
            Cropped::Carried { drawn_in, .. } => {
                written.crops += 1;
                written.crops_drawn_in += usize::from(drawn_in);
            }
            Cropped::Not(why) => *written.crops_not_carried.entry(why).or_default() += 1,
        }
        match transformed {
            Transformed::None => {}
            Transformed::Carried => written.transforms += 1,
            Transformed::Not(why) => *written.transforms_not_carried.entry(why).or_default() += 1,
        }
        match turned {
            Turned::Same => {}
            Turned::Turned => written.turned += 1,
            Turned::Mirrored => written.flips += 1,
            Turned::Unread(code) => *written.orientations_unread.entry(code).or_default() += 1,
        }
    };
    if lightroom {
        // Lightroom's alone: replaced, from where the frame starts.
        let before = sidecar.line.clone();
        // The starting edit as the frame stands, so what `developed`
        // builds over it in the turned frame is placed under that turn.
        sidecar.line = greycard_edit::Line::start(starting.clone(), turn)
            .expect("a fresh edit waits on no shape");
        let (edit, cropped, transformed, turned) =
            developed(image, &starting, stance, at_start, turn);
        tally(cropped, transformed, turned);
        if let Some(edit) = edit {
            sidecar.record_as(edit, Some(label.clone()));
        }
        sidecar.line.fill_ids();
        changed |= sidecar.line != before;
    } else {
        let (edit, cropped, transformed, turned) =
            developed(image, sidecar.current(), stance, at_start, turn);
        tally(cropped, transformed, turned);
        if let Some(edit) = edit {
            changed |= sidecar.record_as(edit, Some(label.clone()));
        }
    }
    let mut made = Vec::new();
    // A version of the copy's name there already is the copy, as a
    // forced import made it before: its line takes the settings again
    // rather than a twin being made. Each is taken once, so two copies
    // of one name stay two.
    let mut there: Vec<(String, String)> = sidecar
        .versions
        .iter()
        .map(|v| (v.name.clone(), v.id.clone()))
        .collect();
    for copy in copies {
        let name = copy_name(copy);
        let id = match there.iter().position(|(n, _)| *n == name) {
            Some(at) => there.remove(at).1,
            None => {
                changed = true;
                sidecar
                    .new_version_from_original(starting.clone(), Some(&name))
                    .expect("a fresh edit waits on no shape")
            }
        };
        if let Some(mut line) = sidecar.line_mut(Some(&id)) {
            let (edit, cropped, transformed, turned) =
                developed(copy, line.current(), stance, at_start, turn);
            tally(cropped, transformed, turned);
            if let Some(edit) = edit {
                changed |= line.record_as(edit, Some(label.clone()));
            }
        }
        made.push((copy.id, id));
    }
    if !changed {
        // Nothing to say about the frame: no sidecar made for it, and
        // one there left as it was.
        return Ok(Done::Written((None, made, hash)));
    }
    let placement = match &found_at {
        Some(at) => Placement::at(at),
        None => placement_for_new(raw, in_folder),
    };
    // Checked (§233): read just before, so a save another writer made
    // since is joined or kept, never written over.
    sidecar
        .save_checked(raw, placement, &greycard_edit::sync::Stamp::now())
        .map_err(|e| e.to_string())?;
    Ok(Done::Written((Some(placement), made, hash)))
}

/// `write` run on each of `files`, `at_once` at a time: each is
/// a small file of its own that waits on the disk's flush, and a disk
/// flushes many together in little more than the time of one. The
/// first error ends it, those not begun by then left unwritten, as one
/// after another would have.
fn side_by_side<T: Sync>(
    files: &[T],
    at_once: usize,
    write: impl Fn(&T) -> std::io::Result<()> + Sync,
) -> std::io::Result<()> {
    use std::sync::atomic::AtomicUsize;
    let next = AtomicUsize::new(0);
    let failed: std::sync::Mutex<Option<std::io::Error>> = std::sync::Mutex::new(None);
    let failed_now = || failed.lock().unwrap_or_else(|e| e.into_inner());
    std::thread::scope(|s| {
        for _ in 0..at_once.min(files.len()) {
            s.spawn(|| {
                while failed_now().is_none()
                    && let Some(file) = files.get(next.fetch_add(1, Ordering::Relaxed))
                {
                    if let Err(e) = write(file) {
                        failed_now().get_or_insert(e);
                    }
                }
            });
        }
    });
    failed
        .into_inner()
        .unwrap_or_else(|e| e.into_inner())
        .map_or(Ok(()), Err)
}

/// The catalog's stacks written as ours, each a file in the stacks'
/// folder beside the collections: the members whose files were found,
/// the top first, a virtual copy as the version made for it. A stack
/// there already with every one of these members is left as it is; one
/// with a member in another stack already is not written, since a frame
/// is in one stack at most; one of fewer than two members found, or
/// across folders (Lightroom's never are), is not a stack.
fn write_stacks(
    catalog: &Catalog,
    at: &HashMap<i64, PathBuf>,
    versions: &HashMap<i64, Option<String>>,
    (hashes, keys): (&mut HashMap<PathBuf, Option<String>>, &mut crate::KeyPaths),
    (collections_dir, at_once): (&Path, usize),
    written: &mut Written,
) -> Result<(), ImportError> {
    if catalog.stacks.is_empty() {
        return Ok(());
    }
    let by_id: HashMap<i64, &Image> = catalog.images.iter().map(|i| (i.id, i)).collect();
    let dir = stacks::dir_in(collections_dir);
    let mut there = stacks::read_folder(&dir, stacks::VERSION);
    let mut not = |why: &str| *written.stacks_not_written.entry(why.into()).or_default() += 1;
    let key = |r: &Reference| (r.hint.clone(), r.version.clone());
    // The stacks each frame is in, by their places in the list, in
    // order and each once however often it names the frame: a stack is
    // asked of its own frames' alone, not of every stack before it.
    let mut holding: HashMap<(String, Option<String>), Vec<usize>> = HashMap::new();
    let hold = |holding: &mut HashMap<_, Vec<usize>>, r: &Reference, i: usize| {
        let at = holding.entry(key(r)).or_default();
        if at.last() != Some(&i) {
            at.push(i);
        }
    };
    for (i, t) in there.list.iter().enumerate() {
        for r in &t.refs {
            hold(&mut holding, r, i);
        }
    }
    let already = there.list.len();
    for st in &catalog.stacks {
        let mut refs: Vec<Reference> = Vec::new();
        let mut folders: Vec<PathBuf> = Vec::new();
        for id in &st.images {
            let Some(image) = by_id.get(id) else {
                continue;
            };
            let own = image.master.unwrap_or(image.id);
            let Some(raw) = at.get(&own) else {
                continue;
            };
            let version = match image.master {
                Some(_) => match versions.get(&image.id).cloned().flatten() {
                    Some(v) => Some(v),
                    // A copy whose version was not made (its file's
                    // sidecar left alone without one) is not a frame.
                    None => continue,
                },
                None => None,
            };
            let hash = hashes
                .entry(raw.clone())
                .or_insert_with(|| crate::hash_file(raw).ok())
                .clone();
            let Some(hash) = hash else {
                continue;
            };
            let key_path = keys.of(raw);
            if let Some(folder) = key_path.parent() {
                folders.push(folder.to_path_buf());
            }
            refs.push(Reference {
                hash,
                hint: collections::hint_of(&key_path),
                version,
            });
        }
        folders.dedup();
        if refs.len() < 2 {
            not("fewer than two of its frames found");
            continue;
        }
        if folders.len() > 1 {
            not("its frames in more than one folder");
            continue;
        }
        // One holding them all holds the first, and is in each other's
        // list: no stack's own frames are gone through.
        let of = |r: &Reference| holding.get(&key(r)).map_or(&[][..], Vec::as_slice);
        let whole = of(&refs[0])
            .iter()
            .any(|i| refs.iter().all(|r| of(r).binary_search(i).is_ok()));
        if whole {
            written.stacks_there += 1;
            continue;
        }
        if refs.iter().any(|r| holding.contains_key(&key(r))) {
            not("a frame of it in another stack already");
            continue;
        }
        for r in &refs {
            hold(&mut holding, r, there.list.len());
        }
        let mut stack = Stack::new(refs);
        stack.open = !st.collapsed;
        there.list.push(stack);
    }
    let made = &there.list[already..];
    side_by_side(made, at_once, |stack| stack.write(&dir).map(drop))?;
    let made = made.len();
    written.stacks += made;
    Ok(())
}

/// Where a root not mapped may be now, beside where the catalog says:
/// a folder of the root's name beside the catalog (a shoot's catalog
/// usually sits beside its pictures' folder) or above it (a catalog
/// kept inside its root), or under one of the library's roots.
#[derive(Debug, Clone, Default)]
pub(crate) struct Near {
    pub(crate) catalog_dir: Option<PathBuf>,
    pub(crate) roots: Vec<PathBuf>,
    /// The folders under the library's roots, each with its root, as
    /// [`Near::walk`] found them: walked once, for every root of the
    /// catalog that is looked for there.
    under: std::cell::OnceCell<Vec<(PathBuf, PathBuf)>>,
}

/// How a walk under the library's roots ended ([`Near::walk`]).
enum Walk {
    /// Each root to its end.
    Done,
    /// Told to stop: the import is over.
    Stopped,
}

/// How deep under a library's root a root's folder is looked for.
const NEAR_DEPTH: usize = 3;

impl Near {
    /// Beside the catalog at `catalog`, and under the roots of the
    /// library at `library`.
    pub(crate) fn of(catalog: &Path, library: &Path) -> Near {
        let roots = Roots::load(&Roots::path_beside(library))
            .map(|r| r.locals())
            .unwrap_or_default();
        Near {
            roots,
            ..Near::beside(catalog)
        }
    }

    /// Beside the catalog at `catalog` alone.
    pub(crate) fn beside(catalog: &Path) -> Near {
        Near {
            catalog_dir: std::path::absolute(catalog)
                .ok()
                .and_then(|p| p.parent().map(Path::to_path_buf)),
            roots: Vec::new(),
            under: std::cell::OnceCell::new(),
        }
    }

    /// Every folder under the library's roots, each with its root:
    /// the root itself, then its folders a level at a time, three deep,
    /// in name order within a folder; hidden ones and other programs'
    /// packages left out. `stop` ends the walk.
    fn walk(&self, stop: &AtomicBool) -> (Vec<(PathBuf, PathBuf)>, Walk) {
        let mut out: Vec<(PathBuf, PathBuf)> = Vec::new();
        for root in &self.roots {
            if root.is_dir() {
                out.push((root.clone(), root.clone()));
            }
            let mut level = vec![root.clone()];
            for _ in 0..NEAR_DEPTH {
                let mut next = Vec::new();
                for dir in &level {
                    if stop.load(Ordering::Relaxed) {
                        return (out, Walk::Stopped);
                    }
                    let Ok(entries) = std::fs::read_dir(dir) else {
                        continue;
                    };
                    let mut subs: Vec<PathBuf> = entries
                        .flatten()
                        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                        .map(|e| e.path())
                        .filter(|p| !greycard_core::decode::is_passed_over(p))
                        .collect();
                    subs.sort();
                    next.extend(subs);
                }
                out.extend(next.iter().map(|d| (d.clone(), root.clone())));
                level = next;
            }
        }
        (out, Walk::Done)
    }

    /// Every folder that may be the root named `name`, and how each was
    /// found, nearest first: beside the catalog, then under each of the
    /// library's roots a level at a time, three deep. Those found so far
    /// once `stop` is set.
    fn candidates(&self, name: &str, stop: &AtomicBool) -> Vec<(PathBuf, Found)> {
        let mut out: Vec<(PathBuf, Found)> = Vec::new();
        if name.trim().is_empty() {
            return out;
        }
        let named = |p: &Path| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name))
        };
        if let Some(dir) = &self.catalog_dir {
            let mut beside = vec![dir.join(name)];
            if named(dir) {
                beside.push(dir.clone());
            }
            if let Some(up) = dir.parent() {
                beside.push(up.join(name));
            }
            // A catalog kept inside its root, a folder or two down: a
            // folder above it of the root's name. Each is taken only on
            // the sample of its files, so a name alone takes nothing.
            for above in dir.ancestors().skip(1).filter(|a| named(a)) {
                if !beside.iter().any(|b| b == above) {
                    beside.push(above.to_path_buf());
                }
            }
            out.extend(
                beside
                    .into_iter()
                    .filter(|d| d.is_dir())
                    .map(|d| (d, Found::BesideCatalog)),
            );
        }
        // One walk for every root of the catalog looked for; one a stop
        // cut short is not kept, the look being over.
        let walked;
        let under: &[(PathBuf, PathBuf)] = match self.under.get() {
            Some(under) => under,
            None => match self.walk(stop) {
                (short, Walk::Stopped) => {
                    walked = short;
                    &walked
                }
                (under, Walk::Done) => self.under.get_or_init(|| under),
            },
        };
        out.extend(
            under
                .iter()
                .filter(|(dir, _)| named(dir))
                .map(|(dir, root)| (dir.clone(), Found::UnderRoot(root.clone()))),
        );
        out.dedup_by(|a, b| a.0 == b.0);
        out
    }
}

/// How many of a root's files a guess at its folder looks for, spread
/// through the catalog's order.
const GUESS_CHECKED: usize = 25;

/// What a folder holds of a sample of a root's files: how many are
/// there, and of those whose size the catalog keeps, how many have it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Held {
    there: usize,
    sized: usize,
    same_size: usize,
}

impl Held {
    /// What `dir` holds of `sample`.
    fn of(dir: &Path, sample: &[&Image]) -> Held {
        let mut held = Held::default();
        for image in sample {
            let Some(path) = under(dir, &image.relative()) else {
                continue;
            };
            let Ok(meta) = std::fs::metadata(path) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            held.there += 1;
            if let Some(size) = image.size {
                held.sized += 1;
                held.same_size += usize::from(meta.len() == size);
            }
        }
        held
    }

    /// Whether a guessed folder is the root's: every file of the sample
    /// there, or all but one, and not most of those the catalog has the
    /// size of at another size, which is another shoot's files of the
    /// same names.
    fn is_the_root(self, sampled: usize) -> bool {
        let wanted = sampled.saturating_sub(1).max(1);
        self.there >= wanted && !self.other_files()
    }

    /// Most of the files whose size the catalog keeps at another size.
    fn other_files(self) -> bool {
        self.sized >= 3 && 2 * self.same_size < self.sized
    }
}

/// A camera or a lens as the index names it, and every spelling of it.
pub(crate) type Named = (String, Vec<String>);

/// The cameras and the lenses a smart collection's rule on either can
/// name: the catalog's and the library's, each camera as the index
/// names it with every spelling it goes by.
#[derive(Debug, Clone, Default)]
pub(crate) struct Known {
    /// Each camera's name in the index, and its spellings: that name,
    /// the EXIF models the decoder knows for it and the catalog's.
    pub(crate) cameras: Vec<Named>,
    pub(crate) lenses: Vec<Named>,
}

impl Known {
    /// The catalog's cameras and lenses, and the library's beside
    /// `library` when it has an index. Each name the catalog gives is
    /// put to one of its files found (`at`), whose own reading is the
    /// index's name for it: the camera's and the lens's both, since a
    /// raw's lens is named by its decoder too ("RF50mm F1.2 L USM" in
    /// the EXIF is "RF 50mm F1.2L USM" in the index). A name none of
    /// whose files is here takes the decoder's table for a camera, and
    /// stands as it is for a lens.
    pub(crate) fn of(catalog: &Catalog, library: &Path, at: &HashMap<i64, PathBuf>) -> Known {
        let (mut cameras, mut lenses) = (Vec::new(), Vec::new());
        if library.is_file()
            && let Ok(lib) = crate::Library::open_read_only(library)
        {
            for (facet, into) in [
                (crate::Facet::Camera, &mut cameras),
                (crate::Facet::Lens, &mut lenses),
            ] {
                if let Ok(named) = lib.named(facet) {
                    *into = named;
                }
            }
        }
        let mut known = Known::default();
        // Lightroom's test is asked of the EXIF's spellings, which the
        // catalog's own names are; a camera of the library's is known
        // by the decoder's spellings of its name, or by that name when
        // the decoder has none.
        // One file a name, read as the index reads it.
        let mut read: HashMap<PathBuf, Option<(String, Option<String>)>> = HashMap::new();
        let mut ours = |spelled: &dyn Fn(&ExifNames) -> Option<&str>, value: &str| {
            let raw = catalog
                .exif
                .iter()
                .filter(|e| spelled(e) == Some(value))
                .find_map(|e| at.get(&e.image))?;
            read.entry(raw.clone())
                .or_insert_with(|| named_as_indexed(raw))
                .clone()
        };
        for model in &catalog.cameras {
            let name = ours(&|e| e.camera.as_deref(), model)
                .map(|(camera, _)| camera)
                .filter(|c| !c.is_empty())
                .or_else(|| greycard_core::decode::cleaned_camera(model))
                .unwrap_or_else(|| model.trim().to_string());
            known.add_camera(&name, Some(model));
        }
        for (name, _) in &cameras {
            known.add_camera(name, None);
        }
        for lens in &catalog.lenses {
            let name = ours(&|e| e.lens.as_deref(), lens)
                .and_then(|(_, lens)| lens)
                .filter(|l| !l.is_empty())
                .unwrap_or_else(|| lens.trim().to_string());
            known.add_lens(&name, Some(lens));
        }
        for (name, spellings) in &lenses {
            for spelling in spellings {
                known.add_lens(name, Some(spelling));
            }
        }
        known
    }

    /// A lens named `name` in the index, spelled `spelling` by a file
    /// when one says, else known by its name.
    pub(crate) fn add_lens(&mut self, name: &str, spelling: Option<&str>) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        let at = match self
            .lenses
            .iter()
            .position(|(n, _)| crate::Facet::Lens.same(n, name))
        {
            Some(at) => at,
            None => {
                self.lenses.push((name.to_string(), Vec::new()));
                self.lenses.len() - 1
            }
        };
        let spelling = spelling.map(str::trim).unwrap_or(name);
        let spellings = &mut self.lenses[at].1;
        if !spellings.iter().any(|s| s.eq_ignore_ascii_case(spelling)) {
            spellings.push(spelling.to_string());
        }
    }

    /// A camera named `name` in the index, spelled `spelling` by a file
    /// when one says. Its spellings are the EXIF's: the decoder's for
    /// the name and the files', or the name itself when there are none.
    pub(crate) fn add_camera(&mut self, name: &str, spelling: Option<&str>) {
        if name.trim().is_empty() {
            return;
        }
        let at = match self
            .cameras
            .iter()
            .position(|(n, _)| crate::Facet::Camera.same(n, name))
        {
            Some(at) => at,
            None => {
                let mut spellings = greycard_core::decode::exif_models(name);
                if spellings.is_empty() && spelling.is_none() {
                    spellings.push(name.to_string());
                }
                self.cameras.push((name.to_string(), spellings));
                self.cameras.len() - 1
            }
        };
        let spellings = &mut self.cameras[at].1;
        if let Some(spelling) = spelling
            && !spellings.iter().any(|s| s.eq_ignore_ascii_case(spelling))
        {
            spellings.push(spelling.trim().to_string());
        }
    }
}

/// Whether a smart collection's rules ask anything of the camera or the
/// lens.
fn asks_exif(rules: &str) -> bool {
    lightroom::parse_table(rules).is_ok_and(|entries| {
        entries.iter().any(|(_, v)| match v {
            Value::Table(fields) => fields.iter().any(|(k, v)| {
                k.as_deref() == Some("criteria")
                    && matches!(v, Value::Word(w) if w == "camera" || w == "lens")
            }),
            _ => false,
        })
    })
}

/// Lightroom's test on a text field, as it asks it of one spelling:
/// case ignored, a word list split on spaces.
fn lightroom_text(op: &str, value: &str, spelling: &str) -> Option<bool> {
    let (v, s) = (value.trim().to_lowercase(), spelling.trim().to_lowercase());
    let words: Vec<&str> = v.split_whitespace().collect();
    Some(match op {
        "==" => s == v,
        "!=" => s != v,
        "any" | "contains" => words.iter().any(|w| s.contains(w)),
        "all" => !words.is_empty() && words.iter().all(|w| s.contains(w)),
        // Every word as the start of one of the spelling's words.
        "words" => {
            !words.is_empty()
                && words
                    .iter()
                    .all(|w| s.split_whitespace().any(|t| t.starts_with(w)))
        }
        "noneOf" => !words.iter().any(|w| s.contains(w)),
        "beginsWith" => s.starts_with(&v),
        "endsWith" => s.ends_with(&v),
        _ => return None,
    })
}

/// A rule on the camera or the lens as filter terms, through the names
/// they go by: Lightroom's test asked of each known one's spellings,
/// and the ones it passes said as the index names them.
///
/// - A test of words the index's names hold the same way (`lens any
///   RF50mm`, passing just the lenses whose name has it) is those words
///   (`lens:RF50mm`).
/// - Else a test passing one is that one (`camera="Canon EOS R6 Mark
///   II"`).
/// - A test leaving some out (`!=`, `noneOf`) is each of those left out
///   (`camera!=...`), since the terms are asked together.
/// - A test passing several and failing others has no term: a filter's
///   terms are asked together, and it has no "either".
/// - One passing none matches nothing and is skipped.
fn exif_terms(
    criteria: &str,
    op: &str,
    value: &str,
    known: &[Named],
) -> Result<Vec<String>, String> {
    let what = if criteria == "camera" {
        "camera"
    } else {
        "lens"
    };
    let quoted = |v: &str| -> Result<String, String> {
        if v.contains('"') {
            return Err(format!("{criteria} names {v}, with a quote in it"));
        }
        Ok(format!("\"{v}\""))
    };
    if lightroom_text(op, value, "").is_none() {
        return Err(format!("{criteria} {op} has no counterpart in the filter"));
    }
    let negative = matches!(op, "!=" | "noneOf");
    // A positive test passes a known one when any of its spellings
    // passes; a negative one, when none of its spellings is left out.
    let passes = |spellings: &[String]| {
        let mut each = spellings
            .iter()
            .map(|s| lightroom_text(op, value, s).unwrap_or(false));
        if negative {
            each.all(|p| p)
        } else {
            each.any(|p| p)
        }
    };
    let (passed, failed): (Vec<&Named>, Vec<&Named>) = known.iter().partition(|(_, sp)| passes(sp));
    if passed.is_empty() {
        return Err(format!(
            "its {what} rule matches no {what} the catalog or the library holds"
        ));
    }
    if negative {
        return failed
            .iter()
            .map(|(name, _)| Ok(format!("{criteria}!={}", quoted(name)?)))
            .collect();
    }
    // Words the index's names answer as Lightroom's spellings do.
    let words: Vec<String> = value.split_whitespace().map(str::to_lowercase).collect();
    let as_words = match op {
        "any" | "contains" if words.len() == 1 => Some(words.clone()),
        "all" | "words" if !words.is_empty() => Some(words.clone()),
        _ => None,
    };
    if let Some(words) = as_words {
        let ours = |name: &str| {
            let name = name.to_lowercase();
            words.iter().all(|w| name.contains(w.as_str()))
        };
        let same = known.iter().all(|(name, sp)| ours(name) == passes(sp));
        if same {
            return words
                .iter()
                .map(|w| {
                    Ok(if w.contains(char::is_whitespace) {
                        format!("{criteria}:{}", quoted(w)?)
                    } else {
                        format!("{criteria}:{w}")
                    })
                })
                .collect();
        }
    }
    let whats = if criteria == "camera" {
        "cameras"
    } else {
        "lenses"
    };
    match passed.as_slice() {
        [(name, _)] => Ok(vec![format!("{criteria}={}", quoted(name)?)]),
        _ if failed.is_empty() => Err(format!(
            "its {what} rule matches every one of the {} {whats} known and names none of them, \
             which no term of the filter says",
            passed.len()
        )),
        _ => Err(format!(
            "its {what} rule matches {} of the {whats} known and not the rest, and a \
             filter's terms are asked together",
            passed.len()
        )),
    }
}

/// A path kept strictly under `dir`, split on either slash as a catalog
/// can carry it, returning `None` for an empty, rooted, drive-prefixed,
/// NUL-containing, or `.` / `..` traversal path.
pub(crate) fn under(dir: &Path, relative: &str) -> Option<PathBuf> {
    if relative.is_empty()
        || relative.contains('\0')
        || relative.starts_with(['/', '\\'])
        || relative.ends_with(['/', '\\'])
    {
        return None;
    }
    let mut out = PathBuf::with_capacity(dir.as_os_str().len() + relative.len() + 1);
    out.push(dir);
    for part in relative.split(['/', '\\']).filter(|p| !p.is_empty()) {
        if !is_safe_segment(part) {
            return None;
        }
        out.push(part);
    }
    Some(out)
}

/// Whether a single separator-free segment is a plain child name with no
/// traversal, root, or (on Windows, where `C:` is one) drive prefix.
fn is_safe_segment(part: &str) -> bool {
    let mut comps = Path::new(part).components();
    matches!(comps.next(), Some(Component::Normal(_))) && comps.next().is_none()
}

/// Combine a catalog folder's `pathFromRoot` with a file's name,
/// inserting a separator when `pathFromRoot` lacks a trailing slash or
/// backslash.
fn join_relative(folder: &str, name: &str) -> String {
    if name.is_empty() {
        return String::new();
    }
    if folder.is_empty() || folder.ends_with(['/', '\\']) {
        return format!("{folder}{name}");
    }
    format!("{folder}/{name}")
}

/// The most levels above a keyword or a collection that its path names,
/// and the most bytes their names come to: many times the depth of any
/// tree made by hand. A path past either keeps the levels nearest its
/// own, so nothing is dropped but the far end of its path.
const MOST_LEVELS: usize = 128;
const MOST_ABOVE: usize = 8 << 10;

/// The most text an import takes from a catalog, whatever the length of
/// its file, and for each byte of the file beside. A catalog's rows give
/// their own text once, which is no more than the file; what we read
/// again is each image's folder, camera, and lens, some hundreds of
/// bytes, where Lightroom writes some KB for an image.
const MOST_TEXT: u64 = 256 << 20;
const TEXT_A_BYTE: u64 = 4;

/// The most bytes one frame's keywords come to: thousands of long paths,
/// where a frame has some tens.
const MOST_ON_A_FRAME: usize = 1 << 20;

/// The most rows a read takes from one table, whatever the length of the
/// catalog's file, and the bytes of the file that allow one more. A
/// stored row takes more than this in any table we read: an image's
/// keyword, the shortest there are many of, some 45 with its indexes.
const MOST_ROWS: u64 = 1 << 16;
const BYTES_A_ROW: u64 = 8;

/// The most bytes of rows SQLite goes through for us, whatever the length
/// of the catalog's file, and for each byte of the file beside: a row's
/// columns are counted whole each time, those we do not ask for among
/// them. A table's rows come to no more than the file, a number to a few
/// times what it is stored in, and we go through none more than four
/// times.
const MOST_READ: u64 = 256 << 20;
const READ_A_BYTE: u64 = 16;

/// The most work the packets are, in bytes inflated and the parser's
/// lookups in them ([`packet_title`]), whatever the length of the
/// catalog's file, and for each byte of the file beside. A real packet
/// inflates to some ten times its bytes in the file, which holds as much
/// again of the image's other rows.
const MOST_UNPACKED: u64 = 512 << 20;
const UNPACKED_A_BYTE: u64 = 32;

/// The text one read of a catalog may still take ([`MOST_TEXT`]), the
/// rows it takes from one table ([`MOST_ROWS`]), the bytes of rows it
/// may still go through ([`MOST_READ`]), the work its packets may still
/// be ([`MOST_UNPACKED`]), and the strings its images share. Every text
/// read, copied, or built goes through here. One past a limit is SQLite's
/// own refusal of a text too long, and the catalog is not imported:
/// nothing of it is left out. `stop`, once set, ends a read at its next
/// row, and within a packet at its next step.
struct Room<'a> {
    stop: &'a AtomicBool,
    left: Cell<u64>,
    rows: u64,
    read: Cell<u64>,
    unpacked: Cell<u64>,
    shared: RefCell<HashSet<Arc<str>>>,
}

impl<'a> Room<'a> {
    /// The room for a catalog of `len` bytes.
    fn of(len: u64, stop: &'a AtomicBool) -> Room<'a> {
        Room {
            stop,
            left: Cell::new(MOST_TEXT.saturating_add(TEXT_A_BYTE.saturating_mul(len))),
            rows: MOST_ROWS.saturating_add(len / BYTES_A_ROW),
            read: Cell::new(MOST_READ.saturating_add(READ_A_BYTE.saturating_mul(len))),
            unpacked: Cell::new(MOST_UNPACKED.saturating_add(UNPACKED_A_BYTE.saturating_mul(len))),
            shared: RefCell::default(),
        }
    }

    /// The room for the catalog at `path`, its log's bytes among its own.
    fn at(path: &Path, stop: &'a AtomicBool) -> Room<'a> {
        let mut log = path.as_os_str().to_owned();
        log.push("-wal");
        let len = |path: &Path| std::fs::metadata(path).map_or(0, |m| m.len());
        Room::of(len(path).saturating_add(len(Path::new(&log))), stop)
    }

    /// `f` on the `columns` of each row of `table`, in the order the
    /// table keeps them, that of its `id_local`. A table is read plainly,
    /// with no condition, order, or join asked of SQLite, so that every
    /// row looked at is counted here, and the bytes of all its columns:
    /// SQLite passes those before the ones we ask for.
    fn each(
        &self,
        db: &Connection,
        table: &str,
        columns: &str,
        mut f: impl FnMut(&rusqlite::Row) -> rusqlite::Result<()>,
    ) -> rusqlite::Result<()> {
        debug_assert!(READ.contains(&table), "{table}");
        // A column's size is in the row's head: none is read for it.
        let sizes: String = db
            .prepare("SELECT name FROM pragma_table_xinfo(?1)")?
            .query_map([table], |r| r.get::<_, String>(0))?
            .map(|name| {
                Ok(format!(
                    ", octet_length(\"{}\")",
                    name?.replace('"', "\"\"")
                ))
            })
            .collect::<rusqlite::Result<_>>()?;
        let sql = format!("SELECT {columns}{sizes} FROM {table} NOT INDEXED");
        let mut stmt = db.prepare(&sql)?;
        let all = stmt.column_count();
        let asked = all - sizes.matches(", octet_length(\"").count();
        let mut rows = stmt.query([])?;
        let mut left = self.rows;
        while let Some(r) = rows.next()? {
            self.going()?;
            let Some(less) = left.checked_sub(1) else {
                log::warn!(
                    "the catalog: more rows in {table} than one of its length holds; not read"
                );
                return Err(refused(rusqlite::ffi::SQLITE_TOOBIG));
            };
            left = less;
            let mut bytes = 0u64;
            for i in asked..all {
                let size = r.get::<_, Option<i64>>(i)?.unwrap_or(0);
                bytes += 1 + u64::try_from(size).unwrap_or(0);
            }
            spend(&self.read, bytes, "bytes in its rows")?;
            f(r)?;
        }
        Ok(())
    }

    /// What `f` makes of each row ([`Room::each`]).
    fn all<T, C: Default + Extend<T>>(
        &self,
        db: &Connection,
        table: &str,
        columns: &str,
        mut f: impl FnMut(&rusqlite::Row) -> rusqlite::Result<T>,
    ) -> rusqlite::Result<C> {
        let mut all = C::default();
        self.each(db, table, columns, |r| {
            all.extend([f(r)?]);
            Ok(())
        })?;
        Ok(all)
    }

    /// The refusal that ends a read, once `stop` is set.
    fn going(&self) -> rusqlite::Result<()> {
        if self.stop.load(Ordering::Relaxed) {
            return Err(refused(rusqlite::ffi::SQLITE_INTERRUPT));
        }
        Ok(())
    }

    /// `n` bytes taken, or the refusal.
    fn take(&self, n: usize) -> rusqlite::Result<()> {
        spend(&self.left, n as u64, "text")
    }

    /// `n` of the packets' work done, or the refusal.
    fn unpack(&self, n: u64) -> rusqlite::Result<()> {
        spend(&self.unpacked, n, "work in its packets")?;
        self.going()
    }

    /// A column as [`text`] reads it.
    fn text(&self, r: &rusqlite::Row, i: usize) -> rusqlite::Result<String> {
        self.take(length(r, i)?)?;
        text(r, i)
    }

    /// A column that holds a text or nothing.
    fn text_or_none(&self, r: &rusqlite::Row, i: usize) -> rusqlite::Result<Option<String>> {
        self.take(length(r, i)?)?;
        r.get(i)
    }

    /// Another copy of `text`.
    fn copy(&self, text: &str) -> rusqlite::Result<String> {
        self.take(text.len())?;
        Ok(text.to_string())
    }

    /// The one string of `text` for all that have it.
    fn share(&self, text: &str) -> Arc<str> {
        let mut shared = self.shared.borrow_mut();
        if let Some(one) = shared.get(text) {
            return one.clone();
        }
        let one: Arc<str> = text.into();
        shared.insert(one.clone());
        one
    }
}

/// `n` taken from what is `left` of a limit on `what`, or the refusal.
fn spend(left: &Cell<u64>, n: u64, what: &str) -> rusqlite::Result<()> {
    match left.get().checked_sub(n) {
        Some(less) => {
            left.set(less);
            Ok(())
        }
        None => {
            log::warn!("the catalog: more {what} than a catalog of its length holds; not read");
            Err(refused(rusqlite::ffi::SQLITE_TOOBIG))
        }
    }
}

/// The bytes a text or a blob column holds; none for any other.
fn length(r: &rusqlite::Row, i: usize) -> rusqlite::Result<usize> {
    use rusqlite::types::ValueRef;
    Ok(match r.get_ref(i)? {
        ValueRef::Text(t) | ValueRef::Blob(t) => t.len(),
        _ => 0,
    })
}

/// The `id_local` a column names, a number however it is kept, as SQLite
/// compares one with an integer key.
fn id_named(r: &rusqlite::Row, i: usize) -> rusqlite::Result<Option<i64>> {
    use rusqlite::types::ValueRef;
    let whole = |f: f64| (f.fract() == 0.0 && f.abs() < 9e15).then_some(f as i64);
    Ok(match r.get_ref(i)? {
        ValueRef::Integer(n) => Some(n),
        ValueRef::Real(f) => whole(f),
        ValueRef::Text(t) => std::str::from_utf8(t).ok().and_then(|t| {
            let t = t.trim();
            t.parse().ok().or_else(|| whole(t.parse().ok()?))
        }),
        _ => None,
    })
}

/// A value to order rows by, in SQLite's order: nothing, then numbers,
/// texts, and blobs.
#[derive(PartialEq, PartialOrd)]
enum Place {
    Nothing,
    Number(f64),
    Text(Box<[u8]>),
    Blob(Box<[u8]>),
}

impl Place {
    fn of(r: &rusqlite::Row, i: usize, room: &Room) -> rusqlite::Result<Place> {
        use rusqlite::types::ValueRef;
        room.take(length(r, i)?)?;
        Ok(match r.get_ref(i)? {
            ValueRef::Null => Place::Nothing,
            ValueRef::Integer(n) => Place::Number(n as f64),
            ValueRef::Real(f) => Place::Number(f),
            ValueRef::Text(t) => Place::Text(t.into()),
            ValueRef::Blob(b) => Place::Blob(b.into()),
        })
    }
}

/// A column as SQLite's `CAST(… AS REAL)` has it: a text by the number it
/// begins with, or 0. Converted here, so its bytes are counted first.
fn real(r: &rusqlite::Row, i: usize) -> rusqlite::Result<Option<f64>> {
    use rusqlite::types::ValueRef;
    Ok(match r.get_ref(i)? {
        ValueRef::Null => None,
        ValueRef::Integer(n) => Some(n as f64),
        ValueRef::Real(f) => Some(f),
        ValueRef::Text(t) | ValueRef::Blob(t) => Some(leading_number(t)),
    })
}

/// The number `text` begins with, past any space, or 0.
fn leading_number(text: &[u8]) -> f64 {
    let space = |b: &u8| matches!(b, b' ' | b'\t'..=b'\r');
    let text = &text[text.iter().take_while(|b| space(b)).count()..];
    let digits = |at: usize| {
        let rest = text.get(at..).unwrap_or(&[]);
        rest.iter().take_while(|b| b.is_ascii_digit()).count()
    };
    let sign = |at: usize| usize::from(matches!(text.get(at), Some(b'+' | b'-')));
    let start = sign(0);
    let whole = digits(start);
    let mut end = start + whole;
    if text.get(end) == Some(&b'.') {
        let part = digits(end + 1);
        if whole + part == 0 {
            return 0.0;
        }
        end += 1 + part;
    } else if whole == 0 {
        return 0.0;
    }
    if matches!(text.get(end), Some(b'e' | b'E')) {
        let power = end + 1 + sign(end + 1);
        if digits(power) > 0 {
            end = power + digits(power);
        }
    }
    let number = std::str::from_utf8(&text[..end]).ok();
    number.and_then(|n| n.parse().ok()).unwrap_or(0.0)
}

/// SQLite's own refusal by the result code `code`, in its own words.
fn refused(code: std::ffi::c_int) -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(code), None)
}

/// The names from the top of a tree down to `parent`, `node` giving
/// each one's name and its own parent; none, the tree's end. A damaged
/// catalog's tree may go round, and ends where it does; and a chain with
/// no end in reason stops at [`MOST_LEVELS`] and [`MOST_ABOVE`], or each
/// of its rows would cost the length of it. One stopped so is counted in
/// `cut`, for [`say_cut`].
fn above<'a>(
    mut parent: Option<i64>,
    node: impl Fn(i64) -> Option<(&'a str, Option<i64>)>,
    cut: &mut usize,
) -> Vec<&'a str> {
    let (mut chain, mut seen, mut bytes) = (Vec::new(), Vec::new(), 0);
    while let Some(id) = parent {
        let Some((name, next)) = node(id).filter(|_| !seen.contains(&id)) else {
            break;
        };
        bytes += name.len();
        if seen.len() == MOST_LEVELS || bytes > MOST_ABOVE {
            *cut += 1;
            break;
        }
        seen.push(id);
        chain.push(name);
        parent = next;
    }
    chain.reverse();
    chain
}

/// Say in the log how many of the catalog's `what` had their paths `cut`
/// ([`above`]): one line for them all.
fn say_cut(what: &str, cut: usize) {
    if cut > 0 {
        log::warn!(
            "the catalog: {cut} {what} more than {MOST_LEVELS} levels or {} KB of names deep; \
             each path keeps the levels nearest its own",
            MOST_ABOVE >> 10
        );
    }
}

/// The nodes by their ids, the first of any that share one.
fn nodes_by_id(nodes: &[Node]) -> HashMap<i64, &Node> {
    let mut map = HashMap::with_capacity(nodes.len());
    for n in nodes {
        map.entry(n.id).or_insert(n);
    }
    map
}

/// The sets a node sits in, under `top`, as a slash path; one cut
/// counted in `cut` ([`above`]).
fn set_of(nodes: &HashMap<i64, &Node>, node: &Node, top: &str, cut: &mut usize) -> String {
    let up = |id| {
        let up = nodes.get(&id).filter(|_| id != node.id)?;
        Some((up.name.as_str(), up.parent))
    };
    let chain = above(node.parent, up, cut);
    let mut parts: Vec<&str> = Vec::new();
    if !top.is_empty() {
        parts.push(top);
    }
    parts.extend(chain);
    parts
        .iter()
        .map(|p| p.replace('/', "-"))
        .collect::<Vec<_>>()
        .join("/")
}

/// A path's components as the catalog's paths are compared: slashes
/// either way, empty pieces gone, and the case folded for a Windows
/// path, whose file system folds it.
fn components(path: &str) -> Vec<String> {
    let windows = path.as_bytes().get(1) == Some(&b':') || path.starts_with("\\\\");
    path.split(['/', '\\'])
        .filter(|p| !p.is_empty())
        .map(|p| {
            if windows {
                p.to_lowercase()
            } else {
                p.to_string()
            }
        })
        .collect()
}

/// Each root of the catalog with where it is looked for and what of it
/// was found there, and the roots taken, by the catalog's id; each root
/// said to `progress` as it is looked for, and [`ImportError::Stopped`]
/// once `stop` is set.
pub(crate) fn map_roots(
    catalog: &Catalog,
    given: &[(String, PathBuf)],
    near: &Near,
    progress: &mut dyn FnMut(Progress),
    stop: &AtomicBool,
) -> Result<(Vec<RootReport>, HashMap<i64, PathBuf>), ImportError> {
    // Every mapping must name a root.
    for (from, _) in given {
        let prefix = components(from);
        let names_one = catalog.roots.iter().any(|r| {
            r.name == *from || (!prefix.is_empty() && components(&r.path).starts_with(&prefix))
        });
        if !names_one {
            let roots: Vec<String> = catalog
                .roots
                .iter()
                .map(|r| format!("{} ({})", r.path, r.name))
                .collect();
            return Err(ImportError::Root(
                from.clone(),
                format!(
                    "names no root of the catalog; its roots are {}",
                    roots.join(", ")
                ),
            ));
        }
    }
    let mut reports = Vec::new();
    let mut taken = HashMap::new();
    for (n, root) in catalog.roots.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            return Err(ImportError::Stopped);
        }
        progress(Progress::Mapping {
            done: n + 1,
            of: catalog.roots.len(),
        });
        let parts = components(&root.path);
        // The mapping that says most: the root by name, else the
        // longest folder above it.
        let mapped = given
            .iter()
            .filter_map(|(from, to)| {
                if *from == root.name {
                    return Some((usize::MAX, to.clone()));
                }
                let prefix = components(from);
                if !prefix.is_empty() && parts.starts_with(&prefix) {
                    let rest: Vec<&str> = root
                        .path
                        .split(['/', '\\'])
                        .filter(|p| !p.is_empty())
                        .skip(prefix.len())
                        .collect();
                    let path = if rest.is_empty() {
                        to.clone()
                    } else {
                        under(to, &rest.join("/"))?
                    };
                    return Some((prefix.len(), path));
                }
                None
            })
            .max_by_key(|(n, _)| *n)
            .map(|(_, to)| to);
        let own: Vec<&Image> = catalog
            .images
            .iter()
            .filter(|i| i.root == root.id && i.master.is_none())
            .collect();
        let spread = evenly(own.len(), GUESS_CHECKED);
        let guess_sample: Vec<&Image> = spread.iter().map(|&i| own[i]).collect();
        // Its first files and the spread sample both, so a root whose
        // first shoot was moved away is still known by the rest.
        let mut taking: Vec<usize> = (0..own.len().min(CHECKED)).chain(spread).collect();
        taking.sort_unstable();
        taking.dedup();
        let sample: Vec<&Image> = taking.into_iter().map(|i| own[i]).collect();
        let found_under = |dir: &Path| {
            sample
                .iter()
                .filter(|i| under(dir, &i.relative()).is_some_and(|p| p.is_file()))
                .count()
        };
        // Given, it is taken or not on its own word; where the catalog
        // says, on any of its first files or of a sample spread through
        // them there. Else a guess: of the folders of its name near the
        // catalog or under the library's roots, the one holding most of
        // a sample spread through its files, every one of them or all
        // but one at their sizes, the nearest of those holding as many.
        // A folder of the name with a file or two of the same names is
        // another shoot's, and is passed over.
        let mut guessed: Option<Held> = None;
        let mut missed: Option<NearMiss> = None;
        let (local, how) = match mapped {
            Some(to) => (Some(to), Found::Given),
            None => {
                let here = PathBuf::from(&root.path);
                if greycard_core::network::leads_off(&here) {
                    log::debug!("{}: a network folder the catalog names", root.path);
                }
                let as_said = (here.is_absolute() && here.is_dir()).then_some(here);
                // At the first file there: on a share, each look is a
                // round trip, and the sample is counted again once taken.
                let holds = |dir: &Path| {
                    if sample.is_empty() {
                        dir.is_dir()
                    } else {
                        sample
                            .iter()
                            .any(|i| under(dir, &i.relative()).is_some_and(|p| p.is_file()))
                    }
                };
                match as_said {
                    Some(here) if holds(&here) => (Some(here), Found::AsCatalogSays),
                    as_said => {
                        let mut best: Option<(PathBuf, Found, Held)> = None;
                        for (dir, how) in near.candidates(&root.name, stop) {
                            let held = Held::of(&dir, &guess_sample);
                            if !guess_sample.is_empty() && !held.is_the_root(guess_sample.len()) {
                                // The nearest miss, said if nothing is
                                // taken.
                                let nearer = missed
                                    .as_ref()
                                    .is_none_or(|m: &NearMiss| held.there > m.there);
                                if held.there > 0 && nearer {
                                    missed = Some(NearMiss {
                                        dir: dir.clone(),
                                        there: held.there,
                                        looked_for: guess_sample.len(),
                                        other_sizes: held.other_files(),
                                    });
                                }
                                continue;
                            }
                            let better = best.as_ref().is_none_or(|(_, _, b)| {
                                (held.there, held.same_size) > (b.there, b.same_size)
                            });
                            if better {
                                best = Some((dir, how, held));
                            }
                        }
                        match best {
                            Some((dir, how, held)) => {
                                guessed = Some(held);
                                (Some(dir), how)
                            }
                            None => {
                                let how = if as_said.is_some() {
                                    Found::AsCatalogSays
                                } else {
                                    Found::Not
                                };
                                (as_said, how)
                            }
                        }
                    }
                }
            }
        };
        let mut report = RootReport {
            catalog: root.path.clone(),
            name: root.name.clone(),
            local: local.clone(),
            how,
            checked: 0,
            checked_found: 0,
            confirmed: false,
            files: 0,
            found: 0,
            near_miss: None,
        };
        match (&local, guessed) {
            (Some(local), Some(held)) => {
                report.checked = guess_sample.len();
                report.checked_found = held.there;
                report.confirmed = true;
                taken.insert(root.id, local.clone());
            }
            (Some(local), None) => {
                report.checked = sample.len();
                report.checked_found = found_under(local);
                report.confirmed = if sample.is_empty() {
                    local.is_dir()
                } else {
                    report.checked_found > 0
                };
                if report.confirmed {
                    taken.insert(root.id, local.clone());
                }
            }
            (None, _) => {}
        }
        if !report.confirmed {
            report.near_miss = missed;
        }
        reports.push(report);
    }
    Ok((reports, taken))
}

/// What the import reads a catalog for. Lightroom writes to every one,
/// so in a catalog of its own each is a table.
const READ: [&str; 19] = [
    "Adobe_AdditionalMetadata",
    "Adobe_imageDevelopSettings",
    "Adobe_images",
    "Adobe_libraryImageDevelopHistoryStep",
    "Adobe_variablesTable",
    "AgHarvestedExifMetadata",
    "AgInternedExifCameraModel",
    "AgInternedExifLens",
    "AgLibraryCollection",
    "AgLibraryCollectionContent",
    "AgLibraryCollectionImage",
    "AgLibraryFile",
    "AgLibraryFolder",
    "AgLibraryFolderStack",
    "AgLibraryFolderStackImage",
    "AgLibraryIPTC",
    "AgLibraryKeyword",
    "AgLibraryKeywordImage",
    "AgLibraryRootFolder",
];

/// The first of [`READ`] that is there and is not a plain table of
/// stored columns: the import reads tables only. Asked of the schema as
/// SQLite parsed it, which reads no row. The names are compared as
/// bytes.
fn not_a_table(db: &Connection) -> rusqlite::Result<Option<&'static str>> {
    let mut stmt =
        db.prepare("SELECT CAST(name AS BLOB), CAST(type AS BLOB) FROM pragma_table_list")?;
    let mut rows = stmt.query([])?;
    let mut there = Vec::new();
    while let Some(r) = rows.next()? {
        let name = r.get_ref(0)?.as_bytes()?;
        let ours = |n: &&str| n.as_bytes().eq_ignore_ascii_case(name);
        if let Some(name) = READ.into_iter().find(ours) {
            if r.get_ref(1)?.as_bytes()? != b"table" {
                return Ok(Some(name));
            }
            there.push(name);
        }
    }
    let mut computed =
        db.prepare("SELECT count(*) FROM pragma_table_xinfo(?1) WHERE hidden != 0")?;
    for name in there {
        if computed.query_row([name], |r| r.get::<_, i64>(0))? > 0 {
            return Ok(Some(name));
        }
    }
    Ok(None)
}

/// The catalog opened read-only, its schema one of [`KNOWN`]: the
/// connection, the schema, which Lightroom wrote it, and how its log
/// stood.
pub(crate) fn open(path: &Path) -> Result<(Connection, i64, &'static str, Wal), ImportError> {
    open_until(path, &AtomicBool::new(false))
}

/// [`open`], or an error soon after `stop` is set.
fn open_until(
    path: &Path,
    stop: &AtomicBool,
) -> Result<(Connection, i64, &'static str, Wal), ImportError> {
    let mut lock = path.as_os_str().to_owned();
    lock.push(".lock");
    if Path::new(&lock).exists() {
        return Err(ImportError::Locked(path.to_path_buf()));
    }
    // A log with changes in it is read with the catalog, which SQLite
    // does only through the shared memory file it makes beside them;
    // without one, the catalog is opened immutable, which makes and
    // locks nothing, so a dry run leaves the folder as it found it.
    let mut log = path.as_os_str().to_owned();
    log.push("-wal");
    let log_len = std::fs::metadata(&log).map(|m| m.len()).ok();
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let (opened, wal) = if log_len.unwrap_or(0) > 0 {
        (Connection::open_with_flags(path, flags), Wal::Read)
    } else {
        let wal = if log_len.is_none() && write_ahead(path) {
            Wal::Absent
        } else {
            Wal::Whole
        };
        (
            Connection::open_with_flags(immutable_uri(path), flags | OpenFlags::SQLITE_OPEN_URI),
            wal,
        )
    };
    let db = opened.map_err(|source| ImportError::Open {
        path: path.to_path_buf(),
        source,
    })?;
    // Another program's database, or no database at all, is no catalog;
    // anything else (a folder that will not let the file be opened, a
    // disk error) is said as it is.
    let unread = |e: rusqlite::Error| {
        let not_ours = e.sqlite_error_code() == Some(rusqlite::ErrorCode::NotADatabase)
            || e.to_string().contains("no such table");
        if not_ours {
            ImportError::NotACatalog(path.to_path_buf())
        } else {
            ImportError::Open {
                path: path.to_path_buf(),
                source: e,
            }
        }
    };
    if let Some(name) = not_a_table(&db).map_err(unread)? {
        log::warn!("{}: its {name} is not a plain table", path.display());
        return Err(unread(refused(rusqlite::ffi::SQLITE_CORRUPT)));
    }
    let room = Room::at(path, stop);
    let schema = match variable(&db, &room, "Adobe_DBVersion").map_err(unread)? {
        Some(rusqlite::types::Value::Integer(n)) => Some(n as f64),
        Some(rusqlite::types::Value::Real(f)) => Some(f),
        Some(rusqlite::types::Value::Text(t)) => t.trim().parse().ok(),
        _ => None,
    };
    let Some(schema) = schema.map(|s| s as i64) else {
        return Err(ImportError::NotACatalog(path.to_path_buf()));
    };
    let Some(&(_, written_by)) = KNOWN.iter().find(|(n, _)| *n == schema) else {
        return Err(ImportError::Unknown {
            path: path.to_path_buf(),
            found: schema,
            known: KNOWN
                .iter()
                .map(|(n, by)| format!("{n} ({by})"))
                .collect::<Vec<_>>()
                .join(", "),
        });
    };
    // No log beside a catalog where Lightroom last had it, and no lock:
    // most likely Lightroom closed it here, its log taken in and removed
    // as it quit. We find nothing in the file that tells that from a copy
    // made while Lightroom ran and put back here, so we still say it,
    // in words that let the import go ahead.
    let wal = if wal == Wal::Absent && in_its_place(&db, &room, path) {
        Wal::InPlace
    } else {
        wal
    };
    Ok((db, schema, written_by, wal))
}

/// The catalog's setting `name`, the first of that name.
fn variable(
    db: &Connection,
    room: &Room,
    name: &str,
) -> rusqlite::Result<Option<rusqlite::types::Value>> {
    use rusqlite::types::ValueRef;
    let mut value = None;
    room.each(db, "Adobe_variablesTable", "name, value", |r| {
        if value.is_none() && r.get_ref(0)? == ValueRef::Text(name.as_bytes()) {
            room.take(length(r, 1)?)?;
            value = Some(match r.get_ref(1)? {
                ValueRef::Text(_) => rusqlite::types::Value::Text(text(r, 1)?),
                _ => r.get(1)?,
            });
        }
        Ok(())
    })?;
    Ok(value)
}

/// Whether the catalog at `path` is the file Lightroom last opened, as
/// its `Adobe_lastScannedCatalogPath` names it (an absolute path on the
/// machine Lightroom ran on): the same file, not a copy of it elsewhere
/// or from another machine. Our own path is made canonical first and
/// compared as text; the setting's path, when absolute, is touched only
/// when the text differs, and then once, as the read already touches
/// each root the catalog names.
fn in_its_place(db: &Connection, room: &Room, path: &Path) -> bool {
    let last = variable(db, room, "Adobe_lastScannedCatalogPath");
    let Ok(Some(rusqlite::types::Value::Text(last))) = last else {
        return false;
    };
    let last = last.trim();
    if last.is_empty() {
        return false;
    }
    let last = Path::new(&last);
    if !last.is_absolute() {
        return false;
    }
    let Ok(ours) = std::fs::canonicalize(path) else {
        return false;
    };
    if ours.as_path() == last {
        return true;
    }
    std::fs::canonicalize(last).is_ok_and(|theirs| theirs == ours)
}

/// A keyword of the catalog: its path, one string for all the images that
/// have it, and a number it shares with any that differ only in case.
struct Keyword {
    path: Arc<str>,
    same: usize,
}

/// Open the catalog read-only and read what the import carries.
pub(crate) fn read(path: &Path) -> Result<Catalog, ImportError> {
    read_until(path, &AtomicBool::new(false))
}

/// [`read`], or an error soon after `stop` is set.
fn read_until(path: &Path, stop: &AtomicBool) -> Result<Catalog, ImportError> {
    let (db, schema, written_by, wal) = open_until(path, stop)?;
    let room = Room::at(path, stop);
    let columns = "id_local, absolutePath, name";
    let mut roots: Vec<CatalogRoot> = room.all(&db, "AgLibraryRootFolder", columns, |r| {
        Ok(CatalogRoot {
            id: r.get(0)?,
            path: room.text_or_none(r, 1)?.unwrap_or_default(),
            name: room.text_or_none(r, 2)?.unwrap_or_default(),
        })
    })?;
    roots.sort_by_key(|r| r.id);

    let keywords: HashMap<i64, Keyword> = {
        let mut same = HashMap::new();
        keyword_paths(&db, &room)?
            .into_iter()
            .map(|(id, path)| {
                // Two that differ only in case are one, as the meta has it.
                let next = same.len();
                let same = *same.entry(path.to_lowercase()).or_insert(next);
                let path = path.into();
                (id, Keyword { path, same })
            })
            .collect()
    };
    let mut tags: HashMap<i64, Vec<&Keyword>> = HashMap::new();
    room.each(&db, "AgLibraryKeywordImage", "image, tag", |r| {
        let (image, tag) = (r.get(0)?, r.get(1)?);
        if let Some(keyword) = keywords.get(&tag) {
            tags.entry(image).or_default().push(keyword);
        }
        Ok(())
    })?;
    let mut captions: HashMap<i64, String> = HashMap::new();
    room.each(&db, "AgLibraryIPTC", "image, caption", |r| {
        if r.get_ref(1)? != rusqlite::types::ValueRef::Null {
            captions.insert(r.get(0)?, room.text(r, 1)?);
        }
        Ok(())
    })?;
    // Each image's packet gives its title and the focal length its
    // tilt goes by ([`lightroom::transform::focal_for`]): as a raw's and
    // as a picture's, the file's name saying which only further down.
    let mut titles: HashMap<i64, String> = HashMap::new();
    let mut focals: HashMap<i64, (Option<f64>, Option<f64>)> = HashMap::new();
    let packets = room.each(&db, "Adobe_AdditionalMetadata", "image, xmp", |r| {
        room.take(length(r, 1)?)?;
        let (Ok(image), Ok(blob)) = (r.get(0), r.get_ref(1)?.as_bytes()) else {
            return Ok(());
        };
        let (packet, unpacked) = xmp_packet(blob, image);
        room.unpack(unpacked)?;
        let Some(packet) = packet else {
            return Ok(());
        };
        if let Some(title) = packet_title(&room, &packet)? {
            room.take(title.len())?;
            titles.insert(image, title);
        }
        let focal = |raw| lightroom::transform::focal_for(&packet, raw);
        focals.insert(image, (focal(true), focal(false)));
        Ok(())
    });
    match packets {
        // A damaged row ends the packets, and the rest is still read.
        Err(e @ rusqlite::Error::SqliteFailure(..))
            if !matches!(
                e.sqlite_error_code(),
                Some(rusqlite::ErrorCode::TooBig | rusqlite::ErrorCode::OperationInterrupted)
            ) && !e.to_string().contains("no such") =>
        {
            log::warn!("the catalog's packets, read no further: {e}");
        }
        read => read?,
    }
    let mut steps: HashMap<i64, i64> = HashMap::new();
    room.each(&db, "Adobe_libraryImageDevelopHistoryStep", "image", |r| {
        *steps.entry(r.get(0)?).or_default() += 1;
        Ok(())
    })?;
    type Develop = (Option<String>, Option<String>, Option<f64>);
    let mut develop: HashMap<i64, Develop> = room.all(
        &db,
        "Adobe_imageDevelopSettings",
        "image, text, processVersion, hasDevelopAdjustmentsEx",
        |r| {
            Ok((
                r.get::<_, i64>(0)?,
                (
                    Some(room.text(r, 1)?).filter(|t| !t.is_empty()),
                    Some(room.text(r, 2)?).filter(|t| !t.is_empty()),
                    r.get::<_, Option<f64>>(3).ok().flatten(),
                ),
            ))
        },
    )?;

    // The file's size and Lightroom's orientation, which its crop is
    // laid over.
    let columns = "id_local, fileWidth, fileHeight, orientation";
    let shapes: HashMap<i64, Shape> = optional(room.all(&db, "Adobe_images", columns, |r| {
        let w = r.get::<_, Option<f64>>(1).ok().flatten();
        let h = r.get::<_, Option<f64>>(2).ok().flatten();
        room.take(length(r, 3)?)?;
        let orientation = r.get::<_, Option<String>>(3).ok().flatten();
        Ok((
            r.get(0)?,
            Shape {
                size: w
                    .zip(h)
                    .filter(|(w, h)| w.is_finite() && h.is_finite() && *w >= 1.0 && *h >= 1.0),
                orientation: orientation.filter(|o| !o.trim().is_empty()),
                focal35: None,
            },
        ))
    }))?;
    // Each file's size when it was imported: Lightroom's `importHash` is
    // its capture time, its name and its size, colons between.
    let mut sizes: HashMap<i64, u64> = HashMap::new();
    optional(
        room.each(&db, "AgLibraryFile", "id_local, importHash", |r| {
            let hash = room.text(r, 1)?;
            let size = hash.rsplit(':').next().map(|n| n.trim().parse::<u64>());
            if let Some(Ok(size)) = size {
                sizes.insert(r.get(0)?, size);
            }
            Ok(())
        }),
    )?;
    // Lightroom's capture time for each image, where it holds one.
    let mut captured: HashMap<i64, String> = HashMap::new();
    optional(
        room.each(&db, "Adobe_images", "id_local, captureTime", |r| {
            let time = room.text(r, 1)?;
            if !time.trim().is_empty() {
                captured.insert(r.get(0)?, time);
            }
            Ok(())
        }),
    )?;
    // Each folder's root and path, and each file's folder and name.
    type Folder = (Option<i64>, Arc<str>);
    let columns = "id_local, rootFolder, pathFromRoot";
    let folders: HashMap<i64, Folder> = room.all(&db, "AgLibraryFolder", columns, |r| {
        Ok((r.get(0)?, (r.get(1).ok(), room.text(r, 2)?.into())))
    })?;
    let columns = "id_local, folder, baseName, extension";
    let files: HashMap<i64, Folder> = room.all(&db, "AgLibraryFile", columns, |r| {
        let (base, extension) = (room.text(r, 2)?, room.text(r, 3)?);
        let name = if extension.is_empty() {
            base
        } else {
            format!("{base}.{extension}")
        };
        Ok((r.get(0)?, (id_named(r, 1)?, name.into())))
    })?;
    let mut images = Vec::new();
    let columns = "id_local, rootFile, masterImage, copyName, rating, pick, colorLabels";
    room.each(&db, "Adobe_images", columns, |r| {
        // An image whose file or folder the catalog does not hold is none.
        let Some(file) = id_named(r, 1)? else {
            return Ok(());
        };
        let Some((within, name)) = files.get(&file) else {
            return Ok(());
        };
        let Some((root, folder)) = within.and_then(|id| folders.get(&id)) else {
            return Ok(());
        };
        let root = root.ok_or_else(|| refused(rusqlite::ffi::SQLITE_CORRUPT))?;
        room.take(size_of::<Image>() + folder.len() + name.len())?;
        let id: i64 = r.get(0)?;
        let rating = r.get::<_, Option<f64>>(4)?;
        let rated = rating.is_some();
        let rating = rating.unwrap_or(0.0);
        let pick = r.get::<_, Option<f64>>(5)?.unwrap_or(0.0);
        let label_text = room.text(r, 6)?;
        let (label, odd_label) = label_of(&label_text);
        let mut meta = Meta {
            rating: rating.clamp(0.0, f64::from(STARS)) as u8,
            flag: if pick > 0.0 {
                Flag::Pick
            } else if pick < 0.0 {
                Flag::Reject
            } else {
                Flag::None
            },
            label,
            ..Meta::default()
        };
        let words = tags.remove(&id).unwrap_or_default();
        let mut met = HashSet::with_capacity(words.len());
        let words: Vec<Arc<str>> = words
            .into_iter()
            .filter(|k| met.insert(k.same))
            .map(|k| k.path.clone())
            .collect();
        if words.iter().map(|k| k.len()).sum::<usize>() > MOST_ON_A_FRAME {
            log::warn!(
                "the catalog's image {id}: more than {} KB of keywords; not read",
                MOST_ON_A_FRAME >> 10
            );
            return Err(refused(rusqlite::ffi::SQLITE_TOOBIG));
        }
        meta.set_title(&room.copy(titles.get(&id).map_or("", String::as_str))?);
        meta.set_caption(&room.copy(captions.get(&id).map_or("", String::as_str))?);
        // Taken, not copied: the settings are most of a catalog's bytes.
        let (develop_text, process, adjusted) = develop.remove(&id).unwrap_or_default();
        let held = shapes.get(&id);
        room.take(
            held.and_then(|s| s.orientation.as_ref())
                .map_or(0, String::len),
        )?;
        room.take(length(r, 3)?)?;
        let shape = Shape {
            // The focal length a tilt goes by, none with no packet.
            focal35: focals.get(&id).and_then(|&(raw, picture)| {
                if greycard_core::picture::is_picture_path(Path::new(&**name)) {
                    picture
                } else {
                    raw
                }
            }),
            ..held.cloned().unwrap_or_default()
        };
        let edited = match adjusted {
            Some(flag) => flag > 0.0,
            // Lightroom's own mark missing: a step past the one the
            // image arrived with.
            None => steps.get(&id).copied().unwrap_or(0) > 1,
        };
        images.push(Image {
            id,
            file,
            root,
            folder: folder.clone(),
            name: name.clone(),
            master: r.get(2)?,
            copy_name: r.get::<_, Option<String>>(3).ok().flatten(),
            said: meta,
            keywords: words,
            rated,
            odd_label,
            develop: develop_text,
            process,
            edited,
            shape,
            size: sizes.get(&file).copied(),
            captured: captured.get(&id).map(|t| room.copy(t)).transpose()?,
        });
        Ok(())
    })?;
    images.sort_by_key(|i| i.id);

    // Each collection's images, by their places in it.
    let mut placed: HashMap<i64, Vec<(Place, i64, i64)>> = HashMap::new();
    let columns = "collection, positionInCollection, id_local, image";
    room.each(&db, "AgLibraryCollectionImage", columns, |r| {
        let member = (Place::of(r, 1, &room)?, r.get(2)?, r.get(3)?);
        placed.entry(r.get(0)?).or_default().push(member);
        Ok(())
    })?;
    let mut members: HashMap<i64, Vec<i64>> = HashMap::new();
    for (collection, mut images) in placed {
        images.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        members.insert(collection, images.into_iter().map(|(.., i)| i).collect());
    }
    let mut rules: HashMap<i64, String> = HashMap::new();
    let columns = "collection, content, owningModule";
    room.each(&db, "AgLibraryCollectionContent", columns, |r| {
        let smart = rusqlite::types::ValueRef::Text(b"ag.library.smart_collection");
        if r.get_ref(2)? == smart {
            rules.insert(r.get(0)?, room.text(r, 1)?);
        }
        Ok(())
    })?;
    let mut nodes: Vec<Node> = Vec::new();
    let columns = "id_local, creationId, name, parent, systemOnly";
    let mut rows: Vec<_> = room.all(&db, "AgLibraryCollection", columns, |r| {
        Ok((
            r.get::<_, i64>(0)?,
            room.text(r, 1)?,
            room.text(r, 2)?,
            r.get::<_, Option<i64>>(3)?,
            r.get::<_, Option<f64>>(4).ok().flatten().unwrap_or(0.0) > 0.0,
        ))
    })?;
    rows.sort_by_key(|r| r.0);
    for (id, creation, name, parent, system) in rows {
        let kind = match creation.as_str() {
            "com.adobe.ag.library.collection" => Kind::Plain,
            "com.adobe.ag.library.group" => Kind::Set,
            "com.adobe.ag.library.smart_collection" => {
                Kind::Smart(room.copy(rules.get(&id).map_or("", String::as_str))?)
            }
            other => Kind::Creation(other.rsplit('.').next().unwrap_or(other).to_string()),
        };
        nodes.push(Node {
            id,
            name,
            parent,
            kind,
            system,
            members: members.remove(&id).unwrap_or_default(),
        });
    }
    // The path each is named by below, taken before any is built to keep.
    let by_id = nodes_by_id(&nodes);
    for node in &nodes {
        room.take(set_of(&by_id, node, "", &mut 0).len())?;
    }
    // The stacks, their images in their order, the top first. A
    // catalog's stack whose images will not read (a table missing from
    // one we have not seen) is counted and carries none.
    let mut ids: Vec<i64> = room.all(&db, "AgLibraryFolderStack", "id_local", |r| {
        r.get::<_, i64>(0)
    })?;
    ids.sort_unstable();
    let mut stacks: Vec<CatalogStack> = ids
        .iter()
        .map(|_| CatalogStack {
            images: Vec::new(),
            collapsed: false,
        })
        .collect();
    let collapsed: HashMap<i64, bool> =
        optional(
            room.all(&db, "AgLibraryFolderStack", "id_local, collapsed", |r| {
                let on = r.get::<_, Option<f64>>(1).ok().flatten();
                Ok((r.get(0)?, on.unwrap_or(0.0) > 0.0))
            }),
        )?;
    let mut members: Vec<(usize, Option<f64>, i64, i64)> = Vec::new();
    let columns = "stack, position, id_local, image";
    optional(room.each(&db, "AgLibraryFolderStackImage", columns, |r| {
        // One of a stack the catalog does not hold is in none.
        let stack = id_named(r, 0)?.filter(|id| collapsed.contains_key(id));
        if let Some(Ok(at)) = stack.map(|id| ids.binary_search(&id)) {
            members.push((at, real(r, 1)?, r.get(2)?, r.get(3)?));
        }
        Ok(())
    }))?;
    members.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    for (at, _, _, image) in members {
        stacks[at].images.push(image);
        stacks[at].collapsed = collapsed[&ids[at]];
    }
    // The camera and the lens each image names, as Lightroom spells
    // them.
    let named = |table: &str| -> rusqlite::Result<HashMap<i64, Arc<str>>> {
        let mut names = HashMap::new();
        room.each(&db, table, "id_local, value", |r| {
            let name = room.text(r, 1)?;
            if !name.trim().is_empty() {
                names.insert(r.get(0)?, room.share(name.trim()));
            }
            Ok(())
        })?;
        Ok(names)
    };
    let exif = || {
        let cameras = named("AgInternedExifCameraModel")?;
        let lenses = named("AgInternedExifLens")?;
        let columns = "image, cameraModelRef, lensRef";
        room.all(&db, "AgHarvestedExifMetadata", columns, |r| {
            let one = |names: &HashMap<i64, Arc<str>>, i| {
                let name = id_named(r, i)?.and_then(|id| names.get(&id).cloned());
                room.take(name.as_ref().map_or(0, |n| n.len()))?;
                Ok::<_, rusqlite::Error>(name)
            };
            Ok(ExifNames {
                image: r.get(0)?,
                camera: one(&cameras, 1)?,
                lens: one(&lenses, 2)?,
            })
        })
    };
    let mut exif: Vec<ExifNames> = optional(exif())?;
    exif.sort_by_key(|e| e.image);
    let distinct = |of: &dyn Fn(&ExifNames) -> Option<&Arc<str>>| {
        let set: std::collections::BTreeSet<&str> =
            exif.iter().filter_map(|e| of(e).map(|n| &**n)).collect();
        set.into_iter().map(str::to_string).collect::<Vec<String>>()
    };
    let cameras = distinct(&|e| e.camera.as_ref());
    let lenses = distinct(&|e| e.lens.as_ref());
    Ok(Catalog {
        schema,
        written_by,
        roots,
        images,
        nodes,
        stacks,
        wal,
        cameras,
        lenses,
        exif,
    })
}

/// A file's camera and lens as the filter's chips name them: read as an index
/// pass reads it, through the decoder for a raw: from its ends, never
/// mapped.
fn named_as_indexed(path: &Path) -> Option<(String, Option<String>)> {
    let probe = if greycard_core::picture::is_picture_path(path) {
        greycard_core::picture::probe_path(path).ok()?
    } else {
        greycard_core::decode::probe_ends_path(path).ok()?
    };
    let exif = crate::Exif::from_probe(&probe);
    Some((
        greycard_core::names::camera(&exif.camera),
        exif.lens.as_deref().map(greycard_core::names::lens),
    ))
}

/// `m` places spread evenly through `n`, all of them when `m` is as
/// many.
fn evenly(n: usize, m: usize) -> Vec<usize> {
    if m >= n {
        return (0..n).collect();
    }
    (0..m).map(|k| (2 * k + 1) * n / (2 * m)).collect()
}

/// A read of tables or columns a catalog may not have: none of them
/// when the table or the column is not there, any other error as it is.
fn optional<T: Default>(read: rusqlite::Result<T>) -> Result<T, ImportError> {
    match read {
        Ok(v) => Ok(v),
        Err(e) if e.to_string().contains("no such") => Ok(T::default()),
        Err(e) => Err(e.into()),
    }
}

/// Whether the database at `path` is in write-ahead mode: its header's
/// read and write versions, bytes 18 and 19, are 2.
fn write_ahead(path: &Path) -> bool {
    let mut head = [0u8; 20];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok_and(|()| head[18] == 2 && head[19] == 2)
}

/// The catalog as an SQLite URI opened immutable: read as it stands,
/// with no lock taken and no file made beside it. A slashed absolute
/// path as `file://...?immutable=1`: `file:///C:/...` on Windows,
/// `file:///home/...` elsewhere, `file:////server/share/...` for a UNC
/// path (the bundled SQLite is built without `SQLITE_ALLOW_URI_AUTHORITY`,
/// so the empty authority is the only one it takes), and a verbatim
/// `//?/...` name passed straight through, which SQLite reads as the
/// verbatim path it is.
fn immutable_uri(path: &Path) -> String {
    let full = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let text = full.to_string_lossy().replace('\\', "/");
    // `file:///C:/...` on Windows, `file:///home/...` elsewhere.
    let mut uri = String::from(if text.starts_with('/') {
        "file://"
    } else {
        "file:///"
    });
    for c in text.chars() {
        match c {
            '%' => uri.push_str("%25"),
            '?' => uri.push_str("%3f"),
            '#' => uri.push_str("%23"),
            c => uri.push(c),
        }
    }
    uri.push_str("?immutable=1");
    uri
}

/// A column as text, whatever SQLite kept it as; none is empty.
fn text(r: &rusqlite::Row, i: usize) -> rusqlite::Result<String> {
    Ok(match r.get_ref(i)? {
        rusqlite::types::ValueRef::Text(t) | rusqlite::types::ValueRef::Blob(t) => {
            String::from_utf8_lossy(t).into_owned()
        }
        rusqlite::types::ValueRef::Integer(n) => n.to_string(),
        rusqlite::types::ValueRef::Real(f) => f.to_string(),
        rusqlite::types::ValueRef::Null => String::new(),
    })
}

/// Each keyword's path from the top of the tree, slashed, by its id.
/// The tree's own root has no name and is no keyword.
fn keyword_paths(db: &Connection, room: &Room) -> rusqlite::Result<HashMap<i64, String>> {
    let rows: HashMap<i64, (Option<String>, Option<i64>)> =
        room.all(db, "AgLibraryKeyword", "id_local, name, parent", |r| {
            Ok((r.get(0)?, (room.text_or_none(r, 1)?, r.get(2)?)))
        })?;
    let mut out = HashMap::new();
    // A keyword's own name and its parent; none for the root's.
    let named = |id: i64| {
        let (name, parent) = rows.get(&id)?;
        let name = name.as_deref()?.trim();
        (!name.is_empty()).then_some((name, *parent))
    };
    let mut cut = 0;
    for &id in rows.keys() {
        let Some((name, parent)) = named(id) else {
            continue;
        };
        // The keyword itself is not looked for above it, or a loop
        // would name it twice.
        let mut chain = above(parent, |up| named(up).filter(|_| up != id), &mut cut);
        chain.push(name);
        // A slash in one of the catalog's names is a slash within it,
        // kept escaped as the meta keeps one.
        let path = greycard_edit::meta::join_parts(chain);
        room.take(path.len())?;
        out.insert(id, path);
    }
    say_cut("keywords", cut);
    Ok(out)
}

/// A label as the catalog spells it: one of the five colors by name,
/// or none and the text it had when it is no color.
fn label_of(text: &str) -> (Label, Option<String>) {
    let text = text.trim();
    let label = Label::ALL
        .into_iter()
        .find(|l| *l != Label::None && l.name().eq_ignore_ascii_case(text));
    match label {
        Some(l) => (l, None),
        None if text.is_empty() => (Label::None, None),
        None => (Label::None, Some(text.to_string())),
    }
}

/// The XMP of the image `image` as the catalog keeps it, four bytes of
/// length and the packet deflated, or the packet as text; and the bytes
/// it was inflated to.
fn xmp_packet(blob: &[u8], image: i64) -> (Option<String>, u64) {
    if blob.first() == Some(&b'<') {
        (Some(String::from_utf8_lossy(blob).into_owned()), 0)
    } else {
        let lost = "its title and its tilt's focal length";
        inflated_counted(blob, image, lost)
    }
}

/// The title a packet gives, none when it gives none. The parser's
/// lookups in it are work, a quarter of a byte each, spent before it is
/// parsed.
fn packet_title(room: &Room, packet: &str) -> rusqlite::Result<Option<String>> {
    let Ok(counted) = greycard_core::xml::counted(packet) else {
        return Ok(None);
    };
    room.unpack(counted.lookups / 4)?;
    let Ok(doc) = counted.parse() else {
        return Ok(None);
    };
    room.going()?;
    let title = greycard_edit_io::xmp::title_of(&doc);
    Ok((!title.is_empty()).then_some(title))
}

/// Text the catalog keeps deflated: four bytes of its length, then the
/// text through zlib. The XMP packets and the history steps' settings.
/// None for one past [`MOST_INFLATED`], inflated no further than that,
/// and the log says which `image` it was and what is `lost` with it.
pub(crate) fn inflated(blob: &[u8], image: i64, lost: &str) -> Option<String> {
    inflated_counted(blob, image, lost).0
}

/// [`inflated`], and the bytes it came to, whether or not they are a
/// text.
fn inflated_counted(blob: &[u8], image: i64, lost: &str) -> (Option<String>, u64) {
    let mut out = Vec::new();
    let read = flate2::read::ZlibDecoder::new(blob.get(4..).unwrap_or(&[]))
        .take(MOST_INFLATED + 1)
        .read_to_end(&mut out);
    let bytes = out.len() as u64;
    (
        read.ok().and_then(|_| inflated_text(out, image, lost)),
        bytes,
    )
}

/// The text `out` is, none for one past [`MOST_INFLATED`].
fn inflated_text(out: Vec<u8>, image: i64, lost: &str) -> Option<String> {
    // Before it is read as text: the stop may fall within a character.
    if out.len() as u64 > MOST_INFLATED {
        log::warn!(
            "the catalog's image {image}: a text of over {} MB, passed over, \
             and with it {lost}",
            MOST_INFLATED >> 20
        );
        return None;
    }
    String::from_utf8(out).ok()
}

/// The most one of the catalog's deflated texts may inflate to. A real
/// packet or step runs to some KB, and one with many painted masks to a
/// few MB; zlib makes a thousand bytes of one, so a small catalog could
/// otherwise ask for all the memory there is.
const MOST_INFLATED: u64 = 32 << 20;

/// Lightroom's six smart collections as every new catalog has them: the
/// name, and the one rule's criteria, operation, value and units.
const STOCK: [(&str, &str, &str, &str, Option<&str>); 6] = [
    ("Colored Red", "labelColor", "==", "1", None),
    ("Five Stars", "rating", ">=", "5", None),
    ("Past Month", "captureTime", "inLast", "1", Some("months")),
    (
        "Recently Modified",
        "touchTime",
        "inLast",
        "2",
        Some("days"),
    ),
    ("Video Files", "fileFormat", "==", "VIDEO", None),
    ("Without Keywords", "keywords", "empty", "", None),
];

/// Whether a smart collection is one of Lightroom's six, untouched: its
/// name and its one rule as the catalog was made with them. Every
/// catalog has them, so they are left out rather than brought into each
/// catalog's set.
fn is_stock(name: &str, rules: &str) -> bool {
    let Some(&(_, criteria, op, value, units)) = STOCK.iter().find(|s| s.0 == name) else {
        return false;
    };
    let Ok(entries) = lightroom::parse_table(rules) else {
        return false;
    };
    let mut list = Vec::new();
    let mut combine = None;
    for (key, v) in entries {
        match (key.as_deref(), v) {
            (Some("combine"), Value::Word(w)) => combine = Some(w),
            (None, Value::Table(fields)) => list.push(fields),
            _ => return false,
        }
    }
    let [rule] = list.as_slice() else {
        return false;
    };
    if combine.as_deref() != Some("intersect") {
        return false;
    }
    let fields: HashMap<&str, &str> = rule
        .iter()
        .filter_map(|(k, v)| match (k, v) {
            (Some(k), Value::Word(w)) => Some((k.as_str(), w.as_str())),
            _ => None,
        })
        .collect();
    let wanted = 2 + usize::from(!value.is_empty()) + usize::from(units.is_some());
    fields.len() == rule.len()
        && fields.len() == wanted
        && fields.get("criteria") == Some(&criteria)
        && fields.get("operation") == Some(&op)
        && fields.get("value").copied().unwrap_or("") == value
        && fields.get("value_units").copied() == units
}

/// A smart collection's rules in the filter language, or why they have
/// no counterpart there. Every rule must have a term, and the rules
/// must all be asked together, since a filter's terms are. A rule on
/// the camera or the lens is asked of the cameras and lenses `known`.
fn translate(rules: &str, known: &Known) -> Result<String, String> {
    let entries =
        lightroom::parse_table(rules).map_err(|e| format!("its rules will not read: {e}"))?;
    let mut combine = "intersect".to_string();
    let mut list: Vec<HashMap<String, Value>> = Vec::new();
    for (key, value) in entries {
        match (key.as_deref(), value) {
            (Some("combine"), Value::Word(w)) => combine = w,
            (None, Value::Table(fields)) => list.push(
                fields
                    .into_iter()
                    .filter_map(|(k, v)| Some((k?, v)))
                    .collect(),
            ),
            _ => {}
        }
    }
    if list.is_empty() {
        return Err("it has no rules".into());
    }
    match combine.as_str() {
        "intersect" => {}
        "union" if list.len() == 1 => {}
        "union" => return Err("it matches any of its rules, and a filter asks all".into()),
        "exclude" => return Err("it matches none of its rules".into()),
        other => return Err(format!("it combines its rules by {other}")),
    }
    let mut terms: Vec<String> = Vec::new();
    for rule in &list {
        let word = |k: &str| match rule.get(k) {
            Some(Value::Word(w)) => Some(w.as_str()),
            _ => None,
        };
        let criteria = word("criteria").unwrap_or("");
        let op = word("operation").unwrap_or("");
        let value = word("value").unwrap_or("");
        terms.extend(match criteria {
            "camera" => exif_terms(criteria, op, value, &known.cameras)?,
            "lens" => exif_terms(criteria, op, value, &known.lenses)?,
            _ => term(criteria, op, value, word("value2"))?,
        });
    }
    let text = terms.join(" ");
    Filter::parse(&text).map_err(|e| format!("its filter would not read: {e}"))?;
    Ok(text)
}

/// A rule's number, finite: `NaN` parses as one and casts to zero, and
/// `inf` casts to the end of the integers.
fn finite(value: &str) -> Option<f64> {
    value.trim().parse::<f64>().ok().filter(|n| n.is_finite())
}

/// One rule's terms.
fn term(
    criteria: &str,
    op: &str,
    value: &str,
    value2: Option<&str>,
) -> Result<Vec<String>, String> {
    let none = || Err(format!("{criteria} {op} has no counterpart in the filter"));
    let cmp = |op: &str| -> Option<&'static str> {
        Some(match op {
            "==" => "=",
            "!=" => "!=",
            "<" => "<",
            "<=" => "<=",
            ">" => ">",
            ">=" => ">=",
            _ => return None,
        })
    };
    let quoted = |v: &str| -> Result<String, String> {
        if v.contains('"') {
            return Err(format!("{criteria} names {v}, with a quote in it"));
        }
        Ok(if v.contains(char::is_whitespace) {
            format!("\"{v}\"")
        } else {
            v.to_string()
        })
    };
    match criteria {
        "rating" => {
            let Some(c) = cmp(op) else { return none() };
            let n = finite(value).ok_or_else(|| format!("a rating of {value}"))?;
            Ok(vec![format!("rating{c}{}", n.round() as i64)])
        }
        "pick" => {
            let is = match op {
                "==" => ":",
                "!=" => "!=",
                _ => return none(),
            };
            let n = finite(value).ok_or_else(|| format!("a flag of {value}"))?;
            let flag = if n > 0.0 {
                "pick"
            } else if n < 0.0 {
                "reject"
            } else {
                "none"
            };
            Ok(vec![format!("flag{is}{flag}")])
        }
        "labelColor" => {
            let is = match op {
                "==" => ":",
                "!=" => "!=",
                _ => return none(),
            };
            let color = match finite(value).map(|n| n as i64) {
                Some(0) => "none",
                Some(1) => "red",
                Some(2) => "yellow",
                Some(3) => "green",
                Some(4) => "blue",
                Some(5) => "purple",
                _ => return Err(format!("a label of {value}")),
            };
            Ok(vec![format!("label{is}{color}")])
        }
        "keywords" => {
            let words: Vec<&str> = value.split_whitespace().collect();
            match op {
                "all" | "words" if !words.is_empty() => words
                    .iter()
                    .map(|w| Ok(format!("keyword:{}", quoted(w)?)))
                    .collect(),
                "any" if words.len() == 1 => Ok(vec![format!("keyword:{}", quoted(words[0])?)]),
                "any" => {
                    Err("keywords any of several words has no counterpart in the filter".into())
                }
                _ => none(),
            }
        }
        "captureTime" => {
            let day = |v: &str| v.get(..10).unwrap_or(v).to_string();
            match (op, value2) {
                ("in", Some(to)) => Ok(vec![
                    format!("date>={}", day(value)),
                    format!("date<={}", day(to)),
                ]),
                (op, _) if cmp(op).is_some() => Ok(vec![format!(
                    "date{}{}",
                    cmp(op).unwrap_or("="),
                    day(value)
                )]),
                _ => Err(format!(
                    "captureTime {op} is a time counted from today, which the filter has not"
                )),
            }
        }
        _ => none(),
    }
}

/// A report's lines as the command prints them: a word in a column,
/// then what it says, a continuation with no word. The window's sheet
/// says the same in its own shape ([`Report::sheet`]).
#[derive(Debug, Default)]
struct Lines(Vec<(String, String)>);

impl Lines {
    fn line(&mut self, label: &str, text: &str) {
        self.0.push((label.to_string(), text.to_string()));
    }

    fn more(&mut self, text: &str) {
        self.0.push((String::new(), text.to_string()));
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (label, text) in self.lines() {
            writeln!(f, "{label:<13} {text}")?;
        }
        Ok(())
    }
}

/// Who a line speaks to where the two answer it differently: the
/// command line, whose user answers with its flags, or the window's
/// sheet, whose user answers with its buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Voice {
    Command,
    Sheet,
}

impl Report {
    /// What the report says as the command prints it, a line at a
    /// time: a word for the line, or none for one that goes on from the
    /// line before, and the text.
    pub fn lines(&self) -> Vec<(String, String)> {
        let mut out = Lines::default();
        let counted = |map: &BTreeMap<String, usize>| {
            let mut v: Vec<(&String, &usize)> = map.iter().collect();
            v.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
            v.iter()
                .map(|(k, n)| format!("{k} ×{n}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        out.line("catalog", &self.catalog.display().to_string());
        out.line(
            "written by",
            &format!("{} (schema {})", self.written_by, self.schema),
        );
        match self.wal {
            Wal::Whole => {}
            Wal::Read => out.line("log", "read with the -wal beside it"),
            Wal::Absent => {
                out.line(
                    "log",
                    "no -wal beside it: whole if Lightroom had quit before it was copied;",
                );
                out.more(
                    "otherwise copy the catalog with its -wal, or quit Lightroom first, \
                     or the newest changes are not in it",
                );
            }
            Wal::InPlace => {
                out.line(
                    "log",
                    "no -wal beside it, where Lightroom last had it: whole if Lightroom quit;",
                );
                out.more(
                    "if this file was copied or restored here while Lightroom ran, \
                     the newest changes are not in it",
                );
            }
        }
        for r in &self.roots {
            out.line("root", &format!("{} ({})", r.catalog, r.name));
            match &r.local {
                None if r.near_miss.is_some() => {
                    out.more("not here, and not mapped; nearest of its name:")
                }
                None => out.more(
                    "not here, and not mapped: say where with --root <catalog path>=<folder>",
                ),
                Some(local) => {
                    let how = match &r.how {
                        Found::Given => "as given".to_string(),
                        Found::BesideCatalog => "found beside the catalog".to_string(),
                        Found::UnderRoot(root) => {
                            format!("found under the library's root {}", root.display())
                        }
                        Found::AsCatalogSays | Found::Not => "where the catalog says".to_string(),
                    };
                    let took = if r.confirmed { "taken" } else { "not taken" };
                    out.more(&format!(
                        "-> {} {how}: {} of {} files looked for found, {took}",
                        local.display(),
                        r.checked_found,
                        r.checked
                    ));
                }
            }
            if let Some(m) = &r.near_miss {
                out.more(&m.said(Voice::Command));
            }
            out.more(&format!(
                "{} files: {} found, {} missing",
                r.files,
                r.found,
                r.files - r.found
            ));
        }
        out.line(
            "images",
            &format!(
                "{}: {} files and {} virtual copies",
                self.images, self.files, self.copies
            ),
        );
        out.line(
            "found",
            &format!("{} images, {} missing", self.found, self.missing),
        );
        // A dry run says what a write would do, of the files found.
        let would = if self.written.is_some() {
            "is"
        } else {
            "would be"
        };
        out.line(
            "with edits",
            &format!(
                "{}, {} of them found: each found {would} written as one named state, \
                 its settings mapped as an approximation",
                self.with_edits, self.with_edits_found
            ),
        );
        if self.crops > 0 {
            out.line(
                "crops",
                &format!(
                    "{}, {} of them found: each {would} carried with its angle where its file \
                     says its size",
                    self.crops, self.crops_found
                ),
            );
        }
        if self.transforms > 0 {
            out.line(
                "transforms",
                &format!(
                    "{}, {} of them found: each {would} carried as a turn, tilts, a stretch, \
                     and a shear where its file says its size, its crop placed through it",
                    self.transforms, self.transforms_found
                ),
            );
        }
        if self.oriented > 0 {
            let mut turns = format!(
                "each frame {would} stood as Lightroom shows it, a turn there taken as the \
                 edit's quarter turns where its file's tag says otherwise"
            );
            if self.flipped > 0 {
                turns.push_str(&format!(
                    "; {} flipped there ({} found), the mirror and any crop not carried",
                    self.flipped, self.flipped_found
                ));
            }
            if !self.orientations_unread.is_empty() {
                turns.push_str(&format!(
                    "; orientation not read: {}",
                    counted(&self.orientations_unread)
                ));
            }
            out.line("turns", &turns);
        }
        if !self.not_carried.is_empty() {
            out.line("not carried", &counted(&self.not_carried));
        }
        if self.unreadable_develop > 0 {
            out.line(
                "unreadable",
                &format!(
                    "{} images' develop settings will not read",
                    self.unreadable_develop
                ),
            );
        }
        if self.old_process > 0 {
            out.line(
                "old process",
                &format!(
                    "{} edits on the 2003 or 2010 process, further off still",
                    self.old_process
                ),
            );
        }
        out.line(
            "meta",
            &format!(
                "{} files with a rating, flag, label, keyword, title or caption, {} of them found",
                self.with_meta, self.with_meta_found
            ),
        );
        if !self.odd_labels.is_empty() {
            out.line(
                "labels",
                &format!("no color for {}: left unlabeled", counted(&self.odd_labels)),
            );
        }
        out.line(
            "keywords",
            &format!("{} keywords on {} files", self.keywords, self.keyworded),
        );
        let apart = if self.copies_apart > 0 {
            format!(
                "; {} whose rating, flag, label, keywords, title or caption differs from \
                 its file's, which keeps its own",
                self.copies_apart
            )
        } else {
            String::new()
        };
        out.line(
            "copies",
            &format!(
                "{} virtual {}, {} of them found, each a version named for it{apart}",
                self.copies,
                if self.copies == 1 { "copy" } else { "copies" },
                self.copies_found
            ),
        );
        out.line(
            "stacks",
            &format!(
                "{}, {} with two frames or more found: each {would} a stack, open or closed \
                 as Lightroom had it",
                self.stacks, self.stacks_found
            ),
        );
        out.line(
            "collections",
            &format!(
                "{} and {} {}",
                self.collections.len(),
                self.sets,
                if self.sets == 1 { "set" } else { "sets" }
            ),
        );
        for c in &self.collections {
            let creation = c
                .creation
                .as_deref()
                .map(|k| format!(" (a {k}: its frames, not its layout)"))
                .unwrap_or_default();
            out.more(&format!(
                "{}{creation}: {} frames, {} found",
                c.name, c.frames, c.found
            ));
        }
        if !self.creations_left.is_empty() {
            out.more(&format!(
                "left out: {} (books, prints, slideshows and web pages, as asked)",
                self.creations_left.join(", ")
            ));
        }
        out.line(
            "smart",
            &format!(
                "{} translated, {} skipped, {} of Lightroom's own six left out",
                self.smart.len(),
                self.smart_skipped.len(),
                self.smart_stock
            ),
        );
        if self.exif_rules + self.exif_rules_skipped > 0 {
            out.more(&format!(
                "on a camera or a lens: {} translated, {} skipped",
                self.exif_rules, self.exif_rules_skipped
            ));
        }
        for (name, text) in &self.smart {
            out.more(&format!("{name}: {text}"));
        }
        for (name, why) in &self.smart_skipped {
            out.more(&format!("{name}: skipped, {why}"));
        }
        out.line(
            "sidecars",
            if self.sidecars_in_folder {
                "a new one under its folder's .greycard/, as the editor's setting says"
            } else {
                "a new one beside its file, or under the folder's .greycard/ where it has one"
            },
        );
        if self.already > 0 {
            out.line(
                "",
                &format!(
                    "{} {} history, versions or meta already: left alone {}",
                    self.already,
                    if self.already == 1 {
                        "file has"
                    } else {
                        "files have"
                    },
                    "without --force"
                ),
            );
        }
        for (path, why) in &self.unreadable_sidecars {
            out.line(
                "unreadable",
                &format!("{}: {why}; left alone", path.display()),
            );
        }
        match &self.written {
            None => out.line("dry run", "nothing written; --write to import"),
            Some(w) => {
                out.line(
                    "written",
                    &format!(
                        "{} sidecars ({} under .greycard/), {} left alone",
                        w.sidecars, w.in_folder, w.left_alone
                    ),
                );
                for (path, why) in &w.failed {
                    out.line("not written", &format!("{}: {why}", path.display()));
                }
                out.line(
                    "collections",
                    &format!(
                        "{} written, {} joined to one of the same name, {} there already \
                         with every frame; {} smart written, {} there already",
                        w.collections, w.joined, w.collections_there, w.smart, w.smart_there
                    ),
                );
                let mut crops = Vec::new();
                if w.crops + w.crops_not_carried.values().sum::<usize>() > 0 {
                    let mut carried = format!("{} carried", w.crops);
                    if w.crops_drawn_in > 0 {
                        carried.push_str(&format!(
                            ", {} of them drawn in to stay on the turned picture",
                            w.crops_drawn_in
                        ));
                    }
                    crops.push(carried);
                }
                // A crop past the edge exports black where the picture
                // does not cover it: said, so that is no surprise.
                if w.crops_past_edge > 0 {
                    crops.push(past_edge_line(
                        w.crops_past_edge,
                        &w.crops_past_edge.to_string(),
                    ));
                }
                if !w.crops_not_carried.is_empty() {
                    crops.push(format!("not: {}", counted(&w.crops_not_carried)));
                }
                if !crops.is_empty() {
                    out.line("crops", &crops.join("; "));
                }
                let mut transforms = format!(
                    "{} carried as a turn, tilts, a stretch, and a shear",
                    w.transforms
                );
                if !w.transforms_not_carried.is_empty() {
                    transforms.push_str(&format!("; not: {}", counted(&w.transforms_not_carried)));
                }
                if w.transforms + w.transforms_not_carried.values().sum::<usize>() > 0 {
                    out.line("transforms", &transforms);
                }
                let unread: usize = w.orientations_unread.values().sum();
                if w.turned + w.flips + unread > 0 {
                    let mut turns = format!("{} turned in Lightroom, the turn carried", w.turned);
                    if w.flips > 0 {
                        turns.push_str(&format!(
                            "; {} flipped there, the mirror not carried",
                            w.flips
                        ));
                    }
                    if unread > 0 {
                        turns.push_str(&format!(
                            "; orientation not read: {}",
                            counted(&w.orientations_unread)
                        ));
                    }
                    out.line("turns", &turns);
                }
                if w.time_shifted + w.time_unread > 0 {
                    let mut times = format!(
                        "{} frames keep the capture time corrected in Lightroom",
                        w.time_shifted
                    );
                    if w.time_unread > 0 {
                        times.push_str(&format!(
                            "; {} could not be compared, the file's own time not read",
                            w.time_unread
                        ));
                    }
                    out.line("capture times", &times);
                }
                let mut stacks = format!("{} written, {} there already", w.stacks, w.stacks_there);
                if !w.stacks_not_written.is_empty() {
                    stacks.push_str(&format!("; not: {}", counted(&w.stacks_not_written)));
                }
                if self.stacks > 0 {
                    out.line("stacks", &stacks);
                }
                if w.copies_as_own > 0 {
                    out.more(&format!(
                        "{} virtual copies in them as their file's own frame: their \
                             sidecar was left alone",
                        w.copies_as_own
                    ));
                }
                for (dir, said) in &w.roots {
                    out.line(
                        "root",
                        &format!(
                            "{}: {}",
                            dir.display(),
                            said.said(&|p| p.display().to_string())
                        ),
                    );
                }
            }
        }
        out.0
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::index::tests::scratch;
    use rusqlite::ErrorCode;
    use std::io::Write;

    /// The frames found inside another program's package below their
    /// root are counted, whether the package is below the catalog root's
    /// folder or holds that folder below a library root.
    #[test]
    fn frames_in_packages_are_counted() {
        let (lib_root, local, inner) = (
            PathBuf::from("/nas/archive"),
            PathBuf::from("/nas/archive/2020"),
            PathBuf::from("/nas/archive/Old.photoslibrary/Masters"),
        );
        let at: HashMap<i64, PathBuf> = [
            (1, local.join("day/a.cr3")),
            (2, local.join("Previews.lrdata/b.dng")),
            (3, inner.join("c.cr3")),
        ]
        .into();
        let local_roots: HashMap<i64, PathBuf> = [(10, local.clone()), (11, inner.clone())].into();
        let rooted = vec![
            (local.clone(), Rooted::Under(lib_root.clone())),
            (inner.clone(), Rooted::Under(lib_root.clone())),
        ];
        let images = [(1, 10), (2, 10), (3, 11), (4, 10)];
        assert_eq!(
            in_packages(images.into_iter(), &at, &local_roots, &rooted),
            2
        );
    }

    /// A catalog's develop table as Lightroom writes one, cut down.
    const DEVELOP: &str = "s = { AutoLateralCA = 1,\n\
        CameraProfile = \"Adobe Standard\",\n\
        Exposure2012 = 1.5,\n\
        Contrast2012 = -20,\n\
        CropLeft = 0.1,\n\
        MaskGroupBasedCorrections = { { CorrectionActive = true,\n\
        CorrectionName = \"Sky\",\n\
        What = \"Correction\" } },\n\
        ProcessVersion = \"15.4\",\n\
        ToneCurvePV2012 = { 0,\n0,\n128,\n140,\n255,\n255 },\n\
        Version = \"18.3\",\n\
        WhiteBalance = \"As Shot\" }\n";

    /// A copy's: the same with its own exposure.
    fn develop_at(exposure: f32) -> String {
        DEVELOP.replace("Exposure2012 = 1.5", &format!("Exposure2012 = {exposure}"))
    }

    /// An image's XMP as the catalog keeps it: four bytes of length
    /// and the packet deflated.
    fn xmp_blob(title: &str) -> Vec<u8> {
        let packet = format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
            <rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="0">
            <dc:title><rdf:Alt><rdf:li xml:lang="x-default">{title}</rdf:li></rdf:Alt></dc:title>
            </rdf:Description></rdf:RDF></x:xmpmeta>"#
        );
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(packet.as_bytes()).unwrap();
        let body = z.finish().unwrap();
        let mut out = (packet.len() as u32).to_be_bytes().to_vec();
        out.extend(body);
        out
    }

    /// A catalog being written, in one transaction, committed when this
    /// is dropped: a statement outside one is a commit of its own, each
    /// a wait on the disk. Drop it before the catalog is read by path.
    pub(crate) struct Building(Connection);

    impl std::ops::Deref for Building {
        type Target = Connection;

        fn deref(&self) -> &Connection {
            &self.0
        }
    }

    impl Drop for Building {
        fn drop(&mut self) {
            let committed = self.0.execute_batch("COMMIT;");
            // A second panic would hide the test's own.
            if !std::thread::panicking() {
                committed.expect("the test's catalog committed");
            }
        }
    }

    /// A catalog of the tables the import reads, in their columns, at
    /// `schema`, empty, and open to be written.
    pub(crate) fn empty_catalog(path: &Path, schema: &str) -> Building {
        let db = Building(Connection::open(path).unwrap());
        db.execute_batch(
            "BEGIN;
             CREATE TABLE Adobe_variablesTable (id_local INTEGER PRIMARY KEY, name, value);
             CREATE TABLE AgLibraryRootFolder (id_local INTEGER PRIMARY KEY, id_global,
                 absolutePath, name, relativePathFromCatalog);
             CREATE TABLE AgLibraryFolder (id_local INTEGER PRIMARY KEY, id_global, parentId,
                 pathFromRoot, rootFolder);
             CREATE TABLE AgLibraryFile (id_local INTEGER PRIMARY KEY, id_global, baseName,
                 extension, folder);
             CREATE TABLE Adobe_images (id_local INTEGER PRIMARY KEY, id_global, rootFile,
                 masterImage, copyName, rating, pick, colorLabels NOT NULL DEFAULT '');
             CREATE TABLE AgLibraryKeyword (id_local INTEGER PRIMARY KEY, id_global, name,
                 parent);
             CREATE TABLE AgLibraryKeywordImage (id_local INTEGER PRIMARY KEY, image, tag);
             CREATE TABLE AgLibraryIPTC (id_local INTEGER PRIMARY KEY, image, caption);
             CREATE TABLE Adobe_AdditionalMetadata (id_local INTEGER PRIMARY KEY, image, xmp);
             CREATE TABLE Adobe_libraryImageDevelopHistoryStep (id_local INTEGER PRIMARY KEY,
                 image, name);
             CREATE TABLE Adobe_imageDevelopSettings (id_local INTEGER PRIMARY KEY, image, text,
                 processVersion, hasDevelopAdjustmentsEx);
             CREATE TABLE AgLibraryCollection (id_local INTEGER PRIMARY KEY, creationId, name,
                 parent, systemOnly);
             CREATE TABLE AgLibraryCollectionImage (id_local INTEGER PRIMARY KEY, collection,
                 image, positionInCollection);
             CREATE TABLE AgLibraryCollectionContent (id_local INTEGER PRIMARY KEY, collection,
                 content, owningModule);
             CREATE TABLE AgLibraryFolderStack (id_local INTEGER PRIMARY KEY, id_global);",
        )
        .unwrap();
        db.execute(
            "INSERT INTO Adobe_variablesTable (name, value) VALUES ('Adobe_DBVersion', ?1)",
            [schema],
        )
        .unwrap();
        db
    }

    /// A shoot and its catalog, the catalog's root at `catalog_root` on
    /// the machine it came from and the files under `here`:
    ///
    /// - `2026/harbor/IMG_0001.CR3`: four stars, a pick, red, two
    ///   keywords (one under two others), a title and a caption,
    ///   developed; and a virtual copy of it, "Warm", two stars and
    ///   developed apart.
    /// - `2026/harbor/IMG_0002.CR3`: a reject, a label of a renamed
    ///   label set, never developed.
    /// - `2026/harbor/IMG_0003.CR3`: in the catalog, not on the disk.
    ///
    /// A set "Clients" holding the collection "Cover" (the copy, the
    /// first frame, the missing one, in that order) and a smart
    /// collection that translates; a book; the quick collection empty;
    /// a smart collection relative to today and one of any of two
    /// rules. One stack.
    fn shoot(catalog: &Path, catalog_root: &str, here: &Path) {
        let db = empty_catalog(catalog, "1504001");
        let dir = here.join("2026").join("harbor");
        std::fs::create_dir_all(&dir).unwrap();
        for n in ["IMG_0001.CR3", "IMG_0002.CR3"] {
            // Not a raw: the probe fails and the frame takes the
            // default blend, which is all a test needs.
            std::fs::write(dir.join(n), format!("not a raw, {n}")).unwrap();
        }
        db.execute_batch(&format!(
            "INSERT INTO AgLibraryRootFolder VALUES (1, 'r', '{catalog_root}', 'Shoots', NULL);
             INSERT INTO AgLibraryFolder VALUES (2, 'f', NULL, '2026/harbor/', 1);
             INSERT INTO AgLibraryFile VALUES (10, 'a', 'IMG_0001', 'CR3', 2);
             INSERT INTO AgLibraryFile VALUES (11, 'b', 'IMG_0002', 'CR3', 2);
             INSERT INTO AgLibraryFile VALUES (12, 'c', 'IMG_0003', 'CR3', 2);
             INSERT INTO Adobe_images VALUES (100, 'i', 10, NULL, NULL, 4.0, 1.0, 'Red');
             INSERT INTO Adobe_images VALUES (101, 'j', 11, NULL, NULL, 0.0, -1.0, 'To Print');
             INSERT INTO Adobe_images VALUES (102, 'k', 12, NULL, NULL, 3.0, 0.0, '');
             INSERT INTO Adobe_images VALUES (103, 'l', 10, 100, 'Warm', 2.0, 0.0, 'Red');
             INSERT INTO AgLibraryKeyword VALUES (1, 'root', NULL, NULL);
             INSERT INTO AgLibraryKeyword VALUES (2, 'p', 'Places', 1);
             INSERT INTO AgLibraryKeyword VALUES (3, 's', 'Scotland', 2);
             INSERT INTO AgLibraryKeyword VALUES (4, 'k', 'Skye', 3);
             INSERT INTO AgLibraryKeyword VALUES (5, 'h', 'Harbor', 1);
             INSERT INTO AgLibraryKeywordImage VALUES (1, 100, 4);
             INSERT INTO AgLibraryKeywordImage VALUES (2, 100, 5);
             INSERT INTO AgLibraryIPTC VALUES (1, 100, 'Boats at low tide');
             INSERT INTO Adobe_libraryImageDevelopHistoryStep VALUES (1, 100, 'Import');
             INSERT INTO Adobe_libraryImageDevelopHistoryStep VALUES (2, 100, 'Exposure');
             INSERT INTO Adobe_libraryImageDevelopHistoryStep VALUES (3, 101, 'Import');
             INSERT INTO AgLibraryCollection VALUES (1, 'com.adobe.ag.library.group',
                 'Clients', NULL, 0.0);
             INSERT INTO AgLibraryCollection VALUES (2, 'com.adobe.ag.library.collection',
                 'Cover', 1, 0.0);
             INSERT INTO AgLibraryCollection VALUES (3, 'com.adobe.ag.library.collection',
                 'quick collection', NULL, 1.0);
             INSERT INTO AgLibraryCollection VALUES (4, 'com.adobe.ag.library.smart_collection',
                 'Red fours', 1, 0.0);
             INSERT INTO AgLibraryCollection VALUES (5, 'com.adobe.ag.library.smart_collection',
                 'Past Month', NULL, 0.0);
             INSERT INTO AgLibraryCollection VALUES (6, 'com.adobe.ag.library.smart_collection',
                 'Either', NULL, 0.0);
             INSERT INTO AgLibraryCollection VALUES (7, 'com.adobe.ag.bookExport',
                 'Album', NULL, 0.0);
             INSERT INTO AgLibraryCollectionImage VALUES (1, 2, 100, 'b');
             INSERT INTO AgLibraryCollectionImage VALUES (2, 2, 103, 'a');
             INSERT INTO AgLibraryCollectionImage VALUES (3, 2, 102, 'c');
             INSERT INTO AgLibraryCollectionImage VALUES (4, 7, 101, 'a');
             INSERT INTO AgLibraryFolderStack VALUES (1, 's');"
        ))
        .unwrap();
        let insert = "INSERT INTO Adobe_imageDevelopSettings (image, text, processVersion, \
                      hasDevelopAdjustmentsEx) VALUES (?1, ?2, '15.4', ?3)";
        db.execute(insert, rusqlite::params![100, DEVELOP, 1.0])
            .unwrap();
        // Never developed, nor cropped: a crop would be carried alone.
        db.execute(
            insert,
            rusqlite::params![101, DEVELOP.replace("CropLeft = 0.1,\n", ""), -1.0],
        )
        .unwrap();
        db.execute(insert, rusqlite::params![103, develop_at(-0.5), 1.0])
            .unwrap();
        db.execute(
            "INSERT INTO Adobe_AdditionalMetadata (image, xmp) VALUES (100, ?1)",
            [xmp_blob("Low tide")],
        )
        .unwrap();
        let rules = |text: &str| format!("s = {{\n{text}\n\tcombine = \"intersect\",\n}}\n");
        for (id, content) in [
            (
                4,
                rules(
                    "{ criteria = \"rating\", operation = \">=\", value = 4, },\n\
                     { criteria = \"labelColor\", operation = \"==\", value = 1, },",
                ),
            ),
            (
                5,
                rules(
                    "{ criteria = \"captureTime\", operation = \"inLast\", value = 1, \
                     value_units = \"months\", },",
                ),
            ),
            (
                6,
                "s = { { criteria = \"rating\", operation = \"==\", value = 5, },\n\
                 { criteria = \"pick\", operation = \"==\", value = 1, },\n\
                 combine = \"union\", }"
                    .to_string(),
            ),
        ] {
            db.execute(
                "INSERT INTO AgLibraryCollectionContent (collection, content, owningModule) \
                 VALUES (?1, ?2, 'ag.library.smart_collection')",
                rusqlite::params![id, content],
            )
            .unwrap();
        }
    }

    /// Every file under `dir`, by path, with its bytes.
    fn tree(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut out = BTreeMap::new();
        let mut todo = vec![dir.to_path_buf()];
        while let Some(d) = todo.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    todo.push(p);
                } else {
                    out.insert(p.clone(), std::fs::read(&p).unwrap());
                }
            }
        }
        out
    }

    struct Setup {
        dir: greycard_core::testing::Scratch,
        catalog: PathBuf,
        here: PathBuf,
        options: Options,
    }

    fn setup(what: &str) -> Setup {
        let dir = scratch(&format!("lrcat-{what}"));
        let catalog = dir.join("Harbor.lrcat");
        let here = dir.join("photos");
        shoot(&catalog, "D:/Pictures/Shoots/", &here);
        let options = Options {
            roots: vec![("D:/Pictures/Shoots".into(), here.clone())],
            library: dir.join("library").join("library.sqlite"),
            ..Options::default()
        };
        Setup {
            dir,
            catalog,
            here,
            options,
        }
    }

    fn writing(s: &Setup) -> Options {
        Options {
            write: true,
            ..s.options.clone()
        }
    }

    #[test]
    fn a_dry_run_reports_and_writes_nothing() {
        let s = setup("dry");
        let before = tree(&s.dir);
        let report = import(&s.catalog, &s.options).unwrap();
        assert_eq!(tree(&s.dir), before, "a dry run writes nothing");
        assert_eq!(report.schema, 1_504_001);
        assert_eq!(report.written_by, "Lightroom Classic 15.4 to 16.0");
        assert_eq!(
            (report.images, report.files, report.copies),
            (4, 3, 1),
            "{report}"
        );
        assert_eq!((report.found, report.missing), (3, 1));
        assert_eq!(report.with_edits, 2, "the frame and its copy");
        assert_eq!(report.with_edits_found, 2);
        assert_eq!((report.with_meta, report.with_meta_found), (3, 2));
        assert_eq!(report.copies_found, 1);
        assert_eq!(report.wal, Wal::Whole);
        assert_eq!(report.not_carried.get("masks"), Some(&2));
        assert_eq!(report.not_carried.get("crop"), None, "the crop is carried");
        assert_eq!((report.crops, report.crops_found), (2, 2));
        assert_eq!(report.old_process, 0);
        assert_eq!(report.with_meta, 3);
        assert_eq!(report.odd_labels.get("To Print"), Some(&1));
        assert_eq!(report.copies_apart, 1, "the copy's two stars");
        assert_eq!((report.keywords, report.keyworded), (2, 1));
        assert_eq!(report.stacks, 1);
        assert_eq!(report.sets, 1);
        let r = &report.roots[0];
        assert_eq!(r.local.as_deref(), Some(s.here.as_path()));
        assert!(r.how == Found::Given && r.confirmed);
        assert_eq!((r.checked, r.checked_found, r.files, r.found), (3, 2, 3, 2));
        // The empty quick collection is left out; the book comes as its
        // frames.
        let names: Vec<&str> = report.collections.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["Harbor/Clients/Cover", "Harbor/Album"]);
        assert_eq!(
            (report.collections[0].frames, report.collections[0].found),
            (3, 2)
        );
        assert_eq!(
            report.collections[1].creation.as_deref(),
            Some("bookExport")
        );
        assert_eq!(
            report.smart,
            vec![(
                "Harbor/Clients/Red fours".to_string(),
                "rating>=4 label:red".to_string()
            )]
        );
        let skipped: Vec<&str> = report
            .smart_skipped
            .iter()
            .map(|(n, _)| n.as_str())
            .collect();
        // Past Month is Lightroom's own, as it made it: left out.
        assert_eq!(skipped, ["Harbor/Either"]);
        assert_eq!(report.smart_stock, 1);
        assert!(report.written.is_none());
        let said = report.to_string();
        assert!(said.contains("dry run"), "{said}");
        assert!(said.contains("would be written"), "{said}");
        assert!(said.contains("1 virtual copy,"), "{said}");
        assert!(said.contains("Either: skipped"), "{said}");
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    /// A sidecar of the user's own made after the look, which the look's
    /// folder listing was sure was not there, is left alone by the
    /// write all the same: its rating kept, nothing of Lightroom's laid
    /// on it.
    #[test]
    fn a_sidecar_made_after_the_look_is_left_alone() {
        let s = setup("after-look");
        let first = s.here.join("2026/harbor/IMG_0001.CR3");
        let mut made = false;
        let report = import_with(&s.catalog, &writing(&s), &mut |p| {
            if matches!(p, Progress::Writing { done: 0, .. }) && !made {
                made = true;
                let mut own = Sidecar::starting_at(&Edit::default());
                own.meta.rating = 1;
                own.save(&first).unwrap();
            }
        })
        .unwrap();
        assert!(made);
        let w = report.written.as_ref().unwrap();
        assert_eq!((w.sidecars, w.left_alone), (1, 1), "{report}");
        let kept = Sidecar::load_as_file(&first).unwrap().unwrap();
        assert_eq!(kept.meta.rating, 1);
        assert!(kept.versions.is_empty(), "the copy not made over it");
        assert!(!kept.line.recorded(), "no develop laid on it");
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    #[test]
    fn a_write_carries_the_meta_the_develop_the_copies_and_the_collections() {
        let s = setup("write");
        let report = import(&s.catalog, &writing(&s)).unwrap();
        let w = report.written.as_ref().unwrap();
        assert_eq!((w.sidecars, w.left_alone), (2, 0), "{report}");
        assert!(w.failed.is_empty());
        let first = s.here.join("2026/harbor/IMG_0001.CR3");
        let second = s.here.join("2026/harbor/IMG_0002.CR3");

        // The meta exactly; the develop as one named state over the
        // starting edit; the copy as a version of its name, its own
        // settings its line's one named state.
        let a = Sidecar::load_as_file(&first).unwrap().unwrap();
        assert_eq!(a.meta.rating, 4);
        assert_eq!(a.meta.flag, Flag::Pick);
        assert_eq!(a.meta.label, Label::Red);
        assert_eq!(a.meta.keywords, ["Places/Scotland/Skye", "Harbor"]);
        assert_eq!(a.meta.title, "Low tide");
        assert_eq!(a.meta.caption, "Boats at low tide");
        assert_eq!(a.history.len(), 1);
        assert_eq!(a.current_label(), Some("Imported from Lightroom"));
        assert_eq!(a.current().light.exposure, 1.5);
        assert!((a.current().curves.rgb[1][1] - 140.0 / 255.0).abs() < 1e-6);
        assert_eq!(a.versions.len(), 1);
        let v = &a.versions[0];
        assert_eq!(v.name, "Warm");
        assert_eq!(v.line.current().light.exposure, -0.5);
        assert_eq!(v.line.current_label(), Some("Imported from Lightroom"));
        assert_eq!(v.line.history.len(), 1);

        // Meta alone: no history.
        let b = Sidecar::load_as_file(&second).unwrap().unwrap();
        assert_eq!(b.meta.flag, Flag::Reject);
        assert_eq!(b.meta.label, Label::None, "a label that is no color");
        assert!(b.history.is_empty() && b.versions.is_empty());

        // The collections: the copy as its version, then the frame's
        // own, the missing one left out; the book's frame; the smart
        // one over the root.
        let folder = collections::read_folder(
            &collections::dir_beside(&s.options.library),
            collections::VERSION,
        );
        let cover = folder.list.iter().find(|c| c.name == "Cover").unwrap();
        assert_eq!(cover.set, "Harbor/Clients");
        let hash = crate::hash_file(&first).unwrap();
        let pairs: Vec<(&str, Option<&str>)> = cover.refs.iter().map(|r| r.pair()).collect();
        assert_eq!(
            pairs,
            [(hash.as_str(), Some(v.id.as_str())), (hash.as_str(), None)]
        );
        assert_eq!(
            cover.refs[0].hint,
            collections::hint_of(&crate::key_path(&first))
        );
        assert!(
            folder
                .list
                .iter()
                .any(|c| c.name == "Album" && c.refs.len() == 1)
        );
        assert_eq!(folder.smart.len(), 1);
        assert_eq!(folder.smart[0].name, "Red fours");
        assert_eq!(folder.smart[0].filter.text, "rating>=4 label:red");
        let root = crate::canonical(&s.here).unwrap();
        assert_eq!(folder.smart[0].root.as_deref(), Some(root.as_path()));
        assert_eq!((w.collections, w.joined, w.smart), (2, 0, 1));

        // The root, through the roots file.
        let roots_file = Roots::path_beside(&s.options.library);
        let roots = Roots::load(&roots_file).unwrap();
        assert_eq!(roots.list(), [root]);

        // Again: every frame left alone, the collections there with
        // every frame, the smart one there, the roots file not written.
        let files = tree(&s.dir);
        let stamp = std::fs::metadata(&roots_file).unwrap().modified().unwrap();
        let again = import(&s.catalog, &writing(&s)).unwrap();
        let w = again.written.as_ref().unwrap();
        assert_eq!((w.sidecars, w.left_alone), (0, 2));
        assert_eq!(
            (
                w.collections,
                w.joined,
                w.collections_there,
                w.smart,
                w.smart_there
            ),
            (0, 0, 2, 0, 1)
        );
        assert_eq!(w.roots[0].1, Rooted::Already);
        assert_eq!(tree(&s.dir), files, "a second import changes nothing");
        assert_eq!(
            std::fs::metadata(&roots_file).unwrap().modified().unwrap(),
            stamp
        );
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    #[test]
    fn a_frame_with_history_or_meta_is_left_alone_unless_forced() {
        let s = setup("force");
        let first = s.here.join("2026/harbor/IMG_0001.CR3");
        let mut mine = Sidecar::default();
        mine.meta.rating = 1;
        mine.save(&first).unwrap();
        let mine_bytes = std::fs::read(Sidecar::path_for(&first)).unwrap();
        let report = import(&s.catalog, &writing(&s)).unwrap();
        assert_eq!(report.already, 1);
        let w = report.written.as_ref().unwrap();
        assert_eq!((w.sidecars, w.left_alone, w.written_over), (1, 1, 0));
        assert_eq!(
            std::fs::read(Sidecar::path_for(&first)).unwrap(),
            mine_bytes
        );
        // The copy in the collection has no version to name: the
        // frame's own stands for it, and that is said.
        assert_eq!(w.copies_as_own, 1);

        let forced = Options {
            force: true,
            ..writing(&s)
        };
        let report = import(&s.catalog, &forced).unwrap();
        assert_eq!(
            report.written.as_ref().unwrap().sidecars,
            1,
            "the second file says what it said already"
        );
        assert_eq!(report.written.as_ref().unwrap().written_over, 1);
        let a = Sidecar::load_as_file(&first).unwrap().unwrap();
        assert_eq!(a.meta.rating, 4);
        assert_eq!(a.current_label(), Some("Imported from Lightroom"));
        assert_eq!(a.versions.len(), 1);
        // Forced again: the copy's version is found by its name, and
        // nothing is made twice.
        import(&s.catalog, &forced).unwrap();
        let again = Sidecar::load_as_file(&first).unwrap().unwrap();
        assert_eq!(again.versions.len(), 1);
        assert_eq!(again.history.len(), a.history.len());
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    /// A sidecar whose edit is Lightroom's alone (an XMP beside the
    /// frame taken on its first read, no step since) has its develop
    /// replaced by the catalog's without force, and its meta field by
    /// field: what the take laid from the XMP, and what says nothing,
    /// take the catalog's; every other field (ours, however old its
    /// stamp, or none) is kept. A step after the take holds the frame
    /// back.
    #[test]
    fn a_sidecar_that_is_lightroom_s_alone_is_replaced_without_force() {
        use greycard_edit::sync::Stamp;
        const XMP: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
   xmp:Rating="2" crs:Exposure2012="-2.00"/>
 </rdf:RDF>
</x:xmpmeta>"#;
        let at = |n: u64| Stamp {
            at: 1_800_000_000 + n,
            host: "here".into(),
        };
        // The XMP beside the frame and its `.gcd` as `before` left it,
        // taken as an open's take does, from the file on disk.
        let taken_over = |raw: &Path, before: Option<&Sidecar>| {
            std::fs::write(greycard_edit_io::xmp::short_path(raw), XMP).unwrap();
            let mut s = before.cloned().unwrap_or_default();
            assert!(
                greycard_edit_io::lightroom::beside::take(raw, &mut s).is_some(),
                "{}",
                raw.display()
            );
            assert!((s.current().light.exposure + 2.0).abs() < 1e-6);
            s.save_unchecked_stamped(raw, Placement::Beside, &at(60))
                .unwrap();
            Sidecar::load_as_file(raw).unwrap().unwrap()
        };
        let first_of = |what: &str| {
            let s = setup(what);
            let first = s.here.join("2026/harbor/IMG_0001.CR3");
            (s, first)
        };
        let imported = |s: &Setup, first: &Path| {
            let report = import(&s.catalog, &writing(s)).unwrap();
            assert_eq!(report.already, 0, "{report}");
            let a = Sidecar::load_as_file(first).unwrap().unwrap();
            assert_eq!(a.history.len(), 1, "replaced, not stacked");
            assert_eq!(a.current_label(), Some("Imported from Lightroom"));
            assert!(a.current().light.exposure > -2.0, "the catalog's develop");
            assert_eq!(a.versions.len(), 1);
            a
        };

        // No meta of ours: the XMP's rating was laid, and the catalog's
        // takes its place.
        let (s, first) = first_of("lightroom-only");
        assert!(lightroom_only(&taken_over(&first, None)));
        assert_eq!(imported(&s, &first).meta.rating, 4);
        greycard_core::testing::remove_dir_retry(&s.dir);

        // Ours, stamped in a save of its own before the take: kept, and
        // a field ours leaves empty takes the catalog's.
        let (s, first) = first_of("lightroom-over-ours");
        let mut ours = Sidecar::default();
        ours.meta.rating = 1;
        ours.meta.set_keywords(vec!["Mine".into()]);
        ours.meta.set_title("My own title");
        ours.save_unchecked_stamped(&first, Placement::Beside, &at(0))
            .unwrap();
        let ours = Sidecar::load_as_file(&first).unwrap().unwrap();
        let taken = taken_over(&first, Some(&ours));
        assert_eq!(taken.meta.rating, 1, "ours kept by the take");
        let a = imported(&s, &first);
        assert_eq!(
            (a.meta.rating, &a.meta.keywords[..], a.meta.title.as_str()),
            (1, &["Mine".to_string()][..], "My own title")
        );
        greycard_core::testing::remove_dir_retry(&s.dir);

        // Ours from a build before the stamps: kept the same.
        let (s, first) = first_of("lightroom-over-unstamped");
        std::fs::write(
            Sidecar::path_for(&first),
            r#"{"meta": {"rating": 1, "title": "Old"}}"#,
        )
        .unwrap();
        let old = Sidecar::load_as_file(&first).unwrap().unwrap();
        taken_over(&first, Some(&old));
        let a = imported(&s, &first);
        assert_eq!((a.meta.rating, a.meta.title.as_str()), (1, "Old"));
        greycard_core::testing::remove_dir_retry(&s.dir);

        // The XMP's rating taken off here after the take: nothing said,
        // so the catalog's, and the develop replaced all the same.
        let (s, first) = first_of("lightroom-then-unrated");
        let mut unrated = taken_over(&first, None);
        unrated.meta.rating = 0;
        unrated
            .save_unchecked_stamped(&first, Placement::Beside, &at(120))
            .unwrap();
        assert!(lightroom_only(
            &Sidecar::load_as_file(&first).unwrap().unwrap()
        ));
        assert_eq!(imported(&s, &first).meta.rating, 4);
        greycard_core::testing::remove_dir_retry(&s.dir);

        // Rated here after the take: the develop replaced, the rating
        // ours.
        let (s, first) = first_of("lightroom-then-rated");
        let mut rated = taken_over(&first, None);
        rated.meta.rating = 5;
        rated
            .save_unchecked_stamped(&first, Placement::Beside, &at(120))
            .unwrap();
        assert_eq!(imported(&s, &first).meta.rating, 5);
        greycard_core::testing::remove_dir_retry(&s.dir);

        // A step of ours after it: held back.
        let (s, first) = first_of("lightroom-then-ours");
        let mut stepped = taken_over(&first, None);
        let mut edit = stepped.current().clone();
        edit.light.exposure = 0.3;
        assert!(stepped.record(edit));
        stepped
            .save_unchecked_stamped(&first, Placement::Beside, &at(120))
            .unwrap();
        assert!(!lightroom_only(&stepped));
        let report = import(&s.catalog, &writing(&s)).unwrap();
        assert_eq!(report.already, 1, "{report}");
        assert_eq!(
            Sidecar::load_as_file(&first)
                .unwrap()
                .unwrap()
                .current()
                .light
                .exposure,
            0.3
        );
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    /// A forced import lays the catalog's rating and the rest over the
    /// sidecar's, and leaves the capture time's shift set here alone:
    /// the catalog's meta has none to say.
    #[test]
    fn a_forced_import_keeps_the_capture_time_shift() {
        let s = setup("force-shift");
        let first = s.here.join("2026/harbor/IMG_0001.CR3");
        let mut mine = Sidecar::default();
        mine.meta.rating = 1;
        mine.meta.set_time_shift(300);
        mine.save(&first).unwrap();
        let forced = Options {
            force: true,
            ..writing(&s)
        };
        import(&s.catalog, &forced).unwrap();
        let a = Sidecar::load_as_file(&first).unwrap().unwrap();
        assert_eq!((a.meta.rating, a.meta.time_shift), (4, 300));
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    /// Five pictures whose own capture time is `2026:03:14 10:00:00`
    /// and whose catalog times are, in order: five minutes later, the
    /// same, none, one second later, and an hour earlier.
    fn timed_shoot(what: &str) -> Setup {
        let dir = scratch(&format!("lrcat-{what}"));
        let catalog = dir.join("Times.lrcat");
        let here = dir.join("photos");
        std::fs::create_dir_all(&here).unwrap();
        let db = empty_catalog(&catalog, "1504001");
        db.execute_batch(
            "ALTER TABLE Adobe_images ADD COLUMN captureTime;
             INSERT INTO AgLibraryRootFolder VALUES (1, 'r', 'D:/Times/', 'Times', NULL);
             INSERT INTO AgLibraryFolder VALUES (2, 'f', NULL, '', 1);",
        )
        .unwrap();
        let times = [
            Some("2026-03-14T10:05:00"),
            Some("2026-03-14T10:00:00"),
            None,
            Some("2026-03-14T10:00:01"),
            Some("2026-03-14T09:00:00"),
        ];
        let mut frame = crate::fixture::R5;
        frame.taken = "2026:03:14 10:00:00";
        for (n, time) in times.iter().enumerate() {
            let id = n as i64 + 1;
            crate::fixture::write_frame(&here.join(format!("f{id}.tif")), &frame, id as u16);
            db.execute(
                "INSERT INTO AgLibraryFile VALUES (?1, 'a', ?2, 'tif', 2)",
                rusqlite::params![id * 10, format!("f{id}")],
            )
            .unwrap();
            db.execute(
                "INSERT INTO Adobe_images (id_local, id_global, rootFile, rating, pick, \
                 captureTime) VALUES (?1, 'i', ?2, 1.0, 0.0, ?3)",
                rusqlite::params![id * 100, id * 10, time],
            )
            .unwrap();
        }
        drop(db);
        let options = Options {
            roots: vec![("D:/Times".into(), here.clone())],
            library: dir.join("library").join("library.sqlite"),
            ..Options::default()
        };
        Setup {
            dir,
            catalog,
            here,
            options,
        }
    }

    fn shift_of(s: &Setup, n: u32) -> i64 {
        Sidecar::load_as_file(&s.here.join(format!("f{n}.tif")))
            .unwrap()
            .unwrap()
            .meta
            .time_shift
    }

    /// The catalog's capture time against the file's own: the
    /// difference is the shift, a time the same, missing or a second
    /// off is none, and the report counts the frames shifted.
    #[test]
    fn a_time_corrected_in_lightroom_comes_across_as_a_shift() {
        let s = timed_shoot("times");
        let report = import(&s.catalog, &writing(&s)).unwrap();
        assert_eq!(shift_of(&s, 1), 300);
        assert_eq!(shift_of(&s, 2), 0);
        assert_eq!(shift_of(&s, 3), 0);
        assert_eq!(shift_of(&s, 4), 0);
        assert_eq!(shift_of(&s, 5), -3600);
        // A zero shift writes no key at all.
        let raw = std::fs::read_to_string(
            Sidecar::find(&s.here.join("f2.tif")).expect("a sidecar for the rating"),
        )
        .unwrap();
        assert!(!raw.contains("time_shift"), "{raw}");
        let w = report.written.as_ref().unwrap();
        assert_eq!((w.time_shifted, w.time_unread), (2, 0));
        let said = report.lines();
        assert!(
            said.iter()
                .any(|(_, t)| t.starts_with("2 frames keep the capture time corrected")),
            "{said:?}"
        );
        let shown = report.sheet(&|p| p.display().to_string()).details;
        assert!(
            shown.iter().any(|(_, t)| t
                .starts_with("capture times: 2 frames keep the time corrected in Lightroom")),
            "{shown:?}"
        );
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    /// A forced import over a sidecar with a shift: the catalog's
    /// corrected time wins where it has one, and a frame the catalog
    /// has no correction for keeps the sidecar's.
    #[test]
    fn a_forced_import_takes_the_catalog_s_shift_where_it_has_one() {
        let s = timed_shoot("times-force");
        for n in [1, 2] {
            let mut mine = Sidecar::default();
            mine.meta.rating = 1;
            mine.meta.set_time_shift(60);
            mine.save(&s.here.join(format!("f{n}.tif"))).unwrap();
        }
        let forced = Options {
            force: true,
            ..writing(&s)
        };
        import(&s.catalog, &forced).unwrap();
        assert_eq!(shift_of(&s, 1), 300, "the catalog's");
        assert_eq!(shift_of(&s, 2), 60, "no correction there: the sidecar's");
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    /// A catalog time against a file whose own cannot be read is no
    /// shift, and is counted.
    #[test]
    fn a_catalog_time_with_no_time_in_the_file_is_counted_not_carried() {
        let s = timed_shoot("times-unread");
        std::fs::write(s.here.join("f1.tif"), b"not a picture").unwrap();
        let report = import(&s.catalog, &writing(&s)).unwrap();
        let w = report.written.as_ref().unwrap();
        assert_eq!(shift_of(&s, 1), 0);
        // Frames 2, 4 and 5 hold a catalog time too; frame 5 shifts.
        assert_eq!((w.time_shifted, w.time_unread), (1, 1));
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    #[test]
    fn an_unknown_schema_is_refused_naming_the_known_ones() {
        let dir = scratch("lrcat-schema");
        let path = dir.join("Old.lrcat");
        drop(empty_catalog(&path, "1100000"));
        let err = import(&path, &Options::default()).unwrap_err();
        let said = err.to_string();
        assert!(
            matches!(
                err,
                ImportError::Unknown {
                    found: 1_100_000,
                    ..
                }
            ),
            "{said}"
        );
        assert!(
            said.contains("1500000") && said.contains("1504001"),
            "{said}"
        );
        // Not a catalog at all.
        let other = dir.join("other.sqlite");
        Connection::open(&other)
            .unwrap()
            .execute_batch("CREATE TABLE t (a)")
            .unwrap();
        assert!(matches!(
            import(&other, &Options::default()),
            Err(ImportError::NotACatalog(_))
        ));
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_catalog_lightroom_has_open_is_refused() {
        let s = setup("locked");
        std::fs::write(s.dir.join("Harbor.lrcat.lock"), "").unwrap();
        assert!(matches!(
            import(&s.catalog, &s.options),
            Err(ImportError::Locked(_))
        ));
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    #[test]
    fn roots_map_by_a_folder_above_or_by_name_and_are_taken_only_when_files_are_there() {
        let s = setup("roots");
        let with = |roots: Vec<(String, PathBuf)>| {
            import(
                &s.catalog,
                &Options {
                    roots,
                    ..s.options.clone()
                },
            )
        };
        // A folder above the root, its case folded as Windows folds it,
        // to a folder with nothing in it.
        let parent = s.here.parent().unwrap().to_path_buf();
        let elsewhere = parent.join("elsewhere");
        let r = with(vec![("d:\\pictures".into(), elsewhere.clone())]).unwrap();
        assert_eq!(
            r.roots[0].local.as_deref(),
            Some(elsewhere.join("Shoots").as_path())
        );
        assert!(!r.roots[0].confirmed, "nothing there");
        assert_eq!((r.roots[0].checked_found, r.found, r.missing), (0, 0, 4));
        // The shoot moved there: taken, and counted.
        let up = parent.join("up");
        std::fs::create_dir_all(&up).unwrap();
        std::fs::rename(&s.here, up.join("Shoots")).unwrap();
        let r = with(vec![("D:/Pictures".into(), up.clone())]).unwrap();
        assert!(r.roots[0].confirmed);
        assert_eq!((r.found, r.missing), (3, 1));
        // By its name.
        let r = with(vec![("Shoots".into(), up.join("Shoots"))]).unwrap();
        assert!(r.roots[0].confirmed && r.roots[0].how == Found::Given);
        // None given: looked for where the catalog says, which is not
        // here.
        let r = with(Vec::new()).unwrap();
        assert!(r.roots[0].local.is_none() && r.roots[0].how == Found::Not);
        assert_eq!(r.found, 0);
        assert!(r.to_string().contains("--root"), "{r}");
        // A mapping that names no root is refused, naming them.
        let err = with(vec![("E:/Elsewhere".into(), parent.clone())]).unwrap_err();
        assert!(err.to_string().contains("D:/Pictures/Shoots/"), "{err}");
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    #[test]
    fn smart_rules_translate_where_the_filter_has_them() {
        let none = Known::default();
        let one = |c: &str, op: &str, v: &str| {
            translate(
                &format!(
                    "s = {{ {{ criteria = \"{c}\", operation = \"{op}\", value = {v}, }}, \
                     combine = \"intersect\", }}"
                ),
                &none,
            )
        };
        assert_eq!(one("rating", ">=", "3").unwrap(), "rating>=3");
        assert_eq!(one("rating", "==", "0").unwrap(), "rating=0");
        assert_eq!(one("pick", "==", "1").unwrap(), "flag:pick");
        assert_eq!(one("pick", "!=", "-1").unwrap(), "flag!=reject");
        assert_eq!(one("pick", "==", "0").unwrap(), "flag:none");
        assert_eq!(one("labelColor", "==", "4").unwrap(), "label:blue");
        assert_eq!(
            one("keywords", "all", "\"skye harbor\"").unwrap(),
            "keyword:skye keyword:harbor"
        );
        assert_eq!(one("keywords", "any", "\"skye\"").unwrap(), "keyword:skye");
        // A camera or a lens nothing known is: skipped, and said why.
        assert!(
            one("camera", "==", "\"Canon EOS R5m2\"")
                .unwrap_err()
                .contains("matches no camera")
        );
        assert!(one("lens", "any", "\"RF50mm\"").is_err());
        assert_eq!(
            one("captureTime", ">=", "\"2026-05-01\"").unwrap(),
            "date>=2026-05-01"
        );
        assert_eq!(
            translate(
                "s = { { criteria = \"captureTime\", operation = \"in\", \
                 value = \"2026-05-01\", value2 = \"2026-05-31\", }, }",
                &none
            )
            .unwrap(),
            "date>=2026-05-01 date<=2026-05-31"
        );
        // What has no counterpart says so.
        assert!(one("keywords", "any", "\"skye harbor\"").is_err());
        assert!(one("keywords", "empty", "nil").is_err());
        assert!(one("fileFormat", "==", "\"VIDEO\"").is_err());
        assert!(one("touchTime", "inLast", "2").is_err());
        assert!(one("captureTime", "inLast", "1").is_err());
        assert!(one("keywords", "all", "\"say \\\"cheese\\\"\"").is_err());
        // A number that is not finite, or no number, is refused: no
        // rating, label, or flag.
        for v in ["nan", "NaN", "inf", "-inf", "infinity", "\"up\""] {
            assert!(one("rating", ">=", v).is_err(), "{v}");
            assert!(one("labelColor", "==", v).is_err(), "{v}");
            assert!(one("pick", "==", v).is_err(), "{v}");
        }
        let union = "s = { { criteria = \"rating\", operation = \"==\", value = 5, },\n\
                     { criteria = \"pick\", operation = \"==\", value = 1, },\n\
                     combine = \"union\", }";
        assert!(translate(union, &none).unwrap_err().contains("any of"));
        assert!(translate("s = { combine = \"intersect\", }", &none).is_err());
        assert!(translate("not a table", &none).is_err());
    }

    /// The cameras and lenses of the catalogs we read, as Lightroom
    /// spells them, put through the decoder's names.
    fn known() -> Known {
        let mut k = Known::default();
        for model in [
            "Canon EOS R5m2",
            "Canon EOS R6m2",
            "Canon EOS R6 Mark III",
            "GFX100S II",
        ] {
            let name = greycard_core::decode::cleaned_camera(model).unwrap_or(model.into());
            k.add_camera(&name, Some(model));
        }
        for lens in ["RF50mm F1.2 L USM", "RF50mm F1.8 STM", "GF110mmF2 R LM WR"] {
            k.lenses.push((lens.into(), vec![lens.into()]));
        }
        k
    }

    #[test]
    fn camera_and_lens_rules_are_asked_of_the_names_they_go_by() {
        let k = known();
        let one = |c: &str, op: &str, v: &str| {
            translate(
                &format!(
                    "s = {{ {{ criteria = \"{c}\", operation = \"{op}\", value = \"{v}\", }}, \
                     combine = \"intersect\", }}"
                ),
                &k,
            )
        };
        // Lightroom's EXIF spelling is the index's cleaned name.
        assert_eq!(
            one("camera", "==", "Canon EOS R5m2").unwrap(),
            "camera=\"Canon EOS R5 Mark II\""
        );
        assert_eq!(
            one("camera", "==", "GFX100S II").unwrap(),
            "camera=\"Fujifilm GFX 100S II\"",
            "the decoder spaces the model"
        );
        // A word of one spelling, standing for one camera.
        assert_eq!(
            one("camera", "any", "R6m2").unwrap(),
            "camera=\"Canon EOS R6 Mark II\""
        );
        // Words the index's names hold as Lightroom's do are those
        // words: every Canon here is a "Canon" either way.
        assert_eq!(one("camera", "any", "canon").unwrap(), "camera:canon");
        // Lightroom asks its own spelling, not ours: "II" is in the
        // R6 Mark III's and the GFX's EXIF names, two of the four,
        // where all four of ours have it.
        let err = one("camera", "any", "II").unwrap_err();
        assert!(err.contains("matches 2 of the cameras"), "{err}");
        assert_eq!(one("lens", "any", "RF50mm").unwrap(), "lens:rf50mm");
        assert_eq!(
            one("lens", "==", "RF50mm F1.2 L USM").unwrap(),
            "lens=\"RF50mm F1.2 L USM\""
        );
        // "Is not" leaves each one out by its name.
        assert_eq!(
            one("camera", "!=", "Canon EOS R5m2").unwrap(),
            "camera!=\"Canon EOS R5 Mark II\""
        );
        // A word that one spelling has and its cleaned name has not,
        // passing two cameras of four: no filter says that.
        let err = one("camera", "any", "m2").unwrap_err();
        assert!(err.contains("matches 2 of the cameras"), "{err}");
        // One passing every lens known names none of them.
        let err = one("lens", "beginsWith", "").unwrap_err();
        assert!(
            err.contains("matches every one of the 3 lenses known"),
            "{err}"
        );
        // A camera nothing here is.
        assert!(
            one("camera", "==", "NIKON Z 8")
                .unwrap_err()
                .contains("matches no camera")
        );
        // Each translation reads as a filter, and asks the index's
        // column.
        for text in [
            one("camera", "==", "Canon EOS R5m2").unwrap(),
            one("camera", "!=", "Canon EOS R5m2").unwrap(),
            one("lens", "any", "RF50mm").unwrap(),
        ] {
            Filter::parse(&text).unwrap();
        }
    }

    #[test]
    fn keywords_labels_and_titles_read_as_the_catalog_keeps_them() {
        assert_eq!(label_of("Purple"), (Label::Purple, None));
        assert_eq!(label_of("red"), (Label::Red, None));
        assert_eq!(label_of(""), (Label::None, None));
        assert_eq!(label_of("Approved"), (Label::None, Some("Approved".into())));
        let room = Room::of(0, &NEVER);
        let title = |blob: &[u8]| {
            let packet = xmp_packet(blob, 1).0?;
            packet_title(&room, &packet).unwrap()
        };
        assert_eq!(title(&xmp_blob("Boats")).as_deref(), Some("Boats"));
        assert_eq!(title(b"junk"), None);
        let dir = scratch("lrcat-keywords");
        let db = empty_catalog(&dir.join("k.lrcat"), "1504001");
        db.execute_batch(
            "INSERT INTO AgLibraryKeyword VALUES (1, 'r', NULL, NULL);
             INSERT INTO AgLibraryKeyword VALUES (2, 'a', 'People', 1);
             INSERT INTO AgLibraryKeyword VALUES (3, 'b', 'Family', 2);
             INSERT INTO AgLibraryKeyword VALUES (4, 'c', 'Ana', 3);
             INSERT INTO AgLibraryKeyword VALUES (5, 'd', 'Dusk', 1);
             INSERT INTO AgLibraryKeyword VALUES (6, 'e', 'Music', 1);
             INSERT INTO AgLibraryKeyword VALUES (7, 'f', 'AC/DC', 6);",
        )
        .unwrap();
        let paths = keyword_paths(&db, &Room::of(0, &NEVER)).unwrap();
        assert_eq!(paths.get(&4).map(String::as_str), Some("People/Family/Ana"));
        // A slash in a name is a slash within it, not a level.
        assert_eq!(paths.get(&7).map(String::as_str), Some(r"Music/AC\/DC"));
        assert_eq!(paths.get(&5).map(String::as_str), Some("Dusk"));
        assert!(!paths.contains_key(&1), "the tree's root is no keyword");
        drop(db);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_write_ahead_catalog_is_read_with_its_log_and_without_one_makes_nothing_beside_it() {
        let s = setup("wal");
        // Lightroom's mode, the log checkpointed and gone at the close:
        // opened immutable, the folder as it was.
        Connection::open(&s.catalog)
            .unwrap()
            .execute_batch("PRAGMA journal_mode = WAL;")
            .unwrap();
        assert!(write_ahead(&s.catalog));
        let before = tree(&s.dir);
        let report = import(&s.catalog, &s.options).unwrap();
        assert_eq!(tree(&s.dir), before, "no -shm or -wal made");
        assert_eq!(report.wal, Wal::Absent);
        assert!(
            report
                .to_string()
                .contains("copy the catalog with its -wal")
        );
        assert_eq!(report.keyworded, 1);
        // A change still in the log, as while Lightroom runs: read.
        let lightroom = Connection::open(&s.catalog).unwrap();
        lightroom
            .execute_batch("INSERT INTO AgLibraryKeywordImage VALUES (3, 101, 5);")
            .unwrap();
        let mut log = s.catalog.as_os_str().to_owned();
        log.push("-wal");
        assert!(std::fs::metadata(&log).unwrap().len() > 0);
        let report = import(&s.catalog, &s.options).unwrap();
        assert_eq!(report.wal, Wal::Read);
        assert_eq!(report.keyworded, 2, "the row in the log");
        drop(lightroom);
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    /// A catalog with no log where Lightroom last had it is most likely
    /// whole, but a copy made while Lightroom ran and put back there
    /// looks the same: we still warn, in words that let the import go
    /// ahead. A copy elsewhere keeps the copy's warning.
    #[test]
    fn a_write_ahead_catalog_where_lightroom_last_had_it_is_said_to_be_importable() {
        let s = setup("wal-in-place");
        let db = Connection::open(&s.catalog).unwrap();
        db.execute_batch("PRAGMA journal_mode = WAL;").unwrap();
        db.execute(
            "INSERT INTO Adobe_variablesTable (name, value) \
             VALUES ('Adobe_lastScannedCatalogPath', ?1)",
            [s.catalog.to_string_lossy()],
        )
        .unwrap();
        drop(db);
        assert!(write_ahead(&s.catalog));
        let mut log = s.catalog.as_os_str().to_owned();
        log.push("-wal");
        assert!(!Path::new(&log).exists());
        let path = |p: &Path| p.display().to_string();
        let report = import(&s.catalog, &s.options).unwrap();
        assert_eq!(report.wal, Wal::InPlace);
        let (warning, remedy) = report.sheet(&path).warning.unwrap();
        assert!(
            warning.starts_with("You can import this catalog."),
            "{warning}"
        );
        assert!(remedy.contains("copied or restored here"), "{remedy}");
        assert!(report.to_string().contains("where Lightroom last had it"));

        // The setting a relative path, or another file's: a copy.
        let copy = s.dir.join("copied").join("Harbor.lrcat");
        std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
        std::fs::copy(&s.catalog, &copy).unwrap();
        let report = import(&copy, &s.options).unwrap();
        assert_eq!(report.wal, Wal::Absent, "a copy may lack the newest");
        let (warning, _) = report.sheet(&path).warning.unwrap();
        assert!(warning.contains("may be missing"), "{warning}");
        let db = Connection::open(&s.catalog).unwrap();
        db.execute(
            "UPDATE Adobe_variablesTable SET value = 'Harbor.lrcat' \
             WHERE name = 'Adobe_lastScannedCatalogPath'",
            [],
        )
        .unwrap();
        drop(db);
        assert_eq!(import(&s.catalog, &s.options).unwrap().wal, Wal::Absent);
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    #[test]
    fn a_new_sidecar_goes_where_the_folder_keeps_them_or_the_setting_says() {
        let s = setup("placement");
        let folder = s.here.join("2026/harbor");
        std::fs::create_dir_all(folder.join(greycard_edit::SIDECAR_FOLDER)).unwrap();
        let w = import(&s.catalog, &writing(&s)).unwrap().written.unwrap();
        assert_eq!((w.sidecars, w.in_folder), (2, 2));
        let raw = folder.join("IMG_0001.CR3");
        assert_eq!(
            Sidecar::find(&raw),
            Some(Sidecar::path_in(&raw, Placement::Folder))
        );
        assert!(!Sidecar::path_for(&raw).exists());
        greycard_core::testing::remove_dir_retry(&s.dir);

        // No .greycard in the folder: beside, unless the setting says.
        let s = setup("placement-setting");
        let report = import(
            &s.catalog,
            &Options {
                sidecars_in_folder: true,
                ..writing(&s)
            },
        )
        .unwrap();
        assert!(report.sidecars_in_folder);
        assert_eq!(report.written.unwrap().in_folder, 2);
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    #[test]
    fn stock_smart_collections_are_known_by_name_and_rule() {
        let stock = "s = {\n\t{\n\t\tcriteria = \"rating\",\n\t\toperation = \">=\",\n\
                     \t\tvalue = 5,\n\t},\n\tcombine = \"intersect\",\n}\n";
        assert!(is_stock("Five Stars", stock));
        assert!(!is_stock("My fives", stock), "another name is the user's");
        assert!(!is_stock(
            "Five Stars",
            &stock.replace("value = 5", "value = 4")
        ));
        assert!(!is_stock(
            "Five Stars",
            &stock.replace("\"intersect\"", "\"union\"")
        ));
        let empty = "s = { { criteria = \"keywords\", operation = \"empty\", }, \
                     combine = \"intersect\", }";
        assert!(is_stock("Without Keywords", empty));
        let months = "s = { { criteria = \"captureTime\", operation = \"inLast\", value = 1, \
                      value_units = \"months\", }, combine = \"intersect\", }";
        assert!(is_stock("Past Month", months));
        assert!(!is_stock("Past Month", &months.replace("months", "weeks")));
    }

    #[test]
    fn same_named_collections_join_and_only_a_plain_system_one_is_the_quick_collection() {
        let s = setup("names");
        let db = Connection::open(&s.catalog).unwrap();
        db.execute_batch(
            "INSERT INTO AgLibraryCollection VALUES (8, 'com.adobe.ag.library.collection',
                 'Cover', 1, 0.0);
             INSERT INTO AgLibraryCollectionImage VALUES (5, 8, 101, 'a');
             INSERT INTO AgLibraryCollection VALUES (9, 'com.adobe.ag.library.collection',
                 'Day/Night', NULL, 0.0);
             INSERT INTO AgLibraryCollection VALUES (10, 'com.adobe.ag.print',
                 'Prints', NULL, 1.0);",
        )
        .unwrap();
        drop(db);
        let report = import(&s.catalog, &writing(&s)).unwrap();
        let names: Vec<&str> = report.collections.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Harbor/Clients/Cover",
                "Harbor/Album",
                "Harbor/Clients/Cover",
                "Harbor/Day-Night",
                "Harbor/Prints"
            ],
            "a slash in a name is no set; a system print is no quick collection"
        );
        let w = report.written.unwrap();
        assert_eq!((w.collections, w.joined), (4, 1));
        let folder = collections::read_folder(
            &collections::dir_beside(&s.options.library),
            collections::VERSION,
        );
        let covers: Vec<&Collection> = folder.list.iter().filter(|c| c.name == "Cover").collect();
        assert_eq!(covers.len(), 1, "the second Cover joined the first");
        assert_eq!(covers[0].refs.len(), 3);
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    /// A catalog of one picture and a virtual copy of it, both cropped
    /// (the copy turned), the two stacked as Lightroom stacks a copy on
    /// its master. The picture is a small TIFF whose size the decoder
    /// reads, 4 by 3, as the catalog has it.
    fn cropped_shoot(what: &str) -> Setup {
        let dir = scratch(&format!("lrcat-{what}"));
        let catalog = dir.join("Crops.lrcat");
        let here = dir.join("photos");
        std::fs::create_dir_all(&here).unwrap();
        crate::fixture::write_frame(&here.join("frame.tif"), &crate::fixture::R5, 1);
        let db = empty_catalog(&catalog, "1504001");
        db.execute_batch(
            "ALTER TABLE Adobe_images ADD COLUMN fileWidth;
             ALTER TABLE Adobe_images ADD COLUMN fileHeight;
             ALTER TABLE Adobe_images ADD COLUMN orientation;
             ALTER TABLE AgLibraryFolderStack ADD COLUMN collapsed;
             CREATE TABLE AgLibraryFolderStackImage (id_local INTEGER PRIMARY KEY,
                 collapsed, image, position, stack);
             INSERT INTO AgLibraryRootFolder VALUES (1, 'r', 'D:/Crops/', 'Crops', NULL);
             INSERT INTO AgLibraryFolder VALUES (2, 'f', NULL, '', 1);
             INSERT INTO AgLibraryFile VALUES (10, 'a', 'frame', 'tif', 2);
             INSERT INTO Adobe_images (id_local, id_global, rootFile, masterImage, copyName,
                 rating, pick, fileWidth, fileHeight, orientation)
                 VALUES (100, 'i', 10, NULL, NULL, 0.0, 0.0, 4.0, 3.0, 'AB');
             INSERT INTO Adobe_images (id_local, id_global, rootFile, masterImage, copyName,
                 rating, pick, fileWidth, fileHeight, orientation)
                 VALUES (101, 'j', 10, 100, 'Turned', 0.0, 0.0, 4.0, 3.0, 'AB');
             INSERT INTO AgLibraryFolderStack VALUES (1, 's', 0);
             INSERT INTO AgLibraryFolderStackImage VALUES (1, 0, 100, '1.0', 1);
             INSERT INTO AgLibraryFolderStackImage VALUES (2, 0, 101, '2.0', 1);",
        )
        .unwrap();
        let insert = "INSERT INTO Adobe_imageDevelopSettings (image, text, processVersion, \
                      hasDevelopAdjustmentsEx) VALUES (?1, ?2, '15.4', 1.0)";
        let master = "s = { Exposure2012 = 0.5, CropLeft = 0.25, CropRight = 0.75, \
                      CropConstrainAspectRatio = false }";
        let copy = "s = { Exposure2012 = -0.5, CropLeft = 0.2, CropTop = 0.2, \
                    CropRight = 0.8, CropBottom = 0.8, CropAngle = 2, \
                    CropConstrainAspectRatio = true }";
        db.execute(insert, rusqlite::params![100, master]).unwrap();
        db.execute(insert, rusqlite::params![101, copy]).unwrap();
        drop(db);
        let options = Options {
            roots: vec![("D:/Crops".into(), here.clone())],
            library: dir.join("library").join("library.sqlite"),
            ..Options::default()
        };
        Setup {
            dir,
            catalog,
            here,
            options,
        }
    }

    /// A file size past the floats is no size: SQLite keeps `1e999` as
    /// infinity (and `NaN` as nothing), and a crop laid over it would
    /// not be a number.
    #[test]
    fn a_catalog_size_that_is_not_finite_is_no_size() {
        let s = cropped_shoot("inf-size");
        let db = Connection::open(&s.catalog).unwrap();
        db.execute(
            "UPDATE Adobe_images SET fileWidth = 1e999 WHERE id_local = 100",
            [],
        )
        .unwrap();
        drop(db);
        let catalog = read(&s.catalog).unwrap();
        let size = |id: i64| {
            catalog
                .images
                .iter()
                .find(|i| i.id == id)
                .unwrap()
                .shape
                .size
        };
        assert_eq!(size(100), None);
        assert_eq!(size(101), Some((4.0, 3.0)));
        drop(catalog);
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    /// A crop that does not read, by a key that is no number or by
    /// edges so far out the placing runs past the floats, is not
    /// carried and says so; the geometry is left as it was.
    #[test]
    fn a_crop_that_does_not_read_is_not_carried_and_says_so() {
        let s = cropped_shoot("crop-unread");
        let frame = greycard_core::decode::stance_path(s.here.join("frame.tif")).ok();
        let shape = Shape {
            size: Some((4.0, 3.0)),
            orientation: Some("AB".into()),
            focal35: None,
        };
        for settings in [
            "s = { CropLeft = 0.25, CropAngle = nan }",
            "s = { CropLeft = 0.25, CropRight = inf }",
            "s = { CropTop = 0.1, CropBottom = \"wide\" }",
            "s = { CropLeft = 0, CropTop = 0, CropRight = 1e300, CropBottom = 0.9, \
             CropAngle = 5, CropConstrainAspectRatio = true }",
        ] {
            let mut edit = Edit::default();
            assert_eq!(
                crop_and_transform_onto(&mut edit, frame.as_ref(), settings, &shape, 0),
                (
                    Cropped::Not("its crop does not read".into()),
                    Transformed::None
                ),
                "{settings}"
            );
            assert_eq!(edit.geometry, Edit::default().geometry, "{settings}");
        }
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    /// A catalog of 300 by 200 frames, one a file, each named and with
    /// the develop settings given, written by an import: where it is,
    /// where its frames are, and the report. Large enough that a 5
    /// degree turn of the whole frame runs well past the edge.
    fn past_edge_shoot(
        what: &str,
        frames: &[(&str, String)],
    ) -> (greycard_core::testing::Scratch, PathBuf, Report) {
        let dir = scratch(&format!("lrcat-{what}"));
        let catalog = dir.join("Past.lrcat");
        let here = dir.join("photos");
        std::fs::create_dir_all(&here).unwrap();
        let (w, h) = (300u32, 200u32);
        let data = vec![30_000u16; (w * h * 3) as usize];
        let db = empty_catalog(&catalog, "1504001");
        db.execute_batch(
            "ALTER TABLE Adobe_images ADD COLUMN fileWidth;
             ALTER TABLE Adobe_images ADD COLUMN fileHeight;
             ALTER TABLE Adobe_images ADD COLUMN orientation;
             INSERT INTO AgLibraryRootFolder VALUES (1, 'r', 'D:/Past/', 'Past', NULL);
             INSERT INTO AgLibraryFolder VALUES (2, 'f', NULL, '', 1);",
        )
        .unwrap();
        for (i, (name, settings)) in frames.iter().enumerate() {
            crate::fixture::write_frame_of(
                &here.join(format!("{name}.tif")),
                &crate::fixture::R5,
                w,
                h,
                &data,
            );
            let (file, image) = (10 + i as i64, 100 + i as i64);
            db.execute(
                "INSERT INTO AgLibraryFile VALUES (?1, ?2, ?3, 'tif', 2)",
                rusqlite::params![file, format!("f{i}"), name],
            )
            .unwrap();
            db.execute(
                "INSERT INTO Adobe_images (id_local, id_global, rootFile, masterImage, \
                 copyName, rating, pick, fileWidth, fileHeight, orientation) \
                 VALUES (?1, ?2, ?3, NULL, NULL, 0.0, 0.0, 300.0, 200.0, 'AB')",
                rusqlite::params![image, format!("i{i}"), file],
            )
            .unwrap();
            db.execute(
                "INSERT INTO Adobe_imageDevelopSettings (image, text, processVersion, \
                 hasDevelopAdjustmentsEx) VALUES (?1, ?2, '15.4', 1.0)",
                rusqlite::params![image, settings],
            )
            .unwrap();
        }
        drop(db);
        let options = Options {
            roots: vec![("D:/Past".into(), here.clone())],
            library: dir.join("library").join("library.sqlite"),
            write: true,
            ..Options::default()
        };
        let report = import(&catalog, &options).unwrap();
        (dir, here, report)
    }

    /// The written crops' line in the command's voice (after what the
    /// catalog holds, under the same word) and in the sheet's.
    fn crops_said(report: &Report) -> (Option<String>, Option<String>) {
        let line = report
            .lines()
            .into_iter()
            .rev()
            .find(|(word, _)| word == "crops")
            .map(|(_, said)| said);
        let shown = report
            .sheet(&|p| p.display().to_string())
            .details
            .into_iter()
            .find(|(_, said)| said.starts_with("crops: "))
            .map(|(_, said)| said);
        (line, shown)
    }

    /// Whether the frame `name` under `here` was given Past the edge.
    fn let_past(here: &Path, name: &str) -> bool {
        Sidecar::load_as_file(&here.join(format!("{name}.tif")))
            .unwrap()
            .unwrap()
            .current()
            .geometry
            .past_edge
    }

    /// A turned crop Lightroom let run past the picture's edge (no
    /// Constrain Crop) comes with Past the edge on, and the report says
    /// so in both voices; one it held there is drawn in, and one on the
    /// picture is carried as it was, neither of them counted with it.
    #[test]
    fn a_crop_let_past_the_edge_is_counted_and_said() {
        let whole = "CropLeft = 0, CropTop = 0, CropRight = 1, CropBottom = 1, CropAngle = 5";
        let (dir, here, report) = past_edge_shoot(
            "past-edge",
            &[
                (
                    "on",
                    "s = { Exposure2012 = 0.5, CropLeft = 0.25, CropRight = 0.75 }".into(),
                ),
                (
                    "in",
                    format!("s = {{ Exposure2012 = 0.5, {whole}, CropConstrainToWarp = 1 }}"),
                ),
                ("past", format!("s = {{ Exposure2012 = 0.5, {whole} }}")),
            ],
        );
        let w = report.written.as_ref().unwrap();
        assert_eq!(
            (w.crops, w.crops_drawn_in, w.crops_past_edge),
            (3, 1, 1),
            "{report}"
        );
        assert!(w.crops_not_carried.is_empty(), "{report}");
        let past = |name: &str| let_past(&here, name);
        assert_eq!((past("on"), past("in"), past("past")), (false, false, true));
        let (line, shown) = crops_said(&report);
        assert_eq!(
            line.as_deref(),
            Some(
                "3 carried, 1 of them drawn in to stay on the turned picture; \
                 1 reaches past the picture's edge"
            ),
            "{report}"
        );
        assert_eq!(
            shown.as_deref(),
            Some(
                "crops: 3 carried, 1 drawn in to stay on the turned picture; \
                 1 reaches past the picture's edge"
            )
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A Transform with no crop over it, which Lightroom shows with the
    /// blank it leaves in the frame, comes with Past the edge on:
    /// counted as past the edge and not as a crop carried, the crops
    /// line saying that alone.
    #[test]
    fn a_transform_with_no_crop_past_the_edge_is_counted_and_said() {
        let (dir, here, report) = past_edge_shoot(
            "past-edge-transform",
            &[(
                "turned",
                "s = { Exposure2012 = 0.5, PerspectiveRotate = 5 }".into(),
            )],
        );
        let w = report.written.as_ref().unwrap();
        assert_eq!(
            (w.crops, w.crops_drawn_in, w.crops_past_edge, w.transforms),
            (0, 0, 1, 1),
            "{report}"
        );
        assert!(w.crops_not_carried.is_empty(), "{report}");
        assert!(let_past(&here, "turned"));
        let (line, shown) = crops_said(&report);
        assert_eq!(
            line.as_deref(),
            Some("1 reaches past the picture's edge"),
            "{report}"
        );
        assert_eq!(
            shown.as_deref(),
            Some("crops: 1 reaches past the picture's edge")
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_write_carries_the_crop_and_the_stack() {
        let s = cropped_shoot("crop");
        let dry = import(&s.catalog, &s.options).unwrap();
        assert_eq!((dry.crops, dry.crops_found), (2, 2), "{dry}");
        assert_eq!((dry.stacks, dry.stacks_found), (1, 1));
        assert!(!dry.not_carried.contains_key("crop"));
        assert!(dry.to_string().contains("would be carried with its angle"));
        let report = import(&s.catalog, &writing(&s)).unwrap();
        let w = report.written.as_ref().unwrap();
        assert_eq!((w.crops, w.crops_drawn_in), (2, 0), "{report}");
        assert!(w.crops_not_carried.is_empty(), "{report}");
        assert_eq!((w.stacks, w.stacks_there), (1, 0), "{report}");

        // The master's: the middle half across, the whole height, no
        // turn, its shape free as Lightroom had it.
        let frame = s.here.join("frame.tif");
        let side = Sidecar::load_as_file(&frame).unwrap().unwrap();
        let g = &side.current().geometry;
        let c = g.crop.unwrap();
        let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(near(c.x, 0.25) && near(c.y, 0.0), "{c:?}");
        assert!(near(c.w, 0.5) && near(c.h, 1.0), "{c:?}");
        assert_eq!((g.turns, g.angle), (0, 0.0));
        assert_eq!(g.aspect, greycard_edit::geometry::Aspect::Free);
        assert_eq!(side.current().light.exposure, 0.5);
        // The copy's: turned 2 degrees, held to its shape, on the
        // picture.
        let v = &side.versions[0];
        let g = &v.line.current().geometry;
        assert_eq!(g.angle, 2.0);
        assert!(g.fits(&g.crop.unwrap(), 4.0, 3.0));
        assert!(matches!(
            g.aspect,
            greycard_edit::geometry::Aspect::Ratio { .. }
        ));

        // The stack: the master on top, the copy as its version, open
        // as Lightroom had it.
        let dir = stacks::dir_in(&collections::dir_beside(&s.options.library));
        let folder = stacks::read_folder(&dir, stacks::VERSION);
        assert_eq!(folder.list.len(), 1);
        let st = &folder.list[0];
        assert!(st.open);
        assert_eq!(st.refs.len(), 2);
        assert_eq!(st.refs[0].version, None);
        assert_eq!(st.refs[1].version.as_deref(), Some(v.id.as_str()));
        assert_eq!(
            st.refs[0].hint,
            collections::hint_of(&crate::key_path(&frame))
        );

        // Again: the stack is there, and no second one is made.
        let again = import(&s.catalog, &writing(&s)).unwrap();
        let w = again.written.unwrap();
        assert_eq!((w.stacks, w.stacks_there), (0, 1));
        assert_eq!(stacks::read_folder(&dir, stacks::VERSION).list.len(), 1);
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    /// A frame only cropped: Lightroom counts no develop adjustment on
    /// it (`hasDevelopAdjustmentsEx` -1, the crop's steps in its history)
    /// and keeps the crop in its settings. The crop is carried over the
    /// frame's start, and nothing else of the settings with it.
    #[test]
    fn a_frame_only_cropped_carries_its_crop_and_nothing_else() {
        let s = cropped_shoot("crop-only");
        let db = Connection::open(&s.catalog).unwrap();
        db.execute_batch(
            "DELETE FROM Adobe_images WHERE id_local = 101;
             DELETE FROM Adobe_imageDevelopSettings;
             INSERT INTO Adobe_imageDevelopSettings (image, text, processVersion,
                 hasDevelopAdjustmentsEx) VALUES (100, 's = { Exposure2012 = 0,
                 Temperature = 5800, CropLeft = 0.25, CropRight = 0.75,
                 CropConstrainAspectRatio = true }', '15.4', -1.0);
             INSERT INTO Adobe_libraryImageDevelopHistoryStep VALUES (1, 100, 'Import');
             INSERT INTO Adobe_libraryImageDevelopHistoryStep VALUES (2, 100, 'Crop Rectangle');",
        )
        .unwrap();
        drop(db);
        let dry = import(&s.catalog, &s.options).unwrap();
        assert_eq!(dry.with_edits, 0, "{dry}");
        assert_eq!((dry.crops, dry.crops_found), (1, 1), "{dry}");
        let report = import(&s.catalog, &writing(&s)).unwrap();
        let w = report.written.as_ref().unwrap();
        assert_eq!((w.sidecars, w.crops), (1, 1), "{report}");
        let frame = s.here.join("frame.tif");
        let side = Sidecar::load_as_file(&frame).unwrap().unwrap();
        let (start, _) = starting_edit(&frame);
        let c = side.current().geometry.crop.unwrap();
        let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(near(c.x, 0.25) && near(c.w, 0.5) && near(c.h, 1.0), "{c:?}");
        let mut rest = side.current().clone();
        rest.geometry = start.geometry.clone();
        assert_eq!(rest, start, "the settings not mapped");
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    /// A catalog's edit of an Adobe DNG of a measured body (a GFX's,
    /// its tag the body's own -0.01) lands where an import of the
    /// body's raw lands, at the same stops over the scene, whether it is
    /// laid over the frame's start (which carries the file's lift) or
    /// over an edit of ours made before the start had one.
    #[test]
    fn a_catalog_edit_of_a_measured_bodys_dng_lands_where_its_raw_does() {
        use greycard_edit::baseline::{file_lift, for_make_model};
        let (make, model, gfx) = ("FUJIFILM", "GFX100S II", "Fujifilm GFX 100S II");
        let body = for_make_model(make, model);
        let lift = file_lift(Some(-0.01), make, model);
        assert!(lift.is_some_and(|l| l < 0.0), "{lift:?}");
        let image = Image {
            id: 1,
            file: 1,
            root: 1,
            folder: "".into(),
            name: "a.dng".into(),
            master: None,
            copy_name: None,
            said: Default::default(),
            keywords: Vec::new(),
            rated: false,
            odd_label: None,
            develop: Some("s = { Exposure2012 = 0.5 }".into()),
            process: None,
            edited: true,
            shape: Default::default(),
            size: None,
            captured: None,
        };
        let stops = |base: &Edit, at: (f32, f32)| {
            let (edit, ..) = developed(&image, base, None, at, 0);
            let edit = edit.unwrap();
            body + edit.lift_stops() + edit.light.exposure
        };
        let raw = stops(
            &Edit::default(),
            (lightroom::frame_offset(Some(gfx), None), 0.0),
        );
        let start = Edit {
            lift,
            ..Edit::default()
        };
        let at = (lightroom::frame_offset(Some(gfx), lift), start.lift_stops());
        let mut old = Edit::default();
        old.light.tone.contrast = 1.1;
        for base in [&start, &old] {
            let dng = stops(base, at);
            assert!((dng - raw).abs() < 1e-5, "{dng} against {raw}");
        }
    }

    /// A catalog's edit of a phone's DNG, and a RawTherapee profile's,
    /// is laid over the frame's start with its own render on: Lightroom's
    /// edit was made over Adobe's render of the same map and curve.
    #[test]
    fn a_phones_dng_is_imported_over_its_own_render() {
        use greycard_core::testing::own_render::{MapAt, own_render_dng};
        let dir = scratch("lrcat-own-render");
        let raw = dir.join("IMG_0001.DNG");
        std::fs::write(&raw, own_render_dng(MapAt::RawImage)).unwrap();
        assert!(
            FrameRead::of(&raw).starting.wants_own_render(),
            "the catalog's"
        );
        assert!(starting_edit(&raw).0.wants_own_render(), "RawTherapee's");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// [`cropped_shoot`] with every frame only cropped as `settings` hold
    /// (no develop adjustment to Lightroom), the master at `orientation`;
    /// with `copy`, the copy cropped alone and the master not at all.
    fn crop_only_shoot(what: &str, orientation: &str, settings: &str, copy: bool) -> Setup {
        let s = cropped_shoot(what);
        let db = Connection::open(&s.catalog).unwrap();
        db.execute_batch("DELETE FROM Adobe_imageDevelopSettings;")
            .unwrap();
        db.execute(
            "UPDATE Adobe_images SET orientation = ?1 WHERE id_local = 100",
            [orientation],
        )
        .unwrap();
        let insert = "INSERT INTO Adobe_imageDevelopSettings (image, text, processVersion, \
                      hasDevelopAdjustmentsEx) VALUES (?1, ?2, '15.4', -1.0)";
        if copy {
            db.execute(insert, rusqlite::params![100, "s = { Exposure2012 = 0 }"])
                .unwrap();
            db.execute(insert, rusqlite::params![101, settings])
                .unwrap();
        } else {
            db.execute_batch("DELETE FROM Adobe_images WHERE id_local = 101;")
                .unwrap();
            db.execute(insert, rusqlite::params![100, settings])
                .unwrap();
        }
        drop(db);
        s
    }

    const HALF_ACROSS: &str = "s = { CropLeft = 0.25, CropRight = 0.75, \
                               CropConstrainAspectRatio = false }";

    /// A frame only cropped and turned in Lightroom: both carried.
    #[test]
    fn a_frame_only_cropped_and_turned_carries_both() {
        let s = crop_only_shoot("crop-only-turned", "BC", HALF_ACROSS, false);
        let dry = import(&s.catalog, &s.options).unwrap();
        assert_eq!((dry.with_edits, dry.crops), (0, 1), "{dry}");
        let report = import(&s.catalog, &writing(&s)).unwrap();
        let w = report.written.as_ref().unwrap();
        assert_eq!((w.crops, w.turned), (1, 1), "{report}");
        let side = Sidecar::load_as_file(&s.here.join("frame.tif"))
            .unwrap()
            .unwrap();
        let g = &side.current().geometry;
        assert!(g.crop.is_some());
        assert_ne!(g.turns, 0);
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    /// A frame only cropped and mirrored in Lightroom: no quarter turn
    /// undoes a mirror, so the crop is not carried, and says why.
    #[test]
    fn a_frame_only_cropped_and_mirrored_is_not_carried_and_says_so() {
        let s = crop_only_shoot("crop-only-mirrored", "BA", HALF_ACROSS, false);
        let dry = import(&s.catalog, &s.options).unwrap();
        assert_eq!((dry.crops, dry.flipped), (1, 1), "{dry}");
        let report = import(&s.catalog, &writing(&s)).unwrap();
        let w = report.written.as_ref().unwrap();
        assert_eq!((w.crops, w.flips), (0, 1), "{report}");
        assert_eq!(
            w.crops_not_carried
                .get("Lightroom's orientation mirrors the frame"),
            Some(&1),
            "{report}"
        );
        let frame = s.here.join("frame.tif");
        if let Some(side) = Sidecar::load_as_file(&frame).unwrap() {
            assert!(side.current().geometry.crop.is_none());
        }
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    /// A virtual copy only cropped: its version carries the crop, the
    /// master, uncropped, none.
    #[test]
    fn a_virtual_copy_only_cropped_carries_its_crop_on_its_version() {
        let s = crop_only_shoot("crop-only-copy", "AB", HALF_ACROSS, true);
        let dry = import(&s.catalog, &s.options).unwrap();
        assert_eq!((dry.with_edits, dry.crops), (0, 1), "{dry}");
        let report = import(&s.catalog, &writing(&s)).unwrap();
        assert_eq!(report.written.as_ref().unwrap().crops, 1, "{report}");
        let side = Sidecar::load_as_file(&s.here.join("frame.tif"))
            .unwrap()
            .unwrap();
        assert!(side.current().geometry.crop.is_none());
        let c = side.versions[0].line.current().geometry.crop.unwrap();
        assert!(
            (c.x - 0.25).abs() < 1e-4 && (c.w - 0.5).abs() < 1e-4,
            "{c:?}"
        );
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    /// A frame only cropped whose settings hold an Upright under the
    /// crop: the write lays both, and the dry run counts both.
    #[test]
    fn a_frame_only_cropped_over_an_upright_is_counted_as_written() {
        let settings = format!("s = {{ {GUIDED_AND_CROPPED} }}");
        let s = crop_only_shoot("crop-only-upright", "AB", &settings, false);
        let dry = import(&s.catalog, &s.options).unwrap();
        assert_eq!(
            (dry.crops, dry.transforms, dry.transforms_found),
            (1, 1, 1),
            "{dry}"
        );
        assert!(
            !dry.not_carried
                .keys()
                .any(|k| lightroom::transform::is_transform_key(k)),
            "{dry}"
        );
        let report = import(&s.catalog, &writing(&s)).unwrap();
        let w = report.written.as_ref().unwrap();
        assert_eq!((w.crops, w.transforms), (1, 1), "{report}");
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    /// A Guided Upright as a catalog keeps one (the transform Lightroom
    /// solved beside the mode), and the crop drawn over it.
    const GUIDED_AND_CROPPED: &str = "PerspectiveUpright = 5, UprightTransformCount = 6, \
        UprightTransform_5 = \"0.982027449,-0.006066586,-0.001837159,-0.011802760,\
        0.985133847,0.000019972,-0.021299288,-0.015043209,1.000000000\", \
        CropLeft = 0.185894, CropTop = 0.041166, CropRight = 0.803458, \
        CropBottom = 0.967512, CropConstrainAspectRatio = false";

    #[test]
    fn a_write_carries_an_upright_and_the_crop_drawn_over_it() {
        let s = cropped_shoot("upright");
        // The master under the Upright and its crop; the copy the same
        // with the picture drawn out across to 2.6 times, further
        // than the Stretch slider reaches.
        let upright = GUIDED_AND_CROPPED;
        let past = upright.replace("\"0.982027449,", "\"2.600000000,");
        assert_ne!(past, upright);
        let db = Connection::open(&s.catalog).unwrap();
        let set = "UPDATE Adobe_imageDevelopSettings SET text = ?2 WHERE image = ?1";
        let master = format!("s = {{ Exposure2012 = 0.5, PerspectiveScale = 100, {upright} }}");
        let copy = format!("s = {{ Exposure2012 = -0.5, PerspectiveScale = 100, {past} }}");
        db.execute(set, rusqlite::params![100, master]).unwrap();
        db.execute(set, rusqlite::params![101, copy]).unwrap();
        drop(db);

        let dry = import(&s.catalog, &s.options).unwrap();
        assert_eq!((dry.transforms, dry.transforms_found), (1, 1), "{dry}");
        assert_eq!((dry.crops, dry.crops_found), (2, 2), "{dry}");
        // The copy's Upright is named; the master's is not, being
        // carried.
        assert_eq!(dry.not_carried.get("PerspectiveUpright"), Some(&1), "{dry}");
        assert!(
            dry.to_string()
                .contains("would be carried as a turn, tilts, a stretch, and a shear"),
            "{dry}"
        );

        let report = import(&s.catalog, &writing(&s)).unwrap();
        let w = report.written.as_ref().unwrap();
        assert_eq!((w.crops, w.crops_drawn_in), (2, 0), "{report}");
        assert_eq!(w.transforms, 1, "{report}");
        assert_eq!(
            w.transforms_not_carried,
            BTreeMap::from([(
                "its Transform is past what the sliders reach".to_string(),
                1
            )]),
            "{report}"
        );
        assert!(
            report
                .to_string()
                .contains("1 carried as a turn, tilts, a stretch, and a shear"),
            "{report}"
        );

        // The master's: turned and tilted a little, as the transform
        // does, its crop a rectangle of that plane, on the picture. The
        // stretch and the shear it also asks (-0.0016 percent and
        // -0.026 degrees) move no corner of this frame, four pixels
        // wide, by half a pixel, and are none.
        let frame = s.here.join("frame.tif");
        let side = Sidecar::load_as_file(&frame).unwrap().unwrap();
        let g = &side.current().geometry;
        let near = |a: f32, b: f32, by: f32| (a - b).abs() < by;
        assert!(g.keystoned() && !g.skewed(), "{g:?}");
        assert!(
            near(g.vertical, -0.438, 0.001) && near(g.horizontal, 0.622, 0.001),
            "{g:?}"
        );
        assert!(near(g.angle, 0.080, 0.001), "{g:?}");
        let c = g.crop.unwrap();
        assert!(g.fits(&c, 4.0, 3.0), "{g:?}");
        assert!(near(c.x, 0.194, 0.002) && near(c.w, 0.611, 0.002), "{c:?}");
        assert!(near(c.y, 0.050, 0.002) && near(c.h, 0.916, 0.002), "{c:?}");
        assert_eq!(side.current().light.exposure, 0.5);
        // The copy's: the crop laid as with no Upright, no tilt and no
        // stretch.
        let g = &side.versions[0].line.current().geometry;
        assert!(!g.keystoned() && !g.skewed() && g.angle == 0.0, "{g:?}");
        let c = g.crop.unwrap();
        assert!(
            near(c.x, 0.185894, 1e-4) && near(c.w, 0.617564, 1e-4),
            "{c:?}"
        );
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    #[test]
    fn a_frame_mirrored_in_lightroom_is_counted_alike_dry_and_written() {
        let s = cropped_shoot("upright-mirrored");
        // The same Upright on both; the copy mirrored in Lightroom,
        // which no quarter turn of ours carries.
        let db = Connection::open(&s.catalog).unwrap();
        let set = "UPDATE Adobe_imageDevelopSettings SET text = ?2 WHERE image = ?1";
        let settings = format!("s = {{ {GUIDED_AND_CROPPED} }}");
        db.execute(set, rusqlite::params![100, settings]).unwrap();
        db.execute(set, rusqlite::params![101, settings]).unwrap();
        db.execute(
            "UPDATE Adobe_images SET orientation = 'BA' WHERE id_local = 101",
            [],
        )
        .unwrap();
        drop(db);

        let dry = import(&s.catalog, &s.options).unwrap();
        assert_eq!(dry.transforms, 1, "{dry}");
        assert_eq!(dry.not_carried.get("PerspectiveUpright"), Some(&1), "{dry}");
        let report = import(&s.catalog, &writing(&s)).unwrap();
        let w = report.written.as_ref().unwrap();
        assert_eq!(w.transforms, dry.transforms, "{report}");
        assert_eq!(
            w.transforms_not_carried,
            BTreeMap::from([("Lightroom's orientation mirrors the frame".to_string(), 1)]),
            "{report}"
        );
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    #[test]
    fn the_edit_read_for_a_frame_names_a_transform_only_where_it_is_not_carried() {
        let s = cropped_shoot("upright-read");
        let frame = s.here.join("frame.tif");
        let upright = GUIDED_AND_CROPPED;
        let near = |a: f32, b: f32, by: f32| (a - b).abs() < by;
        let shape = Shape {
            size: Some((4.0, 3.0)),
            orientation: Some("AB".into()),
            focal35: None,
        };
        // The Upright carried, and not named.
        let carried = format!("s = {{ PerspectiveScale = 100, {upright} }}");
        let read = imported_edit(&frame, &carried, Some(&shape)).unwrap();
        assert!(read.edit.geometry.keystoned());
        assert!(!read.unmapped.iter().any(|n| n == "PerspectiveUpright"));
        // An Aspect over it is a stretch, carried with it: neither
        // named. The frame here is four pixels wide, where 20 percent
        // moves no corner by half a pixel and is none, so the number
        // is read off one of a size it shows on.
        let stretched = format!("s = {{ PerspectiveAspect = 100, {upright} }}");
        let read = imported_edit(&frame, &stretched, Some(&shape)).unwrap();
        assert!(read.edit.geometry.keystoned());
        assert!(!read.unmapped.iter().any(|n| n.starts_with("Perspective")));
        let big = Shape {
            size: Some((4000.0, 3000.0)),
            ..shape.clone()
        };
        let stance = greycard_core::decode::Stance {
            orientation: greycard_core::raw::Orientation::Normal,
            size: Some((4000, 3000)),
            mosaic: None,
        };
        let mut edit = Edit::default();
        crop_and_transform_onto(&mut edit, Some(&stance), &stretched, &big, 0);
        let g = &edit.geometry;
        assert!(g.keystoned() && near(g.stretch, -20.0, 0.1), "{g:?}");
        // One past the Stretch slider's end is not carried, and named.
        let past = upright.replace("\"0.982027449,", "\"2.600000000,");
        let past = format!("s = {{ PerspectiveScale = 100, {past} }}");
        let read = imported_edit(&frame, &past, Some(&shape)).unwrap();
        let g = &read.edit.geometry;
        assert!(!g.keystoned() && !g.skewed(), "{g:?}");
        assert!(read.unmapped.iter().any(|n| n == "PerspectiveUpright"));
        // A tilt is by the focal length Lightroom has for the file, and
        // with none to go by it is not carried on a guess.
        let tilted = format!("s = {{ PerspectiveVertical = 10, {upright} }}");
        let read = imported_edit(&frame, &tilted, Some(&shape)).unwrap();
        assert!(!read.edit.geometry.keystoned());
        assert!(read.unmapped.iter().any(|n| n == "PerspectiveVertical"));
        let film = Shape {
            focal35: Some(28.0),
            ..shape.clone()
        };
        let read = imported_edit(&frame, &tilted, Some(&film)).unwrap();
        assert!(read.edit.geometry.keystoned());
        assert!(!read.unmapped.iter().any(|n| n.starts_with("Perspective")));
        // A Scale over the Upright is carried with it, neither named:
        // the same turn and perspective, the crop the smaller by the
        // scale.
        let scaled = format!("s = {{ PerspectiveScale = 114, {upright} }}");
        let read = imported_edit(&frame, &scaled, Some(&shape)).unwrap();
        let g = &read.edit.geometry;
        assert!(
            near(g.vertical, -0.438, 0.001) && near(g.angle, 0.080, 0.001),
            "{g:?}"
        );
        assert!(!g.skewed(), "{g:?}");
        assert!(near(g.crop.unwrap().w, 0.6109 / 1.14, 0.0005), "{g:?}");
        assert!(!read.unmapped.iter().any(|n| n.starts_with("Perspective")));
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    #[test]
    fn an_upright_with_no_crop_is_carried_with_the_frame_lightroom_showed() {
        let s = cropped_shoot("upright-alone");
        let db = Connection::open(&s.catalog).unwrap();
        let set = "UPDATE Adobe_imageDevelopSettings SET text = ?2 WHERE image = ?1";
        // Auto, with every mode's transform kept as Lightroom keeps
        // them once it has solved one: the mode in force is taken.
        let auto = "s = { PerspectiveUpright = 1, \
            UprightTransform_0 = \"1,0,0,0,1,0,0,0,1\", \
            UprightTransform_1 = \"1.018988782,-0.007759423,-0.004934913,0.019090474,\
            1.019980469,-0.018844329,0.000124045,0.001367346,1.000000000\", \
            UprightTransform_5 = \"1,0,0,0,1,0,0,0,1\" }";
        // A mode with no transform kept, as settings synced onto a
        // frame Lightroom has not solved it for.
        let unsolved = "s = { PerspectiveUpright = 4, UprightTransformCount = 6 }";
        db.execute(set, rusqlite::params![100, auto]).unwrap();
        db.execute(set, rusqlite::params![101, unsolved]).unwrap();
        drop(db);
        let dry = import(&s.catalog, &s.options).unwrap();
        assert_eq!((dry.transforms, dry.crops), (1, 0), "{dry}");
        assert_eq!(dry.not_carried.get("PerspectiveUpright"), Some(&1), "{dry}");
        let report = import(&s.catalog, &writing(&s)).unwrap();
        let w = report.written.as_ref().unwrap();
        assert_eq!((w.transforms, w.crops), (1, 0), "{report}");
        assert_eq!(
            w.transforms_not_carried,
            BTreeMap::from([("Lightroom kept no transform for its Upright".to_string(), 1)]),
            "{report}"
        );
        let side = Sidecar::load_as_file(&s.here.join("frame.tif"))
            .unwrap()
            .unwrap();
        // This Upright fills its frame from the picture, no blank
        // beside it, so the frame is the crop; Lightroom's settings
        // held none, and none is counted.
        let g = &side.current().geometry;
        let c = g.crop.unwrap();
        assert!(g.angle != 0.0 && g.fits(&c, 4.0, 3.0), "{g:?}");
        assert!(
            (c.w - 0.982).abs() < 0.002 && (c.x - 0.0087).abs() < 0.002,
            "{g:?}"
        );
        let g = &side.versions[0].line.current().geometry;
        assert_eq!(*g, greycard_edit::geometry::Geometry::default());
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    #[test]
    fn a_lens_rule_takes_the_name_the_index_reads_off_the_catalog_s_file() {
        // Lightroom spells the lens one way, the file's reading another:
        // the rule goes by the reading, which is the index's.
        let s = cropped_shoot("lens-rule");
        let db = Connection::open(&s.catalog).unwrap();
        db.execute_batch(
            "CREATE TABLE AgHarvestedExifMetadata (id_local INTEGER PRIMARY KEY, image,
                 cameraModelRef, lensRef);
             CREATE TABLE AgInternedExifCameraModel (id_local INTEGER PRIMARY KEY, value);
             CREATE TABLE AgInternedExifLens (id_local INTEGER PRIMARY KEY, value);
             INSERT INTO AgInternedExifCameraModel VALUES (1, 'Canon EOS R5');
             INSERT INTO AgInternedExifLens VALUES (1, 'RF35mm F1.4L VCM');
             INSERT INTO AgHarvestedExifMetadata VALUES (1, 100, 1, 1);
             INSERT INTO AgLibraryCollection VALUES (20, 'com.adobe.ag.library.smart_collection',
                 'The 35', NULL, 0.0);
             INSERT INTO AgLibraryCollectionContent (collection, content, owningModule)
                 VALUES (20, 's = { { criteria = \"lens\", operation = \"==\",
                 value = \"RF35mm F1.4L VCM\", }, combine = \"intersect\", }',
                 'ag.library.smart_collection');",
        )
        .unwrap();
        drop(db);
        let report = import(&s.catalog, &s.options).unwrap();
        assert_eq!(
            report.smart,
            vec![(
                "Crops/The 35".to_string(),
                "lens=\"RF 35mm F1.4L VCM\"".to_string()
            )],
            "{report}"
        );
        assert_eq!((report.exif_rules, report.exif_rules_skipped), (1, 0));
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    /// Two raws their camera rated 3, labeled in Lightroom: one the
    /// catalog never rated (a NULL), one it rated none (a 0). The first
    /// `.gcd` of the one takes the camera's stars, as an open would; the
    /// other keeps the catalog's 0.
    #[test]
    fn a_catalog_silent_on_the_rating_leaves_the_camera_s_stars() {
        use crate::fixture::{Rated, camera_packet, write_rated_dng};
        let dir = scratch("lrcat-camera-stars");
        let catalog = dir.join("Stars.lrcat");
        let here = dir.join("photos");
        let shoot = here.join("shoot");
        std::fs::create_dir_all(&shoot).unwrap();
        let three = camera_packet("3");
        let rated = Rated {
            packet: Some(&three),
            tag: None,
        };
        for name in ["IMG_0001.DNG", "IMG_0002.DNG"] {
            write_rated_dng(&shoot.join(name), (320, 240), &rated);
        }
        let db = empty_catalog(&catalog, "1504001");
        db.execute_batch(
            "INSERT INTO AgLibraryRootFolder VALUES (1, 'r', 'D:/Shoots/', 'Shoots', NULL);
             INSERT INTO AgLibraryFolder VALUES (2, 'f', NULL, 'shoot/', 1);
             INSERT INTO AgLibraryFile VALUES (10, 'a', 'IMG_0001', 'DNG', 2);
             INSERT INTO AgLibraryFile VALUES (11, 'b', 'IMG_0002', 'DNG', 2);
             INSERT INTO Adobe_images VALUES (100, 'i', 10, NULL, NULL, NULL, 0.0, 'Red');
             INSERT INTO Adobe_images VALUES (101, 'j', 11, NULL, NULL, 0.0, 0.0, 'Red');",
        )
        .unwrap();
        drop(db);
        let options = Options {
            roots: vec![("D:/Shoots".into(), here.clone())],
            library: dir.join("library").join("library.sqlite"),
            write: true,
            ..Options::default()
        };
        let report = import(&catalog, &options).unwrap();
        assert_eq!(report.written.as_ref().unwrap().sidecars, 2, "{report}");
        let meta = |name: &str| {
            Sidecar::load_as_file(&shoot.join(name))
                .unwrap()
                .unwrap()
                .meta
        };
        let (silent, none) = (meta("IMG_0001.DNG"), meta("IMG_0002.DNG"));
        greycard_core::testing::remove_dir_retry(&dir);
        assert_eq!((silent.rating, silent.label), (3, Label::Red), "a NULL");
        assert_eq!((none.rating, none.label), (0, Label::Red), "a 0");
    }

    /// The import applies the body's offset where the user takes it:
    /// a GFX 100S II frame at Lightroom's Exposure 0 and its virtual
    /// copy both land at the body's offset in the sidecar, a second
    /// import leaves them there rather than adding it again, and a
    /// frame of another body and a picture land at zero.
    #[test]
    fn a_body_s_offset_is_written_once_and_only_for_that_body() {
        use crate::fixture::write_mosaic_dng_for;
        let gfx = "Fujifilm GFX 100S II";
        let want = lightroom::body_offset(Some(gfx));
        assert!(want < -0.1, "the GFX takes an offset: {want}");
        let dir = scratch("lrcat-body-offset");
        let catalog = dir.join("Offsets.lrcat");
        let here = dir.join("photos");
        let shoot = here.join("shoot");
        std::fs::create_dir_all(&shoot).unwrap();
        write_mosaic_dng_for(
            &shoot.join("DSCF0001.DNG"),
            "RGGB",
            "Fujifilm",
            "GFX 100S II",
        );
        write_mosaic_dng_for(&shoot.join("IMG_0002.DNG"), "RGGB", "Other", "Body");
        std::fs::write(shoot.join("IMG_0003.jpg"), b"not a picture either").unwrap();
        let db = empty_catalog(&catalog, "1504001");
        db.execute_batch(
            "INSERT INTO AgLibraryRootFolder VALUES (1, 'r', 'D:/Shoots/', 'Shoots', NULL);
             INSERT INTO AgLibraryFolder VALUES (2, 'f', NULL, 'shoot/', 1);
             INSERT INTO AgLibraryFile VALUES (10, 'a', 'DSCF0001', 'DNG', 2);
             INSERT INTO AgLibraryFile VALUES (11, 'b', 'IMG_0002', 'DNG', 2);
             INSERT INTO AgLibraryFile VALUES (12, 'c', 'IMG_0003', 'jpg', 2);
             INSERT INTO Adobe_images VALUES (100, 'i', 10, NULL, NULL, 0.0, 0.0, '');
             INSERT INTO Adobe_images VALUES (101, 'j', 11, NULL, NULL, 0.0, 0.0, '');
             INSERT INTO Adobe_images VALUES (102, 'k', 12, NULL, NULL, 0.0, 0.0, '');
             INSERT INTO Adobe_images VALUES (103, 'l', 10, 100, 'Mono', 0.0, 0.0, '');
             INSERT INTO Adobe_libraryImageDevelopHistoryStep VALUES (1, 100, 'Import');
             INSERT INTO Adobe_libraryImageDevelopHistoryStep VALUES (2, 101, 'Import');
             INSERT INTO Adobe_libraryImageDevelopHistoryStep VALUES (3, 102, 'Import');
             INSERT INTO Adobe_libraryImageDevelopHistoryStep VALUES (4, 103, 'Import');",
        )
        .unwrap();
        let insert = "INSERT INTO Adobe_imageDevelopSettings (image, text, processVersion, \
                      hasDevelopAdjustmentsEx) VALUES (?1, ?2, '15.4', 1.0)";
        for image in [100, 101, 102, 103] {
            db.execute(insert, rusqlite::params![image, develop_at(0.0)])
                .unwrap();
        }
        drop(db);
        let options = Options {
            roots: vec![("D:/Shoots".into(), here.clone())],
            library: dir.join("library").join("library.sqlite"),
            write: true,
            ..Options::default()
        };
        let exposures = || {
            let read = |name: &str| {
                Sidecar::load_as_file(&shoot.join(name))
                    .unwrap()
                    .unwrap_or_else(|| panic!("a sidecar for {name}"))
            };
            let a = read("DSCF0001.DNG");
            (
                a.current().light.exposure,
                a.versions[0].line.current().light.exposure,
                read("IMG_0002.DNG").current().light.exposure,
                read("IMG_0003.jpg").current().light.exposure,
            )
        };
        let report = import(&catalog, &options).unwrap();
        assert_eq!(report.written.as_ref().unwrap().sidecars, 3, "{report}");
        let (frame, copy, other, picture) = exposures();
        assert!((frame - want).abs() < 1e-6, "the GFX frame: {frame}");
        assert!((copy - want).abs() < 1e-6, "its copy: {copy}");
        assert_eq!(other, 0.0, "another body takes none");
        assert_eq!(picture, 0.0, "a picture takes none");
        // Again, forced so the frames go through the mapping again
        // rather than being skipped as imported already: the offset is
        // of the settings, not added to what the sidecar holds, so the
        // same edit comes out and nothing needs writing.
        let forced = Options {
            force: true,
            ..options.clone()
        };
        let again = import(&catalog, &forced).unwrap();
        let w = again.written.as_ref().unwrap();
        assert_eq!((w.left_alone, w.sidecars), (0, 0), "{again}");
        assert!(w.failed.is_empty(), "{again}");
        assert_eq!(exposures(), (frame, copy, other, picture));
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn imported_edit_carries_the_crop_given_the_catalog_s_shape() {
        let s = cropped_shoot("imported-edit");
        let frame = s.here.join("frame.tif");
        let settings = "s = { CropLeft = 0.25, CropRight = 0.75 }";
        let shape = Shape {
            size: Some((4.0, 3.0)),
            orientation: Some("AB".into()),
            focal35: None,
        };
        let FrameEdit { edit, unmapped, .. } =
            imported_edit(&frame, settings, Some(&shape)).unwrap();
        assert!(edit.geometry.crop.is_some());
        assert!(!unmapped.iter().any(|n| n == "crop"));
        // Without the shape, left off and named, for a caller that cuts
        // it itself.
        let FrameEdit { edit, unmapped, .. } = imported_edit(&frame, settings, None).unwrap();
        assert!(edit.geometry.crop.is_none());
        assert!(unmapped.iter().any(|n| n == "crop"));
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    #[test]
    fn a_crop_on_a_file_that_says_no_size_is_counted_not_carried() {
        // The shoot's files are not raws: no size, no crop.
        let s = setup("crop-no-size");
        let report = import(&s.catalog, &writing(&s)).unwrap();
        let w = report.written.unwrap();
        assert_eq!(w.crops, 0);
        assert_eq!(w.crops_not_carried.get("its file says no size"), Some(&2));
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    #[test]
    fn a_root_not_mapped_is_found_beside_the_catalog_or_under_a_library_root() {
        // The shoot's root is named Shoots: a folder of that name beside
        // the catalog.
        let s = setup("near");
        let beside = s.dir.join("Shoots");
        std::fs::rename(&s.here, &beside).unwrap();
        let none = Options {
            roots: Vec::new(),
            ..s.options.clone()
        };
        let r = import(&s.catalog, &none).unwrap();
        assert_eq!(r.roots[0].how, Found::BesideCatalog, "{r}");
        assert_eq!(r.roots[0].local.as_deref(), Some(beside.as_path()));
        assert!(r.roots[0].confirmed);
        assert!(r.to_string().contains("found beside the catalog"), "{r}");
        // Under a root of the library, two folders down.
        let library_root = s.dir.join("archive");
        let deep = library_root.join("2026").join("Shoots");
        std::fs::create_dir_all(deep.parent().unwrap()).unwrap();
        std::fs::rename(&beside, &deep).unwrap();
        Roots::edit(&Roots::path_beside(&s.options.library), |l| {
            l.add(&library_root).unwrap();
        })
        .unwrap();
        let r = import(&s.catalog, &none).unwrap();
        assert!(matches!(r.roots[0].how, Found::UnderRoot(_)), "{r}");
        assert!(r.roots[0].confirmed);
        assert_eq!(r.found, 3);
        // A folder of the name holding none of its files is passed over.
        let decoy = s.dir.join("Shoots");
        std::fs::create_dir_all(&decoy).unwrap();
        let r = import(&s.catalog, &none).unwrap();
        assert!(matches!(r.roots[0].how, Found::UnderRoot(_)), "{r}");
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    #[test]
    fn a_guess_takes_the_folder_holding_the_root_s_files_not_the_first_of_its_name() {
        // Two folders named for the root under a library root: another
        // shoot's, the first in order, with one file of the same name;
        // and the shoot's own, with both its files there.
        let s = setup("decoy");
        let library_root = s.dir.join("archive");
        let decoy = library_root
            .join("2025-a")
            .join("Shoots")
            .join("2026/harbor");
        std::fs::create_dir_all(&decoy).unwrap();
        std::fs::write(decoy.join("IMG_0002.CR3"), "another shoot's").unwrap();
        let real = library_root.join("2026-b").join("Shoots");
        std::fs::create_dir_all(library_root.join("2026-b")).unwrap();
        std::fs::rename(&s.here, &real).unwrap();
        Roots::edit(&Roots::path_beside(&s.options.library), |l| {
            l.add(&library_root).unwrap();
        })
        .unwrap();
        let none = Options {
            roots: Vec::new(),
            ..s.options.clone()
        };
        let r = import(&s.catalog, &none).unwrap();
        let root = &r.roots[0];
        assert!(
            root.local
                .as_deref()
                .is_some_and(|l| l.ends_with("2026-b/Shoots")),
            "{r}"
        );
        assert!(matches!(root.how, Found::UnderRoot(_)));
        assert_eq!((root.checked, root.checked_found), (3, 2), "{r}");
        // The shoot's own folder gone: the other shoot's is no guess.
        greycard_core::testing::remove_dir_retry(&real);
        let r = import(&s.catalog, &none).unwrap();
        assert!(r.roots[0].local.is_none(), "{r}");
        assert!(!r.roots[0].confirmed);
        assert_eq!(r.found, 0);
        // It is said as the nearest, to be chosen by hand.
        let miss = r.roots[0].near_miss.as_ref().unwrap();
        assert!(miss.dir.ends_with("2025-a/Shoots"), "{miss:?}");
        assert_eq!((miss.there, miss.looked_for), (1, 3));
        let said = r.to_string();
        assert!(
            said.contains("holds 1 of 3 looked for; --root it to take it"),
            "{said}"
        );
        let shown = r.sheet(&|p| p.display().to_string()).details;
        assert!(
            shown
                .iter()
                .any(|(_, t)| t.ends_with("holds 1 of 3 looked for; choose it to take it")),
            "{shown:?}"
        );
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    #[test]
    fn a_guess_passes_over_files_of_the_root_s_names_at_other_sizes() {
        // The catalog keeps each file's size in its import hash: a
        // folder holding every name at another size is another shoot.
        let s = setup("sizes");
        let db = Connection::open(&s.catalog).unwrap();
        db.execute_batch("ALTER TABLE AgLibraryFile ADD COLUMN importHash;")
            .unwrap();
        for (id, name) in [
            (10, "IMG_0001.CR3"),
            (11, "IMG_0002.CR3"),
            (12, "IMG_0003.CR3"),
        ] {
            let size = format!("not a raw, {name}").len();
            db.execute(
                "UPDATE AgLibraryFile SET importHash = ?1 WHERE id_local = ?2",
                rusqlite::params![format!("800960509.71:{name}:{size}"), id],
            )
            .unwrap();
        }
        drop(db);
        let other = s.dir.join("Shoots").join("2026/harbor");
        std::fs::create_dir_all(&other).unwrap();
        for n in ["IMG_0001.CR3", "IMG_0002.CR3", "IMG_0003.CR3"] {
            std::fs::write(other.join(n), "another shoot's frame, longer").unwrap();
        }
        let none = Options {
            roots: Vec::new(),
            ..s.options.clone()
        };
        let r = import(&s.catalog, &none).unwrap();
        assert!(r.roots[0].local.is_none(), "{r}");
        // At their sizes, beside the catalog: taken.
        greycard_core::testing::remove_dir_retry(&s.dir.join("Shoots"));
        std::fs::rename(&s.here, s.dir.join("Shoots")).unwrap();
        let r = import(&s.catalog, &none).unwrap();
        assert_eq!(r.roots[0].how, Found::BesideCatalog, "{r}");
        assert_eq!(r.found, 3);
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    /// Frame `i` of [`plain_shoot`] on the disk, under `here`.
    fn plain_frame(here: &Path, i: i64) -> PathBuf {
        let path = here.join("2026").join(format!("f{i:04}.CR3"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, format!("not a raw, {i}")).unwrap();
        path
    }

    /// A catalog at `catalog` of `n` frames, `2026/f0001.CR3` on, under
    /// one root named `name` at `root_path` on the machine it came
    /// from; the files of those `on_disk` keeps written under `here`.
    fn plain_shoot(
        catalog: &Path,
        root_path: &str,
        name: &str,
        n: i64,
        here: &Path,
        on_disk: impl Fn(i64) -> bool,
    ) {
        std::fs::create_dir_all(catalog.parent().unwrap()).unwrap();
        std::fs::create_dir_all(here).unwrap();
        let db = empty_catalog(catalog, "1504001");
        db.execute(
            "INSERT INTO AgLibraryRootFolder VALUES (1, 'r', ?1, ?2, NULL)",
            rusqlite::params![root_path, name],
        )
        .unwrap();
        db.execute_batch("INSERT INTO AgLibraryFolder VALUES (2, 'f', NULL, '2026/', 1);")
            .unwrap();
        for i in 1..=n {
            db.execute(
                "INSERT INTO AgLibraryFile VALUES (?1, 'a', ?2, 'CR3', 2)",
                rusqlite::params![i, format!("f{i:04}")],
            )
            .unwrap();
            db.execute(
                "INSERT INTO Adobe_images VALUES (?1, 'i', ?2, NULL, NULL, 0.0, 0.0, '')",
                rusqlite::params![1000 + i, i],
            )
            .unwrap();
            if on_disk(i) {
                plain_frame(here, i);
            }
        }
    }

    fn plain_options(dir: &Path) -> Options {
        Options {
            library: dir.join("library").join("library.sqlite"),
            ..Options::default()
        }
    }

    #[test]
    fn a_root_holding_its_catalog_is_found_above_it() {
        // The catalog in a folder of its own inside the root, the
        // pictures in dated folders beside that one.
        let dir = scratch("lrcat-inside");
        let root = dir.join("Work");
        let catalog = root.join("Lightroom").join("Work.lrcat");
        plain_shoot(&catalog, "D:/Work/", "Work", 40, &root, |_| true);
        let options = plain_options(&dir);
        let r = import(&catalog, &options).unwrap();
        assert_eq!(r.roots[0].how, Found::BesideCatalog, "{r}");
        assert_eq!(r.roots[0].local.as_deref(), Some(root.as_path()), "{r}");
        assert!(r.roots[0].confirmed, "{r}");
        assert_eq!(r.found, 40);
        // Two folders down inside it.
        let deeper = root.join("catalogs").join("Lightroom");
        std::fs::create_dir_all(deeper.parent().unwrap()).unwrap();
        std::fs::rename(catalog.parent().unwrap(), &deeper).unwrap();
        let r = import(&deeper.join("Work.lrcat"), &options).unwrap();
        assert_eq!(r.roots[0].how, Found::BesideCatalog, "{r}");
        assert_eq!(r.roots[0].local.as_deref(), Some(root.as_path()), "{r}");
        assert!(r.roots[0].confirmed, "{r}");
        assert_eq!(r.found, 40);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_folder_of_the_root_s_name_above_the_catalog_without_its_files_is_not_taken() {
        let dir = scratch("lrcat-inside-not");
        let above = dir.join("Work");
        let catalog = above.join("Lightroom").join("Work.lrcat");
        plain_shoot(&catalog, "D:/Work/", "Work", 40, &above, |_| false);
        let options = plain_options(&dir);
        let r = import(&catalog, &options).unwrap();
        assert!(r.roots[0].local.is_none(), "{r}");
        assert_eq!(r.roots[0].how, Found::Not, "{r}");
        assert!(!r.roots[0].confirmed);
        assert!(r.roots[0].near_miss.is_none(), "{r}");
        assert_eq!(r.found, 0);
        // A few of its names there: said as the nearest, not taken.
        for i in 1..=5 {
            plain_frame(&above, i);
        }
        let r = import(&catalog, &options).unwrap();
        assert!(r.roots[0].local.is_none(), "{r}");
        assert!(!r.roots[0].confirmed);
        let miss = r.roots[0].near_miss.as_ref().unwrap();
        assert_eq!(miss.dir, above);
        assert!(miss.there > 0 && miss.there < miss.looked_for, "{miss:?}");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_root_where_the_catalog_says_is_taken_though_its_first_frames_are_gone() {
        // The root at the path the catalog names, its first shoot moved
        // away and the rest there.
        let dir = scratch("lrcat-early-gone");
        let here = dir.join("disk").join("Work");
        let catalog = dir.join("catalogs").join("Work.lrcat");
        let said = format!("{}/", here.display());
        plain_shoot(&catalog, &said, "Work", 40, &here, |i| i > 5);
        let options = plain_options(&dir);
        let r = import(&catalog, &options).unwrap();
        assert_eq!(r.roots[0].how, Found::AsCatalogSays, "{r}");
        assert_eq!(r.roots[0].local.as_deref(), Some(here.as_path()), "{r}");
        assert!(r.roots[0].confirmed, "{r}");
        assert_eq!((r.found, r.missing), (35, 5), "{r}");
        // Given by its name, alike.
        let given = Options {
            roots: vec![("Work".into(), here.clone())],
            ..options.clone()
        };
        let r = import(&catalog, &given).unwrap();
        assert_eq!(r.roots[0].how, Found::Given, "{r}");
        assert!(r.roots[0].confirmed, "{r}");
        // None of its files there: refused.
        greycard_core::testing::remove_dir_retry(&here.join("2026"));
        let r = import(&catalog, &options).unwrap();
        assert!(!r.roots[0].confirmed, "{r}");
        assert_eq!(r.found, 0);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_turn_in_lightroom_is_carried_on_every_frame_and_a_flip_is_counted() {
        let s = cropped_shoot("turns");
        let db = Connection::open(&s.catalog).unwrap();
        // The master turned right in Lightroom, its crop taken off; the
        // copy flipped there; a third file never developed, turned.
        crate::fixture::write_frame(&s.here.join("other.tif"), &crate::fixture::R5, 2);
        db.execute_batch(
            "UPDATE Adobe_images SET orientation = 'BC' WHERE id_local = 100;
             UPDATE Adobe_images SET orientation = 'BA' WHERE id_local = 101;
             UPDATE Adobe_imageDevelopSettings SET text = 's = { Exposure2012 = 0.5 }'
                 WHERE image = 100;
             INSERT INTO AgLibraryFile VALUES (11, 'b', 'other', 'tif', 2);
             INSERT INTO Adobe_images (id_local, id_global, rootFile, masterImage, copyName,
                 rating, pick, fileWidth, fileHeight, orientation)
                 VALUES (102, 'k', 11, NULL, NULL, 1.0, 0.0, 4.0, 3.0, 'DA');
             INSERT INTO Adobe_images (id_local, id_global, rootFile, masterImage, copyName,
                 rating, pick, fileWidth, fileHeight, orientation)
                 VALUES (103, 'l', 11, NULL, NULL, 0.0, 0.0, 4.0, 3.0, 'ZZ');",
        )
        .unwrap();
        drop(db);
        // The dry run says what it can without the files' tags: the
        // flip and the code it does not read.
        let dry = import(&s.catalog, &s.options).unwrap();
        assert_eq!((dry.oriented, dry.flipped, dry.flipped_found), (4, 1, 1));
        assert_eq!(dry.orientations_unread.get("ZZ"), Some(&1));
        let said = dry.to_string();
        assert!(said.contains("1 flipped there (1 found)"), "{said}");
        let report = import(&s.catalog, &writing(&s)).unwrap();
        let w = report.written.as_ref().unwrap();
        assert_eq!((w.turned, w.flips), (2, 1), "{report}");
        assert_eq!(w.orientations_unread.get("ZZ"), Some(&1), "{report}");
        assert_eq!(
            w.crops_not_carried
                .get("Lightroom's orientation mirrors the frame"),
            Some(&1),
            "{report}"
        );
        let side = Sidecar::load_as_file(&s.here.join("frame.tif"))
            .unwrap()
            .unwrap();
        assert_eq!(
            side.current().geometry.turns,
            3,
            "a quarter right is three of ours"
        );
        assert!(side.current().geometry.crop.is_none());
        assert_eq!(side.versions[0].line.current().geometry.turns, 0);
        // Never developed, turned left: one of ours, a state of its own.
        let other = Sidecar::load_as_file(&s.here.join("other.tif"))
            .unwrap()
            .unwrap();
        assert_eq!(other.current().geometry.turns, 1);
        assert_eq!(other.history.len(), 1);
        assert!(
            report.to_string().contains("2 turned in Lightroom"),
            "{report}"
        );
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    #[test]
    fn creations_are_left_out_when_asked() {
        let s = setup("creations");
        let options = Options {
            no_creations: true,
            ..writing(&s)
        };
        let report = import(&s.catalog, &options).unwrap();
        let names: Vec<&str> = report.collections.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["Harbor/Clients/Cover"]);
        assert_eq!(report.creations_left, ["Harbor/Album"]);
        assert!(report.to_string().contains("left out: Harbor/Album"));
        let folder = collections::read_folder(
            &collections::dir_beside(&s.options.library),
            collections::VERSION,
        );
        assert!(folder.list.iter().all(|c| c.name != "Album"));
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    #[test]
    fn progress_is_said_as_the_import_goes() {
        let s = setup("progress");
        let mut seen = Vec::new();
        import_with(&s.catalog, &writing(&s), &mut |p| seen.push(p)).unwrap();
        assert_eq!(seen.first(), Some(&Progress::Mapping { done: 1, of: 1 }));
        assert!(
            seen.contains(&Progress::Writing { done: 2, of: 2 }),
            "{seen:?}"
        );
        assert_eq!(seen.last(), Some(&Progress::Finishing));
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    /// A stop set while the roots are looked for ends a write before it
    /// writes anything, and nothing more is said.
    #[test]
    fn a_stop_ends_the_import_before_it_writes() {
        let s = setup("stopped");
        let before = tree(&s.dir);
        let stop = AtomicBool::new(false);
        let mut seen = Vec::new();
        let read = import_until(
            &s.catalog,
            &writing(&s),
            &mut |p| {
                seen.push(p);
                if matches!(p, Progress::Mapping { .. }) {
                    stop.store(true, Ordering::Relaxed);
                }
            },
            &stop,
        );
        assert!(matches!(read, Err(ImportError::Stopped)), "{read:?}");
        assert_eq!(seen, [Progress::Mapping { done: 1, of: 1 }]);
        assert_eq!(tree(&s.dir), before, "nothing written");
        // Set before it starts, it reads the catalog and goes no further.
        let mut heard = 0;
        let read = import_until(&s.catalog, &s.options, &mut |_| heard += 1, &stop);
        assert!(matches!(read, Err(ImportError::Stopped)), "{read:?}");
        assert_eq!(heard, 0);
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    /// Files under `dir` named as a save's temporary is (`.~NAME.*`, or
    /// `.NAME.*` as an older save named it): none once a write is done.
    fn temporaries(dir: &Path) -> Vec<PathBuf> {
        tree(dir)
            .into_keys()
            .filter(|p| {
                p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with('.'))
            })
            .collect()
    }

    /// A stop set once the write has begun is not heeded: the write goes
    /// to its end, every frame's sidecar whole and as a write never told
    /// to stop leaves it, no temporary left, and a write again over it
    /// changes no sidecar and fails none.
    #[test]
    fn a_stop_during_the_write_leaves_every_frame_whole() {
        let s = many_shoot("stop-writing", 12);
        let before = tree(&s.dir);
        let never = AtomicBool::new(false);
        import_until(&s.catalog, &writing(&s), &mut |_| {}, &never).unwrap();
        let unstopped = sidecars_under(&s);
        assert!(!unstopped.is_empty());
        put_back(&s.dir, &before);
        let stop = AtomicBool::new(false);
        let mut told = false;
        let report = import_until(
            &s.catalog,
            &writing(&s),
            &mut |p| {
                if matches!(p, Progress::Writing { done: 1, .. }) {
                    stop.store(true, Ordering::Relaxed);
                    told = true;
                }
            },
            &stop,
        )
        .unwrap();
        assert!(told, "stopped partway through the write");
        let w = report.written.as_ref().unwrap();
        assert!(w.failed.is_empty(), "{report}");
        assert_eq!(sidecars_under(&s), unstopped, "{report}");
        assert_eq!(temporaries(&s.dir), Vec::<PathBuf>::new());
        let written: BTreeMap<_, _> = tree(&s.here)
            .into_iter()
            .filter(|(p, _)| p.extension().is_some_and(|x| x == "gcd"))
            .collect();
        assert!(!written.is_empty());
        let again = import_until(&s.catalog, &writing(&s), &mut |_| {}, &never).unwrap();
        assert!(again.written.as_ref().unwrap().failed.is_empty(), "{again}");
        let rewritten: BTreeMap<_, _> = tree(&s.here)
            .into_iter()
            .filter(|(p, _)| p.extension().is_some_and(|x| x == "gcd"))
            .collect();
        assert_eq!(rewritten, written, "no sidecar changed by the write again");
        assert_eq!(temporaries(&s.dir), Vec::<PathBuf>::new());
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    /// A raw there when the look was made and gone by its write fails by
    /// name: no sidecar laid beside where it was, and the frames around
    /// it written.
    #[test]
    fn a_raw_gone_between_the_look_and_the_write_fails_by_name() {
        let s = many_shoot("gone-since", 6);
        let never = AtomicBool::new(false);
        let (dry, look) = import_from(&s.catalog, &s.options, None, &mut |_| {}, &never).unwrap();
        assert!(look.whole(), "{dry}");
        let raw = s.here.join("f0002.dng");
        std::fs::remove_file(&raw).unwrap();
        let (report, _) =
            import_from(&s.catalog, &writing(&s), Some(look), &mut |_| {}, &never).unwrap();
        let w = report.written.as_ref().unwrap();
        assert_eq!(
            w.failed.iter().map(|(p, _)| p).collect::<Vec<_>>(),
            [&raw],
            "{report}"
        );
        assert!(
            report.to_string().contains(&format!("{}:", raw.display())),
            "{report}"
        );
        assert_eq!(Sidecar::find(&raw), None);
        let stray: Vec<PathBuf> = tree(&s.dir)
            .into_keys()
            .filter(|p| {
                p.file_name()
                    .is_some_and(|n| n.to_string_lossy().contains("f0002"))
            })
            .collect();
        assert_eq!(stray, Vec::<PathBuf>::new(), "{report}");
        assert!(w.sidecars > 0, "{report}");
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    /// A catalog of `n` synthetic raws in one folder: every other frame
    /// developed with a crop, every third turned in Lightroom, every
    /// fourth with a virtual copy developed apart, every seventh not on
    /// the disk, and the fifth with a sidecar of its own already. One
    /// collection holds every image, the copies with them, and one stack
    /// the first two frames and the first copy.
    fn many_shoot(what: &str, n: i64) -> Setup {
        let dir = scratch(&format!("lrcat-{what}"));
        let catalog = dir.join("Many.lrcat");
        let here = dir.join("photos");
        std::fs::create_dir_all(&here).unwrap();
        let db = empty_catalog(&catalog, "1504001");
        db.execute_batch(
            "ALTER TABLE Adobe_images ADD COLUMN fileWidth;
             ALTER TABLE Adobe_images ADD COLUMN fileHeight;
             ALTER TABLE Adobe_images ADD COLUMN orientation;
             ALTER TABLE AgLibraryFolderStack ADD COLUMN collapsed;
             CREATE TABLE AgLibraryFolderStackImage (id_local INTEGER PRIMARY KEY,
                 collapsed, image, position, stack);
             INSERT INTO AgLibraryRootFolder VALUES (1, 'r', 'D:/Many/', 'Many', NULL);
             INSERT INTO AgLibraryFolder VALUES (2, 'f', NULL, '', 1);
             INSERT INTO AgLibraryCollection VALUES (1, 'com.adobe.ag.library.collection',
                 'All', NULL, 0.0);
             INSERT INTO AgLibraryFolderStack VALUES (1, 's', 0);",
        )
        .unwrap();
        let insert_settings = "INSERT INTO Adobe_imageDevelopSettings (image, text, \
                               processVersion, hasDevelopAdjustmentsEx) VALUES (?1, ?2, '15.4', 1.0)";
        let image = "INSERT INTO Adobe_images (id_local, id_global, rootFile, masterImage, \
                     copyName, rating, pick, fileWidth, fileHeight, orientation) \
                     VALUES (?1, 'i', ?2, ?3, ?4, ?5, 0.0, 24.0, 18.0, ?6)";
        let mut member = 0;
        let mut collect = |db: &Connection, id: i64| {
            member += 1;
            db.execute(
                "INSERT INTO AgLibraryCollectionImage VALUES (?1, 1, ?2, ?3)",
                rusqlite::params![member, id, format!("{member:06}")],
            )
            .unwrap();
        };
        for i in 1..=n {
            let name = format!("f{i:04}");
            if i % 7 != 0 {
                let raw = here.join(format!("{name}.dng"));
                crate::fixture::write_mosaic_dng_for(&raw, "RGGB", "Canon", "Canon EOS R5");
                // A length of its own, so each frame hashes apart.
                let mut file = std::fs::OpenOptions::new().append(true).open(&raw).unwrap();
                file.write_all(&vec![0; i as usize]).unwrap();
            }
            db.execute(
                "INSERT INTO AgLibraryFile VALUES (?1, 'a', ?2, 'dng', 2)",
                rusqlite::params![i, name],
            )
            .unwrap();
            let turned = if i % 3 == 0 { "BC" } else { "AB" };
            let id = 1000 + i;
            db.execute(
                image,
                rusqlite::params![id, i, None::<i64>, None::<String>, (i % 6) as f64, turned],
            )
            .unwrap();
            collect(&db, id);
            if i % 2 == 0 {
                db.execute(insert_settings, rusqlite::params![id, DEVELOP])
                    .unwrap();
            }
            if i % 4 == 0 {
                let copy = 100_000 + i;
                db.execute(image, rusqlite::params![copy, i, id, "Warm", 1.0, turned])
                    .unwrap();
                db.execute(insert_settings, rusqlite::params![copy, develop_at(-0.5)])
                    .unwrap();
                collect(&db, copy);
            }
        }
        db.execute_batch(
            "INSERT INTO AgLibraryFolderStackImage VALUES (1, 0, 1001, '1.0', 1);
             INSERT INTO AgLibraryFolderStackImage VALUES (2, 0, 1002, '2.0', 1);
             INSERT INTO AgLibraryFolderStackImage VALUES (3, 0, 100004, '3.0', 1);",
        )
        .unwrap();
        drop(db);
        let mut mine = Sidecar::default();
        mine.meta.rating = 2;
        mine.save(&here.join("f0005.dng")).unwrap();
        let options = Options {
            roots: vec![("D:/Many".into(), here.clone())],
            library: dir.join("library").join("library.sqlite"),
            ..Options::default()
        };
        Setup {
            dir,
            catalog,
            here,
            options,
        }
    }

    /// With `GREYCARD_LRCAT_FRAMES` a count: a write of that many
    /// synthetic frames timed, on the temporary folder. Ignored, since
    /// it is a measurement.
    #[test]
    #[ignore]
    fn a_write_of_many_frames_timed() {
        let n = std::env::var("GREYCARD_LRCAT_FRAMES")
            .ok()
            .and_then(|n| n.parse().ok())
            .unwrap_or(400);
        let s = many_shoot("timed", n);
        let start = std::time::Instant::now();
        let report = import(&s.catalog, &writing(&s)).unwrap();
        let took = start.elapsed();
        let w = report.written.as_ref().unwrap();
        println!(
            "{n} frames: {} sidecars in {:.3} s, {} bytes of raws read",
            w.sidecars,
            took.as_secs_f64(),
            w.read
        );
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    /// The folder put back as `before` had it: every file it did not
    /// hold removed, every one it did written back.
    fn put_back(dir: &Path, before: &BTreeMap<PathBuf, Vec<u8>>) {
        for (path, bytes) in tree(dir) {
            match before.get(&path) {
                None => std::fs::remove_file(&path).unwrap(),
                Some(was) if *was != bytes => std::fs::write(&path, was).unwrap(),
                Some(_) => {}
            }
        }
    }

    /// Each sidecar under `dir` as a write leaves it, but for what
    /// differs from one write to the next (ids and times): the meta,
    /// the turn, the edit, and each version's name and edit.
    #[allow(clippy::type_complexity)]
    fn sidecars_under(s: &Setup) -> BTreeMap<String, (Meta, u8, Edit, Vec<(String, Edit)>)> {
        let mut out = BTreeMap::new();
        for e in std::fs::read_dir(&s.here).unwrap().flatten() {
            let raw = e.path();
            if raw.extension().is_none_or(|x| x != "dng") {
                continue;
            }
            if let Some(c) = Sidecar::load_as_file(&raw).unwrap() {
                let versions = c
                    .versions
                    .iter()
                    .map(|v| (v.name.clone(), v.line.current().clone()))
                    .collect();
                let name = raw.file_name().unwrap().to_string_lossy().into_owned();
                out.insert(
                    name,
                    (c.meta.clone(), c.turn, c.current().clone(), versions),
                );
            }
        }
        out
    }

    /// A write on a few threads writes what one frame after another
    /// did: the same report, frame for frame in the catalog's order,
    /// the same sidecars, collections, and stacks, a forced write too;
    /// and the write is said as frames finish, from none of them to all.
    #[test]
    fn a_write_on_a_few_threads_is_the_write_one_at_a_time() {
        let s = many_shoot("threads", 60);
        let before = tree(&s.dir);
        let never = AtomicBool::new(false);
        for force in [false, true] {
            let options = Options {
                force,
                ..writing(&s)
            };
            let mut runs = Vec::new();
            for threads in [1, WRITE_THREADS, LOCAL_THREADS] {
                let mut said = Vec::new();
                let report = import_on(
                    &s.catalog,
                    &options,
                    &mut |p| {
                        if let Progress::Writing { done, of } = p {
                            said.push((done, of));
                        }
                    },
                    &never,
                    threads,
                )
                .unwrap();
                let of = said[0].1;
                assert_eq!(
                    said,
                    (0..=of).map(|d| (d, of)).collect::<Vec<_>>(),
                    "{threads} threads"
                );
                let stacks = stacks::read_folder(
                    &stacks::dir_in(&collections::dir_beside(&s.options.library)),
                    stacks::VERSION,
                );
                let collections = collections::read_folder(
                    &collections::dir_beside(&s.options.library),
                    collections::VERSION,
                );
                let frames = |c: &Collection| c.refs.len();
                runs.push((
                    report,
                    sidecars_under(&s),
                    collections.list.iter().map(frames).collect::<Vec<_>>(),
                    stacks.list.len(),
                ));
                put_back(&s.dir, &before);
            }
            let one = &runs[0];
            let w = one.0.written.as_ref().unwrap();
            assert_eq!(w.sidecars, if force { 52 } else { 51 }, "{}", one.0);
            assert_eq!(w.left_alone, usize::from(!force));
            assert!(w.crops > 0 && w.turned > 0, "{}", one.0);
            assert_eq!(one.2, [60 + 15 - 8 - 2], "the collection's frames found");
            assert_eq!(one.3, 1, "the stack");
            assert_eq!(one, &runs[1], "force {force}");
            assert_eq!(one, &runs[2], "force {force}, on our own disks");
        }
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    /// Two of the catalog's files that are one file here, by two roots
    /// on one folder, are written one after the other on the pool, as
    /// one frame after another wrote them: the sidecar holds both
    /// files' copies, and every version the collection names is in it.
    #[test]
    fn two_catalog_files_on_one_file_here_are_written_in_turn() {
        let dir = scratch("lrcat-one-file");
        let catalog = dir.join("Twice.lrcat");
        let here = dir.join("photos");
        std::fs::create_dir_all(&here).unwrap();
        crate::fixture::write_mosaic_dng_for(&here.join("frame.dng"), "RGGB", "Canon", "R5");
        let db = empty_catalog(&catalog, "1504001");
        db.execute_batch(
            "INSERT INTO AgLibraryRootFolder VALUES (1, 'r', 'D:/A/', 'A', NULL);
             INSERT INTO AgLibraryRootFolder VALUES (2, 's', 'E:/B/', 'B', NULL);
             INSERT INTO AgLibraryFolder VALUES (3, 'f', NULL, '', 1);
             INSERT INTO AgLibraryFolder VALUES (4, 'g', NULL, '', 2);
             INSERT INTO AgLibraryFile VALUES (10, 'a', 'frame', 'dng', 3);
             INSERT INTO AgLibraryFile VALUES (20, 'b', 'frame', 'dng', 4);
             INSERT INTO Adobe_images VALUES (100, 'i', 10, NULL, NULL, 4.0, 0.0, '');
             INSERT INTO Adobe_images VALUES (101, 'j', 10, 100, 'Warm', 0.0, 0.0, '');
             INSERT INTO Adobe_images VALUES (200, 'k', 20, NULL, NULL, 2.0, 0.0, '');
             INSERT INTO Adobe_images VALUES (201, 'l', 20, 200, 'Cool', 0.0, 0.0, '');
             INSERT INTO AgLibraryCollection VALUES (1, 'com.adobe.ag.library.collection',
                 'Both', NULL, 0.0);
             INSERT INTO AgLibraryCollectionImage VALUES (1, 1, 101, 'a');
             INSERT INTO AgLibraryCollectionImage VALUES (2, 1, 201, 'b');",
        )
        .unwrap();
        drop(db);
        let options = Options {
            roots: vec![("D:/A".into(), here.clone()), ("E:/B".into(), here.clone())],
            library: dir.join("library").join("library.sqlite"),
            write: true,
            ..Options::default()
        };
        let never = AtomicBool::new(false);
        let report = import_on(&catalog, &options, &mut |_| {}, &never, WRITE_THREADS).unwrap();
        let w = report.written.as_ref().unwrap();
        assert_eq!((w.sidecars, w.copies_as_own), (2, 0), "{report}");
        let sidecar = Sidecar::load_as_file(&here.join("frame.dng"))
            .unwrap()
            .unwrap();
        let names: Vec<&str> = sidecar.versions.iter().map(|v| v.name.as_str()).collect();
        assert_eq!(names, ["Warm", "Cool"]);
        let folder = collections::read_folder(
            &collections::dir_beside(&options.library),
            collections::VERSION,
        );
        let both = folder.list.iter().find(|c| c.name == "Both").unwrap();
        assert_eq!(both.refs.len(), 2);
        for r in &both.refs {
            let v = r.version.as_deref().unwrap();
            assert!(sidecar.versions.iter().any(|s| s.id == v), "{v} dangles");
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Two of the catalog's files on one file here, its sidecar of the
    /// user's own made after the look: the first leaves it alone, and so
    /// does the second, which finds no write of this run there.
    #[test]
    fn a_sidecar_made_after_the_look_is_left_alone_by_each_file_on_it() {
        let dir = scratch("lrcat-one-file-after-look");
        let catalog = dir.join("Twice.lrcat");
        let here = dir.join("photos");
        std::fs::create_dir_all(&here).unwrap();
        let frame = here.join("frame.dng");
        crate::fixture::write_mosaic_dng_for(&frame, "RGGB", "Canon", "R5");
        let db = empty_catalog(&catalog, "1504001");
        db.execute_batch(
            "INSERT INTO AgLibraryRootFolder VALUES (1, 'r', 'D:/A/', 'A', NULL);
             INSERT INTO AgLibraryRootFolder VALUES (2, 's', 'E:/B/', 'B', NULL);
             INSERT INTO AgLibraryFolder VALUES (3, 'f', NULL, '', 1);
             INSERT INTO AgLibraryFolder VALUES (4, 'g', NULL, '', 2);
             INSERT INTO AgLibraryFile VALUES (10, 'a', 'frame', 'dng', 3);
             INSERT INTO AgLibraryFile VALUES (20, 'b', 'frame', 'dng', 4);
             INSERT INTO Adobe_images VALUES (100, 'i', 10, NULL, NULL, 4.0, 0.0, '');
             INSERT INTO Adobe_images VALUES (200, 'k', 20, NULL, NULL, 2.0, 0.0, '');",
        )
        .unwrap();
        drop(db);
        let options = Options {
            roots: vec![("D:/A".into(), here.clone()), ("E:/B".into(), here.clone())],
            library: dir.join("library").join("library.sqlite"),
            write: true,
            ..Options::default()
        };
        let never = AtomicBool::new(false);
        let mut made = false;
        let report = import_on(
            &catalog,
            &options,
            &mut |p| {
                if matches!(p, Progress::Writing { done: 0, .. }) && !made {
                    made = true;
                    let mut own = Sidecar::starting_at(&Edit::default());
                    own.meta.rating = 1;
                    own.save(&frame).unwrap();
                }
            },
            &never,
            WRITE_THREADS,
        )
        .unwrap();
        assert!(made);
        let w = report.written.as_ref().unwrap();
        assert_eq!((w.sidecars, w.left_alone), (0, 2), "{report}");
        let kept = Sidecar::load_as_file(&frame).unwrap().unwrap();
        assert_eq!(kept.meta.rating, 1);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The write reads each raw once for its probe and its stance,
    /// however many of its images turn or crop it: a synthetic DNG is
    /// read whole, so the bytes are each written frame's length. A clip
    /// in the catalog is not read at all. And nothing the import does,
    /// on any thread, the cameras' names among it, reads a raw out of its
    /// turn.
    #[test]
    fn a_write_reads_each_raw_once_in_its_turn() {
        let s = many_shoot("read-once", 24);
        let db = Connection::open(&s.catalog).unwrap();
        db.execute_batch(
            "CREATE TABLE AgHarvestedExifMetadata (id_local INTEGER PRIMARY KEY, image,
                 cameraModelRef, lensRef);
             CREATE TABLE AgInternedExifCameraModel (id_local INTEGER PRIMARY KEY, value);
             CREATE TABLE AgInternedExifLens (id_local INTEGER PRIMARY KEY, value);
             INSERT INTO AgInternedExifCameraModel VALUES (1, 'Canon EOS R5');
             INSERT INTO AgInternedExifLens VALUES (1, 'RF35mm F1.4L VCM');
             INSERT INTO AgHarvestedExifMetadata VALUES (1, 1001, 1, 1);
             INSERT INTO AgLibraryFile VALUES (900, 'm', 'clip', 'mov', 2);
             INSERT INTO Adobe_images (id_local, id_global, rootFile, rating, pick)
                 VALUES (9000, 'm', 900, 3.0, 0.0);",
        )
        .unwrap();
        drop(db);
        std::fs::write(s.here.join("clip.mov"), vec![7u8; 1 << 16]).unwrap();
        greycard_core::decode::watch_direct_reads_under(&s.dir);
        let report = import(&s.catalog, &writing(&s)).unwrap();
        let w = report.written.as_ref().unwrap();
        let mut lengths = 0;
        for e in std::fs::read_dir(&s.here).unwrap().flatten() {
            let raw = e.path();
            // The fifth frame's sidecar holds a rating: left alone.
            if raw.extension().is_some_and(|x| x == "dng") && !raw.ends_with("f0005.dng") {
                lengths += std::fs::metadata(&raw).unwrap().len();
            }
        }
        assert!(w.crops > 0 && w.turned > 0, "{report}");
        assert!(w.frames.contains(&s.here.join("clip.mov")), "its rating");
        assert_eq!(w.read, lengths, "{report}");
        let _ = starting_edit(&s.here.join("f0001.dng"));
        assert_eq!(
            greycard_core::decode::direct_reads_under(&s.dir),
            0,
            "raws read out of turn"
        );
        let clip = FrameRead::of(&s.here.join("clip.mov"));
        assert!(clip.stance.is_none() && clip.camera.is_none() && clip.bytes == 0);
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    /// A write given the dry run's look reports what one that looks
    /// for itself does, and a dry run given it reports the dry run's
    /// own: the look carries everything the disk was asked.
    #[test]
    fn a_write_on_the_dry_run_s_look_does_what_one_looking_itself_does() {
        // Six: the seventh frame is not on the disk, and the look whole.
        let s = many_shoot("look", 6);
        let before = tree(&s.dir);
        let never = AtomicBool::new(false);
        let (dry, look) = import_from(&s.catalog, &s.options, None, &mut |_| {}, &never).unwrap();
        assert!(look.whole(), "{dry}");
        let (again, look) =
            import_from(&s.catalog, &s.options, Some(look), &mut |_| {}, &never).unwrap();
        assert_eq!(again, dry);
        let own = import(&s.catalog, &writing(&s)).unwrap();
        let after = tree(&s.dir);
        put_back(&s.dir, &before);
        let mut heard = Vec::new();
        let (given, _) = import_from(
            &s.catalog,
            &writing(&s),
            Some(look),
            &mut |p| heard.push(p),
            &never,
        )
        .unwrap();
        assert!(
            !heard
                .iter()
                .any(|p| matches!(p, Progress::Mapping { .. } | Progress::Looking { .. })),
            "nothing looked for again: {heard:?}"
        );
        assert_eq!(given.to_string(), own.to_string());
        // The same sidecars; a collection's file is named by an id made
        // anew at each write.
        let sidecars = |tree: &BTreeMap<PathBuf, Vec<u8>>| {
            tree.keys()
                .filter(|p| p.starts_with(&s.here))
                .cloned()
                .collect::<Vec<_>>()
        };
        assert_eq!(sidecars(&tree(&s.dir)), sidecars(&after));
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    /// A sidecar the look saw as Lightroom's alone, which an import
    /// replaces unforced, and edited since (a sheet's look may be a
    /// while old by its write) is left alone by a write on that look:
    /// the step of the user's own kept, nothing of the catalog's laid
    /// over it.
    #[test]
    fn a_sidecar_edited_between_the_look_and_the_write_is_left_alone() {
        let s = many_shoot("edited-since", 6);
        let never = AtomicBool::new(false);
        import(&s.catalog, &writing(&s)).unwrap();
        // Developed in Lightroom, with no copy: Lightroom's alone now.
        let raw = s.here.join("f0002.dng");
        let mut mine = Sidecar::load_as_file(&raw).unwrap().unwrap();
        assert!(lightroom_only(&mine));
        let (dry, look) = import_from(&s.catalog, &s.options, None, &mut |_| {}, &never).unwrap();
        assert!(look.whole(), "{dry}");
        let mut edit = mine.current().clone();
        edit.light.exposure = 0.3;
        assert!(mine.record(edit));
        mine.save(&raw).unwrap();
        let at = Sidecar::find(&raw).unwrap();
        let edited = std::fs::read(&at).unwrap();
        let mut heard = Vec::new();
        let (report, _) = import_from(
            &s.catalog,
            &writing(&s),
            Some(look),
            &mut |p| heard.push(p),
            &never,
        )
        .unwrap();
        assert!(
            !heard.iter().any(|p| matches!(p, Progress::Looking { .. })),
            "written on the look given: {heard:?}"
        );
        let w = report.written.as_ref().unwrap();
        assert!(w.failed.is_empty(), "{report}");
        assert_eq!(std::fs::read(&at).unwrap(), edited, "{report}");
        let kept = Sidecar::load_as_file(&raw).unwrap().unwrap();
        assert_eq!(kept.current().light.exposure, 0.3);
        greycard_core::testing::remove_dir_retry(&s.dir);
    }

    #[test]
    fn relative_paths_stay_under_root_and_handle_backslashes_and_missing_slash() {
        let dir = scratch("lrcat-rel-paths");
        let catalog = dir.join("Paths.lrcat");
        let here = dir.join("photos");
        let outside = dir.join("outside");
        std::fs::create_dir_all(here.join("2026").join("harbor")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(
            here.join("2026").join("harbor").join("win.CR3"),
            b"not a raw",
        )
        .unwrap();
        std::fs::write(
            here.join("2026").join("harbor").join("no_slash.CR3"),
            b"not a raw",
        )
        .unwrap();
        std::fs::write(
            here.join("2026").join("harbor").join("win_no_slash.CR3"),
            b"not a raw",
        )
        .unwrap();
        let escaped = outside.join("secret.CR3");
        std::fs::write(&escaped, b"not a raw").unwrap();

        let db = empty_catalog(&catalog, "1504001");
        db.execute_batch(
            "INSERT INTO AgLibraryRootFolder VALUES (1, 'r1', 'D:/Pictures/Shoots/', 'Shoots', NULL);
             INSERT INTO AgLibraryRootFolder VALUES (2, 'r2', 'D:/Pictures/../outside/', 'EscapedRoot', NULL);
             INSERT INTO AgLibraryFolder VALUES (10, 'f1', NULL, '2026\\harbor\\', 1);
             INSERT INTO AgLibraryFolder VALUES (11, 'f2', NULL, '2026/harbor', 1);
             INSERT INTO AgLibraryFolder VALUES (12, 'f3', NULL, '2026\\harbor', 1);
             INSERT INTO AgLibraryFolder VALUES (13, 'f4', NULL, '../outside/', 1);
             INSERT INTO AgLibraryFolder VALUES (14, 'f5', NULL, '..\\outside\\', 1);
             INSERT INTO AgLibraryFolder VALUES (15, 'f6', NULL, '', 1);
             INSERT INTO AgLibraryFolder VALUES (16, 'f7', NULL, '', 2);
             INSERT INTO AgLibraryFile VALUES (20, 'a1', 'win', 'CR3', 10);
             INSERT INTO AgLibraryFile VALUES (21, 'a2', 'no_slash', 'CR3', 11);
             INSERT INTO AgLibraryFile VALUES (22, 'a3', 'win_no_slash', 'CR3', 12);
             INSERT INTO AgLibraryFile VALUES (23, 'a4', 'secret', 'CR3', 13);
             INSERT INTO AgLibraryFile VALUES (24, 'a5', 'secret', 'CR3', 14);
             INSERT INTO AgLibraryFile VALUES (25, 'a6', '../outside/secret', 'CR3', 15);
             INSERT INTO AgLibraryFile VALUES (26, 'a7', '', '', 15);
             INSERT INTO AgLibraryFile VALUES (27, 'a8', 'secret', 'CR3', 16);
             INSERT INTO Adobe_images VALUES (100, 'i1', 20, NULL, NULL, 4.0, 1.0, '');
             INSERT INTO Adobe_images VALUES (101, 'i2', 21, NULL, NULL, 3.0, 1.0, '');
             INSERT INTO Adobe_images VALUES (102, 'i3', 22, NULL, NULL, 2.0, 1.0, '');
             INSERT INTO Adobe_images VALUES (103, 'i4', 23, NULL, NULL, 5.0, 1.0, '');
             INSERT INTO Adobe_images VALUES (104, 'i5', 24, NULL, NULL, 5.0, 1.0, '');
             INSERT INTO Adobe_images VALUES (105, 'i6', 25, NULL, NULL, 5.0, 1.0, '');
             INSERT INTO Adobe_images VALUES (106, 'i7', 26, NULL, NULL, 5.0, 1.0, '');
             INSERT INTO Adobe_images VALUES (107, 'i8', 27, NULL, NULL, 5.0, 1.0, '');",
        )
        .unwrap();
        drop(db);

        let options = Options {
            roots: vec![
                ("Shoots".into(), here.clone()),
                ("D:/Pictures".into(), here.clone()),
            ],
            library: dir.join("library").join("library.sqlite"),
            write: true,
            ..Options::default()
        };
        let report = import(&catalog, &options).unwrap();
        assert_eq!(
            report.found, 3,
            "only the three valid files inside the root should be found: {report}"
        );
        assert_eq!(report.missing, 5, "{report}");
        assert!(
            Sidecar::load_as_file(&here.join("2026").join("harbor").join("win.CR3"))
                .unwrap()
                .is_some(),
            "backslash pathFromRoot should resolve"
        );
        assert!(
            Sidecar::load_as_file(&here.join("2026").join("harbor").join("no_slash.CR3"))
                .unwrap()
                .is_some(),
            "pathFromRoot without trailing slash should resolve"
        );
        assert!(
            Sidecar::load_as_file(&here.join("2026").join("harbor").join("win_no_slash.CR3"))
                .unwrap()
                .is_some(),
            "backslash pathFromRoot without trailing slash should resolve"
        );
        assert!(
            Sidecar::load_as_file(&escaped).unwrap().is_none(),
            "no sidecar may be written outside the mapped root"
        );
        assert!(
            !dir.join("photos.gcd").exists() && !dir.join("photos.xmp").exists(),
            "empty filename must not target the root folder itself"
        );
        assert!(
            report.roots[1].local.is_none(),
            "root path containing '..' suffix must not escape mapped parent"
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn under_rejects_escapes_and_accepts_both_separators() {
        let root = Path::new("/photos/root");

        // Ordinary and Windows-separated relative paths.
        assert_eq!(under(root, "IMG_0001.CR3"), Some(root.join("IMG_0001.CR3")));
        assert_eq!(
            under(root, "2026/harbor/IMG_0001.CR3"),
            Some(root.join("2026").join("harbor").join("IMG_0001.CR3"))
        );
        assert_eq!(
            under(root, "2026\\harbor\\IMG_0001.CR3"),
            Some(root.join("2026").join("harbor").join("IMG_0001.CR3"))
        );
        assert_eq!(
            under(root, "2026\\harbor/IMG_0001.CR3"),
            Some(root.join("2026").join("harbor").join("IMG_0001.CR3"))
        );
        assert_eq!(
            under(root, "2026/.hidden/12:30:00.CR3"),
            Some(root.join("2026").join(".hidden").join("12:30:00.CR3"))
        );

        // Traversal, rooted, drive-prefixed, NUL, and empty/trailing-slash paths.
        for bad in [
            "",
            "/",
            "\\",
            "2026/harbor/",
            "2026\\harbor\\",
            "/etc/passwd",
            "\\Windows\\win.ini",
            "//server/share/IMG.CR3",
            "\\\\server\\share\\IMG.CR3",
            "..",
            ".",
            "../secret.CR3",
            "..\\secret.CR3",
            "2026/../../secret.CR3",
            "2026\\..\\..\\secret.CR3",
            "2026/./IMG.CR3",
            "2026/.",
            "2026/IMG\0.CR3",
        ] {
            assert_eq!(under(root, bad), None, "must reject {bad:?}");
        }
        // A drive prefix is one only on Windows; elsewhere `C:` is a
        // folder name like any other.
        for drive in ["C:/Windows/win.ini", "c:relative.CR3", "2026/D:evil.CR3"] {
            if cfg!(windows) {
                assert_eq!(under(root, drive), None, "must reject {drive:?}");
            } else {
                assert!(under(root, drive).is_some(), "must keep {drive:?}");
            }
        }

        // Folder/filename joining with and without trailing separators.
        assert_eq!(join_relative("", "IMG.CR3"), "IMG.CR3");
        assert_eq!(
            join_relative("2026/harbor/", "IMG.CR3"),
            "2026/harbor/IMG.CR3"
        );
        assert_eq!(
            join_relative("2026/harbor", "IMG.CR3"),
            "2026/harbor/IMG.CR3"
        );
        assert_eq!(
            join_relative("2026\\harbor\\", "IMG.CR3"),
            "2026\\harbor\\IMG.CR3"
        );
        assert_eq!(
            join_relative("2026\\harbor", "IMG.CR3"),
            "2026\\harbor/IMG.CR3"
        );
        assert_eq!(join_relative("2026/harbor", ""), "");
    }

    /// The URI the catalog open builds really opens its database with
    /// the bundled SQLite: a catalog made, closed, and read again
    /// through `immutable_uri` with the same flags the open uses,
    /// with no `-wal` or `-shm` made beside it.
    #[test]
    fn an_immutable_uri_opens_its_database() {
        let dir = scratch("lrcat-immutable-uri");
        let path = dir.join("lr.lrcat");
        {
            let db = rusqlite::Connection::open(&path).unwrap();
            db.execute(
                "CREATE TABLE Adobe_variablesTable (name TEXT, value TEXT)",
                [],
            )
            .unwrap();
            db.execute(
                "INSERT INTO Adobe_variablesTable VALUES ('Adobe_DBVersion', '6.0')",
                [],
            )
            .unwrap();
        }
        let uri = immutable_uri(&path);
        assert!(
            uri.starts_with("file://"),
            "a file: URI, not a plain path: {uri}"
        );
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_URI;
        let db = rusqlite::Connection::open_with_flags(&uri, flags)
            .unwrap_or_else(|e| panic!("the URI did not open its database ({uri}): {e}"));
        let version: String = db
            .query_row(
                "SELECT value FROM Adobe_variablesTable WHERE name = 'Adobe_DBVersion'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(version, "6.0");
        drop(db);
        assert!(!dir.join("lr.lrcat-wal").exists(), "no journal beside it");
        assert!(
            !dir.join("lr.lrcat-shm").exists(),
            "no shared memory beside it"
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A packet of some KB that inflates to tens of MB of nothing is
    /// passed over: one of 20 MB would come to 20 GB, on Check too.
    #[test]
    fn a_packet_that_inflates_without_end_is_passed_over() {
        let mut blob = vec![0; 4];
        let mut z = flate2::write::ZlibEncoder::new(&mut blob, flate2::Compression::best());
        let zeros = vec![0u8; 1 << 20];
        for _ in 0..64 {
            z.write_all(&zeros).unwrap();
        }
        z.finish().unwrap();
        assert!(blob.len() < 128 << 10, "{}", blob.len());
        let made = inflated(&blob, 1, "it").map(|text| text.len());
        assert_eq!(made, None, "bytes made of {}", blob.len());
    }

    /// A text of some MB, more than any real one, still reads whole.
    #[test]
    fn a_long_packet_is_read_whole() {
        let text = "a painted mask's point, ".repeat(400_000);
        let mut blob = (text.len() as u32).to_be_bytes().to_vec();
        let mut z = flate2::write::ZlibEncoder::new(&mut blob, flate2::Compression::fast());
        z.write_all(text.as_bytes()).unwrap();
        z.finish().unwrap();
        assert!(inflated(&blob, 1, "it") == Some(text));
    }

    /// A text is kept or passed over by its length alone, whatever
    /// character the limit falls within.
    #[test]
    fn a_text_of_wide_characters_is_judged_by_its_length() {
        let deflated = |text: &str| {
            let mut blob = vec![0; 4];
            let mut z = flate2::write::ZlibEncoder::new(&mut blob, flate2::Compression::fast());
            z.write_all(text.as_bytes()).unwrap();
            z.finish().unwrap();
            blob
        };
        let to_the_most = "\u{e9}".repeat(MOST_INFLATED as usize / 2);
        assert_eq!(to_the_most.len() as u64, MOST_INFLATED);
        assert!(inflated(&deflated(&to_the_most), 1, "it").as_deref() == Some(&*to_the_most));
        // The byte past the limit is half a character.
        let past = to_the_most + "\u{e9}";
        assert!(inflated(&deflated(&past), 1, "it").is_none());
    }

    /// Keywords that are each other's parents, in a catalog with many
    /// more: the path stops where it comes round, rather than at the
    /// count of keywords, which costs the catalog's square in memory.
    #[test]
    fn a_loop_of_keywords_is_walked_once_round() {
        let dir = scratch("lrcat-keyword-loop");
        let db = empty_catalog(&dir.join("k.lrcat"), "1504001");
        db.execute_batch(
            "INSERT INTO AgLibraryKeyword VALUES (1, 'a', 'Sea', 2);
             INSERT INTO AgLibraryKeyword VALUES (2, 'b', 'Sky', 1);
             WITH RECURSIVE n(i) AS (SELECT 10 UNION ALL SELECT i + 1 FROM n WHERE i < 209)
             INSERT INTO AgLibraryKeyword SELECT i, 'k' || i, 'Other', NULL FROM n;",
        )
        .unwrap();
        let paths = keyword_paths(&db, &Room::of(0, &NEVER)).unwrap();
        drop(db);
        assert_eq!(paths.len(), 202);
        let levels = paths[&1].split('/').count();
        assert!(levels <= 2, "{levels} levels of a loop of two");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Collection sets that are each other's parents, the same: each
    /// step up looks through every set there is, so a loop walked to
    /// their count is the catalog's cube.
    #[test]
    fn a_loop_of_collection_sets_is_walked_once_round() {
        let node = |id: i64, name: &str, parent: Option<i64>| Node {
            id,
            name: name.into(),
            parent,
            kind: Kind::Set,
            system: false,
            members: Vec::new(),
        };
        let mut nodes = vec![node(1, "Sea", Some(2)), node(2, "Sky", Some(1))];
        nodes.extend((10..210).map(|i| node(i, "Other", None)));
        let of = node(3, "Boats", Some(1));
        let mut cut = 0;
        let levels = set_of(&nodes_by_id(&nodes), &of, "", &mut cut)
            .split('/')
            .count();
        assert_eq!(cut, 0, "a loop is ended, not cut");
        assert!(levels <= 2, "{levels} levels of a loop of two");
    }

    /// A chain of keywords far longer than any made by hand, each the
    /// next one's parent: every keyword is there, a deep one with the
    /// levels nearest it, and all the paths together stay small. One of
    /// as many levels as a path has keeps every one.
    #[test]
    fn a_long_chain_of_keywords_keeps_the_levels_nearest() {
        let dir = scratch("lrcat-keyword-chain");
        let db = empty_catalog(&dir.join("k.lrcat"), "1504001");
        db.execute_batch(
            "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 4999)
             INSERT INTO AgLibraryKeyword
             SELECT i, 'g' || i, 'k' || i, CASE i WHEN 0 THEN NULL ELSE i - 1 END FROM n;",
        )
        .unwrap();
        let paths = keyword_paths(&db, &Room::of(0, &NEVER)).unwrap();
        drop(db);
        assert_eq!(paths.len(), 5000);
        let whole: Vec<String> = (0..=MOST_LEVELS).map(|i| format!("k{i}")).collect();
        assert_eq!(paths[&(MOST_LEVELS as i64)], whole.join("/"));
        let deep: Vec<&str> = paths[&4999].split('/').collect();
        assert_eq!(deep.len(), MOST_LEVELS + 1);
        assert_eq!((deep[0], deep[MOST_LEVELS]), ("k4871", "k4999"));
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The same for collection sets, and for names so long that a few
    /// of them are too much for every collection under them to repeat.
    #[test]
    fn a_long_chain_of_collection_sets_keeps_the_levels_nearest() {
        let node = |id: i64, name: String| Node {
            id,
            name,
            parent: (id > 0).then(|| id - 1),
            kind: Kind::Set,
            system: false,
            members: Vec::new(),
        };
        let nodes: Vec<Node> = (0..5000).map(|i| node(i, format!("s{i}"))).collect();
        let nodes = nodes_by_id(&nodes);
        let mut cut = 0;
        let mut of = |id| set_of(&nodes, nodes[&id], "Top", &mut cut);
        assert_eq!(of(3), "Top/s0/s1/s2");
        let deep = of(4999);
        let deep: Vec<&str> = deep.split('/').collect();
        assert_eq!(deep.len(), MOST_LEVELS + 1);
        assert_eq!(
            (deep[0], deep[1], deep[MOST_LEVELS]),
            ("Top", "s4871", "s4998")
        );
        assert_eq!(cut, 1, "the deep one's, and not the other's");
        let long: Vec<Node> = (0..5).map(|i| node(i, "n".repeat(3 << 10))).collect();
        let long = nodes_by_id(&long);
        assert_eq!(set_of(&long, long[&4], "", &mut cut).split('/').count(), 2);
        assert_eq!(cut, 2);
    }

    /// Every table the import and the measuring tools read of a catalog
    /// is one [`not_a_table`] looks for.
    #[test]
    fn every_table_read_is_a_known_one() {
        let words: Vec<&str> = include_str!("lightroom_exports.rs")
            .split_whitespace()
            .collect();
        for pair in words.windows(2) {
            let name = pair[1].trim_matches(|c: char| !c.is_alphanumeric() && c != '_');
            if ["FROM", "JOIN"].iter().any(|w| pair[0].ends_with(w))
                && (name.starts_with("Ag") || name.starts_with("Adobe_"))
            {
                assert!(READ.contains(&name), "{name}");
            }
        }
        // The import's own go through `Room::each`, which asks the same.
        let import = include_str!("lightroom_catalog.rs");
        let import = &import[..import.find("mod tests {").unwrap()];
        for word in ["FROM Ag", "FROM Adobe_", "JOIN "] {
            assert!(!import.contains(word), "{word}");
        }
    }

    /// A catalog is read when each of the tables we ask for is a plain
    /// table, whatever is beside them, and is otherwise refused before a
    /// row of it is asked for.
    #[test]
    fn only_plain_tables_are_read() {
        let dir = scratch("lrcat-tables");
        let made = |name: &str, more: &str| {
            let path = dir.join(name);
            let db = empty_catalog(&path, "1504001");
            // A name beside ours that is not text.
            db.execute_batch(
                "CREATE TABLE Beside (one); CREATE VIEW Aside AS SELECT 1 AS one;
                 PRAGMA writable_schema = ON;
                 UPDATE sqlite_schema SET
                     name = CAST(x'41FF' AS TEXT),
                     tbl_name = CAST(x'41FF' AS TEXT),
                     sql = CAST(x'435245415445205649455720' || x'41FF' ||
                         CAST(' AS SELECT 1 AS one' AS BLOB) AS TEXT)
                 WHERE name = 'Aside';
                 PRAGMA writable_schema = OFF;",
            )
            .unwrap();
            drop(db);
            let db = Connection::open(&path).unwrap();
            let count = "SELECT count(*) FROM sqlite_schema WHERE CAST(name AS BLOB) = x'41FF'";
            let count: i64 = db.query_row(count, [], |r| r.get(0)).unwrap();
            assert_eq!(count, 1);
            db.execute_batch(more).unwrap();
            drop(db);
            read(&path).map(|_| ())
        };
        made("plain", "").unwrap();
        for (name, caption) in [
            (
                "view",
                "CREATE VIEW AgLibraryIPTC AS SELECT 1 AS image, 'a' AS caption",
            ),
            (
                "virtual",
                "CREATE VIRTUAL TABLE aglibraryiptc USING fts5(image, caption)",
            ),
            (
                "computed",
                "CREATE TABLE AgLibraryIPTC (image, caption AS ('a'))",
            ),
            (
                "stored",
                "CREATE TABLE AgLibraryIPTC (image, caption AS ('a') STORED)",
            ),
        ] {
            let read = made(name, &format!("DROP TABLE AgLibraryIPTC; {caption};"));
            let corrupt = |e: &rusqlite::Error| {
                e.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseCorrupt)
            };
            assert!(
                matches!(&read, Err(ImportError::Open { source, .. }) if corrupt(source)),
                "{name}: {read:?}"
            );
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A damaged catalog and one too large are said in our words, with
    /// none of SQLite's; another error of its is said as it was.
    #[test]
    fn a_catalog_that_will_not_read_is_said_plainly() {
        use rusqlite::ffi::{SQLITE_CORRUPT, SQLITE_IOERR, SQLITE_TOOBIG};
        let at = Path::new("s.lrcat");
        for (code, words) in [
            (SQLITE_CORRUPT, Some("this catalog is damaged")),
            (SQLITE_TOOBIG, Some("this catalog is too large to read")),
            (SQLITE_IOERR, None),
        ] {
            let open = || ImportError::Open {
                path: at.to_path_buf(),
                source: refused(code),
            };
            let db = || ImportError::Db(refused(code));
            for (as_it_was, said) in [(open(), open().plain(at)), (db(), db().plain(at))] {
                let words = words.map_or_else(|| as_it_was.to_string(), str::to_string);
                assert_eq!(said.to_string(), words);
            }
        }

        let dir = scratch("lrcat-plainly");
        let path = dir.join("s.lrcat");
        let db = empty_catalog(&path, "1504001");
        db.execute_batch(
            "DROP TABLE AgLibraryIPTC;
             CREATE VIEW AgLibraryIPTC AS SELECT 1 AS image, 'a' AS caption;",
        )
        .unwrap();
        drop(db);
        let read = import(&path, &Options::default());
        assert!(matches!(read, Err(ImportError::Damaged)), "{read:?}");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The stop of a read none ends.
    static NEVER: AtomicBool = AtomicBool::new(false);

    /// A stop ends a table's read at its next row, and the import with it.
    #[test]
    fn a_stop_ends_a_catalogs_read() {
        let dir = scratch("lrcat-stop");
        let path = dir.join("s.lrcat");
        catalog_of(&path, 9, "");
        let db = Connection::open(&path).unwrap();
        let stop = AtomicBool::new(false);
        let mut met = 0;
        let room = Room::of(0, &stop);
        let read = room.each(&db, "Adobe_images", "id_local", |_| {
            met += 1;
            stop.store(met == 3, Ordering::Relaxed);
            Ok(())
        });
        let code = read.unwrap_err().sqlite_error_code();
        assert_eq!(code, Some(rusqlite::ErrorCode::OperationInterrupted));
        assert_eq!(met, 3);
        drop(db);
        let import = import_until(&path, &Options::default(), &mut |_| {}, &stop);
        assert!(matches!(import, Err(ImportError::Stopped)), "{import:?}");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A catalog of `images` files in one folder, `more` run on it.
    fn catalog_of(path: &Path, images: usize, more: &str) {
        let db = empty_catalog(path, "1504001");
        db.execute_batch(&format!(
            "CREATE TABLE AgHarvestedExifMetadata (image, cameraModelRef, lensRef);
             CREATE TABLE AgInternedExifCameraModel (id_local INTEGER PRIMARY KEY, value);
             CREATE TABLE AgInternedExifLens (id_local INTEGER PRIMARY KEY, value);
             INSERT INTO AgLibraryRootFolder VALUES (1, 'r', '/nowhere/', 'nowhere', NULL);
             INSERT INTO AgLibraryFolder VALUES (1, 'f', NULL, '', 1);
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {images})
             INSERT INTO AgLibraryFile SELECT i, 'l' || i, 'F' || i, 'CR3', 1 FROM n;
             INSERT INTO Adobe_images (id_local, id_global, rootFile)
             SELECT id_local, 'i' || id_local, id_local FROM AgLibraryFile;
             {more}"
        ))
        .unwrap();
    }

    /// A folder, a name, a lens, and a keyword are each one string for all
    /// the images that have them, and every image has all of its keywords,
    /// one of two that differ in case.
    #[test]
    fn what_images_share_is_held_once() {
        let dir = scratch("lrcat-shared");
        let path = dir.join("s.lrcat");
        let words: String = (0..9)
            .map(|i| {
                let word = "\u{0436}".repeat(150);
                format!("INSERT INTO AgLibraryKeyword VALUES ({i}, 'k', '{word}{i}', NULL);")
            })
            .collect();
        catalog_of(
            &path,
            5000,
            &format!(
                "{words}
                 INSERT INTO AgLibraryKeyword VALUES (10, 'a', 'Sea', NULL);
                 INSERT INTO AgLibraryKeyword VALUES (11, 'b', 'sea', NULL);
                 INSERT INTO AgLibraryKeywordImage (image, tag)
                 SELECT i.id_local, k.id_local FROM AgLibraryKeyword k, Adobe_images i
                 ORDER BY k.id_local;
                 UPDATE AgLibraryFolder SET pathFromRoot = '2026/harbor/';
                 INSERT INTO AgInternedExifLens VALUES (1, 'A lens');
                 INSERT INTO AgHarvestedExifMetadata SELECT id_local, NULL, 1 FROM Adobe_images;
                 INSERT INTO Adobe_images (id_local, rootFile, masterImage)
                 VALUES (6000, 1, 1);"
            ),
        );
        let catalog = read(&path).unwrap();
        let (first, copy) = (&catalog.images[0], &catalog.images[5000]);
        assert_eq!(first.relative(), "2026/harbor/F1.CR3");
        assert!(Arc::ptr_eq(&first.name, &copy.name));
        for image in &catalog.images[..5000] {
            assert!(Arc::ptr_eq(&image.folder, &first.folder));
            assert_eq!(image.keywords.len(), 10);
            let same = |(a, b)| Arc::ptr_eq(a, b);
            assert!(image.keywords.iter().zip(&first.keywords).all(same));
        }
        assert_eq!(first.meta().keywords.len(), 10);
        assert_eq!(first.meta().keywords[9], "Sea");
        let lens = |i: usize| catalog.exif[i].lens.clone().unwrap();
        assert!(Arc::ptr_eq(&lens(0), &lens(4999)));
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A catalog with more text than one of its length holds is refused
    /// whole, in SQLite's words for a text too long, whichever of its
    /// texts that is; and so is one with a frame of more keywords than
    /// any has.
    #[test]
    fn a_catalog_of_too_much_text_is_refused() {
        let dir = scratch("lrcat-room");
        let long = "printf('%.*c', 4 << 20, 'x')";
        for (name, more) in [
            (
                "folder",
                format!("UPDATE AgLibraryFolder SET pathFromRoot = {long};"),
            ),
            (
                "lens",
                format!(
                    "INSERT INTO AgInternedExifLens VALUES (1, {long});
                     INSERT INTO AgHarvestedExifMetadata SELECT id_local, 1, 1 FROM Adobe_images;"
                ),
            ),
            (
                "file",
                format!(
                    "UPDATE AgLibraryFile SET baseName = {long} WHERE id_local = 1;
                     UPDATE Adobe_images SET rootFile = 1;"
                ),
            ),
            (
                "keyword",
                format!(
                    "INSERT INTO AgLibraryKeyword VALUES (1, 'k', {long}, NULL);
                     INSERT INTO AgLibraryKeywordImage (image, tag) VALUES (1, 1);"
                ),
            ),
        ] {
            let path = dir.join(name);
            catalog_of(&path, 200, &more);
            let read = read(&path).map(|_| ());
            let too_big =
                |e: &rusqlite::Error| e.sqlite_error_code() == Some(rusqlite::ErrorCode::TooBig);
            assert!(
                matches!(&read, Err(ImportError::Db(e)) if too_big(e)),
                "{name}: {read:?}"
            );
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A catalog with more rows in a table than one of its length holds is
    /// refused whole, whichever table that is; one row fewer is read.
    #[test]
    fn a_table_of_too_many_rows_is_refused() {
        let dir = scratch("lrcat-rows");
        let path = dir.join("r.lrcat");
        catalog_of(&path, 9, "");
        let db = Connection::open(&path).unwrap();
        let counted = |rows: u64, table: &str| {
            let room = Room {
                rows,
                ..Room::of(0, &NEVER)
            };
            let mut met = 0;
            let read = room.each(&db, table, "id_local", |_| {
                met += 1;
                Ok(())
            });
            (read.map_err(|e| e.sqlite_error_code()), met)
        };
        let too_big = Some(ErrorCode::TooBig);
        for table in ["AgLibraryFile", "Adobe_images"] {
            assert_eq!(counted(9, table), (Ok(()), 9));
            assert_eq!(counted(8, table), (Err(too_big), 8));
        }
        drop(db);
        assert_eq!(Room::of(80, &NEVER).rows, MOST_ROWS + 10);
        assert_eq!(read(&path).unwrap().images.len(), 9);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Files and folders are found by the numbers that name them, an image
    /// with neither is none, and a collection's and a stack's images are
    /// in their places' order.
    #[test]
    fn rows_are_joined_and_ordered_as_the_catalog_has_them() {
        let dir = scratch("lrcat-joined");
        let path = dir.join("j.lrcat");
        catalog_of(
            &path,
            5,
            "UPDATE Adobe_images SET rootFile = '2' WHERE id_local = 1;
             UPDATE Adobe_images SET rootFile = 77 WHERE id_local = 3;
             UPDATE AgLibraryFile SET folder = 9 WHERE id_local = 4;
             UPDATE AgLibraryFile SET folder = 1.0 WHERE id_local = 5;
             INSERT INTO AgLibraryCollection
             VALUES (7, 'com.adobe.ag.library.collection', 'c', NULL, 0);
             INSERT INTO AgLibraryCollectionImage (collection, image, positionInCollection)
             VALUES (7, 1, x'00'), (7, 2, 'b'), (7, 3, 'a'), (7, 4, 10), (7, 5, 9.5),
                    (7, 6, NULL), (7, 8, 9.5);
             DROP TABLE AgLibraryFolderStack;
             CREATE TABLE AgLibraryFolderStack (id_local INTEGER PRIMARY KEY, collapsed);
             INSERT INTO AgLibraryFolderStack VALUES (4, 1), (2, 0);
             CREATE TABLE AgLibraryFolderStackImage (id_local INTEGER PRIMARY KEY, stack,
                 position, image);
             INSERT INTO AgLibraryFolderStackImage (stack, position, image)
             VALUES (4, '10', 1), (4, '9', 2), (2, 1, 5), (3, 1, 3), (NULL, 1, 4);",
        );
        let catalog = read(&path).unwrap();
        let images: Vec<_> = catalog.images.iter().map(|i| (i.id, &*i.name)).collect();
        assert_eq!(images, [(1, "F2.CR3"), (2, "F2.CR3"), (5, "F5.CR3")]);
        assert_eq!(catalog.nodes[0].members, [6, 5, 8, 4, 3, 2, 1]);
        let stacks: Vec<_> = catalog
            .stacks
            .iter()
            .map(|s| (&s.images[..], s.collapsed))
            .collect();
        assert_eq!(stacks, [(&[5][..], false), (&[2, 1][..], true)]);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The bytes of a table's rows count toward the limit, those of a
    /// column we do not ask for too, and what a packet is inflated to
    /// toward its own; a catalog past either is refused whole.
    #[test]
    fn the_bytes_in_a_row_are_counted() {
        let dir = scratch("lrcat-bytes");
        let path = dir.join("b.lrcat");
        catalog_of(
            &path,
            4,
            "UPDATE Adobe_images SET copyName = printf('%.*c', 1000, 'x');",
        );
        let db = Connection::open(&path).unwrap();
        let room = |read: u64| Room {
            read: Cell::new(read),
            ..Room::of(0, &NEVER)
        };
        let each = |room: &Room| room.each(&db, "Adobe_images", "id_local", |_| Ok(()));
        let spent = room(100_000);
        each(&spent).unwrap();
        let spent = 100_000 - spent.read.get();
        assert!((4_000..4_200).contains(&spent), "{spent}");
        let too_big = |e: rusqlite::Error| e.sqlite_error_code() == Some(ErrorCode::TooBig);
        assert!(each(&room(spent)).is_ok());
        assert!(too_big(each(&room(spent - 1)).unwrap_err()));

        // A packet as long as one may be, and as many as pass the limit.
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        z.write_all(&vec![b' '; MOST_INFLATED as usize]).unwrap();
        let mut packet = (MOST_INFLATED as u32).to_be_bytes().to_vec();
        packet.extend(z.finish().unwrap());
        assert_eq!(xmp_packet(&packet, 1).1, MOST_INFLATED);
        let cut = &packet[..packet.len() - 9];
        let (text, bytes) = xmp_packet(cut, 1);
        assert!(text.is_none() && bytes > MOST_INFLATED / 2, "{bytes}");
        let insert = "INSERT INTO Adobe_AdditionalMetadata (image, xmp) VALUES (?1, ?2)";
        let mut len = std::fs::metadata(&path).unwrap().len();
        for image in 0.. {
            if image * MOST_INFLATED > MOST_UNPACKED + UNPACKED_A_BYTE * len {
                break;
            }
            db.execute(insert, rusqlite::params![image as i64, packet])
                .unwrap();
            len = std::fs::metadata(&path).unwrap().len();
        }
        drop(db);
        let read = read(&path).map(|_| ());
        assert!(
            matches!(&read, Err(ImportError::Db(e))
                if e.sqlite_error_code() == Some(ErrorCode::TooBig)),
            "{read:?}"
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A packet of many lookups counts for more than its bytes.
    #[test]
    fn a_packets_lookups_are_work() {
        let names: String = (0..4000).map(|i| format!(" a{i}='b'")).collect();
        let packet = format!("<a{names}/>");
        let spent = |packet: &str| {
            let room = Room::of(0, &NEVER);
            packet_title(&room, packet).unwrap();
            MOST_UNPACKED - room.unpacked.get()
        };
        assert_eq!(spent(&packet), 4_000_000);
        assert_eq!(spent("<a>b</a>"), 0);

        // A catalog of as many as pass the limit is refused whole, though
        // their bytes are a small part of it.
        let dir = scratch("lrcat-lookups");
        let path = dir.join("l.lrcat");
        catalog_of(&path, 1, "");
        let db = Connection::open(&path).unwrap();
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        z.write_all(packet.as_bytes()).unwrap();
        let mut blob = (packet.len() as u32).to_be_bytes().to_vec();
        blob.extend(z.finish().unwrap());
        let many = |to: i64| {
            let from: i64 = db
                .query_row("SELECT COUNT(*) FROM Adobe_AdditionalMetadata", [], |r| {
                    r.get(0)
                })
                .unwrap();
            for image in from..to {
                db.execute(
                    "INSERT INTO Adobe_AdditionalMetadata (image, xmp) VALUES (?1, ?2)",
                    rusqlite::params![image, blob],
                )
                .unwrap();
            }
            (MOST_UNPACKED + UNPACKED_A_BYTE * std::fs::metadata(&path).unwrap().len()) as i64
        };
        let limit = many(100);
        assert!(limit > 100 * 4_100_000, "{limit}");
        assert!(read(&path).is_ok());
        let limit = many(250);
        assert!(limit < 250 * 4_000_000, "{limit}");
        assert!(250 * (packet.len() as i64) < limit / 10);
        let read = read(&path).map(|_| ());
        assert!(
            matches!(&read, Err(ImportError::Db(e))
                if e.sqlite_error_code() == Some(ErrorCode::TooBig)),
            "{read:?}"
        );
        drop(db);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A stop is looked at within a packet too, before it is parsed and
    /// after.
    #[test]
    fn a_stop_ends_a_packets_read() {
        let stop = AtomicBool::new(true);
        let room = Room::of(0, &stop);
        let stopped = |e: rusqlite::Error| {
            assert_eq!(e.sqlite_error_code(), Some(ErrorCode::OperationInterrupted));
        };
        stopped(room.unpack(1).unwrap_err());
        stopped(packet_title(&room, "<a/>").unwrap_err());
        stop.store(false, Ordering::Relaxed);
        assert_eq!(packet_title(&room, "<a/>").unwrap(), None);
    }

    /// A text's number is the one SQLite reads in it.
    #[test]
    fn a_text_is_the_number_it_begins_with() {
        let db = Connection::open_in_memory().unwrap();
        for text in [
            "",
            " ",
            "12",
            " 12.5 ",
            "-3",
            "+4.25x",
            ".5",
            "5.",
            ".",
            "-.",
            "1e3",
            "1e",
            "1e+",
            "2E-2z",
            "1.5e2.5",
            "e5",
            "x",
            "\t\n\u{b}\u{c}\r7",
            "0x10",
            "inf",
            "nan",
            "--1",
            "1 2",
            "a0",
            "a0V",
            "1e999",
            "9007199254740993",
            "\u{0436}1",
        ] {
            let sql = "SELECT ?1, CAST(?1 AS REAL)";
            let (ours, theirs): (Option<f64>, f64) = db
                .query_row(sql, [text], |r| Ok((real(r, 0)?, r.get(1)?)))
                .unwrap();
            assert_eq!(ours, Some(theirs), "{text:?}");
        }
    }
}
