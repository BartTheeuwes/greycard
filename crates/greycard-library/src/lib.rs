//! The library: directories as the truth, this index as a cache
//! (notes §72).
//!
//! One SQLite file, one row a file: where it is, how big it is and
//! when it changed, a content hash that names it when its path
//! cannot, the EXIF worth filtering on, and its sidecar's meta —
//! rating, flag, label, keywords — mirrored in with a hash of the
//! sidecar's bytes so a changed sidecar always wins. Nothing here is
//! authoritative: the raw and its `.gcd` are, and the index can be
//! deleted and rebuilt from them at any time.
//!
//! Indexing a folder is incremental. A file whose size and mtime
//! the index already holds is not read; a sidecar whose bytes
//! changed refreshes the meta and nothing else; a file that arrives
//! under a new path with a hash the index knows, gone from a folder
//! that is still there, is a move and keeps its row. A file gone
//! from a folder, or a whole folder gone from under a tree, is
//! marked missing rather than forgotten, so the move can be found
//! from either side, and [`Library::prune_missing`] forgets them
//! when asked.
//!
//! The filter language over the index is [`filter`]; the CLI's
//! `library list` is its first surface and the filter bar its
//! second. This crate depends on `greycard-edit` for the sidecar and
//! `greycard-core` for the probe, and never on a UI.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use greycard_core::decode::Probe;
use greycard_core::names;
use greycard_core::raw::{Shot, Taking, camera_name};
use greycard_edit::baseline::FrameStart;
use greycard_edit::meta::{Meta, Position};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};

pub mod brackets;
pub mod bursts;
pub mod carry;
pub mod collections;
pub mod export_record;
mod far;
pub mod files;
pub mod filter;
#[cfg(any(test, feature = "fixtures"))]
pub mod fixture;
pub mod hash;
pub mod held;
mod index;
pub mod lightroom_catalog;
pub mod lightroom_exports;
pub mod missing;
pub mod order;
pub mod pairs;
pub mod rawtherapee;
mod readers;
pub mod roots;
pub mod score;
pub mod stacks;
pub mod sync_note;
pub mod thumbs;

pub use far::{
    NetworkReads, READ_LIMIT, READS_AT_ONCE, leave_stuck_reads, nothing_mounted, reads_out,
};
pub use filter::{Facet, Filter, ParseError};
pub use hash::{hash_bytes, hash_file, hash_open};
pub use index::{
    GIVE_UP_AFTER, Progress, Rehash, Report, TreeWalk, abandonable, is_indexed_path, read_meta,
};
pub use order::{Order, SortBy, SortKey};
pub use roots::{BackupDefault, Change, Pairing, Roots, Watcher};
pub use thumbs::{Thumb, Thumbs};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no data directory: XDG_DATA_HOME is not set and the platform names none")]
    NoDataDir,
    #[error("no cache directory: XDG_CACHE_HOME is not set and the platform names none")]
    NoCacheDir,
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("library database: {0}")]
    Db(#[from] rusqlite::Error),
    /// A pass its caller left behind ([`abandonable`]), stopped
    /// before it wrote anything more.
    #[error("the pass was left behind; nothing more written")]
    Abandoned,
    #[error("filter: {0}")]
    Filter(#[from] ParseError),
    /// A SQLite file that is not a greycard library: another
    /// program's, or one made by hand. Left alone rather than
    /// rebuilt over.
    #[error("{0} is not a greycard library")]
    NotALibrary(PathBuf),
    /// A library written by a later build. Refused rather than
    /// rebuilt, since the later build may still want it.
    #[error("{path} is schema {found}, written by a later greycard than this one ({ours})")]
    NewerSchema {
        path: PathBuf,
        found: i32,
        ours: i32,
    },
    /// An older library opened read-only, which cannot be brought
    /// up to date without writing.
    #[error("{0} is an older library; open it for writing once to rebuild it")]
    NeedsRebuild(PathBuf),
}

impl Error {
    /// The library file the error's words name, if they do.
    pub fn path(&self) -> Option<&Path> {
        match self {
            Error::NotALibrary(path)
            | Error::NeedsRebuild(path)
            | Error::NewerSchema { path, .. } => Some(path),
            _ => None,
        }
    }

    /// Whether another connection held the library's lock past the wait
    /// for it: nothing was written, and the same write may go later.
    pub fn is_locked(&self) -> bool {
        matches!(self, Error::Db(e) if e.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy))
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// The schema this build writes, raised by a step that changes a
/// table, a column, or an index. A fix that only needs files read
/// again (a maker's tags, a lens, a sidecar's words) takes no step: it
/// raises a reader's version (`READER_VERSIONS`, `readers.rs`).
///
/// A library at an older version is dropped and rebuilt on open: it is
/// a cache, and a migration would
/// be more code than the rebuild costs. The exception is a step that
/// only adds columns a pass can fill without rehashing anything:
/// [`MIGRATIONS`] holds those, and a library they reach is brought up
/// in place, its rows marked for the next pass to fill. A newer one
/// is refused.
pub const SCHEMA_VERSION: i32 = POSITION_FROM + 1;

/// The version the step that reads keywords again for their paths
/// steps from: the one number to change when the step is renumbered.
/// Every row with keywords, and every row with an XMP beside it and no
/// `.gcd`, has its sidecar read once more, since a build before read a
/// packet's keywords from its flat list alone (`dc:subject`) and the
/// row holds the leaves; and every file's embedded words that named
/// keywords are read again likewise. Nothing else of the file is read.
pub(crate) const KEYWORD_PATHS_FROM: i32 = 37;

/// The version the step that adds `edit_marks` steps from: the one
/// number to change when the step is renumbered.
pub(crate) const EDIT_MARKS_FROM: i32 = 38;

/// The version the step that reads a Panasonic RW2's EXIF again for
/// its GPS steps from: the one number to change when the step is
/// renumbered.
pub(crate) const RW2_GPS_FROM: i32 = 39;

/// The version the step that adds what Info says of how a frame was
/// taken steps from: the one number to change when the step is
/// renumbered. `style_settings` holds what a Fujifilm frame had set on
/// top of its film simulation
/// (`CameraStyle::settings`), and the rest `greycard_core::raw::Taking`; each is
/// NULL where the file does not say.
pub(crate) const TAKING_FROM: i32 = 40;

/// The version the step that adds `artist` and `copyright` steps from:
/// the one number to change when the step is renumbered.
pub(crate) const RIGHTS_FROM: i32 = 41;

/// The version the step that reads a Fujifilm frame's maker note again
/// for its white balance shift steps from: the one number to change
/// when the step is renumbered.
pub(crate) const FUJI_WB_SHIFT_FROM: i32 = 42;

/// The version the step that reads unfixed Fujifilm `.raf` rows again
/// for lifted DR200/DR400 recipes steps from: the one number to change
/// when the step is renumbered.
pub(crate) const FUJI_DR_RECIPES_FROM: i32 = 43;

/// The version the step that scores pictures again by their color steps
/// from: the one number to change when the step is renumbered.
pub(crate) const PICTURE_COLOR_FROM: i32 = 44;

/// The version the position-columns step migrates from: the one number
/// to change when the step is renumbered, with [`SCHEMA_VERSION`]
/// following it.
pub(crate) const POSITION_FROM: i32 = 45;

/// The step from [`KEYWORD_PATHS_FROM`]. Embedded words are read again
/// only where they named keywords: a packet that holds paths and no
/// `dc:subject` (only `lr:hierarchicalSubject`, or only
/// `digiKam:TagsList`) was read before as no keywords, and this step
/// does not read it again. We accept that: Adobe's tools always write
/// `dc:subject`, and digiKam writes both; a re-index reads it.
const KEYWORD_PATHS_STEP: &str = "UPDATE files SET sidecar_hash = NULL
         WHERE sidecar_hash IS NOT NULL AND (sidecar IS NULL OR keywords <> '[]');
     UPDATE files SET camera_words = NULL WHERE camera_words LIKE '%\"keywords\":[\"%';";

/// The frame's position, a coordinate at a time, one text for
/// [`SCHEMA`] and [`POSITION_FROM`]'s step both: none where the
/// sidecar withholds it, else the sidecar's, else the camera's.
macro_rules! pos {
    (lat) => {
        "CASE WHEN sidecar_pos_removed <> 0 THEN NULL WHEN sidecar_lat IS NOT NULL THEN sidecar_lat ELSE gps_lat END"
    };
    (lon) => {
        "CASE WHEN sidecar_pos_removed <> 0 THEN NULL WHEN sidecar_lat IS NOT NULL THEN sidecar_lon ELSE gps_lon END"
    };
    (alt) => {
        "CASE WHEN sidecar_pos_removed <> 0 THEN NULL WHEN sidecar_lat IS NOT NULL THEN sidecar_alt ELSE gps_alt END"
    };
}

/// `taken_at`'s expression, one text for [`SCHEMA`] and the step from
/// schema 11 both: `taken` moved by `shift` seconds, worked out by
/// SQLite as the row is read (a virtual column, which `ALTER TABLE`
/// can add where a stored one it cannot) and kept in an index, so a
/// hundred thousand frames sort by it without a pass in Rust. `taken`
/// itself stays the EXIF's own, and a row with no shift reads it as
/// it is, so a date with no time keeps its form.
macro_rules! taken_at {
    () => {
        "CASE WHEN shift = 0 THEN taken ELSE datetime(taken, shift || ' seconds') END"
    };
}

/// Before adding a step that changes no table, see `readers.rs`: the
/// ones here that only have files read again are from before it.
///
/// The steps a library is brought up by in place rather than rebuilt:
/// from the version on the left to the next, the statements on the
/// right. Schema 3 added the maker's rendering tags, which the camera
/// match groups frames by; a schema 2 row gets them from the next
/// pass over its folder, which reads the tags of every row whose
/// `style_read` is zero and nothing else of the file. Schema 4 added
/// whether the sidecar holds a develop (`edited`) and the quarter
/// turns its picture is shown at (`turns`), both read from the
/// sidecar beside the meta; a schema 3 row's sidecar hash is cleared
/// so the next pass over its folder reads the sidecar again and fills
/// them, and nothing else of the file is read. Schema 5 added the
/// whole file's BLAKE3 (`whole_hash`, notes §216), which only a backup
/// or a bring-back fills, so a schema 4 row simply has none. Schema 6
/// added two tables beside `files` for a frame's sidecar on its
/// archive copy (§233): `archive_writes`, what we last wrote there,
/// and `pending`, the writes that could not be made yet. Both are
/// keyed by the frame's content hash and the archive root, not by a
/// row, so a row forgotten or pruned does not take them with it; a
/// schema 5 library gains them empty. Schema 7 adds nothing: the style
/// reader learned Nikon's, Sony's and Panasonic's maker notes, and a
/// frame with a setting on that replaces its style, or one not known,
/// now has no group whatever its maker, so every schema 6 row with a
/// maker is marked unread and the next pass over its folder reads its
/// tags again and nothing else of the file. Schema 8 adds whether the
/// sidecar records an export (`exported`), read from the sidecar as
/// `edited` is, so a schema 7 row's sidecar hash is cleared and the
/// next pass over its folder fills it; the same pass counts a frame as
/// `edited` by the edit applied, not by a history left behind a reset.
/// Schema 9 adds the develop key of the sidecar's edit (`develop_key`,
/// `greycard_edit::Edit::develop_key`, the name the pictures made from
/// the edit are kept under), read by the same pass; no hash is cleared
/// this time: an edited row with no key yet has its sidecar read again
/// on the next pass over its folder ([`index`]'s `same_sidecar`), and
/// nothing else is read. Schema 10 adds the `versions` table
/// (a row for each version a sidecar keeps beside the file's
/// own, keyed by the file's row and the version's id, going with the
/// file's row), read by the same pass; every sidecar hash is cleared
/// as schema 8 did, so the next pass over each folder fills it. Schema
/// 11 adds the file's kind of mosaic (`mosaic`: bayer, xtrans, other,
/// none for a picture or a raw that is not a mosaic, unknown for one
/// that would not say), which the editor's demosaic menu and a sync's
/// demosaic check ask before reading the file; a schema 10 row has it
/// NULL, and the next pass over its folder reads it (an image's
/// description, no samples) and nothing else of the file. Schema 12
/// adds the capture time's shift from the sidecar's meta (`shift`,
/// seconds) and the time it makes (`taken_at`, a virtual column worked
/// out from `taken` and `shift`, with an index, which is what a list
/// sorted by capture time and the Day facet read). A schema 11 row
/// comes up with no shift, and every sidecar hash is cleared as schema
/// 10's step did, so the next pass over each folder reads the shift a
/// sidecar may already carry (written by this build on another
/// machine, and indexed here by an older one that passed it over).
/// Schema 13 adds the `looks` table, a frame's signature and focus
/// score from its preview ([`bursts`]), made when the bursts are first
/// asked for; a schema 12 library gains it empty. Schema 14 adds the
/// frame's focus score from its preview (`focus`,
/// `greycard_core::sharpness::focus_score`), which the sort, the
/// `focus` term, and a burst's order read; a schema 13 row has it
/// NULL, and the scorer ([`score`]) reads its preview, the pass
/// nothing. The looks kept go, since their focus was
/// the variance of the Laplacian, and are made again with the score.
/// Schema 15 adds nothing: the style reader learned Olympus's and OM
/// System's maker note, so every row of theirs that has no maker yet
/// is marked unread, and the next pass over its folder reads its tags
/// and nothing else of the file. Schema 16 adds nothing either: the
/// reader learned Olympus's Gradation Auto, which a schema 15 row holds
/// as no style (a setting not known leaves no group key,
/// `CameraStyle::group_key`), so every Olympus and OM System row with
/// no style is marked unread the same way; one with a style read the
/// tag as it reads now. Schema 17 adds the camera's frame
/// (`camera_frame`, `greycard_core::raw::CameraFrame::to_text`, NULL
/// for none), which a frame shot at an aspect the sensor is not opens
/// at; it is read with the maker's tags, so every Olympus and OM
/// System row is marked unread and the next pass over its folder reads
/// its tags (the maker note, from the file's head) and nothing else.
/// Every other row has none, and no maker but these two is read.
/// Schema 19 adds nothing: the style reader learned Hasselblad's one
/// rendering, so every Hasselblad 3FR row with no maker is marked
/// unread and the next pass reads its tags, as schema 14's step did;
/// a Sony-made Hasselblad's ARW, which the reader leaves as it was, is
/// not. Schema 20 adds the `mounts` table, the mount points of the
/// shares passes have read ([`index`]'s `mounts`); a schema 19 library
/// gains it empty, and a pass over each share fills it. Schema 21 adds
/// nothing: the style reader learned a Leica M11's film style, so
/// every Leica DNG row with no maker is marked unread and the next
/// pass reads its tags, as schema 19's step did; the reader holds the
/// style to the M11's own DNG, so the others read as before, with
/// their maker now named. Schema 22 adds the
/// lift a frame's capture gives a new edit of it (`lift`, stops,
/// `Probe::exposure_lift`: a Fujifilm DR200 or DR400 frame's; 0 for
/// none, NULL not read yet), which a listing gives a frame's start
/// without opening its raw; a schema 21 row that is not a RAF has none
/// and is marked read, and a RAF row's next pass reads the file's head
/// for it, once, and nothing else. Schema 23 adds `camera_stars`: the
/// stars the raw's own head gives, 0 for none, apart from the frame's
/// rating (a `.gcd`'s or an XMP's may stand over them); NULL until
/// read, so every row before it is, and a later pass over its folder
/// reads the raw's head once for a frame nothing else rates. Schema 24
/// adds `style_failed`: the version of the build whose read of the
/// maker's tags completed and found none it could take (NULL for none),
/// so a row it names is not read again until the file changes (which
/// clears it) or a build of another version reads it, once. Every row
/// before it comes up NULL, and nothing is read for the step. It adds
/// `exif_unread` too: 1 for a row whose EXIF is to be read again with
/// the file unchanged, a new file's probe an I/O error cut short (the
/// row is written all the same, so the frame shows), NULL otherwise.
/// The step marks the Panasonic and Olympus or OM rows with no lens,
/// whose lens names a later reader finds, so each is read once. Schema
/// 25 adds `own_render`: 1 for a DNG that carries its own render
/// (`Probe::own_render`, a phone's), which a new edit of it starts
/// with, 0 otherwise; read with the lift, whose NULL still says the
/// frame's start is not read. The step marks every DNG row's start
/// unread, and the next pass over its folder reads the file's IFDs
/// for it, once. Schema 26 adds nothing: the reader learned Fujifilm's
/// D-Range Priority lift and camera-match group, so every `.raf` row
/// has its `lift` cleared and `style_read` zeroed, and the next pass
/// over its folder re-reads the file's head. Schema 27 adds nothing:
/// the reader learned that Fujifilm's DR Auto at 100% is fixed, so
/// every `.raf` row with `style_fixed = 0` has `style_read` zeroed and
/// the next pass over its folder re-reads its maker note. Schema 28
/// adds nothing: a DNG with a gain table map and no tone curve now
/// carries its own render, so every `.dng` row not marked with one has
/// its `lift` cleared, and the next pass over its folder reads its
/// IFDs for it, once. The same step marks every Sony A7 V and a7R VI
/// row's EXIF unread, for the lens the reader before misnamed. Schema
/// 29 adds `camera_words`: the title, caption, keywords, and label the
/// XMP packet a file embeds gives (a JPEG or a DNG Lightroom saved its
/// metadata into), as a `Meta`'s JSON, `{}` for none, NULL until read:
/// what a frame with no `.gcd` and no XMP beside it shows, as its
/// camera's stars are. Every row before it comes up NULL, so a pass over
/// its folder reads the head of each file nothing of ours rates or
/// names, once, as schema 23's step did for the stars; the step marks
/// the rows of raws Lightroom never writes into (none but a DNG) read
/// for none, where their stars are read already. Schema 30 adds nothing:
/// the reader now treats nonzero Fujifilm Color (on color simulations),
/// Color Chrome Effect, and Color Chrome FX Blue as not fixed, so every
/// `.raf` row with `style_fixed = 1` has `style_read` zeroed and the
/// next pass over its folder re-reads its maker note. Schema 31 adds
/// nothing: the style reader learned a Ricoh GR's Image Control, so
/// every Ricoh DNG row with no maker is marked unread and the next pass
/// reads its tags, as schema 21's step did for Leica's; a Pentax body
/// of Ricoh's make reads as before, once more. Schema 32 adds nothing:
/// a DNG with a transparency mask (a merged panorama's) now has a
/// camera frame, so every DNG row has its maker's tags marked unread,
/// and the next pass over its folder reads its head for the frame,
/// once. Schema 33 adds `style_recipe`: a Fujifilm DR100 frame's
/// deterministic non-neutral settings (`CameraStyle::recipe`, NULL for
/// neutral frames, DR > 100%, D-Range Priority, and other makers), so
/// every `.raf` row with `style_fixed = 0` has `style_read` zeroed and
/// the next pass over its folder re-reads its maker note.
///
/// Schema 34 adds `bracket` and `shot`: the frame's place in a
/// sequence the camera shot (`greycard_core::decode::Sequence`), read
/// from the maker note with the maker's tags; `bracket` is the kind
/// (`focus`), and both are NULL for a frame that is not a shot of one,
/// which Stack bursts groups by its time and look. Only an Olympus or
/// OM System focus bracket is read. As schema 17's step did, every
/// Olympus and OM System row is marked unread, and the next pass over
/// its folder reads its maker note once and nothing else of the file;
/// until then Stack bursts reads the sequence of an unread row itself.
///
/// Schema 35 adds nothing: a DNG's own `BaselineExposure` now goes into
/// its lift, so every DNG row's lift is read again, once.
///
/// Schema 36 adds `gps_lat`, `gps_lon` and `gps_alt`: where the
/// camera's GPS put the frame (`Probe::gps`), NULL for none, so the
/// geotag sheet knows which frames have a position without reading a
/// header. Where the step adds them,
/// it marks every row's EXIF unread ([`WHEN_ADDED`]), and the next
/// pass over its folder reads each file's head again, once.
///
/// Schema 37 adds `made_from`: the frame a picture is an export of ours
/// from, as its packet's `greycard:Source` names it
/// (`greycard_edit_io::xmp::made_from`), empty for a file whose packet
/// was read and names none, and NULL where it was never looked for (a
/// raw, a row from before, a head that would not read): what
/// keeps an export named as the camera's JPEG out of the pairs
/// ([`pairs::COMPANION_SQL`]) and the bursts. It is read with the words
/// (`camera_words`), from the same packet in the same read, and written
/// with them, so it says something only where they are read. The step
/// marks unread the words of each JPEG, TIFF, and PNG row (the kinds an
/// export is written as that the index lists) that has a raw of its stem
/// in its folder, the one place the mark says anything, so the next pass
/// over its folder reads that file's packet once, a few pieces of its
/// head, and nothing else; a picture with no raw of its stem and a raw's
/// row are not touched, nor is any file hashed. A picture left NULL that
/// a raw of its stem comes beside later is read the same way by the
/// first pass over its folder to find the raw there. It adds
/// `sidecar_size` too, the length of the `.gcd` the row was read from,
/// so a delete can take a raw's row as its sidecar's word only while the
/// `.gcd` is of the size and the time the row has ([`Mark`]); a row from
/// before, NULL there, has its `.gcd` read once more by the next pass
/// over its folder, which reads it anyway to hash it. And it adds
/// `sidecar_unsure`, set where the `.gcd` would not read whole or a
/// newer build wrote it, so a delete asks that sidecar itself rather
/// than take the row's word that it records no export.
/// Until that pass a plain-named export beside its raw is paired as it
/// was before.
///
/// Schema 38 adds nothing: keywords are kept as paths, so the rows
/// that hold them are read again, once ([`KEYWORD_PATHS_FROM`]).
///
/// Schema 39 adds `edit_marks` to `files` and `versions`: whether the
/// edit crops and whether it uses learned denoise ([`EditMarks`]), so
/// a thumbnail shows both before its sidecar is read. Where the step
/// adds them, it clears the sidecar's hash of each row that can carry
/// a mark (an edited frame, or one with versions), and the next pass
/// reads those sidecars once ([`WHEN_ADDED`]).
///
/// Schema 40 adds nothing: some Panasonic bodies keep the GPS IFD only
/// in the EXIF of the JPEG their RW2 embeds, which the reader now
/// reads, so every Panasonic RW2 row with no position has its EXIF
/// read again, once ([`RW2_GPS_FROM`]).
///
/// Schema 41 adds how the camera was set, for Info: `style_settings`,
/// what a Fujifilm frame had set on top of its film simulation
/// (`CameraStyle::settings`), and `exposure_bias`, `program`,
/// `metering`, `flash`, `white_balance`, and `light_source`
/// (`greycard_core::raw::Taking`), each NULL where the file does not
/// say. Where the step adds them, it marks every row's EXIF unread and
/// zeroes every `.raf` row's `style_read` ([`WHEN_ADDED`]), and the
/// next pass over its folder reads each file's head, and a RAF's maker
/// note, again, once.
///
/// Schema 42 adds `artist` and `copyright`: the file's own EXIF
/// `Artist` and `Copyright` (`Probe::artist`), NULL for none, so the
/// window shows them over a selection without opening a file. Where the
/// step adds them, it marks every row's EXIF unread ([`WHEN_ADDED`]),
/// and the next pass over its folder reads each file's head again,
/// once.
///
/// Schema 43 adds nothing: a white balance shift is of a Fujifilm
/// frame's look now, unless its body is measured to carry the shift in
/// the raw, so every `.raf` row has `style_read` zeroed and the next
/// pass over its folder re-reads its maker note
/// ([`FUJI_WB_SHIFT_FROM`]).
///
/// Schema 44 adds nothing: lifted Fujifilm DR200 and DR400 frames
/// (Manual or DR Auto) now carry `style_recipe` alongside DR100 frames,
/// so every unfixed `.raf` row (`style_fixed = 0`) has `style_read`
/// zeroed and the next pass over its folder re-reads its maker note
/// ([`FUJI_DR_RECIPES_FROM`]).
///
/// Schema 45 adds nothing: a picture file's focus score and look are
/// made from its color, by its profile, where its samples were taken
/// for sRGB's before. The scores and looks of the formats that may
/// decode to linear floats (TIFF, JPEG XL, and HEIF) go, and are made
/// again ([`PICTURE_COLOR_FROM`]).
///
/// Schema 46 adds the frame's position as its sidecar says it, so the
/// filter answers "has a position" for a whole folder without opening
/// a file. `sidecar_lat`, `sidecar_lon`, and `sidecar_alt` hold the
/// place set here, or another tool's in the XMP beside the frame while
/// none is set here. `sidecar_pos_removed` is 1 where the position was
/// removed here (`Place::Withheld`), which holds the camera's back. The
/// generated columns `pos_lat`, `pos_lon`, and `pos_alt` resolve those
/// over the camera's. Where the step adds them, every sidecar is read
/// once more ([`POSITION_FROM`], [`WHEN_ADDED`]).
const MIGRATIONS: &[(i32, &str)] = &[
    (
        2,
        "ALTER TABLE files ADD COLUMN maker TEXT;
         ALTER TABLE files ADD COLUMN style TEXT;
         ALTER TABLE files ADD COLUMN style_fixed INTEGER NOT NULL DEFAULT 0;
         ALTER TABLE files ADD COLUMN peripheral INTEGER;
         ALTER TABLE files ADD COLUMN style_read INTEGER NOT NULL DEFAULT 0;
         CREATE INDEX IF NOT EXISTS files_style ON files(model, style);",
    ),
    (
        3,
        "ALTER TABLE files ADD COLUMN edited INTEGER NOT NULL DEFAULT 0;
         ALTER TABLE files ADD COLUMN turns INTEGER NOT NULL DEFAULT 0;
         UPDATE files SET sidecar_hash = NULL WHERE sidecar IS NOT NULL;",
    ),
    (4, "ALTER TABLE files ADD COLUMN whole_hash TEXT;"),
    (5, SYNC_SCHEMA),
    (
        6,
        "UPDATE files SET style_read = 0 WHERE maker IS NOT NULL;",
    ),
    (
        7,
        "ALTER TABLE files ADD COLUMN exported INTEGER NOT NULL DEFAULT 0;
         UPDATE files SET sidecar_hash = NULL WHERE sidecar IS NOT NULL;",
    ),
    (
        8,
        "ALTER TABLE files ADD COLUMN develop_key INTEGER;
         CREATE TABLE IF NOT EXISTS meta (name TEXT PRIMARY KEY, value TEXT NOT NULL);",
    ),
    (
        9,
        "CREATE TABLE IF NOT EXISTS versions (
             file        INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
             version     TEXT NOT NULL,
             name        TEXT NOT NULL,
             made        INTEGER NOT NULL,
             position    INTEGER NOT NULL,
             edited      INTEGER NOT NULL DEFAULT 0,
             exported    INTEGER NOT NULL DEFAULT 0,
             develop_key INTEGER,
             PRIMARY KEY (file, version)
         );
         UPDATE files SET sidecar_hash = NULL WHERE sidecar IS NOT NULL;",
    ),
    (10, "ALTER TABLE files ADD COLUMN mosaic TEXT;"),
    (
        11,
        concat!(
            "ALTER TABLE files ADD COLUMN shift INTEGER NOT NULL DEFAULT 0;
             ALTER TABLE files ADD COLUMN taken_at TEXT GENERATED ALWAYS AS (",
            taken_at!(),
            ") VIRTUAL;
             CREATE INDEX IF NOT EXISTS files_taken_at ON files(taken_at);
             UPDATE files SET sidecar_hash = NULL WHERE sidecar IS NOT NULL;"
        ),
    ),
    (12, bursts::LOOKS_SCHEMA),
    (
        13,
        "ALTER TABLE files ADD COLUMN focus REAL;
         DELETE FROM looks;",
    ),
    (
        14,
        "UPDATE files SET style_read = 0 WHERE maker IS NULL
             AND (make LIKE 'OLYMPUS%' OR make LIKE 'OM Digital%');",
    ),
    (
        15,
        "UPDATE files SET style_read = 0 WHERE style IS NULL
             AND (make LIKE 'OLYMPUS%' OR make LIKE 'OM Digital%');",
    ),
    (
        16,
        "UPDATE files SET style_read = 0
             WHERE make LIKE 'OLYMPUS%' OR make LIKE 'OM Digital%';",
    ),
    // A DNG's focus score and look made again: they were made from the
    // first preview its file lists, which a camera may write as a
    // 160 px thumbnail ahead of its full-size one.
    (
        17,
        "UPDATE files SET focus = NULL WHERE lower(name) LIKE '%.dng';
         DELETE FROM looks WHERE file IN
             (SELECT id FROM files WHERE lower(name) LIKE '%.dng');",
    ),
    (
        18,
        "UPDATE files SET style_read = 0 WHERE maker IS NULL AND make LIKE 'Hasselblad%'
             AND lower(name) LIKE '%.3fr';",
    ),
    (19, index::MOUNTS_SCHEMA),
    (
        20,
        "UPDATE files SET style_read = 0 WHERE maker IS NULL AND make LIKE 'Leica%'
             AND lower(name) LIKE '%.dng';",
    ),
    (
        21,
        "UPDATE files SET lift = 0 WHERE lower(name) NOT LIKE '%.raf';",
    ),
    // Every row is from before the camera's stars: the column comes in
    // NULL (`COLUMNS_ADDED`), so each is read once more by a later pass
    // over its folder that needs them, and no row is written here.
    (22, ""),
    // `style_failed` comes in NULL (`COLUMNS_ADDED`): no row failed
    // yet. The Panasonic and Olympus or OM rows with no lens are marked
    // to have their EXIF read once more, for the lens names their
    // makers' tags give, nothing else of them touched.
    (
        23,
        "UPDATE files SET exif_unread = 1 WHERE (lens IS NULL OR lens = '')
             AND (make LIKE 'Panasonic%' OR make LIKE 'OLYMPUS%' OR make LIKE 'OM Digital%');",
    ),
    (
        24,
        "UPDATE files SET lift = NULL WHERE lower(name) LIKE '%.dng';",
    ),
    // Fujifilm D-Range Priority frames now carry a lift (+1/+2 stops)
    // and their own camera-match group; mark every RAF's lift and style
    // unread so the next pass over its folder re-reads the head.
    (
        25,
        "UPDATE files SET lift = NULL, style_read = 0 WHERE lower(name) LIKE '%.raf';",
    ),
    // Fujifilm DR Auto frames where the camera chose 100% are now fixed;
    // re-read the maker note on unfixed RAF rows without touching lift.
    (
        26,
        "UPDATE files SET style_read = 0 WHERE lower(name) LIKE '%.raf' AND style_fixed = 0;",
    ),
    // A DNG with a gain table map and no tone curve (a Galaxy's linear
    // DNG) now carries its own render; read the start of every DNG row
    // not marked with one again. The reader also named every full-frame
    // lens on a Sony A7 V or a7R VI a Sigma 24-70mm (lens id 514 read at
    // the wrong offset); mark those bodies' rows to have their EXIF read
    // once more, whatever lens they hold. rawler's clean make and model
    // are what the row stores, and its fix matches the model by prefix.
    (
        27,
        "UPDATE files SET lift = NULL WHERE lower(name) LIKE '%.dng' AND own_render = 0;
         UPDATE files SET exif_unread = 1 WHERE make LIKE 'Sony%'
             AND (model LIKE 'ILCE-7M5%' OR model LIKE 'ILCE-7RM6%');",
    ),
    // The words a JPEG, a TIFF, or a DNG embeds: read once for every
    // row whose file may hold them, and for any row whose stars are not
    // read yet; the other raws' rows are read for none.
    (
        28,
        "UPDATE files SET camera_words = '{}' WHERE camera_stars IS NOT NULL
             AND NOT (lower(name) LIKE '%.jpg' OR lower(name) LIKE '%.jpeg'
                 OR lower(name) LIKE '%.tif' OR lower(name) LIKE '%.tiff'
                 OR lower(name) LIKE '%.dng');",
    ),
    // Fujifilm frames with nonzero Color (on color simulations), Color
    // Chrome Effect, or Color Chrome FX Blue are now marked not fixed;
    // re-read the maker note on fixed RAF rows without touching lift.
    (
        29,
        "UPDATE files SET style_read = 0 WHERE lower(name) LIKE '%.raf' AND style_fixed = 1;",
    ),
    (
        30,
        "UPDATE files SET style_read = 0 WHERE maker IS NULL AND make LIKE 'Ricoh%'
             AND lower(name) LIKE '%.dng';",
    ),
    // A DNG with a transparency mask now has a camera frame: read every
    // DNG row's head for it once, whatever a read before found.
    (
        31,
        "UPDATE files SET style_read = 0, style_failed = NULL WHERE lower(name) LIKE '%.dng';",
    ),
    // Fujifilm DR100 frames with deterministic non-neutral tweaks now
    // carry `style_recipe` (`COLUMNS_ADDED`); re-read the maker note on
    // unfixed RAF rows without touching lift or already-fixed rows.
    (
        32,
        "UPDATE files SET style_read = 0 WHERE lower(name) LIKE '%.raf' AND style_fixed = 0;",
    ),
    // An Olympus or OM System focus bracket's shots: the maker note
    // read again for the frame's place in the bracket.
    (
        33,
        "UPDATE files SET style_read = 0
             WHERE make LIKE 'OLYMPUS%' OR make LIKE 'OM Digital%';",
    ),
    // A DNG's own `BaselineExposure` now goes into the lift a new edit
    // of it starts with (`baseline::file_lift`): read the start of every
    // DNG row again, once.
    (
        34,
        "UPDATE files SET lift = NULL WHERE lower(name) LIKE '%.dng';",
    ),
    // The camera's GPS comes in NULL
    // (`COLUMNS_ADDED`); where they are added, every row's EXIF is
    // read again once (`WHEN_ADDED`).
    (35, ""),
    // `made_from` comes in NULL (`COLUMNS_ADDED`); the packet it is read
    // from is read again, with the words, for every picture an export
    // may be that has a raw of its stem beside it, the one place the
    // mark says anything (`stemkey`, against the raws' keys gathered
    // once). A picture with no raw of its stem is left as it was.
    (
        36,
        "UPDATE files SET camera_words = NULL
             WHERE (lower(name) LIKE '%.jpg' OR lower(name) LIKE '%.jpeg'
                 OR lower(name) LIKE '%.tif' OR lower(name) LIKE '%.tiff'
                 OR lower(name) LIKE '%.png')
               AND stemkey(folder, name) IN
                   (SELECT pairkey(pr.folder, pr.name, 'raw') FROM files AS pr);",
    ),
    (KEYWORD_PATHS_FROM, KEYWORD_PATHS_STEP),
    // `edit_marks` comes in 0 on `files` and `versions`
    // (`COLUMNS_ADDED`); where it is added, the sidecars that can carry
    // a mark are read again once (`WHEN_ADDED`).
    (EDIT_MARKS_FROM, ""),
    // A Panasonic RW2's GPS from its embedded JPEG's EXIF: the rows
    // with no position read again, once.
    (
        RW2_GPS_FROM,
        "UPDATE files SET exif_unread = 1 WHERE make LIKE 'Panasonic%'
             AND lower(name) LIKE '%.rw2' AND gps_lat IS NULL;",
    ),
    // How the camera was set comes in NULL (`COLUMNS_ADDED`); where it is
    // added, every row's EXIF is read again once, and every RAF's maker
    // note, which reads where its EXIF does not (`WHEN_ADDED`).
    (TAKING_FROM, ""),
    // `artist` and `copyright` come in NULL (`COLUMNS_ADDED`); where
    // they are added, every row's EXIF is read again once
    // (`WHEN_ADDED`).
    (RIGHTS_FROM, ""),
    // A white balance shift is of a Fujifilm frame's look now, on every
    // body but those measured to carry it in the raw: a shifted frame
    // read as fixed is not, and a recipe is named with its shift, so
    // every RAF's maker note reads again, once.
    (
        FUJI_WB_SHIFT_FROM,
        "UPDATE files SET style_read = 0 WHERE lower(name) LIKE '%.raf';",
    ),
    // Lifted Fujifilm DR200 and DR400 frames (Manual or DR Auto) now
    // carry `style_recipe` alongside DR100 frames; re-read unfixed RAF
    // rows once without touching already-fixed rows or `lift`.
    (
        FUJI_DR_RECIPES_FROM,
        "UPDATE files SET style_read = 0 WHERE lower(name) LIKE '%.raf' AND style_fixed = 0;",
    ),
    // A picture's focus score and look made again where its samples may
    // be linear floats, which were read as sRGB's values. A JPEG's or a
    // PNG's never are: only one under a profile that is not sRGB's
    // scores otherwise now, and theirs stay until the file changes.
    (
        PICTURE_COLOR_FROM,
        "DELETE FROM looks WHERE file IN
             (SELECT id FROM files WHERE lower(name) LIKE '%.tif' OR lower(name) LIKE '%.tiff'
                 OR lower(name) LIKE '%.jxl' OR lower(name) LIKE '%.heic'
                 OR lower(name) LIKE '%.heif' OR lower(name) LIKE '%.hif');
         UPDATE files SET focus = NULL
             WHERE lower(name) LIKE '%.tif' OR lower(name) LIKE '%.tiff'
                 OR lower(name) LIKE '%.jxl' OR lower(name) LIKE '%.heic'
                 OR lower(name) LIKE '%.heif' OR lower(name) LIKE '%.hif';",
    ),
    // The position's columns come in (`COLUMNS_ADDED`), and where they
    // do every sidecar is read once more (`WHEN_ADDED`).
    (POSITION_FROM, ""),
];

/// The statements a step runs only where it added its columns
/// ([`COLUMNS_ADDED`]): a read again of what the columns are for, which
/// a library that already has them (one a build of this schema wrote
/// and an older one marked back) has made already.
///
/// The `edit_marks` step reads again only the sidecars that can carry a
/// mark: a frame with no edit has neither crop nor learned denoise (no
/// start of a new edit has either), so a row neither edited nor with
/// versions is left as it was.
const WHEN_ADDED: &[(i32, &str)] = &[
    (35, "UPDATE files SET exif_unread = 1;"),
    (
        EDIT_MARKS_FROM,
        "UPDATE files SET sidecar_hash = NULL WHERE sidecar IS NOT NULL
             AND (edited <> 0 OR id IN (SELECT file FROM versions));",
    ),
    (
        TAKING_FROM,
        "UPDATE files SET exif_unread = 1;
         UPDATE files SET style_read = 0 WHERE lower(name) LIKE '%.raf';",
    ),
    (RIGHTS_FROM, "UPDATE files SET exif_unread = 1;"),
    (
        POSITION_FROM,
        "UPDATE files SET sidecar_hash = NULL WHERE sidecar_hash IS NOT NULL;",
    ),
];

/// The columns a step adds, by the version it steps from: added before
/// the step's statements, and only where the table lacks them, so a
/// step met again (a library a build of this schema wrote and an older
/// one marked back) adds nothing twice. The steps before these add
/// theirs in their statements.
const COLUMNS_ADDED: &[(i32, &str, &str, &str)] = &[
    (16, "files", "camera_frame", "TEXT"),
    (21, "files", "lift", "REAL"),
    (22, "files", "camera_stars", "INTEGER"),
    (23, "files", "style_failed", "TEXT"),
    (23, "files", "exif_unread", "INTEGER"),
    (24, "files", "own_render", "INTEGER NOT NULL DEFAULT 0"),
    (28, "files", "camera_words", "TEXT"),
    (32, "files", "style_recipe", "TEXT"),
    (33, "files", "bracket", "TEXT"),
    (33, "files", "shot", "INTEGER"),
    (35, "files", "gps_lat", "REAL"),
    (35, "files", "gps_lon", "REAL"),
    (35, "files", "gps_alt", "REAL"),
    (36, "files", "made_from", "TEXT"),
    (36, "files", "sidecar_size", "INTEGER"),
    (36, "files", "sidecar_unsure", "INTEGER"),
    (
        EDIT_MARKS_FROM,
        "files",
        "edit_marks",
        "INTEGER NOT NULL DEFAULT 0",
    ),
    (
        EDIT_MARKS_FROM,
        "versions",
        "edit_marks",
        "INTEGER NOT NULL DEFAULT 0",
    ),
    (TAKING_FROM, "files", "style_settings", "TEXT"),
    (TAKING_FROM, "files", "exposure_bias", "REAL"),
    (TAKING_FROM, "files", "program", "INTEGER"),
    (TAKING_FROM, "files", "metering", "INTEGER"),
    (TAKING_FROM, "files", "flash", "INTEGER"),
    (TAKING_FROM, "files", "white_balance", "INTEGER"),
    (TAKING_FROM, "files", "light_source", "INTEGER"),
    (RIGHTS_FROM, "files", "artist", "TEXT"),
    (RIGHTS_FROM, "files", "copyright", "TEXT"),
    (POSITION_FROM, "files", "sidecar_lat", "REAL"),
    (POSITION_FROM, "files", "sidecar_lon", "REAL"),
    (POSITION_FROM, "files", "sidecar_alt", "REAL"),
    (
        POSITION_FROM,
        "files",
        "sidecar_pos_removed",
        "INTEGER NOT NULL DEFAULT 0",
    ),
    (
        POSITION_FROM,
        "files",
        "pos_lat",
        concat!("REAL GENERATED ALWAYS AS (", pos!(lat), ") VIRTUAL"),
    ),
    (
        POSITION_FROM,
        "files",
        "pos_lon",
        concat!("REAL GENERATED ALWAYS AS (", pos!(lon), ") VIRTUAL"),
    ),
    (
        POSITION_FROM,
        "files",
        "pos_alt",
        concat!("REAL GENERATED ALWAYS AS (", pos!(alt), ") VIRTUAL"),
    ),
];

/// Add any columns in [`COLUMNS_ADDED`] for migration `from` that are missing from their table,
/// and return whether any was added.
fn add_columns(tx: &rusqlite::Transaction<'_>, from: i32) -> rusqlite::Result<bool> {
    let mut added = false;
    for (_, table, name, kind) in COLUMNS_ADDED.iter().filter(|(v, ..)| *v == from) {
        if !has_column(tx, table, name)? {
            tx.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {name} {kind};"))?;
            added = true;
        }
    }
    Ok(added)
}

/// Whether `table` has the column `name`.
fn has_column(tx: &rusqlite::Transaction<'_>, table: &str, name: &str) -> rusqlite::Result<bool> {
    tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_table_xinfo(?1) WHERE name = ?2)",
        [table, name],
        |r| r.get(0),
    )
}

/// The first step whose columns a library stamped past it is checked
/// for ([`first_step`]). A test build that numbered the `edit_marks`
/// step 36 (now [`EDIT_MARKS_FROM`]) stamped its libraries 37 without
/// step 36's own columns, and a library at 37 or 38 is told from one
/// that had step 36 by them. Every step from here runs again safely:
/// each adds only what is missing and marks rows to read again.
const CHECKED_FROM: i32 = 36;

/// The step a library at `version` is brought up from: `version`, or
/// the first step from [`CHECKED_FROM`] before it whose columns the
/// library lacks, so it is walked again from there. Only a library at
/// 37 or 38 is checked, the versions that test build, or a build of
/// master over its library, could have stamped, and only the steps
/// before [`EDIT_MARKS_FROM`]'s: any other library is brought up from
/// its own version, so a later step that drops or renames one of these
/// columns never rewinds one.
fn first_step(tx: &rusqlite::Transaction<'_>, version: i32) -> rusqlite::Result<i32> {
    if !(37..=38).contains(&version) {
        return Ok(version);
    }
    let checked = CHECKED_FROM..version.min(EDIT_MARKS_FROM + 1);
    for (from, table, name, _) in COLUMNS_ADDED.iter().filter(|(v, ..)| checked.contains(v)) {
        if !has_column(tx, table, name)? {
            return Ok(*from);
        }
    }
    Ok(version)
}

/// The index's own facts about itself, by name: `develop_keys`, what
/// the rows' develop keys were made under
/// ([`Library::settle_develop_keys`]), and the version of each reader
/// its rows were read by (`readers.rs`). Part of [`SCHEMA`] and the step
/// from schema 8.
const META_SCHEMA: &str =
    "CREATE TABLE IF NOT EXISTS meta (name TEXT PRIMARY KEY, value TEXT NOT NULL);";

/// What the develop keys in the rows were made under; none when the
/// library does not say, or has no `meta` table yet.
fn made_under(conn: &Connection) -> Result<Option<String>> {
    if !conn.table_exists(None, "meta")? {
        return Ok(None);
    }
    Ok(conn
        .query_row(
            "SELECT value FROM meta WHERE name = 'develop_keys'",
            [],
            |r| r.get(0),
        )
        .optional()?)
}

/// The lens database the editor develops with, named as
/// `Edit::develop_key` takes it (where it was found and when it was
/// made), for the keys the index writes: set by the editor before the
/// index runs and again when the database is fetched. `None` for none.
static LENS_DATABASE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Name the lens database the index's develop keys are made with; see
/// [`LENS_DATABASE`]. The keys already written were made with the old
/// name, so the caller clears them ([`Library::clear_develop_keys`]).
pub fn set_lens_database(name: Option<String>) {
    *LENS_DATABASE.lock().expect("lens database name") = name;
}

/// The lens database's name as last set.
pub fn lens_database() -> Option<String> {
    LENS_DATABASE.lock().expect("lens database name").clone()
}

/// A path as a sheet, a list, or the log shows it: the home folder as
/// `~`, so the end of a long path, which is the part that differs, has
/// the room.
pub fn tilde(p: &Path) -> String {
    match dirs::home_dir().and_then(|h| p.strip_prefix(&h).ok().map(Path::to_path_buf)) {
        Some(rest) if !rest.as_os_str().is_empty() => {
            format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display())
        }
        _ => p.display().to_string(),
    }
}

/// A count with its thousands set apart by commas.
pub fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// The tables for a frame's sidecar on its archive copy (§233), part
/// of [`SCHEMA`] and the step from schema 5. `archive_writes` keeps,
/// per frame, archive and copy, the sidecar we last wrote to that copy:
/// the revision we wrote, its size and its mtime, which is what a
/// write-behind checks the copy against before it writes again, so
/// that a copy another machine saved since is joined and not written
/// over. `pending` keeps the writes that could not be made: the
/// archive away, the write given up, a copy to compare, the window
/// closed first; the catch-up pass takes them when the archive
/// answers. The copy is part of both keys because one content hash
/// can stand at two paths on one archive (a shoot and its selects),
/// each the copy of its own local frame; a pending row whose copy is
/// not known (more than one candidate) has an empty copy. The frame is
/// part of `pending`'s key too: two local frames of one hash (a shoot
/// and its selects) each wait on their own row, and one's write never
/// clears the other's. Paths are stored as the `files` columns are.
const SYNC_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS archive_writes (
    hash     TEXT NOT NULL,
    archive  BLOB NOT NULL,
    copy     BLOB NOT NULL,
    path     BLOB NOT NULL,
    revision TEXT NOT NULL,
    size     INTEGER NOT NULL,
    mtime    INTEGER NOT NULL,
    written  INTEGER NOT NULL,
    PRIMARY KEY (hash, archive, copy)
);
CREATE TABLE IF NOT EXISTS pending (
    hash     TEXT NOT NULL,
    archive  BLOB NOT NULL,
    copy     BLOB NOT NULL,
    frame    BLOB NOT NULL,
    since    INTEGER NOT NULL,
    tries    INTEGER NOT NULL DEFAULT 0,
    reason   TEXT NOT NULL,
    PRIMARY KEY (hash, archive, copy, frame)
);
CREATE INDEX IF NOT EXISTS pending_archive ON pending(archive);
";

/// `PRAGMA application_id`: "GRCY", so a SQLite file that is not a
/// library is never rebuilt over.
pub const APPLICATION_ID: i32 = 0x4752_4359;

/// The database's name under the data directory.
pub const FILE_NAME: &str = "library.sqlite";

const SCHEMA: &str = concat!(
    "
CREATE TABLE IF NOT EXISTS files (
    id            INTEGER PRIMARY KEY,
    path          BLOB NOT NULL UNIQUE,
    folder        BLOB NOT NULL,
    folder_text   TEXT NOT NULL,
    name          TEXT NOT NULL,
    size          INTEGER NOT NULL,
    mtime         INTEGER NOT NULL,
    hash          TEXT NOT NULL,
    make          TEXT,
    model         TEXT,
    camera        TEXT,
    lens          TEXT,
    iso           INTEGER,
    focal         REAL,
    aperture      REAL,
    shutter       REAL,
    taken         TEXT,
    sidecar       BLOB,
    sidecar_hash  TEXT,
    sidecar_mtime INTEGER,
    rating        INTEGER NOT NULL DEFAULT 0,
    flag          TEXT NOT NULL DEFAULT 'none',
    label         TEXT NOT NULL DEFAULT 'none',
    keywords      TEXT NOT NULL DEFAULT '[]',
    missing_since INTEGER,
    maker         TEXT,
    style         TEXT,
    style_fixed   INTEGER NOT NULL DEFAULT 0,
    peripheral    INTEGER,
    style_read    INTEGER NOT NULL DEFAULT 0,
    edited        INTEGER NOT NULL DEFAULT 0,
    turns         INTEGER NOT NULL DEFAULT 0,
    whole_hash    TEXT,
    exported      INTEGER NOT NULL DEFAULT 0,
    develop_key   INTEGER,
    mosaic        TEXT,
    shift         INTEGER NOT NULL DEFAULT 0,
    taken_at      TEXT GENERATED ALWAYS AS (",
    taken_at!(),
    ") VIRTUAL,
    focus         REAL,
    camera_frame  TEXT,
    lift          REAL,
    camera_stars  INTEGER,
    style_failed  TEXT,
    exif_unread   INTEGER,
    own_render    INTEGER NOT NULL DEFAULT 0,
    camera_words  TEXT,
    style_recipe  TEXT,
    bracket       TEXT,
    shot          INTEGER,
    gps_lat       REAL,
    gps_lon       REAL,
    gps_alt       REAL,
    made_from     TEXT,
    sidecar_size  INTEGER,
    sidecar_unsure INTEGER,
    edit_marks    INTEGER NOT NULL DEFAULT 0,
    style_settings TEXT,
    exposure_bias REAL,
    program       INTEGER,
    metering      INTEGER,
    flash         INTEGER,
    white_balance INTEGER,
    light_source  INTEGER,
    artist        TEXT,
    copyright     TEXT,
    sidecar_lat   REAL,
    sidecar_lon   REAL,
    sidecar_alt   REAL,
    sidecar_pos_removed INTEGER NOT NULL DEFAULT 0,
    pos_lat       REAL GENERATED ALWAYS AS (",
    pos!(lat),
    ") VIRTUAL,
    pos_lon       REAL GENERATED ALWAYS AS (",
    pos!(lon),
    ") VIRTUAL,
    pos_alt       REAL GENERATED ALWAYS AS (",
    pos!(alt),
    ") VIRTUAL
);
CREATE INDEX IF NOT EXISTS files_folder ON files(folder);
CREATE INDEX IF NOT EXISTS files_hash ON files(hash);
CREATE INDEX IF NOT EXISTS files_taken ON files(taken);
CREATE INDEX IF NOT EXISTS files_taken_at ON files(taken_at);
CREATE INDEX IF NOT EXISTS files_style ON files(model, style);
CREATE TABLE IF NOT EXISTS keywords (
    file INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    word TEXT NOT NULL,
    PRIMARY KEY (file, word)
);
CREATE INDEX IF NOT EXISTS keywords_word ON keywords(word);
CREATE TABLE IF NOT EXISTS meta (name TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS versions (
    file        INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    version     TEXT NOT NULL,
    name        TEXT NOT NULL,
    made        INTEGER NOT NULL,
    position    INTEGER NOT NULL,
    edited      INTEGER NOT NULL DEFAULT 0,
    exported    INTEGER NOT NULL DEFAULT 0,
    develop_key INTEGER,
    edit_marks  INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (file, version)
);
"
);

/// What we last wrote to a frame's sidecar on an archive copy
/// ([`Library::record_archive_write`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveWrite {
    /// The archive-side sidecar's path as written.
    pub path: PathBuf,
    /// The revision written: `revisions.last().hash` of the sidecar.
    pub revision: String,
    /// The file's size as written.
    pub size: u64,
    /// The file's mtime after the write, nanoseconds since the epoch.
    pub mtime: i64,
    /// When, seconds since the epoch.
    pub written: i64,
}

/// What waits for one archive ([`Library::pending_counts`]).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct PendingCount {
    pub archive: PathBuf,
    /// Rows waiting, frames whose copy is not known among them.
    pub total: usize,
    pub unknown: usize,
}

/// A write to an archive copy that could not be made yet
/// ([`Library::add_pending`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    /// The frame's content hash.
    pub hash: String,
    /// The archive root, canonical.
    pub archive: PathBuf,
    /// The frame's copy on the archive the write is for; empty when
    /// which copy is this frame's is not known.
    pub copy: PathBuf,
    /// The local frame whose sidecar is to go, a hint for the pass.
    pub frame: PathBuf,
    /// When it was first queued, seconds since the epoch.
    pub since: i64,
    /// How many times a pass has tried.
    pub tries: i64,
    /// Why it waits: what the last attempt said.
    pub reason: String,
}

/// A [`Pending`] from a row of its seven columns.
fn pending(r: &rusqlite::Row<'_>) -> rusqlite::Result<Pending> {
    Ok(Pending {
        hash: r.get(0)?,
        archive: path_from_bytes(&r.get::<_, Vec<u8>>(1)?),
        copy: path_from_bytes(&r.get::<_, Vec<u8>>(2)?),
        frame: path_from_bytes(&r.get::<_, Vec<u8>>(3)?),
        since: r.get(4)?,
        tries: r.get(5)?,
        reason: r.get(6)?,
    })
}

/// The columns [`Entry`] is read from, in the order `entry` reads
/// them.
const COLUMNS: &str = "files.id, files.path, files.size, files.mtime, files.hash, \
    files.make, files.model, files.camera, files.lens, files.iso, files.focal, \
    files.aperture, files.shutter, files.taken, files.sidecar, files.sidecar_mtime, \
    files.rating, files.flag, files.label, files.keywords, files.missing_since, \
    files.maker, files.style, files.style_fixed, files.peripheral, files.edited, \
    files.turns, files.exported, files.mosaic, files.taken_at, files.shift, files.focus, \
    files.camera_frame, files.lift, files.own_render, files.style_recipe, files.bracket, \
    files.shot, files.gps_lat, files.gps_lon, files.gps_alt, files.style_settings, \
    files.exposure_bias, files.program, files.metering, files.flash, files.white_balance, \
    files.light_source, files.artist, files.copyright";

/// The columns [`RowMeta`] is read from, in the order `row_meta`
/// reads them, after the path.
const META_COLUMNS: &str = "files.id, files.hash, files.mtime, files.rating, files.flag, files.label, \
    files.keywords, files.edited, files.turns, files.exported, files.iso, files.sidecar_hash, \
    files.develop_key, \
    (SELECT json_group_array(json_array(v.version, v.name, v.made, v.edited, v.exported, \
     v.develop_key, v.edit_marks) ORDER BY v.position) FROM versions v WHERE v.file = files.id), \
    files.taken_at, CASE WHEN files.edited <> 0 THEN files.sidecar_mtime END, files.shift, \
    files.focus, CASE WHEN files.style_read <> 0 THEN COALESCE(files.camera_frame, '') END, \
    files.lift, files.camera_stars, files.own_render, files.camera_words, files.gps_lat, \
    files.gps_lon, files.gps_alt, files.sidecar IS NOT NULL, files.edit_marks, \
    EXISTS (SELECT 1 FROM meta m WHERE m.name = 'owed_sidecar ' || files.id \
     AND instr(m.value, files.hash))";

/// Whether the learned denoiser's `blend` is what nobody has touched:
/// the default, or what the first open or export of a raw seeds from
/// its ISO (`Noise::blend_for_iso`). Any other value was set on
/// purpose and is an edit.
pub fn blend_is_default(blend: f32, iso: Option<u32>) -> bool {
    let close = |a: f32, b: f32| (a - b).abs() < 1e-3;
    close(blend, greycard_edit::Noise::default().learned_strength)
        || close(blend, greycard_edit::Noise::blend_for_iso(iso))
}

/// Whether `edit` is no develop of the frame at `raw`: its start.
/// `start` is that start where its line knows it
/// (`Sidecar::noted_start`: a default preset's, or a line nobody
/// developed); with none, what a frame starts from with no setting
/// behind it: for a raw, any of `Edit::raw_defaults()`, so one that
/// started with lens corrections off for new edits is not edited; for a
/// picture, whatever `start` says, any of `Edit::picture_defaults()`, so
/// a picture only rated by an older build is not edited. The learned blend is judged by [`blend_is_default`] against the frame's `iso`
/// (`Some(None)` for a frame whose camera gave none); with the ISO not
/// known (`None`) the blend is left out of it, as a seeded one is the
/// likelier.
pub fn is_untouched(
    edit: &greycard_edit::Edit,
    start: Option<&greycard_edit::Edit>,
    raw: &Path,
    iso: Option<Option<u32>>,
) -> bool {
    let picture = greycard_core::picture::is_picture_path(raw);
    let start = start.filter(|_| !picture);
    let seeded = |s: &greycard_edit::Edit| {
        (s.noise.learned_strength - edit.noise.learned_strength).abs() < 1e-3
    };
    if let Some(iso) = iso
        && !blend_is_default(edit.noise.learned_strength, iso)
        && !start.is_some_and(seeded)
    {
        return false;
    }
    // Made under any process: the process is no develop.
    let untouched = |default: greycard_edit::Edit| edit.develops_but_blend(&default);
    if picture {
        greycard_edit::Edit::picture_defaults()
            .into_iter()
            .any(untouched)
    } else if let Some(start) = start {
        edit.develops_but_blend(start)
    } else {
        greycard_edit::Edit::raw_defaults()
            .into_iter()
            .any(untouched)
    }
}

/// Whether `sidecar` holds a develop of the frame at `raw` and whether
/// it records an export, as a row's `edited` and `exported` columns
/// say it from the file: the same rule for the sidecar in memory, so a
/// cell can follow a save without waiting for the index.
pub fn develop_marks(
    sidecar: &greycard_edit::Sidecar,
    raw: &Path,
    iso: Option<Option<u32>>,
) -> (bool, bool) {
    version_marks(sidecar, None, raw, iso)
}

/// Whether version `version` of `sidecar` (the file's own line for
/// none) is developed away from the frame's start ([`is_untouched`]);
/// false for a version the sidecar does not have.
pub fn is_developed(
    sidecar: &greycard_edit::Sidecar,
    version: Option<&str>,
    raw: &Path,
    iso: Option<Option<u32>>,
) -> bool {
    sidecar
        .line(version)
        .is_some_and(|line| !is_untouched(line.current(), sidecar.noted_start(version), raw, iso))
}

/// [`develop_marks`] of one line of a sidecar: the file's own for none,
/// or a version's, each marked by its own edit and its own exports.
pub fn version_marks(
    sidecar: &greycard_edit::Sidecar,
    version: Option<&str>,
    raw: &Path,
    iso: Option<Option<u32>>,
) -> (bool, bool) {
    let Some(line) = sidecar.line(version) else {
        return (false, false);
    };
    let edited = is_developed(sidecar, version, raw, iso) || !line.snapshots.is_empty();
    let exported = line.last_export.is_some()
        || !line.current_exports.is_empty()
        || line.history.iter().any(|s| !s.exports.is_empty());
    (edited, exported)
}

/// Per-edit crop/straighten and learned-denoise flags stored in the index (`edit_marks`)
/// so thumbnails can display them before the sidecar is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EditMarks {
    /// True when the edit crops or straightens the frame.
    pub cropped: bool,
    /// True when learned denoise is active.
    pub denoised: bool,
}

impl EditMarks {
    /// Derive marks from `edit`.
    pub fn of(edit: &greycard_edit::Edit) -> Self {
        let g = &edit.geometry;
        let crops = g
            .crop
            .is_some_and(|c| c.x > 1e-3 || c.y > 1e-3 || c.w < 0.999 || c.h < 0.999);
        EditMarks {
            cropped: crops || g.angle.abs() > 1e-3,
            denoised: edit.noise.tier().is_some(),
        }
    }

    /// Pack into the `edit_marks` bitmask column.
    pub(crate) fn pack(self) -> i64 {
        i64::from(self.cropped) | (i64::from(self.denoised) << 1)
    }

    /// Unpack from the `edit_marks` bitmask column.
    pub(crate) fn unpack(bits: i64) -> Self {
        EditMarks {
            cropped: bits & 1 != 0,
            denoised: bits & 2 != 0,
        }
    }
}

/// The index, open.
pub struct Library {
    conn: Connection,
    path: PathBuf,
    read_only: bool,
    /// Whether a camera's JPEG beside its raw is listed as a frame of
    /// its own ([`Library::set_jpegs_apart`]); off, a listing leaves
    /// the companions out ([`pairs`]).
    jpegs_apart: bool,
    /// Where a pass writes the sidecar of a raw whose Lightroom develop
    /// it takes ([`Library::set_lightroom_takes`]); none takes nothing.
    lightroom: Option<greycard_edit::Placement>,
    /// Which folders a pass reads as a network mount's
    /// ([`Library::set_network`]); none, every folder is read as a
    /// local disk's.
    network: Option<far::Network>,
    /// What this pass has learned of the shares' mount points
    /// ([`index`]'s `mounts`).
    mount_looks: index::MountLooks,
    /// Folders lately gone and lately filled, kept for a few minutes so
    /// the two halves of a rename met by separate passes find each
    /// other ([`index::Renames`]).
    renames: index::Renames,
    /// Each carried set's file a pass has read on this connection, by
    /// its size and time then: a pass reports a file again only when
    /// they changed ([`Report::sets`]).
    sets_seen: HashMap<PathBuf, carry::Seen>,
    /// The files whose stat answered on this connection, every pass and
    /// folder ([`index::Progress::read`]).
    files_read: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

/// What a file's EXIF says that a filter can ask about.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Exif {
    pub make: String,
    pub model: String,
    /// Make and model joined as the panel shows them, the make not
    /// said twice (`greycard_core::raw::camera_name`): `Canon EOS
    /// R5`, `Nikon Z 6 3`, `Sony ILCE-7M4`, as rawler spells the
    /// bodies.
    pub camera: String,
    pub lens: Option<String>,
    pub iso: Option<u32>,
    /// Millimeters.
    pub focal: Option<f64>,
    /// The f-number.
    pub aperture: Option<f64>,
    /// Seconds.
    pub shutter: Option<f64>,
    /// How the camera was set to take it, beyond the exposure.
    pub taking: Taking,
    /// `YYYY-MM-DD HH:MM:SS`, as far as the file said; lexically
    /// ordered. The camera's own time, never moved by a shift: a list
    /// and the date filter read [`Entry::taken_at`] and
    /// [`RowMeta::taken`], which are.
    pub taken: Option<String>,
    /// The maker's rendering tags, read beside the EXIF from the
    /// maker note; empty for a picture and for a raw the reader does
    /// not know.
    pub style: StyleTags,
    /// The file's kind of mosaic, read beside the EXIF; `None` when it
    /// would not say.
    pub mosaic: Option<FileMosaic>,
    /// The focus score of its preview, scored after the pass
    /// ([`FOCUS_SQL`]); `None` for a file not scored yet, one with no
    /// preview, and one that would not read.
    pub focus: Option<f32>,
    /// What the frame gives a new edit of it, read with the EXIF: its
    /// capture's lift in stops (`Probe::exposure_lift`) and whether its
    /// file carries its own render (`Probe::own_render`).
    pub start: FrameStart,
    /// Where the camera's GPS put the frame (`Probe::gps`).
    pub gps: Option<Position>,
    /// EXIF `Artist` and `Copyright` as the file has them, no longer
    /// than [`RIGHTS_MAX`]: not the settings' own, which only an export
    /// carries.
    pub artist: Option<String>,
    pub copyright: Option<String>,
}

/// The most characters of a file's `Artist` or `Copyright` the index
/// keeps: past any real notice, and short of what a file made to be
/// slow could put on the window.
pub const RIGHTS_MAX: usize = 1000;

/// A row's focus score in SQL, over a `files` row: nought to one, the
/// sharper the higher (`greycard_core::sharpness::focus_score`). The
/// column is NULL for a row not scored yet, which the scorer after a
/// pass scores ([`score`]), and for a file on a network mount whose
/// preview is not at the file's ends, which it leaves; and below nought
/// for a file read and found with no preview, or one that would not
/// read (a failed probe's among them), which is not read again until it
/// changes. This is NULL for all of them.
pub const FOCUS_SQL: &str = "CASE WHEN files.focus >= 0 THEN files.focus END";

/// The `focus` column's value for a score: below nought for none.
pub(crate) fn focus_column(focus: Option<f32>) -> f64 {
    focus.map_or(-1.0, f64::from)
}

/// The `focus` column read back: none for NULL or below nought.
pub(crate) fn focus_of_column(v: Option<f64>) -> Option<f32> {
    v.filter(|v| *v >= 0.0).map(|v| v as f32)
}

/// What the index keeps of a file's mosaic, which decides the
/// demosaics it takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileMosaic {
    Mosaic(greycard_core::raw::Mosaic),
    /// A picture, or a raw that is not a mosaic (a linear DNG, a
    /// monochrome sensor).
    NotMosaic,
}

impl FileMosaic {
    /// The column's word for it; `unknown` for a file read and found
    /// to say nothing, which is not read again until it changes.
    pub fn text(mosaic: Option<FileMosaic>) -> &'static str {
        use greycard_core::raw::Mosaic;
        match mosaic {
            Some(FileMosaic::Mosaic(Mosaic::Bayer)) => "bayer",
            Some(FileMosaic::Mosaic(Mosaic::XTrans)) => "xtrans",
            Some(FileMosaic::Mosaic(Mosaic::OtherRgb)) => "other-rgb",
            Some(FileMosaic::Mosaic(Mosaic::Other)) => "other",
            Some(FileMosaic::NotMosaic) => "none",
            None => "unknown",
        }
    }

    /// The column's word read back; `None` for unknown, or a word this
    /// build does not know.
    pub fn from_text(text: &str) -> Option<FileMosaic> {
        use greycard_core::raw::Mosaic;
        match text {
            "bayer" => Some(FileMosaic::Mosaic(Mosaic::Bayer)),
            "xtrans" => Some(FileMosaic::Mosaic(Mosaic::XTrans)),
            "other-rgb" => Some(FileMosaic::Mosaic(Mosaic::OtherRgb)),
            "other" => Some(FileMosaic::Mosaic(Mosaic::Other)),
            "none" => Some(FileMosaic::NotMosaic),
            _ => None,
        }
    }
}

/// What a raw says of the rendering its camera JPEG was made with,
/// as the index keeps it: `greycard_core::decode::CameraStyle` cut
/// down to what a query asks about.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StyleTags {
    /// The maker as the reader names it: "Canon", "Fujifilm".
    pub maker: Option<String>,
    /// The group key, the maker and a fixed style: "Canon Faithful",
    /// "Fujifilm Reala Ace". None with no style, a style that adapts
    /// to the scene itself, or a setting on that replaces the style or
    /// one not known (`CameraStyle::group_key`).
    pub style: Option<String>,
    /// A fixed style with every adaptive setting off: a frame the
    /// camera match can fit on.
    pub fixed: bool,
    /// The camera's own vignetting correction, where the file says.
    pub peripheral: Option<bool>,
    /// The part of the picture the camera framed, where it framed less
    /// than the raw keeps: read from the maker note with the style.
    pub camera_frame: Option<greycard_core::raw::CameraFrame>,
    /// Deterministic non-neutral settings on top of a fixed style at
    /// DR100 (`CameraStyle::recipe`), `None` for neutral frames,
    /// DR > 100%, D-Range Priority, and other makers.
    pub recipe: Option<String>,
    /// What was set on top of the style, in words to show
    /// (`CameraStyle::settings`).
    pub settings: Option<String>,
    /// The frame's place in a sequence the camera shot, a bracket's
    /// shot: read from the maker note with the style.
    pub sequence: Option<greycard_core::decode::Sequence>,
}

impl StyleTags {
    /// The tags of a style, and `camera_frame` and `sequence` beside it.
    pub fn from_style(
        style: &greycard_core::decode::CameraStyle,
        camera_frame: Option<greycard_core::raw::CameraFrame>,
        sequence: Option<greycard_core::decode::Sequence>,
    ) -> StyleTags {
        StyleTags {
            maker: Some(style.maker.name().to_string()),
            style: style.group_key(),
            fixed: style.is_fixed(),
            peripheral: style.peripheral_correction,
            camera_frame,
            recipe: style.recipe.clone(),
            settings: style.settings.clone(),
            sequence,
        }
    }

    /// The style without its maker, "Reala Ace" of "Fujifilm Reala
    /// Ace", to show beside a camera that names the maker already.
    /// None with no style, and for a maker whose one rendering has no
    /// name of its own ("Hasselblad").
    pub fn style_name(&self) -> Option<&str> {
        self.style
            .as_deref()?
            .strip_prefix(self.maker.as_deref()?)?
            .strip_prefix(' ')
    }

    /// The camera's frame as its column holds it.
    pub fn camera_frame_text(&self) -> Option<String> {
        self.camera_frame.map(|c| c.to_text())
    }

    /// The sequence as its columns hold it: `bracket` and `shot`, both
    /// NULL for none, or a kind this build has no word for.
    pub fn sequence_columns(&self) -> (Option<&'static str>, Option<i64>) {
        let Some(s) = self.sequence else {
            return (None, None);
        };
        match bracket_text(s.bracket) {
            Some(kind) => (Some(kind), Some(i64::from(s.shot))),
            None => (None, None),
        }
    }
}

/// A kind of bracket's word in the `bracket` column.
fn bracket_text(bracket: greycard_core::decode::Bracket) -> Option<&'static str> {
    use greycard_core::decode::Bracket;
    match bracket {
        Bracket::Focus => Some("focus"),
        _ => None,
    }
}

/// The `bracket` and `shot` columns read back: none for NULL, a word
/// this build does not know, or a shot out of range.
pub(crate) fn sequence_of_columns(
    bracket: Option<String>,
    shot: Option<i64>,
) -> Option<greycard_core::decode::Sequence> {
    use greycard_core::decode::{Bracket, Sequence};
    let bracket = match bracket.as_deref()? {
        "focus" => Bracket::Focus,
        _ => return None,
    };
    let shot = u16::try_from(shot?).ok()?;
    Some(Sequence { bracket, shot })
}

/// The `camera_frame` column read back: none for NULL or text this
/// build does not read.
pub(crate) fn camera_frame_of_column(
    text: Option<String>,
) -> Option<greycard_core::raw::CameraFrame> {
    text.as_deref()
        .and_then(greycard_core::raw::CameraFrame::from_text)
}

impl Exif {
    /// From a probe, the date normalized.
    pub fn from_probe(probe: &Probe) -> Exif {
        let rights = |said: &Option<String>| -> Option<String> {
            said.as_ref().map(|s| s.chars().take(RIGHTS_MAX).collect())
        };
        Exif {
            make: probe.make.clone(),
            model: probe.model.clone(),
            camera: camera_name(&probe.make, &probe.model),
            lens: probe.lens_model.clone(),
            iso: probe.iso,
            focal: probe.focal_length,
            aperture: probe.fnumber,
            shutter: probe.exposure_time,
            taking: probe.taking,
            taken: probe.taken.as_deref().and_then(normalize_taken),
            style: StyleTags::default(),
            mosaic: None,
            focus: None,
            start: FrameStart {
                lift: greycard_edit::baseline::start_lift(
                    probe.exposure_lift,
                    greycard_edit_io::on_disk::file_lift_of(Some(probe)),
                ),
                own_render: probe.own_render,
            },
            gps: probe.gps.map(Position::from),
            artist: rights(&probe.artist),
            copyright: rights(&probe.copyright),
        }
    }

    /// The exposure as the engine's [`Shot`] carries it, for
    /// [`Shot::summary`] and the lens lookup.
    pub fn shot(&self) -> Shot {
        Shot {
            // The index keeps the tidied names alone.
            camera: None,
            lens_make: None,
            lens_model: self.lens.clone(),
            // The index does not keep it: the develop reads it from the
            // decode.
            decoder_lens_model: None,
            focal_length: self.focal.map(|v| v as f32),
            f_number: self.aperture.map(|v| v as f32),
            focus_distance: None,
            iso: self.iso,
            exposure_time: self.shutter.map(|v| v as f32),
            camera_frame: self.style.camera_frame,
            focus_point: None,
            // The index keeps it for a frame's start (`RowMeta::lift`),
            // not for the exposure the panel shows.
            exposure_lift: None,
            // Not kept by the index: a preset reads the decode's.
            camera_whites: Default::default(),
            pixels_per_site: None,
            // The index does not keep it: what the picker lists is the
            // same either way, and the develop reads it from the decode.
            merged: false,
        }
    }
}

/// EXIF's `YYYY:MM:DD HH:MM:SS` to `YYYY-MM-DD HH:MM:SS`, so the
/// column sorts and compares lexically and a filter's `2026-09` is a
/// prefix of it. What does not fit that shape after the colons are
/// turned — a camera with no clock writes spaces, a tag edited by
/// hand has a letter where a digit should be, rawler's replacement
/// character for a byte it could not decode — is no date rather
/// than a date that `date:2024-01` would find and `date:2024-01-05`
/// would not. Counted in characters, not bytes: the first cut split
/// inside a multibyte character and took the process down. A shape
/// that holds no real time (month 00, the 30th of February, hour 25)
/// is no date either: unshifted it would sort by its text, and
/// shifted SQLite's `datetime` would make it NULL or another day, so
/// the one frame would sort in two places.
pub fn normalize_taken(exif: &str) -> Option<String> {
    let taken = shaped_taken(exif)?;
    greycard_core::exif::seconds_of(&taken).map(|_| taken)
}

/// [`normalize_taken`]'s shape alone.
fn shaped_taken(exif: &str) -> Option<String> {
    let s = exif.trim();
    let date: String = s
        .chars()
        .take(10)
        .map(|c| if c == ':' { '-' } else { c })
        .collect();
    let time: String = s.chars().skip(10).collect();
    let time = time.trim();
    let shaped = |text: &str, len: usize, seps: [usize; 2], sep: char| {
        text.chars().count() == len
            && text.chars().enumerate().all(|(i, c)| {
                if seps.contains(&i) {
                    c == sep
                } else {
                    c.is_ascii_digit()
                }
            })
    };
    if !shaped(&date, 10, [4, 7], '-') || date.starts_with("0000") {
        return None;
    }
    if time.is_empty() {
        return Some(date);
    }
    shaped(time, 8, [2, 5], ':').then(|| format!("{date} {time}"))
}

/// One file as the index holds it.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub id: i64,
    pub path: PathBuf,
    pub size: u64,
    /// Nanoseconds since the epoch.
    pub mtime: i64,
    /// The content hash, hex; see [`hash`].
    pub hash: String,
    pub exif: Exif,
    /// When the frame was taken as every list reads it: the EXIF's
    /// [`Exif::taken`] moved by the meta's `time_shift`, and the
    /// EXIF's own when there is none. In the index's form, as the
    /// `taken_at` column gives it.
    pub taken_at: Option<String>,
    pub meta: Meta,
    /// The sidecar the meta came from, wherever it was found, and
    /// its mtime; `None` when the file has none.
    pub sidecar: Option<PathBuf>,
    pub sidecar_mtime: Option<i64>,
    /// Whether the file was gone from its path the last time its
    /// folder was indexed.
    pub missing: bool,
    /// Whether the sidecar holds a develop: see [`RowMeta::edited`].
    pub edited: bool,
    /// The quarter turns the picture is shown at, packed: see
    /// [`RowMeta::turns`].
    pub turns: u8,
    /// Whether the sidecar records an export of the frame: see
    /// [`RowMeta::exported`].
    pub exported: bool,
}

impl Entry {
    /// What this file is sorted by, as [`Order::sql`] sorts its row.
    pub fn sort_key(&self) -> SortKey<'_> {
        SortKey {
            path: &self.path,
            taken: self.taken_at.as_deref(),
            rating: self.meta.rating,
            edited_at: self.sidecar_mtime.filter(|_| self.edited),
            focus: self.exif.focus,
        }
    }

    pub fn name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

/// What a row mirrors of a file's sidecar, with the file's identity:
/// enough for a browser to list the file, badge it, filter it and
/// find its thumbnail without reading the sidecar or the file. The
/// sidecar stays the truth; this is as of the last pass over the
/// folder, or the last save the editor indexed.
#[derive(Debug, Clone, PartialEq)]
pub struct RowMeta {
    pub id: i64,
    /// The content hash, hex; see [`hash`].
    pub hash: String,
    /// The file's mtime, nanoseconds since the epoch.
    pub mtime: i64,
    pub meta: Meta,
    /// The sidecar holds a develop: a snapshot, or a current edit that
    /// is not the frame's default (a raw's `Edit::default()`; for a
    /// picture, any of `Edit::picture_defaults()`). A frame only rated, or never
    /// opened, has none, and neither has one whose edit was reset,
    /// whatever history that left behind. A sidecar whose edit
    /// this build cannot read counts as edited: there is something in
    /// it, whatever it is.
    pub edited: bool,
    /// The quarter turns and the mirror the frame's picture is shown
    /// at (`Geometry::shown_turns` of its edit with its own turn),
    /// packed as the turns plus four when mirrored: see
    /// [`RowMeta::shown_turns`].
    pub turns: u8,
    /// The sidecar records an export of the frame, on its current
    /// state or a step of its history. The editor
    /// writes the record when an export lands, so the fact needs no
    /// state of its own and travels with the sidecar through a move or
    /// a rename.
    pub exported: bool,
    /// The frame's ISO as the index holds it, `None` for a camera that
    /// gave none: what the learned blend's seed is judged against.
    pub iso: Option<u32>,
    /// The hash of the sidecar the row was last read from (with the XMP
    /// beside it), `None` for a frame with none: what tells a browser the
    /// sidecar changed under a frame it holds, when nothing else the row
    /// mirrors moved (another edit of the same kind).
    pub sidecar_hash: Option<String>,
    /// The develop key of the sidecar's edit (`Edit::develop_key`, the
    /// name the pictures made from the edit are kept under), as the
    /// index last read it; `None` for a row not yet read for it (a row
    /// from before schema 9, until the next pass over its folder), and
    /// `Some(0)` for an edited frame whose edit could not be read.
    pub develop_key: Option<u64>,
    /// The versions the sidecar keeps beside the file's own, in the
    /// sidecar's order, as the `versions` table mirrors them.
    pub versions: Vec<VersionRow>,
    /// When the frame was taken, the index's `taken_at`: the EXIF's
    /// time moved by the meta's `time_shift`, what a list sorted by
    /// capture time reads ([`order::capture_time`]). The camera's own
    /// time is this moved back by `meta.time_shift`.
    pub taken: Option<String>,
    /// The sidecar's last write, nanoseconds since the epoch, when it
    /// holds a develop; none when it holds none: what a list sorted by
    /// date edited reads ([`SortBy::Edited`]).
    pub edited_at: Option<i64>,
    /// The focus score, none for a frame not scored or with no preview
    /// ([`FOCUS_SQL`]): what a list sorted by focus reads.
    pub focus: Option<f32>,
    /// The part of the picture the camera framed, where it framed less
    /// than the raw keeps (`StyleTags::camera_frame`): what the views
    /// of a frame with no edit are cut to, and its keys take. `None`
    /// until the row's maker tags are read (the frame unknown, and to
    /// be read from the file's head), `Some(None)` where they say the
    /// camera framed the whole.
    pub camera_frame: Option<Option<greycard_core::raw::CameraFrame>>,
    /// What the frame gives a new edit of it (its capture's lift, its
    /// file's own render), as the index read it from the file's head:
    /// what a listing gives the frame's start without opening the raw.
    /// `None` for a RAF or DNG row not read yet, until a pass fills it,
    /// which a load of the frame reads for itself.
    pub start: Option<FrameStart>,
    /// The stars the raw's own head gives, `Some(0)` for none, apart
    /// from `meta.rating`; `None` until the index has read them. What a
    /// load of a frame with no `.gcd` lays, with no raw read, and what
    /// the frame shows with sidecars off.
    pub camera_stars: Option<u8>,
    /// The words the XMP packet the file embeds gives (title, caption,
    /// keywords, label), apart from `meta`; `None` until the index has
    /// read them. What a load of a frame with no `.gcd` and no XMP beside
    /// it lays, with no file read, as it lays [`Self::camera_stars`].
    pub camera_words: Option<Box<Meta>>,
    /// Where the camera's GPS put the frame, as the index read it from
    /// the file's head ([`Exif::gps`]): not a position set here, which
    /// is the meta's.
    pub gps: Option<Position>,
    /// The last pass found a `.gcd` for the frame (the `sidecar`
    /// column): marks alone written to it are the frame's, which a
    /// sidecar out of reach must not lose. A pass that cannot look at
    /// the `.gcd` leaves it as it was (`index::sidecar_of`).
    pub gcd: bool,
    /// Crop and learned-denoise flags for the file's edit.
    pub marks: EditMarks,
    /// The frame moved and its `.gcd` could not follow, and is still to
    /// come (`index::owed`): no Lightroom develop is taken in its place.
    pub owed: bool,
}

/// One version of a file as the index mirrors it from the sidecar: what
/// a browser lists, names and marks a version's cell by without reading
/// the sidecar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionRow {
    /// The version's id in the sidecar.
    pub id: String,
    pub name: String,
    /// Seconds since the epoch.
    pub made: i64,
    /// As [`RowMeta::edited`], of the version's line.
    pub edited: bool,
    /// As [`RowMeta::exported`], of the version's line.
    pub exported: bool,
    /// As [`RowMeta::develop_key`], of the version's edit.
    pub develop_key: Option<u64>,
    /// Crop and learned-denoise flags for this version's edit.
    pub marks: EditMarks,
}

/// The `versions` column of [`META_COLUMNS`]: a JSON array of arrays,
/// one a version, in the order the subquery gives.
fn version_rows(json: Option<String>) -> Vec<VersionRow> {
    let Some(json) = json else {
        return Vec::new();
    };
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(&json)
    else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let a = item.as_array()?;
            Some(VersionRow {
                id: a.first()?.as_str()?.to_string(),
                name: a.get(1)?.as_str().unwrap_or_default().to_string(),
                made: a.get(2)?.as_i64().unwrap_or(0),
                edited: a.get(3)?.as_i64().unwrap_or(0) != 0,
                exported: a.get(4)?.as_i64().unwrap_or(0) != 0,
                develop_key: a.get(5)?.as_i64().map(|k| k as u64),
                marks: EditMarks::unpack(a.get(6).and_then(|m| m.as_i64()).unwrap_or(0)),
            })
        })
        .collect()
}

impl RowMeta {
    /// The quarter turns clockwise and whether the picture is mirrored,
    /// as the grid and the strip draw it.
    pub fn shown_turns(&self) -> (u8, bool) {
        unpack_turns(self.turns)
    }

    /// What the file at `path` is sorted by, from this row.
    pub fn sort_key<'a>(&'a self, path: &'a Path) -> SortKey<'a> {
        SortKey {
            path,
            taken: self.taken.as_deref(),
            rating: self.meta.rating,
            edited_at: self.edited_at,
            focus: self.focus,
        }
    }
}

/// `(turns, flip)` as the `turns` column holds it.
pub fn pack_turns((turns, flip): (u8, bool)) -> u8 {
    (turns % 4) + if flip { 4 } else { 0 }
}

/// The `turns` column as `(turns, flip)`.
pub fn unpack_turns(packed: u8) -> (u8, bool) {
    (packed % 4, packed & 4 != 0)
}

/// A file of one content hash, as [`Library::rows_by_hash`] lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct HashRow {
    pub path: PathBuf,
    /// When the frame was taken as a list sorts it, the index's
    /// `taken_at`: as [`RowMeta::taken`] has it, the EXIF's time moved
    /// by the shift, so a frame shown from its reference sorts with the
    /// rest.
    pub taken: Option<String>,
    pub row: RowMeta,
}

/// One chip of a facet: a value the files hold and how many hold it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FacetCount {
    /// The value as a [`filter::Term::Facet`] takes it back: the
    /// camera or the lens as we show it, the ISO and the focal
    /// length as numbers (`35`, `23.9`), the day as `2026-09-21`, a
    /// keyword folded to lower case.
    pub value: String,
    /// The value as a chip shows it: the same, except a keyword,
    /// which keeps a case it was written in.
    pub label: String,
    pub count: usize,
}

/// A body and fixed style the index holds frames of: what the camera
/// match fits a look for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleGroup {
    pub make: String,
    pub model: String,
    /// Make and model as the panel shows them.
    pub camera: String,
    /// The maker as the style reader names it.
    pub maker: String,
    /// The group key: the maker and the style, "Canon Faithful".
    pub style: String,
    /// Frames with every adaptive setting off.
    pub fixed: usize,
    /// Frames with one on, or one the reader could not name.
    pub unfixed: usize,
}

/// One frame of a [`StyleGroup`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleFrame {
    pub path: PathBuf,
    /// As [`Exif::taken`] has it.
    pub taken: Option<String>,
    pub lens: Option<String>,
    pub fixed: bool,
    pub peripheral: Option<bool>,
    pub recipe: Option<String>,
    /// Whether the frame carries a nonzero exposure lift in the index
    /// (`lift` column).
    pub lifted: bool,
}

/// A file's path as the index keys it — its folder canonical, its
/// own name kept — for a caller that looks rows up by the paths it
/// holds.
pub fn key_path(path: &Path) -> PathBuf {
    canonical_file(path)
}

/// [`key_path`] for many files, each folder made canonical once: a
/// folder's canonical path is a look at each of its components, which
/// over a share is a round trip each, and a pass over an archive keys
/// thousands of files in a few hundred folders.
#[derive(Debug, Default)]
pub struct KeyPaths {
    folders: HashMap<PathBuf, PathBuf>,
}

impl KeyPaths {
    /// [`key_path`] of `path`.
    pub fn of(&mut self, path: &Path) -> PathBuf {
        match (path.parent(), path.file_name()) {
            (Some(parent), Some(name)) => self
                .folders
                .entry(parent.to_path_buf())
                .or_insert_with(|| {
                    nearest_canonical(if parent.as_os_str().is_empty() {
                        Path::new(".")
                    } else {
                        parent
                    })
                })
                .join(name),
            _ => canonical_file(path),
        }
    }
}

/// What the index last knew of a file for telling an export of ours
/// from the camera's JPEG ([`Library::marks_in`]): the file's size and
/// time when read, whether its packet was read (`camera_words`) and the
/// frame it names (`made_from`), and of a raw whether its sidecar
/// records an export and the `.gcd` it had then.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    pub size: u64,
    /// As [`mtime_of`] gives it.
    pub mtime: i64,
    /// The packet was read under this schema and the mark looked for
    /// in it (`made_from` not NULL: empty for none), so `made_from` says
    /// something. A row from before, or one whose head would not read,
    /// leaves the file to be read.
    pub read: bool,
    pub made_from: Option<String>,
    /// The sidecar records an export, on the frame or on a version.
    pub exported: bool,
    /// A `.gcd` was found, of the time `sidecar_mtime` and the length
    /// `sidecar_size`.
    pub sidecar: bool,
    pub sidecar_mtime: Option<i64>,
    pub sidecar_size: Option<u64>,
    /// The `.gcd` would not read whole, or a newer build wrote it: its
    /// exports are not the row's to say.
    pub sidecar_unsure: bool,
}

/// A folder's path as the index keys it (canonical, or as near as the
/// disk still has it): what [`Library::ids_of_with`] is handed.
pub fn key_folder(dir: &Path) -> PathBuf {
    nearest_canonical(dir)
}

/// A file's mtime as the index stores it.
/// A file's mtime as the index stores it: nanoseconds since the
/// epoch, 0 when the file will not say.
pub fn mtime_of(metadata: &std::fs::Metadata) -> i64 {
    metadata
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

/// What [`Library::prune_missing_but`] did with the missing files.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pruned {
    pub forgotten: usize,
    /// Those in a folder the caller kept.
    pub kept: usize,
    /// Those left because the file is there after all, or a look at it
    /// failed otherwise than "not there": the next pass over its folder
    /// says which.
    pub back: usize,
}

/// Now, in seconds, for `missing_since`.
pub(crate) fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// A path's exact bytes, as the `path` and `folder` columns hold
/// them: the OS string's own bytes on Unix, the UTF-16 units on
/// Windows. Two names that a lossy conversion would spell the same
/// stay two paths.
#[cfg(unix)]
pub(crate) fn path_bytes(path: &Path) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    path.as_os_str().as_bytes().to_vec()
}

#[cfg(unix)]
pub(crate) fn path_from_bytes(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
}

#[cfg(windows)]
pub(crate) fn path_bytes(path: &Path) -> Vec<u8> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str()
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect()
}

#[cfg(windows)]
pub(crate) fn path_from_bytes(bytes: &[u8]) -> PathBuf {
    use std::os::windows::ffi::OsStringExt;
    let (pairs, _) = bytes.as_chunks::<2>();
    let wide: Vec<u16> = pairs.iter().map(|c| u16::from_le_bytes(*c)).collect();
    PathBuf::from(std::ffi::OsString::from_wide(&wide))
}

/// A path as the text columns show it, for the `folder:` filter and
/// the log; lossy, and never what a row is matched by.
pub(crate) fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The canonical form of a path, without Windows' `\\?\` prefix.
pub(crate) fn canonical(path: &Path) -> std::io::Result<PathBuf> {
    dunce::canonicalize(path)
}

/// A file's path as the index keys it: its folder canonical, its own
/// name kept. Canonicalizing the file too would follow a link to its
/// target, and a folder pass lists the link under its own name, so
/// the link's row would never be the one a save or a lookup found.
pub(crate) fn canonical_file(path: &Path) -> PathBuf {
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => {
            let parent = if parent.as_os_str().is_empty() {
                Path::new(".")
            } else {
                parent
            };
            nearest_canonical(parent).join(name)
        }
        _ => canonical(path).unwrap_or_else(|_| path.to_path_buf()),
    }
}

/// A folder's canonical path even when the folder is gone: the
/// nearest ancestor that is there, canonical, with the rest of the
/// path put back under it. A lookup by a path under a deleted folder
/// must still key the way the index stored it, which matters where
/// the temporary directory is a link (macOS's `/var` is `/private/var`).
pub(crate) fn nearest_canonical(path: &Path) -> PathBuf {
    match canonical(path) {
        Ok(p) => p,
        Err(_) => match (path.parent(), path.file_name()) {
            (Some(parent), Some(name)) if !parent.as_os_str().is_empty() => {
                nearest_canonical(parent).join(name)
            }
            _ => path.to_path_buf(),
        },
    }
}

impl Library {
    /// Where the user's library is: `greycard/library.sqlite` under
    /// `$XDG_DATA_HOME` when that is set, else under the platform's
    /// local data directory — `~/.local/share` on Linux, `~/Library/
    /// Application Support` on macOS, `%LOCALAPPDATA%` on Windows
    /// (local, not roaming: an index of this machine's disks has no
    /// business following a profile to another). Under data rather
    /// than cache, since a rebuild of a large library is hours and
    /// cache cleaners wipe `~/.cache` (§72).
    pub fn user_path() -> Option<PathBuf> {
        Some(Self::path_under(&Self::data_base()?))
    }

    /// greycard's own folder of this machine's data, where the library
    /// is ([`Library::user_path`]), resolved as it is: for what else
    /// belongs to this machine rather than to a folder of pictures.
    pub fn data_dir() -> Option<PathBuf> {
        Some(Self::data_base()?.join("greycard"))
    }

    /// The data directory the library's folder is under: `$XDG_DATA_HOME`
    /// when that is set and absolute, else the platform's local one.
    fn data_base() -> Option<PathBuf> {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(dirs::data_local_dir)
    }

    /// The library's path under a data directory.
    pub fn path_under(data_dir: &Path) -> PathBuf {
        data_dir.join("greycard").join(FILE_NAME)
    }

    /// Open the user's library, making it if it is not there.
    pub fn open_user() -> Result<Library> {
        Self::open(&Self::user_path().ok_or(Error::NoDataDir)?)
    }

    /// Open a library at `path`, making it and its directory if they
    /// are not there. A library from an older schema is emptied and
    /// rebuilt, with a warning; a newer one, or a SQLite file that
    /// is not a library, is refused.
    pub fn open(path: &Path) -> Result<Library> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        refuse_newer(path)?;
        let conn = Connection::open(path)?;
        Self::prepare(conn, path.to_path_buf(), false)
    }

    /// Open a library for reading only: a listing beside a running
    /// index, which under write-ahead logging never waits for it.
    /// The file has to be there.
    pub fn open_read_only(path: &Path) -> Result<Library> {
        refuse_newer(path)?;
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        Self::prepare(conn, path.to_path_buf(), true)
    }

    /// [`Library::open`] or [`Library::open_read_only`] with `handler`
    /// as the connection's busy handler from the first statement, the
    /// open's own reads among them: for a caller whose waits on the
    /// library's lock have to be told from a disk that stopped
    /// answering (notes §215, §216).
    pub fn open_with_busy(
        path: &Path,
        read_only: bool,
        handler: fn(i32) -> bool,
    ) -> Result<Library> {
        refuse_newer(path)?;
        let mut conn = if read_only {
            Connection::open_with_flags(
                path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )?
        } else {
            if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
                std::fs::create_dir_all(dir)?;
            }
            Connection::open(path)?
        };
        conn.busy_handler(Some(handler))?;
        Self::prepare(conn, path.to_path_buf(), read_only)
    }

    /// Open a library for writing only if it is there and already at
    /// this build's schema: nothing is made, migrated or rebuilt. For
    /// a caller that is not the editor and has no business changing
    /// the user's library (a headless export noting a row, §233): an
    /// older library is refused as `NeedsRebuild`, for the window to
    /// bring up. Waits at most `busy` for the file's lock.
    pub fn open_current(path: &Path, busy: std::time::Duration) -> Result<Library> {
        refuse_newer(path)?;
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(busy)?;
        Self::settle_connection(&conn)?;
        let mut conn = conn;
        let state = {
            let tx = conn.transaction()?;
            let state = State::read(&tx)?;
            tx.commit()?;
            state
        };
        match state.judge() {
            Judgement::Ours => {
                conn.pragma_update(None, "synchronous", "NORMAL")?;
                Ok(Library {
                    conn,
                    path: path.to_path_buf(),
                    read_only: false,
                    jpegs_apart: false,
                    lightroom: None,
                    files_read: Default::default(),
                    renames: index::Renames::default(),
                    sets_seen: HashMap::new(),
                    network: None,
                    mount_looks: index::MountLooks::default(),
                })
            }
            Judgement::NotOurs => Err(Error::NotALibrary(path.to_path_buf())),
            Judgement::Newer => Err(Error::NewerSchema {
                path: path.to_path_buf(),
                found: state.version,
                ours: SCHEMA_VERSION,
            }),
            Judgement::ToMake => Err(Error::NeedsRebuild(path.to_path_buf())),
        }
    }

    /// A library that lives only as long as the process: for tests
    /// and for a listing nobody wants kept.
    pub fn open_in_memory() -> Result<Library> {
        Self::prepare(
            Connection::open_in_memory()?,
            PathBuf::from(":memory:"),
            false,
        )
    }

    /// Per-connection settings, none of them a write to the file.
    fn settle_connection(conn: &Connection) -> Result<()> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        // The order of names, for [`Order::sql`]: the one function
        // [`Order::compare`] calls.
        conn.create_collation(order::NAME_COLLATION, order::compare_names)?;
        conn.create_scalar_function(
            "ulower",
            1,
            rusqlite::functions::FunctionFlags::SQLITE_UTF8
                | rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
            |ctx| {
                // Text folded with Unicode's rules; anything else
                // is NULL, which no text test matches.
                Ok(match ctx.get_raw(0) {
                    rusqlite::types::ValueRef::Text(t) => {
                        Some(String::from_utf8_lossy(t).to_lowercase())
                    }
                    _ => None,
                })
            },
        )?;
        conn.create_scalar_function(
            "filekind",
            1,
            rusqlite::functions::FunctionFlags::SQLITE_UTF8
                | rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
            |ctx| {
                // A file's name to its kind, by `filter::kind_of`,
                // the function the path in hand is asked through;
                // a name of no kind, or no name, is NULL.
                Ok(match ctx.get_raw(0) {
                    rusqlite::types::ValueRef::Text(t) => {
                        filter::kind_of(Path::new(&*String::from_utf8_lossy(t)))
                    }
                    _ => None,
                })
            },
        )?;
        // A camera's or a lens's name as shown, and what it is compared
        // by.
        for (sql, of) in [
            ("cameraname", names::camera as fn(&str) -> String),
            ("camerakey", names::camera_key),
            ("lensname", names::lens),
            ("lenskey", names::lens_key),
        ] {
            named_function(conn, sql, of)?;
        }
        conn.create_scalar_function(
            "pairkey",
            3,
            rusqlite::functions::FunctionFlags::SQLITE_UTF8
                | rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
            |ctx| {
                // A file's folder and name, when the name is of the kind
                // asked, to the key a raw and its JPEG share
                // (`pairs::pair_key`); any other file is NULL.
                use rusqlite::types::ValueRef;
                Ok(match (ctx.get_raw(0), ctx.get_raw(1), ctx.get_raw(2)) {
                    (ValueRef::Blob(folder), ValueRef::Text(name), ValueRef::Text(kind)) => {
                        let name = String::from_utf8_lossy(name);
                        let kind = String::from_utf8_lossy(kind);
                        pairs::pair_key(folder, Path::new(&*name), &kind)
                    }
                    _ => None,
                })
            },
        )?;
        conn.create_scalar_function(
            "stemkey",
            2,
            rusqlite::functions::FunctionFlags::SQLITE_UTF8
                | rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
            |ctx| {
                // Any file's folder and name to the key [`pairs::pair_key`]
                // gives a raw of the same stem there, whatever the file's
                // kind (`pairs::any_stem_key`).
                use rusqlite::types::ValueRef;
                Ok(match (ctx.get_raw(0), ctx.get_raw(1)) {
                    (ValueRef::Blob(folder), ValueRef::Text(name)) => {
                        let name = String::from_utf8_lossy(name);
                        pairs::any_stem_key(folder, Path::new(&*name))
                    }
                    _ => None,
                })
            },
        )?;
        Ok(())
    }

    fn prepare(conn: Connection, path: PathBuf, read_only: bool) -> Result<Library> {
        Self::settle_connection(&conn)?;
        // What the file is, read in one transaction so that the
        // three answers are from one moment: read one at a time, they
        // straddled another process's making of the schema and read
        // "no id, no version, tables" — somebody else's file.
        let mut conn = conn;
        let state = {
            let tx = conn.transaction()?;
            let state = State::read(&tx)?;
            tx.commit()?;
            state
        };
        match state.judge() {
            Judgement::Ours => {
                if !read_only {
                    conn.pragma_update(None, "synchronous", "NORMAL")?;
                    readers::settle(&mut conn, &path);
                }
                return Ok(Library {
                    conn,
                    path,
                    read_only,
                    jpegs_apart: false,
                    lightroom: None,
                    files_read: Default::default(),
                    renames: index::Renames::default(),
                    sets_seen: HashMap::new(),
                    network: None,
                    mount_looks: index::MountLooks::default(),
                });
            }
            Judgement::NotOurs => return Err(Error::NotALibrary(path)),
            Judgement::Newer => {
                return Err(Error::NewerSchema {
                    path,
                    found: state.version,
                    ours: SCHEMA_VERSION,
                });
            }
            Judgement::ToMake => {}
        }
        // Fresh, or older: the file is written, which a read-only
        // connection cannot do.
        if read_only {
            return Err(Error::NeedsRebuild(path));
        }
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        // The making, as one write transaction taken from the start:
        // two processes opening a library that is not there yet both
        // find it fresh, and the second waits here for the first and
        // then finds the schema made. The first cut had both make
        // it, and the second got "database is locked".
        {
            let tx = index::begin(&mut conn)?;
            // Judged again under the write lock: the other opener may
            // have made it while this one waited.
            let now = State::read(&tx)?;
            match now.judge() {
                Judgement::Ours => {}
                Judgement::NotOurs => return Err(Error::NotALibrary(path)),
                Judgement::Newer => {
                    return Err(Error::NewerSchema {
                        path,
                        found: now.version,
                        ours: SCHEMA_VERSION,
                    });
                }
                Judgement::ToMake if now.migrates() => {
                    let start = first_step(&tx, now.version)?;
                    for (from, sql) in MIGRATIONS.iter().filter(|(v, _)| *v >= start) {
                        log::info!(
                            "{}: schema version {from} brought up to {}",
                            path.display(),
                            from + 1
                        );
                        let added = add_columns(&tx, *from)?;
                        tx.execute_batch(sql)?;
                        for (_, read) in WHEN_ADDED.iter().filter(|(v, _)| added && v == from) {
                            tx.execute_batch(read)?;
                        }
                    }
                    tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
                }
                Judgement::ToMake => {
                    if !now.fresh() {
                        log::warn!(
                            "{}: schema version {}, this build writes {SCHEMA_VERSION}; \
                             rebuilding",
                            path.display(),
                            now.version
                        );
                        // The sync tables are kept: a rebuild re-reads
                        // the files, and a pending write is not a thing
                        // the files say.
                        tx.execute_batch(
                            "DROP TABLE IF EXISTS keywords; DROP TABLE IF EXISTS files;",
                        )?;
                    }
                    tx.execute_batch(SCHEMA)?;
                    tx.execute_batch(SYNC_SCHEMA)?;
                    tx.execute_batch(bursts::LOOKS_SCHEMA)?;
                    tx.execute_batch(index::MOUNTS_SCHEMA)?;
                    tx.pragma_update(None, "application_id", APPLICATION_ID)?;
                    tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
                }
            }
            tx.commit()?;
        }
        readers::settle(&mut conn, &path);
        // Write-ahead logging is a property of the file and is set
        // once, here: a listing then reads while an index writes.
        // `synchronous=NORMAL` is safe under WAL: a crash loses the
        // last transaction, never the file, and the index is
        // rebuildable anyway. The switch wants the file to itself for
        // a moment and does not wait for it, so it is tried again
        // while another connection is busy; an in-memory database has
        // no WAL and says so, which is not an error either.
        for attempt in 0..50 {
            match conn.pragma_update(None, "journal_mode", "WAL") {
                Ok(()) => break,
                Err(rusqlite::Error::SqliteFailure(e, _))
                    if e.code == rusqlite::ErrorCode::DatabaseBusy && attempt < 49 =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                Err(_) => break,
            }
        }
        Ok(Library {
            conn,
            path,
            read_only,
            jpegs_apart: false,
            lightroom: None,
            files_read: Default::default(),
            renames: index::Renames::default(),
            sets_seen: HashMap::new(),
            network: None,
            mount_looks: index::MountLooks::default(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// List a camera's JPEG beside its raw as a frame of its own, as
    /// the editor's setting says, or (the default) leave it out of
    /// every listing and count as the raw's companion ([`pairs`]).
    /// Questions about rows already chosen ([`Library::ids_passing`],
    /// [`Library::facet_counts`] within ids, a lookup by path or hash)
    /// answer for the rows given either way.
    pub fn set_jpegs_apart(&mut self, apart: bool) {
        self.jpegs_apart = apart;
    }

    /// Take the Lightroom develop in the XMP beside a raw with nothing
    /// of ours in a pass ([`greycard_edit_io::lightroom::beside`]), its
    /// sidecar written where `placement` says, as the editor's setting
    /// does; none, the default, takes nothing, so a pass writes nothing
    /// beside the frames.
    pub fn set_lightroom_takes(&mut self, placement: Option<greycard_edit::Placement>) {
        self.lightroom = placement;
    }

    /// Tell the passes which folders are on a network mount, by
    /// `is_network` (the caller's mount table: the crate has none), and
    /// how to read them: each read under `reads.limit`, `reads.at_once`
    /// files at a time. Asked once a tree pass, of its root, and once a
    /// folder pass, of its folder. A save's [`Library::index_file`] is
    /// read as before.
    pub fn set_network(
        &mut self,
        is_network: impl Fn(&Path) -> bool + Send + 'static,
        reads: NetworkReads,
    ) {
        self.network = Some(far::Network {
            is: Box::new(is_network),
            reads,
        });
    }

    /// The reads of a pass over `dir`: a network mount's, or none.
    pub(crate) fn far_for(&self, dir: &Path) -> Option<far::Far> {
        self.network
            .as_ref()
            .filter(|n| (n.is)(dir))
            .map(|n| far::Far::new(n.reads, dir))
    }

    /// Whether a camera's JPEG beside its raw is listed apart.
    pub fn jpegs_apart(&self) -> bool {
        self.jpegs_apart
    }

    /// " AND not a companion" for a listing, or nothing when the
    /// JPEGs are listed apart.
    fn frames_only(&self) -> String {
        if self.jpegs_apart {
            String::new()
        } else {
            format!(" AND NOT {}", pairs::COMPANION_SQL)
        }
    }

    /// [`Library::frames_only`] for a listing of the one folder bound
    /// as `?1`.
    pub(crate) fn frames_only_in_folder(&self) -> String {
        if self.jpegs_apart {
            String::new()
        } else {
            format!(" AND NOT {}", pairs::COMPANION_IN_FOLDER_SQL)
        }
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// How long a query waits for a lock before it answers busy;
    /// rusqlite's default is five seconds. A reader on a window's
    /// thread wants to hear busy at once and keep its last answer
    /// rather than hold the window: under write-ahead logging a
    /// reader waits only while the log is being recovered or
    /// checkpointed from under it, which is rare and short.
    pub fn set_busy_timeout(&self, timeout: std::time::Duration) -> Result<()> {
        self.conn.busy_timeout(timeout)?;
        Ok(())
    }

    /// In place of the busy timeout, `handler` asked each time a query
    /// finds the lock held, with how many times it has been asked for
    /// this wait; it sleeps as long as it likes and answers whether to
    /// try again. For a caller that wants to hear, while it waits, that
    /// the wait is a lock's and not the disk's.
    pub fn set_busy_handler(&mut self, handler: fn(i32) -> bool) -> Result<()> {
        self.conn.busy_handler(Some(handler))?;
        Ok(())
    }

    /// The kind of mosaic the index knows of the file at `path`:
    /// `None` when it has no row for it, or the row's file has not been
    /// read for it yet or would not say.
    pub fn mosaic(&self, path: &Path) -> Result<Option<FileMosaic>> {
        use rusqlite::OptionalExtension;
        let text: Option<Option<String>> = self
            .conn
            .prepare_cached("SELECT mosaic FROM files WHERE path = ?")?
            .query_row(params![path_bytes(path)], |r| r.get(0))
            .optional()?;
        Ok(text.flatten().as_deref().and_then(FileMosaic::from_text))
    }

    /// How many files the index holds, the missing among them.
    pub fn len(&self) -> Result<usize> {
        let n: i64 = self
            .conn
            .query_row("SELECT count(*) FROM files", [], |r| r.get(0))?;
        Ok(n as usize)
    }

    pub fn is_empty(&self) -> Result<bool> {
        Ok(self.len()? == 0)
    }

    /// The files that pass `filter`, by folder then name. A file the
    /// index last found missing is left out unless the filter asks
    /// about missing files, and a camera's JPEG beside its raw unless
    /// the JPEGs are listed apart ([`Library::set_jpegs_apart`]).
    pub fn query(&self, filter: &Filter) -> Result<Vec<Entry>> {
        self.query_by(filter, "files.folder, files.name")
    }

    /// [`Library::query`] in `order`, as the editor's grid lists them.
    pub fn query_sorted(&self, filter: &Filter, order: Order) -> Result<Vec<Entry>> {
        self.query_by(filter, &order.sql())
    }

    fn query_by(&self, filter: &Filter, order: &str) -> Result<Vec<Entry>> {
        let (body, params) = filter.to_sql();
        let sql = format!(
            "SELECT {COLUMNS} FROM files WHERE ({body}){}{} ORDER BY {order}",
            if filter.mentions_missing() {
                ""
            } else {
                " AND files.missing_since IS NULL"
            },
            self.frames_only()
        );
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(params.iter().map(param)), entry)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// How many files pass `filter`, under the same rule as
    /// [`Library::query`].
    pub fn count(&self, filter: &Filter) -> Result<usize> {
        let (body, params) = filter.to_sql();
        let sql = format!(
            "SELECT count(*) FROM files WHERE ({body}){}{}",
            if filter.mentions_missing() {
                ""
            } else {
                " AND files.missing_since IS NULL"
            },
            self.frames_only()
        );
        let n: i64 = self
            .conn
            .prepare_cached(&sql)?
            .query_row(rusqlite::params_from_iter(params.iter().map(param)), |r| {
                r.get(0)
            })?;
        Ok(n as usize)
    }

    /// The row id of each of `paths`, where the index holds the file
    /// and last found it there; `None` for a file it has no row for
    /// yet. One query a folder, each folder made canonical once, so
    /// the filter bar can map its frames to rows on every refresh.
    pub fn ids_of(&self, paths: &[PathBuf]) -> Result<Vec<Option<i64>>> {
        self.ids_of_with(paths, &mut |dir| nearest_canonical(dir))
    }

    /// [`Library::ids_of`], each folder made canonical by `canonical`
    /// rather than by asking the disk: a caller that already knows a
    /// folder's canonical form (the index's own paths are) keeps its
    /// thread off the disk.
    pub fn ids_of_with(
        &self,
        paths: &[PathBuf],
        canonical: &mut dyn FnMut(&Path) -> PathBuf,
    ) -> Result<Vec<Option<i64>>> {
        let mut folders: HashMap<PathBuf, (PathBuf, HashMap<Vec<u8>, i64>)> = HashMap::new();
        let mut out = Vec::with_capacity(paths.len());
        let mut stmt = self.conn.prepare_cached(
            "SELECT path, id FROM files WHERE folder = ? AND missing_since IS NULL",
        )?;
        for path in paths {
            let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
                out.push(None);
                continue;
            };
            if !folders.contains_key(parent) {
                let dir = if parent.as_os_str().is_empty() {
                    Path::new(".")
                } else {
                    parent
                };
                let canonical = canonical(dir);
                let rows = stmt
                    .query_map(params![path_bytes(&canonical)], |r| {
                        Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, i64>(1)?))
                    })?
                    .collect::<rusqlite::Result<HashMap<_, _>>>()?;
                folders.insert(parent.to_path_buf(), (canonical, rows));
            }
            let (canonical, rows) = &folders[parent];
            out.push(rows.get(&path_bytes(&canonical.join(name))).copied());
        }
        Ok(out)
    }

    /// Which of the rows `ids` pass `filter`, under the same rule as
    /// [`Library::query`].
    pub fn ids_passing(&self, ids: &[i64], filter: &Filter) -> Result<HashSet<i64>> {
        let (body, params) = filter.to_sql();
        let sql = format!(
            "SELECT files.id FROM files WHERE files.id IN (SELECT value FROM json_each(?)) \
             AND ({body}){}",
            if filter.mentions_missing() {
                ""
            } else {
                " AND files.missing_since IS NULL"
            }
        );
        let mut all = vec![rusqlite::types::Value::Text(ids_json(ids))];
        all.extend(params.iter().map(param));
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(all), |r| r.get::<_, i64>(0))?;
        Ok(rows.collect::<rusqlite::Result<HashSet<_>>>()?)
    }

    /// A facet's chips: each value `facet` takes among the rows that
    /// pass `filter`, with how many files hold it — one `GROUP BY`.
    /// `within` narrows the rows to those ids first, which is how the
    /// filter bar counts only the frames its other tests leave; `None`
    /// is the whole library. A file that does not say (no lens, no
    /// date) is on no chip. Cameras, lenses and keywords come most
    /// held first; ISOs, focal lengths and days in their own order.
    /// A camera or a lens spelled several ways is one chip, named as
    /// the decoder names it or, for one it does not know, by the
    /// spelling most files hold.
    pub fn facet_counts(
        &self,
        facet: Facet,
        within: Option<&[i64]>,
        filter: &Filter,
    ) -> Result<Vec<FacetCount>> {
        if let Some(named) = NamedFacet::of(facet) {
            return Ok(named
                .chips(self.spellings(named.column, within, filter)?)
                .into_iter()
                .map(|(chip, _)| chip)
                .collect());
        }
        let (body, params) = filter.to_sql();
        let key = facet.key();
        let (from, label, count) = match facet {
            Facet::Keyword => (
                "files JOIN keywords k ON k.file = files.id",
                "min(k.word)",
                "count(DISTINCT files.id)",
            ),
            _ => ("files", key, "count(*)"),
        };
        let order = match facet {
            Facet::Camera | Facet::Lens | Facet::Kind | Facet::Style | Facet::Keyword => {
                "2 DESC, 1"
            }
            Facet::Iso | Facet::Focal | Facet::Date => "1",
            // `yes` before `no`.
            Facet::Gps => "1 DESC",
        };
        let sql = format!(
            "SELECT {key}, {count}, {label} FROM {from} \
             WHERE {key} IS NOT NULL AND {key} <> '' AND ({body}){}{} \
             GROUP BY 1 ORDER BY {order}",
            if filter.mentions_missing() {
                ""
            } else {
                " AND files.missing_since IS NULL"
            },
            if within.is_some() {
                " AND files.id IN (SELECT value FROM json_each(?))".to_string()
            } else {
                self.frames_only()
            }
        );
        let mut all: Vec<rusqlite::types::Value> = params.iter().map(param).collect();
        if let Some(ids) = within {
            all.push(rusqlite::types::Value::Text(ids_json(ids)));
        }
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(all), |r| {
            use rusqlite::types::ValueRef;
            let value = match r.get_ref(0)? {
                ValueRef::Integer(i) => i.to_string(),
                // `35.0` reads back as 35, and 23.9 as 23.9: the
                // shortest spelling that parses to the same number,
                // which is what a chip hands back to be matched.
                ValueRef::Real(f) => f.to_string(),
                ValueRef::Text(t) => String::from_utf8_lossy(t).into_owned(),
                _ => String::new(),
            };
            let label = match r.get_ref(2)? {
                ValueRef::Text(t) => String::from_utf8_lossy(t).into_owned(),
                _ => value.clone(),
            };
            Ok(FacetCount {
                value,
                label,
                count: r.get::<_, i64>(1)? as usize,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// The spellings `column` (`files.camera` or `files.lens`) holds
    /// among the rows [`Library::facet_counts`] counts, each with how
    /// many files hold it, most held first.
    fn spellings(
        &self,
        column: &str,
        within: Option<&[i64]>,
        filter: &Filter,
    ) -> Result<Vec<(String, usize)>> {
        let (body, params) = filter.to_sql();
        let sql = format!(
            "SELECT {column}, count(*) FROM files \
             WHERE {column} IS NOT NULL AND {column} <> '' AND ({body}){}{} \
             GROUP BY 1 ORDER BY 2 DESC, 1 DESC",
            if filter.mentions_missing() {
                ""
            } else {
                " AND files.missing_since IS NULL"
            },
            if within.is_some() {
                " AND files.id IN (SELECT value FROM json_each(?))".to_string()
            } else {
                self.frames_only()
            }
        );
        let mut all: Vec<rusqlite::types::Value> = params.iter().map(param).collect();
        if let Some(ids) = within {
            all.push(rusqlite::types::Value::Text(ids_json(ids)));
        }
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(all), |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as usize))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Every camera or lens the index holds, by the name its chip shows,
    /// each with the spellings the files have for it; nothing for
    /// another facet. What a filter from elsewhere, asked of the files'
    /// own names, is matched against.
    pub(crate) fn named(&self, facet: Facet) -> Result<Vec<(String, Vec<String>)>> {
        let Some(named) = NamedFacet::of(facet) else {
            return Ok(Vec::new());
        };
        let spelled = self.spellings(named.column, None, &Filter::default())?;
        Ok(named
            .chips(spelled)
            .into_iter()
            .map(|(chip, spellings)| (chip.value, spellings))
            .collect())
    }

    /// Every keyword the library holds, each spelling with how many
    /// files hold it, missing files' left out: the vocabulary the
    /// panel's Keywords field completes from. One pass over the
    /// table, read once and kept by the window, which folds the
    /// spellings by the rule the meta keeps keywords apart by; the
    /// order is the word's. A row is a file and a word, each pair
    /// once (the table's key), so the rows a word has are its files.
    pub fn keyword_counts(&self) -> Result<Vec<(String, usize)>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT k.word, count(*) FROM keywords k \
             JOIN files ON files.id = k.file \
             WHERE files.missing_since IS NULL GROUP BY k.word ORDER BY k.word",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as usize))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Every file with this content hash, missing ones included: a
    /// copy on two disks is two rows with one hash.
    pub fn by_hash(&self, hash: &str) -> Result<Vec<Entry>> {
        let sql = format!("SELECT {COLUMNS} FROM files WHERE hash = ? ORDER BY files.path");
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(params![hash], entry)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// The files with this content hash that are on disk as the index
    /// last saw it, by path, each with what its row mirrors of its
    /// sidecar and when it was taken: where a collection's reference
    /// can be shown from.
    pub fn rows_by_hash(&self, hash: &str) -> Result<Vec<HashRow>> {
        let sql = format!(
            "SELECT files.path, files.taken_at, {META_COLUMNS} FROM files WHERE hash = ? \
             AND missing_since IS NULL ORDER BY files.path"
        );
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(params![hash], |r| {
            Ok(HashRow {
                path: path_from_bytes(&r.get::<_, Vec<u8>>(0)?),
                taken: r.get(1)?,
                row: row_meta(r, 2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// The rows, missing ones included, whose content hash is one of
    /// `hashes`: what a browser marks as a collection's member.
    pub fn ids_by_hashes<'a>(
        &self,
        hashes: impl IntoIterator<Item = &'a str>,
    ) -> Result<HashSet<i64>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT id FROM files WHERE hash = ?")?;
        let mut ids = HashSet::new();
        for hash in hashes {
            for id in stmt.query_map(params![hash], |r| r.get::<_, i64>(0))? {
                ids.insert(id?);
            }
        }
        Ok(ids)
    }

    /// The files with this content hash under any of `roots` (canonical,
    /// as [`Roots`] keeps them), the missing left out: where a copy of a
    /// frame is under an archive, or under the local roots, whatever
    /// its path there. Nothing is asked of the disk; a caller confirms
    /// each find there before it trusts it.
    pub fn by_hash_under(&self, hash: &str, roots: &[PathBuf]) -> Result<Vec<Entry>> {
        if roots.is_empty() {
            return Ok(Vec::new());
        }
        let (clause, mut values) = under_roots_as(roots, false);
        let sql = format!(
            "SELECT {COLUMNS} FROM files WHERE hash = ? AND missing_since IS NULL \
             AND ({clause}) ORDER BY files.path"
        );
        values.insert(0, rusqlite::types::Value::Text(hash.to_owned()));
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(values), entry)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Keep the whole file's BLAKE3 on its row, as a backup or a
    /// bring-back took it, when the row is there and holds the size
    /// the hash was taken at: a file changed since is not given a hash
    /// that is no longer its own. True when a row took it.
    pub fn set_whole_hash(&mut self, path: &Path, size: u64, whole: &str) -> Result<bool> {
        let n = self.conn.execute(
            "UPDATE files SET whole_hash = ? WHERE path = ? AND size = ?",
            params![whole, path_bytes(&canonical_file(path)), size as i64],
        )?;
        Ok(n > 0)
    }

    /// Keep what was just written to a frame's sidecar on `archive`'s
    /// copy: the archive-side sidecar's path, the revision written,
    /// and the file's size and mtime as it landed (`written` is set
    /// here, to now). The stat check before the next write reads these
    /// back.
    pub fn record_archive_write(
        &mut self,
        hash: &str,
        archive: &Path,
        copy: &Path,
        write: &ArchiveWrite,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO archive_writes (hash, archive, copy, path, revision, size, mtime, written)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(hash, archive, copy) DO UPDATE SET
                 path = excluded.path, revision = excluded.revision,
                 size = excluded.size, mtime = excluded.mtime, written = excluded.written",
            params![
                hash,
                path_bytes(&nearest_canonical(archive)),
                path_bytes(copy),
                path_bytes(&write.path),
                write.revision,
                write.size as i64,
                write.mtime,
                now_secs()
            ],
        )?;
        Ok(())
    }

    /// What was last written to a frame's sidecar on `archive`'s copy,
    /// if anything was.
    pub fn archive_write(
        &self,
        hash: &str,
        archive: &Path,
        copy: &Path,
    ) -> Result<Option<ArchiveWrite>> {
        Ok(self
            .conn
            .prepare_cached(
                "SELECT path, revision, size, mtime, written FROM archive_writes
                 WHERE hash = ? AND archive = ? AND copy = ?",
            )?
            .query_row(
                params![
                    hash,
                    path_bytes(&nearest_canonical(archive)),
                    path_bytes(copy)
                ],
                |r| {
                    Ok(ArchiveWrite {
                        path: path_from_bytes(&r.get::<_, Vec<u8>>(0)?),
                        revision: r.get(1)?,
                        size: r.get::<_, i64>(2)? as u64,
                        mtime: r.get(3)?,
                        written: r.get(4)?,
                    })
                },
            )
            .optional()?)
    }

    /// Note that a frame's sidecar is to go to `archive`'s copy and
    /// could not yet: `reason` is what the attempt said. A frame
    /// already pending keeps its first time and gains a try.
    pub fn add_pending(
        &mut self,
        hash: &str,
        archive: &Path,
        copy: &Path,
        frame: &Path,
        reason: &str,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO pending (hash, archive, copy, frame, since, tries, reason)
             VALUES (?, ?, ?, ?, ?, 1, ?)
             ON CONFLICT(hash, archive, copy, frame) DO UPDATE SET
                 tries = tries + 1, reason = excluded.reason",
            params![
                hash,
                path_bytes(&nearest_canonical(archive)),
                path_bytes(copy),
                path_bytes(&canonical_file(frame)),
                now_secs(),
                reason
            ],
        )?;
        Ok(())
    }

    /// What the latest try at a pending write said, without counting
    /// it a try of its own.
    pub fn note_pending(
        &mut self,
        hash: &str,
        archive: &Path,
        copy: &Path,
        frame: &Path,
        reason: &str,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE pending SET reason = ?
             WHERE hash = ? AND archive = ? AND copy = ? AND frame = ?",
            params![
                reason,
                hash,
                path_bytes(&nearest_canonical(archive)),
                path_bytes(copy),
                path_bytes(&canonical_file(frame))
            ],
        )?;
        Ok(())
    }

    /// A pending write's frame moved from `from` to `to`: the row says
    /// where it is now. A row already waiting at `to` is replaced.
    pub fn move_pending(
        &mut self,
        hash: &str,
        archive: &Path,
        copy: &Path,
        from: &Path,
        to: &Path,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE OR REPLACE pending SET frame = ?
             WHERE hash = ? AND archive = ? AND copy = ? AND frame = ?",
            params![
                path_bytes(&canonical_file(to)),
                hash,
                path_bytes(&nearest_canonical(archive)),
                path_bytes(copy),
                path_bytes(&canonical_file(from))
            ],
        )?;
        Ok(())
    }

    /// The write went: `frame` is no longer pending for this copy on
    /// `archive`. True when it was.
    pub fn clear_pending(
        &mut self,
        hash: &str,
        archive: &Path,
        copy: &Path,
        frame: &Path,
    ) -> Result<bool> {
        let n = self.conn.execute(
            "DELETE FROM pending WHERE hash = ? AND archive = ? AND copy = ? AND frame = ?",
            params![
                hash,
                path_bytes(&nearest_canonical(archive)),
                path_bytes(copy),
                path_bytes(&canonical_file(frame))
            ],
        )?;
        Ok(n > 0)
    }

    /// Every write waiting for `archive`, oldest first.
    pub fn pending_for(&self, archive: &Path) -> Result<Vec<Pending>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT hash, archive, copy, frame, since, tries, reason FROM pending
             WHERE archive = ? ORDER BY since, hash, copy",
        )?;
        let rows = stmt.query_map(params![path_bytes(&nearest_canonical(archive))], pending)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Every write waiting, for any archive, oldest first.
    pub fn pending_all(&self) -> Result<Vec<Pending>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT hash, archive, copy, frame, since, tries, reason FROM pending
             ORDER BY since, hash, copy",
        )?;
        let rows = stmt.query_map([], pending)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// How many writes wait for each archive that has any, and how
    /// many of those are frames whose copy there is not known (an
    /// empty copy).
    pub fn pending_counts(&self) -> Result<Vec<PendingCount>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT archive, COUNT(*), SUM(copy = X'') FROM pending
             GROUP BY archive ORDER BY archive",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(PendingCount {
                archive: path_from_bytes(&r.get::<_, Vec<u8>>(0)?),
                total: r.get::<_, i64>(1)? as usize,
                unknown: r.get::<_, i64>(2)? as usize,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Whether a frame has a write waiting for any archive.
    pub fn is_pending(&self, hash: &str) -> Result<bool> {
        Ok(self
            .conn
            .prepare_cached("SELECT 1 FROM pending WHERE hash = ? LIMIT 1")?
            .query_row(params![hash], |_| Ok(()))
            .optional()?
            .is_some())
    }

    /// The whole file's BLAKE3 the row keeps, if a backup or a
    /// bring-back took it and the file has not changed since.
    pub fn whole_hash(&self, path: &Path) -> Result<Option<String>> {
        Ok(self
            .conn
            .prepare_cached("SELECT whole_hash FROM files WHERE path = ?")?
            .query_row(params![path_bytes(&canonical_file(path))], |r| {
                r.get::<_, Option<String>>(0)
            })
            .optional()?
            .flatten())
    }

    /// The file at this path, if the index holds it. The path is
    /// canonicalized when it can be, as the index stores it.
    pub fn by_path(&self, path: &Path) -> Result<Option<Entry>> {
        let stored = canonical_file(path);
        let sql = format!("SELECT {COLUMNS} FROM files WHERE path = ?");
        Ok(self
            .conn
            .prepare_cached(&sql)?
            .query_row(params![path_bytes(&stored)], entry)
            .optional()?)
    }

    /// The folders a network path read from a file may be under and still
    /// be asked about: the roots kept beside the library, and the folders
    /// the index holds files in, each of which the user opened.
    pub fn trusted_folders(&self) -> Result<greycard_core::network::Trusted> {
        let roots = roots::Roots::load(&roots::Roots::path_beside(self.path())).unwrap_or_default();
        let mut trusted = greycard_core::network::Trusted::new(roots.list());
        trusted.add(self.folders()?);
        Ok(trusted)
    }

    /// The file with this id, if the index holds it. Nothing is asked
    /// of the disk, which is what a caller on the window's thread
    /// wants when it has the id already.
    pub fn by_id(&self, id: i64) -> Result<Option<Entry>> {
        let sql = format!("SELECT {COLUMNS} FROM files WHERE id = ?");
        Ok(self
            .conn
            .prepare_cached(&sql)?
            .query_row(params![id], entry)
            .optional()?)
    }

    /// The folders the index holds files in, sorted.
    pub fn folders(&self) -> Result<Vec<PathBuf>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT DISTINCT folder FROM files ORDER BY folder")?;
        let rows = stmt.query_map([], |r| r.get::<_, Vec<u8>>(0).map(|b| path_from_bytes(&b)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Every file under these roots the index last found where it
    /// is, by folder then name: the all-roots view's list. A root is
    /// a folder, and a file is under it when its folder is the root
    /// or starts with it and a separator. A camera's JPEG beside its
    /// raw is left out, here and in every listing and count of a
    /// folder or a root below, unless the JPEGs are listed apart.
    pub fn paths_under(&self, roots: &[PathBuf]) -> Result<Vec<PathBuf>> {
        self.paths_under_as(roots, true)
    }

    /// [`Library::paths_under`] for roots already canonical, as
    /// [`Roots`] keeps them: nothing is asked of the disk.
    pub fn paths_under_canonical(&self, roots: &[PathBuf]) -> Result<Vec<PathBuf>> {
        self.paths_under_as(roots, false)
    }

    fn paths_under_as(&self, roots: &[PathBuf], canonicalize: bool) -> Result<Vec<PathBuf>> {
        if roots.is_empty() {
            return Ok(Vec::new());
        }
        let (clause, params) = under_roots_as(roots, canonicalize);
        let sql = format!(
            "SELECT path FROM files WHERE missing_since IS NULL AND ({clause}){} \
             ORDER BY folder, name",
            self.frames_only()
        );
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(params), |r| {
            r.get::<_, Vec<u8>>(0).map(|b| path_from_bytes(&b))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// [`Library::paths_under_canonical`] with what each row mirrors
    /// of the file's sidecar beside the path, in `order`: a view of the
    /// roots built from this reads no sidecar.
    pub fn rows_under_canonical(
        &self,
        roots: &[PathBuf],
        order: Order,
    ) -> Result<Vec<(PathBuf, RowMeta)>> {
        if roots.is_empty() {
            return Ok(Vec::new());
        }
        let (clause, params) = under_roots_as(roots, false);
        let sql = format!(
            "SELECT files.path, {META_COLUMNS} FROM files WHERE missing_since IS NULL \
             AND ({clause}){} ORDER BY {}",
            self.frames_only(),
            order.sql()
        );
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(params), |r| {
            Ok((path_from_bytes(&r.get::<_, Vec<u8>>(0)?), row_meta(r, 1)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// [`Library::ids_of_with`] with what each row mirrors of the
    /// file's sidecar: `None` for a file the index has no row for yet.
    pub fn rows_of_with(
        &self,
        paths: &[PathBuf],
        canonical: &mut dyn FnMut(&Path) -> PathBuf,
    ) -> Result<Vec<Option<RowMeta>>> {
        let mut folders: HashMap<PathBuf, (PathBuf, HashMap<Vec<u8>, RowMeta>)> = HashMap::new();
        let mut out = Vec::with_capacity(paths.len());
        let sql = format!(
            "SELECT files.path, {META_COLUMNS} FROM files WHERE folder = ? \
             AND missing_since IS NULL"
        );
        let mut stmt = self.conn.prepare_cached(&sql)?;
        for path in paths {
            let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
                out.push(None);
                continue;
            };
            if !folders.contains_key(parent) {
                let dir = if parent.as_os_str().is_empty() {
                    Path::new(".")
                } else {
                    parent
                };
                let canonical = canonical(dir);
                let rows = stmt
                    .query_map(params![path_bytes(&canonical)], |r| {
                        Ok((r.get::<_, Vec<u8>>(0)?, row_meta(r, 1)?))
                    })?
                    .collect::<rusqlite::Result<HashMap<_, _>>>()?;
                folders.insert(parent.to_path_buf(), (canonical, rows));
            }
            let (canonical, rows) = &folders[parent];
            out.push(rows.get(&path_bytes(&canonical.join(name))).cloned());
        }
        Ok(out)
    }

    /// How many files the index holds under one root, the missing
    /// left out: the count beside the root's name.
    pub fn count_under(&self, root: &Path) -> Result<usize> {
        self.count_under_as(root, true)
    }

    /// [`Library::count_under`] for a root already canonical, as
    /// [`Roots`] keeps it: nothing is asked of the disk.
    pub fn count_under_canonical(&self, root: &Path) -> Result<usize> {
        self.count_under_as(root, false)
    }

    fn count_under_as(&self, root: &Path, canonicalize: bool) -> Result<usize> {
        let (clause, params) =
            under_roots_as(std::slice::from_ref(&root.to_path_buf()), canonicalize);
        let sql = format!(
            "SELECT count(*) FROM files WHERE missing_since IS NULL AND ({clause}){}",
            self.frames_only()
        );
        let n: i64 = self
            .conn
            .prepare_cached(&sql)?
            .query_row(rusqlite::params_from_iter(params), |r| r.get(0))?;
        Ok(n as usize)
    }

    /// [`Library::count_under_canonical`] of each of `roots`, in their
    /// order, from one query. A count that leaves the companions out
    /// reads every raw in the index to know them, however small its
    /// root, so a query a root reads the whole index once a root.
    pub fn counts_under_canonical(&self, roots: &[PathBuf]) -> Result<Vec<usize>> {
        let mut counts = vec![0; roots.len()];
        if roots.is_empty() {
            return Ok(counts);
        }
        // A folder is under a root as `under_roots_as` asks it.
        let under: Vec<(Vec<u8>, Vec<u8>)> = roots
            .iter()
            .map(|r| path_bytes(r))
            .map(|root| (index::under_prefix(&root), root))
            .collect();
        let sql = format!(
            "SELECT folder, count(*) FROM files WHERE missing_since IS NULL{} GROUP BY folder",
            self.frames_only()
        );
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let folder: Vec<u8> = row.get(0)?;
            let n = row.get::<_, i64>(1)? as usize;
            for (count, (prefix, root)) in counts.iter_mut().zip(&under) {
                if folder == *root || folder.starts_with(prefix) {
                    *count += n;
                }
            }
        }
        Ok(counts)
    }

    /// Each folder under a root (canonical, as [`Roots`] keeps it) that
    /// the index holds files in, the root itself among them, with how
    /// many are directly in it, the missing left out; by folder. What
    /// a tree of the root's folders is built from: a folder with files
    /// only in the folders under it is not here, and its place in the
    /// tree is made by theirs.
    pub fn folder_counts_under_canonical(&self, root: &Path) -> Result<Vec<(PathBuf, usize)>> {
        let (clause, params) = under_roots_as(std::slice::from_ref(&root.to_path_buf()), false);
        let sql = format!(
            "SELECT folder, count(*) FROM files WHERE missing_since IS NULL AND ({clause}){} \
             GROUP BY folder ORDER BY folder",
            self.frames_only()
        );
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(params), |r| {
            Ok((
                path_from_bytes(&r.get::<_, Vec<u8>>(0)?),
                r.get::<_, i64>(1)? as usize,
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// The files directly in one folder (canonical, as the index keys
    /// it), not those in the folders under it, with what each row
    /// mirrors of the file's sidecar; in `order`, the missing left out.
    /// A folder of a root opened from the index reads no sidecar.
    pub fn rows_in_canonical(
        &self,
        folder: &Path,
        order: Order,
    ) -> Result<Vec<(PathBuf, RowMeta)>> {
        let sql = format!(
            "SELECT files.path, {META_COLUMNS} FROM files WHERE folder = ?1 \
             AND missing_since IS NULL{} ORDER BY {}",
            self.frames_only_in_folder(),
            order.sql()
        );
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(params![path_bytes(folder)], |r| {
            Ok((path_from_bytes(&r.get::<_, Vec<u8>>(0)?), row_meta(r, 1)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// What the index last knew of each file in these folders
    /// (canonical, as the index keys them) for telling an export of ours
    /// ([`Mark`]), by its path as the index keys it: what a delete asks
    /// rather than reading every JPEG's head and every raw's sidecar on
    /// the window's thread.
    pub fn marks_in(&self, folders: &[PathBuf]) -> Result<HashMap<PathBuf, Mark>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT path, size, mtime, made_from IS NOT NULL, nullif(made_from, ''), \
             exported OR EXISTS (SELECT 1 FROM versions AS v \
                                 WHERE v.file = files.id AND v.exported), \
             sidecar IS NOT NULL, sidecar_mtime, sidecar_size, \
             coalesce(sidecar_unsure, 0) <> 0 FROM files \
             WHERE folder = ? AND missing_since IS NULL",
        )?;
        let mut out = HashMap::new();
        for folder in folders {
            let rows = stmt.query_map(params![path_bytes(folder)], |r| {
                Ok((
                    path_from_bytes(&r.get::<_, Vec<u8>>(0)?),
                    Mark {
                        size: r.get::<_, i64>(1)? as u64,
                        mtime: r.get(2)?,
                        read: r.get(3)?,
                        made_from: r.get(4)?,
                        exported: r.get(5)?,
                        sidecar: r.get(6)?,
                        sidecar_mtime: r.get(7)?,
                        sidecar_size: r.get::<_, Option<i64>>(8)?.map(|n| n as u64),
                        sidecar_unsure: r.get(9)?,
                    },
                ))
            })?;
            for row in rows {
                let (path, mark) = row?;
                out.insert(path, mark);
            }
        }
        Ok(out)
    }

    /// The camera's JPEGs beside raws in these folders (canonical, as
    /// the index keys them), raw by raw, by [`pairs::pair`] over the
    /// rows the index last found there, its exports of ours
    /// (`made_from`) in no pair: what a view listed from the index knows
    /// its frames' companions by, with no folder read. Nothing when the
    /// JPEGs are listed apart.
    pub fn companions_in(&self, folders: &[PathBuf]) -> Result<Vec<(PathBuf, Vec<PathBuf>)>> {
        if self.jpegs_apart {
            return Ok(Vec::new());
        }
        let mut stmt = self.conn.prepare_cached(
            "SELECT path FROM files WHERE folder = ? AND missing_since IS NULL \
                 AND coalesce(made_from, '') = ''",
        )?;
        let mut out = Vec::new();
        for folder in folders {
            let paths = stmt
                .query_map(params![path_bytes(folder)], |r| {
                    r.get::<_, Vec<u8>>(0).map(|b| path_from_bytes(&b))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            out.extend(pairs::pair_where(paths, false, |_, _| false).companions);
        }
        Ok(out)
    }

    /// How many files are directly in one folder (canonical), the
    /// missing left out.
    pub fn count_in_canonical(&self, folder: &Path) -> Result<usize> {
        let sql = format!(
            "SELECT count(*) FROM files WHERE folder = ?1 AND missing_since IS NULL{}",
            self.frames_only_in_folder()
        );
        let n: i64 = self
            .conn
            .prepare_cached(&sql)?
            .query_row(params![path_bytes(folder)], |r| r.get(0))?;
        Ok(n as usize)
    }

    /// The camera match's groups: each body and fixed style the index
    /// holds frames of, under `roots` or in the whole library, with
    /// how many of its frames had every adaptive setting off and how
    /// many had one on. By camera, then style. A file last found
    /// missing is not counted.
    ///
    /// A body is one group however its make and model are cased: Sony
    /// writes `SONY` in a JPEG and `Sony` in a raw (issue 225). The
    /// group shows the spelling that sorts last, `Sony` over `SONY`,
    /// the same one whichever frame was indexed first.
    pub fn style_groups(&self, roots: Option<&[PathBuf]>) -> Result<Vec<StyleGroup>> {
        let Some((clause, params)) = within_roots(roots) else {
            return Ok(Vec::new());
        };
        let sql = format!(
            "SELECT max(coalesce(make, '')), max(coalesce(model, '')), \
             max(coalesce(camera, '')), max(coalesce(maker, '')), style, \
             sum(style_fixed), count(*) FROM files \
             WHERE style IS NOT NULL AND missing_since IS NULL{clause} \
             GROUP BY lower(coalesce(make, '')), lower(coalesce(model, '')), style \
             ORDER BY 3, 5"
        );
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(params), |r| {
            let fixed = r.get::<_, i64>(5)? as usize;
            Ok(StyleGroup {
                make: r.get(0)?,
                model: r.get(1)?,
                camera: r.get(2)?,
                maker: r.get(3)?,
                style: r.get(4)?,
                fixed,
                unfixed: r.get::<_, i64>(6)? as usize - fixed,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// The frames of one group of [`Library::style_groups`], by date
    /// taken then path; a frame with no date sorts first.
    pub fn style_frames(
        &self,
        group: &StyleGroup,
        roots: Option<&[PathBuf]>,
    ) -> Result<Vec<StyleFrame>> {
        use rusqlite::types::Value;
        let Some((clause, mut params)) = within_roots(roots) else {
            return Ok(Vec::new());
        };
        let sql = format!(
            "SELECT path, taken, lens, style_fixed, peripheral, style_recipe, lift FROM files \
             WHERE lower(coalesce(make, '')) = lower(?) \
             AND lower(coalesce(model, '')) = lower(?) AND style = ? \
             AND missing_since IS NULL{clause} ORDER BY taken, path"
        );
        let mut all = vec![
            Value::Text(group.make.clone()),
            Value::Text(group.model.clone()),
            Value::Text(group.style.clone()),
        ];
        all.append(&mut params);
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(all), |r| {
            Ok(StyleFrame {
                path: path_from_bytes(&r.get::<_, Vec<u8>>(0)?),
                taken: r.get(1)?,
                lens: r.get(2)?,
                fixed: r.get::<_, i64>(3)? != 0,
                peripheral: r.get::<_, Option<i64>>(4)?.map(|v| v != 0),
                recipe: r.get(5)?,
                lifted: r.get::<_, Option<f64>>(6)?.is_some_and(|v| v != 0.0),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// How many raws, under `roots` or in the whole library, have not
    /// had their maker's tags read yet: rows from before the tags were
    /// indexed, which the next pass over their folders fills. A row
    /// whose read this build made and found wanting is not one.
    pub fn styles_unread(&self, roots: Option<&[PathBuf]>) -> Result<usize> {
        self.count_raws(
            &format!(
                "style_read = 0 AND style_failed IS NOT '{}'",
                env!("CARGO_PKG_VERSION")
            ),
            roots,
        )
    }

    /// How many raws, under `roots` or in the whole library, had their
    /// maker's tags read and carry no fixed style: an adaptive one such
    /// as Auto, or a maker whose styles are not read.
    pub fn styles_missing(&self, roots: Option<&[PathBuf]>) -> Result<usize> {
        self.count_raws("style_read = 1 AND style IS NULL", roots)
    }

    /// The raws present under `roots` (or anywhere) that pass `test`.
    fn count_raws(&self, test: &str, roots: Option<&[PathBuf]>) -> Result<usize> {
        let Some((clause, params)) = within_roots(roots) else {
            return Ok(0);
        };
        let sql = format!(
            "SELECT count(*) FROM files WHERE {test} AND {} AND missing_since IS NULL{clause}",
            raw_name_clause()
        );
        let n: i64 = self
            .conn
            .prepare_cached(&sql)?
            .query_row(rusqlite::params_from_iter(params), |r| r.get(0))?;
        Ok(n as usize)
    }

    /// Where each of these rows' files is now, for a window holding
    /// frames by path when a pass may have moved them. A row the index
    /// last found at its path is there, which is a move within a root
    /// (§160 keeps the row's id). A row marked missing is answered by
    /// its hash in one case only, a folder renamed: the index takes a
    /// renamed folder's files for new rows, since a row whose folder is
    /// gone is never a move's other end (§160), so the answer is a row
    /// with the same hash and the same name, present, added after the
    /// missing one, with the missing row's own folder gone from the
    /// disk. A copy is not an answer: the first cut took any present
    /// row with the hash, and a frame deleted after it was backed up
    /// was "followed" to the backup, whose sidecar its edit would then
    /// have been saved over. A row with no answer is left out.
    pub fn found_at(&self, ids: &[i64]) -> Result<HashMap<i64, PathBuf>> {
        let mut out = HashMap::new();
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, path, folder, hash, name, missing_since FROM files \
             WHERE id IN (SELECT value FROM json_each(?))",
        )?;
        let rows = stmt
            .query_map(params![ids_json(ids)], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, Vec<u8>>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, Option<i64>>(5)?.is_some(),
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut twins = self.conn.prepare_cached(
            "SELECT path FROM files WHERE hash = ? AND id > ? AND name IS ? \
             AND missing_since IS NULL ORDER BY id",
        )?;
        for (id, path, folder, hash, name, missing) in rows {
            if !missing {
                out.insert(id, path_from_bytes(&path));
                continue;
            }
            if path_from_bytes(&folder).exists() {
                continue;
            }
            let found = twins
                .query_map(params![hash, id, name], |r| {
                    Ok(path_from_bytes(&r.get::<_, Vec<u8>>(0)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            if let Some(p) = found.into_iter().find(|p| p.is_file()) {
                out.insert(id, p);
            }
        }
        Ok(out)
    }

    /// Forget every file in the library last found missing and still not
    /// there; how many went.
    pub fn prune_missing(&mut self) -> Result<usize> {
        Ok(self.prune_missing_but(|_| false)?.forgotten)
    }

    /// [`Library::prune_missing`], the files of each folder `keep` is
    /// true of left as they are. It is asked once a folder with files
    /// missing, before anything is written, so it may look at the disk.
    pub fn prune_missing_but(&mut self, keep: impl Fn(&Path) -> bool) -> Result<Pruned> {
        let rows = self
            .conn
            .prepare(
                "SELECT folder, path, id FROM files WHERE missing_since IS NOT NULL \
                 ORDER BY folder",
            )?
            .query_map([], |r| {
                Ok((
                    r.get::<_, Vec<u8>>(0)?,
                    r.get::<_, Vec<u8>>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut pruned = Pruned::default();
        let mut go = Vec::new();
        for folder in rows.chunk_by(|a, b| a.0 == b.0) {
            if keep(&path_from_bytes(&folder[0].0)) {
                pruned.kept += folder.len();
                continue;
            }
            for (_, path, id) in folder {
                // Found gone once, and maybe back since: its drive
                // connected again, and no pass over it yet.
                if index::is_file_or_unsure(&path_from_bytes(path)) {
                    pruned.back += 1;
                } else {
                    go.push((path, id));
                }
            }
        }
        let tx = self.conn.transaction()?;
        for (path, id) in go {
            pruned.forgotten += tx
                .prepare_cached(
                    "DELETE FROM files WHERE id = ? AND path = ? AND missing_since IS NOT NULL",
                )?
                .execute(params![id, path])?;
        }
        tx.commit()?;
        Ok(pruned)
    }

    /// Take every develop key out: what they were made under changed
    /// (the lens database, a look, the recipe), so each edited row's
    /// sidecar is read again on the next pass over its folder and the
    /// key made anew. How many rows had one.
    pub fn clear_develop_keys(&mut self) -> Result<usize> {
        Ok(self.conn.execute(
            "UPDATE files SET develop_key = NULL WHERE develop_key IS NOT NULL",
            [],
        )?)
    }

    /// The develop keys in the rows against what keys are made under
    /// now ([`greycard_edit_io::key::keys_made_under`], with the lens
    /// database as [`set_lens_database`] last named it): when the
    /// index's were made under something else (the recipe raised, the
    /// lens database fetched or its cache wiped, a look refitted while
    /// the editor was away), every key is cleared for the next pass over
    /// each folder to make anew, and what they will be made under is
    /// kept. `Some` with how many were cleared when they were; `None`
    /// when they stand.
    pub fn settle_develop_keys(&mut self) -> Result<Option<usize>> {
        let under = greycard_edit_io::key::keys_made_under(lens_database().as_deref());
        self.settle_develop_keys_under(&under)
    }

    /// [`Library::settle_develop_keys`] against `under`, given.
    pub fn settle_develop_keys_under(&mut self, under: &str) -> Result<Option<usize>> {
        // Asked before the lock is taken: most launches end here.
        if made_under(&self.conn)?.as_deref() == Some(under) {
            return Ok(None);
        }
        // And again under it: another editor may have settled them.
        let tx = index::begin(&mut self.conn)?;
        if made_under(&tx)?.as_deref() == Some(under) {
            return Ok(None);
        }
        // A library made at this schema before the table was part of it.
        tx.execute_batch(META_SCHEMA)?;
        let cleared = tx.execute(
            "UPDATE files SET develop_key = NULL WHERE develop_key IS NOT NULL",
            [],
        )?;
        tx.execute(
            "INSERT INTO meta (name, value) VALUES ('develop_keys', ?) \
             ON CONFLICT(name) DO UPDATE SET value = excluded.value",
            params![under],
        )?;
        tx.commit()?;
        Ok(Some(cleared))
    }

    /// Forget the rows of these files, whatever state they are in; how
    /// many went. For a delete the editor made itself: the files are
    /// gone on purpose, so their rows are not kept missing for a move
    /// to find, as a pass over the folder would keep them. The paths
    /// are keyed as the index keys them, the folder canonical, so a
    /// path whose file is already gone still finds its row while its
    /// folder is there. The keywords go with the rows.
    pub fn forget(&mut self, paths: &[PathBuf]) -> Result<usize> {
        // Keyed first: neither the lock nor the map below is held across
        // a look at the disk.
        let keys: Vec<PathBuf> = paths.iter().map(|p| canonical_file(p)).collect();
        let tx = index::begin(&mut self.conn)?;
        let mut gone = 0;
        {
            let mut stmt = tx.prepare_cached("DELETE FROM files WHERE path = ?")?;
            // A frame the editor deleted has no archive write owed any
            // more (§233): its pending rows go with its row.
            let mut pending = tx.prepare_cached("DELETE FROM pending WHERE frame = ?")?;
            for p in &keys {
                let key = path_bytes(p);
                gone += stmt.execute(params![key])?;
                pending.execute(params![key])?;
            }
        }
        tx.commit()?;
        let mut given_up = index::given_up_files();
        for p in keys.iter().chain(paths) {
            given_up.remove(p);
        }
        Ok(gone)
    }

    /// Drop the pending writes of frames under `root`, and those owed
    /// to it as an archive: the root was taken out of the library, so
    /// nothing is owed either way. How many rows went.
    pub fn clear_pending_under(&mut self, root: &Path) -> Result<usize> {
        let root = nearest_canonical(root);
        let rows = self.pending_all()?;
        let tx = index::begin(&mut self.conn)?;
        let mut gone = 0;
        {
            let mut stmt = tx.prepare_cached(
                "DELETE FROM pending WHERE hash = ? AND archive = ? AND copy = ? AND frame = ?",
            )?;
            for r in rows
                .iter()
                .filter(|r| r.frame.starts_with(&root) || r.archive == root)
            {
                gone += stmt.execute(params![
                    r.hash,
                    path_bytes(&r.archive),
                    path_bytes(&r.copy),
                    path_bytes(&r.frame)
                ])?;
            }
        }
        tx.commit()?;
        Ok(gone)
    }

    /// The row of a file the editor moved itself, taken from `from` to
    /// `to`: its path, folder and name, and found again if it was
    /// missing. Its size, time and hash stay, since the file is the
    /// same file; its id stays, so whatever is keyed by it follows. The
    /// editor knows both paths, which a pass does not always: a pass
    /// over a folder the move emptied takes it for a drive that is
    /// away and marks nothing missing, so the move is never seen. A
    /// row already at `to` is a file that was there once and is not
    /// now (the move never writes over one), and goes. A sidecar the move
    /// left behind is recorded with it, to be tried again (`index::owed`).
    /// Whether there was a row at `from` to move
    /// ([`Library::index_moved`] where there was none).
    pub fn file_moved(&mut self, from: &Path, to: &Path) -> Result<bool> {
        let (from, to) = (canonical_file(from), canonical_file(to));
        let folder = to.parent().unwrap_or(Path::new("."));
        let name = to
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        // Asked of the disk before the lock is taken.
        let left = self.left_behind(&from, &to);
        let tx = index::begin(&mut self.conn)?;
        let moved = {
            let row: Option<(i64, String)> = tx
                .prepare_cached("SELECT id, hash FROM files WHERE path = ?")?
                .query_row(params![path_bytes(&from)], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?;
            match row {
                Some((id, hash)) => {
                    tx.prepare_cached("DELETE FROM files WHERE path = ? AND id != ?")?
                        .execute(params![path_bytes(&to), id])?;
                    tx.prepare_cached(
                        "UPDATE files SET path = ?, folder = ?, folder_text = ?, name = ?, \
                         missing_since = NULL WHERE id = ?",
                    )?
                    .execute(params![
                        path_bytes(&to),
                        path_bytes(folder),
                        path_text(folder),
                        name,
                        id
                    ])?;
                    if let Some(seen) = left {
                        index::owed::record(&tx, id, &hash, &from, seen)?;
                    }
                    true
                }
                None => false,
            }
        };
        tx.commit()?;
        Ok(moved)
    }

    /// The database's size on disk, for the numbers.
    pub fn size_on_disk(&self) -> Result<u64> {
        if self.path.as_os_str() == ":memory:" {
            return Ok(0);
        }
        Ok(std::fs::metadata(&self.path)?.len())
    }

    /// Fold the write-ahead log into the file, for a size that means
    /// something. Passive: it does what it can without blocking
    /// anyone, and never invokes the busy handler. A truncating
    /// checkpoint, the first cut's, waits for every other connection
    /// and then resets the log under them, and a pass on another
    /// connection starting a read at that moment got "database is
    /// locked" with no busy handler to wait it out.
    pub fn checkpoint(&self) -> Result<()> {
        self.conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE);")?;
        Ok(())
    }

    /// Fold the whole write-ahead log into the file and empty it,
    /// waiting on the other connections as the busy handler allows:
    /// for a process on its way out, where nothing else starts a read
    /// that a truncating checkpoint could refuse (see `checkpoint`).
    pub fn checkpoint_all(&self) -> Result<()> {
        self.conn
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        Ok(())
    }

    pub(crate) fn conn_mut(&mut self) -> &mut Connection {
        &mut self.conn
    }
}

/// A later build's library, told from the file's header before any
/// connection is made: a connection, even one that only reads, leaves
/// a `-wal` and a `-shm` beside a write-ahead file, and the later
/// build's file is not this one's to touch. Whatever the header does
/// not settle (no file, a short one, not SQLite, another program's
/// id, a version this build takes) is left to [`State::judge`] under
/// a connection, as is a header behind a log that holds a later
/// version.
fn refuse_newer(path: &Path) -> Result<()> {
    use std::io::Read;
    let mut head = [0u8; 100];
    let read = std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut head));
    if read.is_err() || &head[..16] != b"SQLite format 3\0" {
        return Ok(());
    }
    // The header's user version and application id, big-endian.
    let field =
        |at: usize| i32::from_be_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
    let found = field(60);
    if field(68) == APPLICATION_ID && found > SCHEMA_VERSION {
        return Err(Error::NewerSchema {
            path: path.to_path_buf(),
            found,
            ours: SCHEMA_VERSION,
        });
    }
    Ok(())
}

/// What a SQLite file says it is, read at one moment.
struct State {
    app_id: i32,
    version: i32,
    has_tables: bool,
    /// A `files` table with this crate's `hash` and `folder` columns:
    /// a table by that name alone is anybody's.
    has_our_files: bool,
}

enum Judgement {
    /// A library at this schema.
    Ours,
    /// Fresh, or an older library: to be made.
    ToMake,
    /// Somebody else's SQLite file.
    NotOurs,
    /// A later build's library.
    Newer,
}

impl State {
    fn read(conn: &Connection) -> rusqlite::Result<State> {
        Ok(State {
            app_id: conn.query_row("PRAGMA application_id", [], |r| r.get(0))?,
            version: conn.query_row("PRAGMA user_version", [], |r| r.get(0))?,
            has_tables: conn.query_row(
                "SELECT count(*) > 0 FROM sqlite_master WHERE type = 'table'",
                [],
                |r| r.get(0),
            )?,
            has_our_files: conn.query_row(
                "SELECT count(*) = 2 FROM pragma_table_info('files') \
                 WHERE name IN ('hash', 'folder')",
                [],
                |r| r.get(0),
            )?,
        })
    }

    /// An older library of ours that [`MIGRATIONS`] brings up to this
    /// schema in place: there is a step from its version and from
    /// every one after it.
    fn migrates(&self) -> bool {
        self.app_id == APPLICATION_ID
            && self.version < SCHEMA_VERSION
            && (self.version..SCHEMA_VERSION).all(|v| MIGRATIONS.iter().any(|(from, _)| *from == v))
    }

    fn fresh(&self) -> bool {
        self.app_id == 0 && self.version == 0 && !self.has_tables
    }

    fn judge(&self) -> Judgement {
        // Schema 1 was written before the application id was: a
        // `files` table with this crate's columns at that version
        // with no id is an early library of ours, and is rebuilt like
        // any older one.
        let early = self.app_id == 0 && self.version == 1 && self.has_our_files;
        if !self.fresh() && !early && self.app_id != APPLICATION_ID {
            Judgement::NotOurs
        } else if self.version > SCHEMA_VERSION {
            Judgement::Newer
        } else if self.version == SCHEMA_VERSION {
            Judgement::Ours
        } else {
            Judgement::ToMake
        }
    }
}

/// The `WHERE` clause for "under one of these roots", over the folder
/// column's bytes, and its parameters. A root is compared canonical,
/// as the index stores folders. "Starts with the root and a
/// separator" is asked as a range, from that prefix up to the prefix
/// with its last byte one higher, which the folder's index answers
/// without reading every row; BLOBs compare as `memcmp` does, so the
/// range holds exactly the folders that start with the prefix. The
/// separator's last byte is `/` or `\`'s low byte or the zero after
/// it in UTF-16, never 0xFF, so it always has a next.
fn under_roots(roots: &[PathBuf]) -> (String, Vec<rusqlite::types::Value>) {
    under_roots_as(roots, true)
}

/// [`under_roots`], with the roots made canonical first or taken as
/// they are.
pub(crate) fn under_roots_as(
    roots: &[PathBuf],
    canonicalize: bool,
) -> (String, Vec<rusqlite::types::Value>) {
    use rusqlite::types::Value;
    let mut clauses = Vec::with_capacity(roots.len());
    let mut params = Vec::with_capacity(roots.len() * 3);
    for root in roots {
        let bytes = if canonicalize {
            path_bytes(&nearest_canonical(root))
        } else {
            path_bytes(root)
        };
        let prefix = index::under_prefix(&bytes);
        let mut past = prefix.clone();
        if let Some(last) = past.last_mut() {
            *last = last.saturating_add(1);
        }
        clauses.push("folder = ? OR (folder >= ? AND folder < ?)");
        params.push(Value::Blob(bytes));
        params.push(Value::Blob(prefix));
        params.push(Value::Blob(past));
    }
    (clauses.join(" OR "), params)
}

/// "The file's name has a raw's extension and is not hidden", as
/// `greycard_core::decode::is_raw_path` and [`is_indexed_path`] have
/// it, over the name column. `LIKE` folds ASCII case, which is all an
/// extension has.
fn raw_name_clause() -> String {
    let each: Vec<String> = greycard_core::decode::RAW_EXTENSIONS
        .iter()
        .map(|e| format!("files.name LIKE '%.{e}'"))
        .collect();
    format!("(({}) AND files.name NOT LIKE '.%')", each.join(" OR "))
}

/// " AND under these roots" for a query that may be over the whole
/// library (`None`), and its parameters; `None` back for no roots at
/// all, which nothing is under.
fn within_roots(roots: Option<&[PathBuf]>) -> Option<(String, Vec<rusqlite::types::Value>)> {
    match roots {
        None => Some((String::new(), Vec::new())),
        Some([]) => None,
        Some(roots) => {
            let (clause, params) = under_roots(roots);
            Some((format!(" AND ({clause})"), params))
        }
    }
}

/// Row ids as the JSON array `json_each` takes.
fn ids_json(ids: &[i64]) -> String {
    let mut s = String::with_capacity(ids.len() * 6 + 2);
    s.push('[');
    for (n, id) in ids.iter().enumerate() {
        if n > 0 {
            s.push(',');
        }
        s.push_str(&id.to_string());
    }
    s.push(']');
    s
}

fn param(p: &filter::Param) -> rusqlite::types::Value {
    match p {
        filter::Param::Text(s) => rusqlite::types::Value::Text(s.clone()),
        filter::Param::Int(i) => rusqlite::types::Value::Integer(*i),
        filter::Param::Real(r) => rusqlite::types::Value::Real(*r),
    }
}

/// A facet whose values are names a file may spell several ways: its
/// column, and the functions that give the name shown for a spelling
/// and what it is compared by.
struct NamedFacet {
    column: &'static str,
    shown: fn(&str) -> String,
    key: fn(&str) -> String,
}

impl NamedFacet {
    fn of(facet: Facet) -> Option<NamedFacet> {
        match facet {
            Facet::Camera => Some(NamedFacet {
                column: "files.camera",
                shown: names::camera,
                key: names::camera_key,
            }),
            Facet::Lens => Some(NamedFacet {
                column: "files.lens",
                shown: names::lens,
                key: names::lens_key,
            }),
            _ => None,
        }
    }

    /// Spellings, most held first, as the chips of what they name, each
    /// with its spellings: one chip for all the spellings of one thing,
    /// by the first's name, most held first and then by name.
    fn chips(&self, spelled: Vec<(String, usize)>) -> Vec<(FacetCount, Vec<String>)> {
        let mut at: HashMap<String, usize> = HashMap::new();
        let mut out: Vec<(FacetCount, Vec<String>)> = Vec::new();
        for (spelling, count) in spelled {
            let place = *at.entry((self.key)(&spelling)).or_insert(out.len());
            match out.get_mut(place) {
                Some((chip, spellings)) => {
                    chip.count += count;
                    spellings.push(spelling);
                }
                None => {
                    let value = (self.shown)(&spelling);
                    let chip = FacetCount {
                        label: value.clone(),
                        value,
                        count,
                    };
                    out.push((chip, vec![spelling]));
                }
            }
        }
        out.sort_by(|(a, _), (b, _)| b.count.cmp(&a.count).then_with(|| a.value.cmp(&b.value)));
        out
    }
}

/// A name's function given to SQLite as `sql`; anything but text is
/// NULL. A library names a few hundred cameras and lenses over all its
/// rows, so each answer is kept, up to [`NAMES_KEPT`] of them.
fn named_function(conn: &Connection, sql: &str, of: fn(&str) -> String) -> rusqlite::Result<()> {
    let kept: std::sync::Mutex<HashMap<String, String>> = Default::default();
    conn.create_scalar_function(
        sql,
        1,
        rusqlite::functions::FunctionFlags::SQLITE_UTF8
            | rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
        move |ctx| {
            let rusqlite::types::ValueRef::Text(t) = ctx.get_raw(0) else {
                return Ok(None);
            };
            let name = String::from_utf8_lossy(t);
            let mut kept = kept.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(said) = kept.get(&*name) {
                return Ok(Some(said.clone()));
            }
            let said = of(&name);
            if kept.len() >= NAMES_KEPT {
                kept.clear();
            }
            kept.insert(name.into_owned(), said.clone());
            Ok(Some(said))
        },
    )
}

/// How many names [`named_function`] keeps the answers for.
const NAMES_KEPT: usize = 4096;

/// An [`Entry`] from a row of [`COLUMNS`].
fn entry(row: &rusqlite::Row<'_>) -> rusqlite::Result<Entry> {
    let keywords: String = row.get(19)?;
    let mut meta = Meta {
        rating: row.get::<_, i64>(16)?.clamp(0, 255) as u8,
        flag: filter::flag_from_name(&row.get::<_, String>(17)?),
        label: filter::label_from_name(&row.get::<_, String>(18)?),
        ..Meta::default()
    };
    meta.set_keywords(serde_json::from_str(&keywords).unwrap_or_default());
    meta.set_time_shift(row.get(30)?);
    Ok(Entry {
        taken_at: row.get(29)?,
        id: row.get(0)?,
        path: path_from_bytes(&row.get::<_, Vec<u8>>(1)?),
        size: row.get::<_, i64>(2)? as u64,
        mtime: row.get(3)?,
        hash: row.get(4)?,
        exif: Exif {
            make: row.get::<_, Option<String>>(5)?.unwrap_or_default(),
            model: row.get::<_, Option<String>>(6)?.unwrap_or_default(),
            camera: row.get::<_, Option<String>>(7)?.unwrap_or_default(),
            lens: row.get(8)?,
            iso: row.get::<_, Option<i64>>(9)?.map(|i| i as u32),
            focal: row.get(10)?,
            aperture: row.get(11)?,
            shutter: row.get(12)?,
            taking: Taking {
                bias: row.get(42)?,
                program: row.get(43)?,
                metering: row.get(44)?,
                flash: row.get(45)?,
                white_balance: row.get(46)?,
                light_source: row.get(47)?,
            },
            taken: row.get(13)?,
            style: StyleTags {
                maker: row.get(21)?,
                style: row.get(22)?,
                fixed: row.get::<_, i64>(23)? != 0,
                peripheral: row.get::<_, Option<i64>>(24)?.map(|v| v != 0),
                camera_frame: camera_frame_of_column(row.get(32)?),
                recipe: row.get(35)?,
                settings: row.get(41)?,
                sequence: sequence_of_columns(row.get(36)?, row.get(37)?),
            },
            mosaic: row
                .get::<_, Option<String>>(28)?
                .as_deref()
                .and_then(FileMosaic::from_text),
            focus: focus_of_column(row.get(31)?),
            start: FrameStart {
                lift: greycard_edit::baseline::lift(
                    row.get::<_, Option<f64>>(33)?.map(|v| v as f32),
                ),
                own_render: row.get::<_, i64>(34)? != 0,
            },
            gps: gps_of_columns(row.get(38)?, row.get(39)?, row.get(40)?),
            artist: row.get(48)?,
            copyright: row.get(49)?,
        },
        meta,
        sidecar: row
            .get::<_, Option<Vec<u8>>>(14)?
            .map(|b| path_from_bytes(&b)),
        sidecar_mtime: row.get(15)?,
        missing: row.get::<_, Option<i64>>(20)?.is_some(),
        edited: row.get::<_, i64>(25)? != 0,
        turns: (row.get::<_, i64>(26)?.clamp(0, 7)) as u8,
        exported: row.get::<_, i64>(27)? != 0,
    })
}

/// A [`RowMeta`] from a row of [`META_COLUMNS`] starting at `from`.
fn row_meta(row: &rusqlite::Row<'_>, from: usize) -> rusqlite::Result<RowMeta> {
    let keywords: String = row.get(from + 6)?;
    let mut meta = Meta {
        rating: row.get::<_, i64>(from + 3)?.clamp(0, 255) as u8,
        flag: filter::flag_from_name(&row.get::<_, String>(from + 4)?),
        label: filter::label_from_name(&row.get::<_, String>(from + 5)?),
        ..Meta::default()
    };
    meta.set_keywords(serde_json::from_str(&keywords).unwrap_or_default());
    meta.set_time_shift(row.get(from + 16)?);
    Ok(RowMeta {
        id: row.get(from)?,
        hash: row.get(from + 1)?,
        mtime: row.get(from + 2)?,
        meta,
        edited: row.get::<_, i64>(from + 7)? != 0,
        turns: (row.get::<_, i64>(from + 8)?.clamp(0, 7)) as u8,
        exported: row.get::<_, i64>(from + 9)? != 0,
        iso: row.get::<_, Option<i64>>(from + 10)?.map(|v| v as u32),
        sidecar_hash: row.get(from + 11)?,
        develop_key: row.get::<_, Option<i64>>(from + 12)?.map(|v| v as u64),
        versions: version_rows(row.get(from + 13)?),
        taken: row.get(from + 14)?,
        edited_at: row.get(from + 15)?,
        focus: focus_of_column(row.get(from + 17)?),
        camera_frame: row
            .get::<_, Option<String>>(from + 18)?
            .map(|t| camera_frame_of_column(Some(t))),
        start: match row.get::<_, Option<f64>>(from + 19)? {
            Some(v) => Some(FrameStart {
                lift: greycard_edit::baseline::lift(Some(v as f32)),
                own_render: row.get::<_, i64>(from + 21)? != 0,
            }),
            None => None,
        },
        camera_stars: row
            .get::<_, Option<i64>>(from + 20)?
            .map(|v| v.clamp(0, 5) as u8),
        camera_words: row
            .get::<_, Option<String>>(from + 22)?
            .map(|j| Box::new(words_of_column(&j))),
        gps: gps_of_columns(
            row.get(from + 23)?,
            row.get(from + 24)?,
            row.get(from + 25)?,
        ),
        gcd: row.get::<_, i64>(from + 26)? != 0,
        marks: EditMarks::unpack(row.get(from + 27)?),
        owed: row.get(from + 28)?,
    })
}

/// A `camera_words` column's words: a `Meta`'s JSON, read loosely, so
/// one that will not read is none.
pub(crate) fn words_of_column(json: &str) -> Meta {
    serde_json::from_str(json).unwrap_or_default()
}

/// The camera's GPS from its three columns: none where either angle is
/// NULL or the two are no place on the globe.
fn gps_of_columns(lat: Option<f64>, lon: Option<f64>, alt: Option<f64>) -> Option<Position> {
    Position::new(lat?, lon?, alt)
}

/// [`Exif::gps`] as its three columns.
pub(crate) fn gps_columns(gps: Option<Position>) -> (Option<f64>, Option<f64>, Option<f64>) {
    (
        gps.map(Position::lat),
        gps.map(Position::lon),
        gps.and_then(Position::alt),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A phone's frame at its start, its own render on, is no develop;
    /// with the own render turned off it is one, so the frame shows its
    /// edited mark and a picture of ours, not the phone's JPEG.
    #[test]
    fn a_style_is_named_without_its_maker() {
        let tags = |maker: Option<&str>, style: Option<&str>| StyleTags {
            maker: maker.map(Into::into),
            style: style.map(Into::into),
            ..Default::default()
        };
        let named = |maker, style| tags(maker, style).style_name().map(str::to_string);
        assert_eq!(
            named(Some("Fujifilm"), Some("Fujifilm Reala Ace")).as_deref(),
            Some("Reala Ace")
        );
        // One rendering, which its maker gives no name; and none read.
        assert_eq!(named(Some("Hasselblad"), Some("Hasselblad")), None);
        assert_eq!(named(Some("Fujifilm"), None), None);
        assert_eq!(named(None, None), None);
    }

    #[test]
    fn turning_a_phones_own_render_off_is_an_edit() {
        let raw = Path::new("IMG_0001.DNG");
        let start = FrameStart {
            lift: None,
            own_render: true,
        }
        .start(greycard_edit::Edit::default());
        assert!(is_untouched(&start, None, raw, None));
        let mut off = start.clone();
        off.own_render = Some(false);
        assert!(!is_untouched(&off, None, raw, None));
    }

    /// A frame an earlier build recorded at its start (an export of it,
    /// a snapshot) holds that start at the sharpen's twenty iterations,
    /// which it keeps: no develop, so no edited mark, and the Original
    /// that Reset and a section's reset put back.
    #[test]
    fn a_start_at_the_old_sharpen_count_is_no_develop() {
        use greycard_edit::Edit;
        let raw = Path::new("IMG_0001.CR3");
        for file in [
            r#"{"version": 10, "process": 4}"#,
            r#"{"version": 10, "process": 4, "lens": {"enabled": false}}"#,
        ] {
            let old = Edit::from_json(file).unwrap();
            assert_eq!(old.sharpen.iterations, 20);
            assert!(is_untouched(&old, None, raw, None), "{file}");
        }
        let picture = Edit::for_picture().with_left_out();
        assert!(is_untouched(&picture, None, Path::new("a.tif"), None));
        let mut set = Edit::default();
        set.sharpen.iterations = 30;
        assert!(!is_untouched(&set, None, raw, None));
    }

    /// A raw begun at a default preset's start is judged by that start,
    /// before and after a state is recorded: at it untouched, its ISO's
    /// blend and all; away from it edited, the built-in default
    /// included. A picture is judged by its own whatever a line says.
    #[test]
    fn a_frame_is_untouched_at_its_own_start() {
        use greycard_edit::{Edit, Sidecar};
        let raw = Path::new("IMG_0001.CR3");
        let iso = Some(Some(6400));
        // The second is exactly a picture's start.
        let mut contrast = Edit::default();
        contrast.light.tone.contrast = 0.3;
        for start in [contrast, Edit::for_picture()] {
            let mut s = Sidecar::starting_at(&start);
            s.line.seed(|e| {
                e.noise.learned_strength = greycard_edit::Noise::blend_for_iso(Some(6400));
            });
            assert_eq!(develop_marks(&s, raw, iso), (false, false));
            let seeded = s.current().clone();
            let mut brighter = seeded.clone();
            brighter.light.exposure = 1.0;
            assert!(s.record(brighter));
            assert_eq!(develop_marks(&s, raw, iso), (true, false));
            // The setting gone since: the file says its start.
            let mut s = Sidecar::from_json(&s.to_json(), &Edit::default()).unwrap();
            assert_eq!(develop_marks(&s, raw, iso), (true, false));
            assert!(s.record(seeded.clone()), "a reset");
            assert_eq!(develop_marks(&s, raw, iso), (false, false));
            let mut plain = Edit::default();
            plain.noise.learned_strength = seeded.noise.learned_strength;
            assert!(s.record(plain));
            assert_eq!(develop_marks(&s, raw, iso), (true, false));
        }
        let jpeg = Path::new("a.jpg");
        let lens_on = &Edit::picture_defaults()[1];
        assert!(is_untouched(
            lens_on,
            Some(&Edit::for_picture()),
            jpeg,
            None
        ));
    }

    #[test]
    fn the_date_is_normalized_for_lexical_order() {
        assert_eq!(
            normalize_taken("2024:08:24 15:32:39").as_deref(),
            Some("2024-08-24 15:32:39")
        );
        assert_eq!(normalize_taken("2024-08-24").as_deref(), Some("2024-08-24"));
        assert_eq!(
            normalize_taken("  2024:08:24 ").as_deref(),
            Some("2024-08-24")
        );
        assert_eq!(normalize_taken("    :  :     :  :  "), None);
        assert_eq!(normalize_taken("0000:00:00 00:00:00"), None);
        assert_eq!(normalize_taken(""), None);
    }

    /// A multibyte character where a digit should be — a tag edited
    /// by hand, or rawler's replacement character for a byte it
    /// could not decode — used to split the string inside the
    /// character and take the process down.
    #[test]
    fn a_bad_date_is_no_date_and_not_a_panic() {
        assert_eq!(normalize_taken("2024:01:0é 10:00:00"), None);
        assert_eq!(normalize_taken("2024:01:0\u{fffd} 10:00:00"), None);
        assert_eq!(normalize_taken("2024:0é"), None);
        assert_eq!(normalize_taken("é024:01:01"), None);
        // The shape, exactly: a date, or a date and a time.
        assert_eq!(normalize_taken("2024:01:05 10:00"), None);
        assert_eq!(normalize_taken("2024:01:05 10:00:0x"), None);
        assert_eq!(normalize_taken("2024:1:5"), None);
        // The shape with no real time in it: no date, so a shift and
        // no shift sort the frame in the same place.
        for unreal in [
            "2024:00:05 10:00:00",
            "2024:01:00 10:00:00",
            "2026:02:30 10:00:00",
            "2024:01:05 25:00:00",
            "2024:01:05 10:60:00",
            "2024:01:05 10:00:60",
            "2024:13:05",
        ] {
            assert_eq!(normalize_taken(unreal), None, "{unreal}");
        }
        assert_eq!(
            normalize_taken("2024:02:29 23:59:59").as_deref(),
            Some("2024-02-29 23:59:59")
        );
        assert_eq!(normalize_taken("2024-01-05T10:00:00"), None);
        assert_eq!(
            normalize_taken("2024:01:05 10:00:00").as_deref(),
            Some("2024-01-05 10:00:00")
        );
    }

    #[test]
    fn the_user_path_is_under_the_data_directory() {
        assert_eq!(
            Library::path_under(Path::new("/home/x/.local/share")),
            PathBuf::from("/home/x/.local/share/greycard/library.sqlite")
        );
    }

    #[test]
    fn an_exif_becomes_a_shot_the_panel_can_say() {
        let exif = Exif::from_probe(&Probe {
            make: "Canon".into(),
            model: "Canon EOS R5".into(),
            other_names: Vec::new(),
            lens_model: Some("RF35mm F1.4 L VCM".into()),
            focal_length: Some(35.0),
            iso: Some(100),
            exposure_time: Some(1.0 / 2500.0),
            fnumber: Some(2.0),
            taken: Some("2024:08:24 15:32:39".into()),
            ..Probe::default()
        });
        assert_eq!(exif.camera, "Canon EOS R5");
        assert_eq!(exif.taken.as_deref(), Some("2024-08-24 15:32:39"));
        let summary = exif.shot().summary(&exif.make, &exif.model);
        assert_eq!(summary.camera, "Canon EOS R5 · RF 35mm F1.4L VCM");
        assert_eq!(summary.exposure, "35 mm · f/2 · 1/2500 s · ISO 100");
    }

    #[test]
    fn an_older_library_is_rebuilt_and_a_newer_one_refused() {
        let dir = crate::index::tests::scratch("schema");
        let path = dir.join("library.sqlite");
        {
            let lib = Library::open(&path).unwrap();
            lib.conn
                .execute(
                    "INSERT INTO files (path, folder, folder_text, name, size, mtime, hash) \
                     VALUES (x'2f61', x'2f', '/', 'a', 1, 1, 'h')",
                    [],
                )
                .unwrap();
            assert_eq!(lib.len().unwrap(), 1);
            lib.conn.pragma_update(None, "user_version", 1).unwrap();
        }
        // Older: rebuilt, empty, at this version and still marked ours.
        let lib = Library::open(&path).unwrap();
        assert_eq!(lib.len().unwrap(), 0);
        let version: i32 = lib
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        let app: i32 = lib
            .conn
            .query_row("PRAGMA application_id", [], |r| r.get(0))
            .unwrap();
        assert_eq!(app, APPLICATION_ID);
        // Older and read-only: cannot be rebuilt, says so.
        lib.conn.pragma_update(None, "user_version", 1).unwrap();
        drop(lib);
        assert!(matches!(
            Library::open_read_only(&path),
            Err(Error::NeedsRebuild(_))
        ));
        // Newer: refused, and left as it was.
        {
            let lib = Library::open(&path).unwrap();
            lib.conn
                .pragma_update(None, "user_version", SCHEMA_VERSION + 1)
                .unwrap();
        }
        match Library::open(&path) {
            Err(Error::NewerSchema { found, ours, .. }) => {
                assert_eq!((found, ours), (SCHEMA_VERSION + 1, SCHEMA_VERSION));
            }
            other => panic!("{:?}", other.map(|_| ())),
        }
        assert!(matches!(
            Library::open_read_only(&path),
            Err(Error::NewerSchema { .. })
        ));
        let conn = Connection::open(&path).unwrap();
        let version: i32 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION + 1);
        drop(conn);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A later build's library, refused by every way in: not a byte of
    /// it moves, and no `-wal` or `-shm` is left beside it.
    #[test]
    fn a_newer_library_is_refused_without_a_byte_moved() {
        let dir = crate::index::tests::scratch("newer-untouched");
        let path = dir.join("library.sqlite");
        {
            let lib = Library::open(&path).unwrap();
            lib.conn
                .pragma_update(None, "user_version", SCHEMA_VERSION + 1)
                .unwrap();
        }
        let listing = || {
            let mut names: Vec<String> = std::fs::read_dir(&dir)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        };
        let before = (std::fs::read(&path).unwrap(), listing());
        assert_eq!(before.1, ["library.sqlite"]);
        type Open<'a> = &'a dyn Fn(&Path) -> Result<Library>;
        let opens: [(&str, Open); 5] = [
            ("open", &|p| Library::open(p)),
            ("open_read_only", &|p| Library::open_read_only(p)),
            ("open_with_busy", &|p| {
                Library::open_with_busy(p, false, |_| false)
            }),
            ("open_with_busy read-only", &|p| {
                Library::open_with_busy(p, true, |_| false)
            }),
            ("open_current", &|p| {
                Library::open_current(p, std::time::Duration::ZERO)
            }),
        ];
        for (how, open) in opens {
            match open(&path) {
                Err(Error::NewerSchema { found, ours, .. }) => {
                    assert_eq!((found, ours), (SCHEMA_VERSION + 1, SCHEMA_VERSION), "{how}");
                }
                other => panic!("{how}: {:?}", other.map(|_| ())),
            }
            let after = (std::fs::read(&path).unwrap(), listing());
            assert!(after.0 == before.0, "{how}: the file's bytes moved");
            assert_eq!(after.1, before.1, "{how}");
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A SQLite file that is somebody else's — no application id,
    /// but tables — is not rebuilt over, whatever its user_version
    /// says.
    #[test]
    fn a_sqlite_file_that_is_not_a_library_is_left_alone() {
        let dir = crate::index::tests::scratch("notours");
        let path = dir.join("other.sqlite");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE files (id INTEGER PRIMARY KEY, note TEXT); \
                 INSERT INTO files (note) VALUES ('mine');",
            )
            .unwrap();
            conn.pragma_update(None, "user_version", SCHEMA_VERSION)
                .unwrap();
        }
        assert!(matches!(Library::open(&path), Err(Error::NotALibrary(_))));
        assert!(matches!(
            Library::open_read_only(&path),
            Err(Error::NotALibrary(_))
        ));
        let conn = Connection::open(&path).unwrap();
        let note: String = conn
            .query_row("SELECT note FROM files", [], |r| r.get(0))
            .unwrap();
        assert_eq!(note, "mine");
        drop(conn);
        // A library of another application id, likewise.
        let path = dir.join("theirs.sqlite");
        {
            let conn = Connection::open(&path).unwrap();
            conn.pragma_update(None, "application_id", 0x1234).unwrap();
            conn.execute_batch("CREATE TABLE t (x);").unwrap();
        }
        assert!(matches!(Library::open(&path), Err(Error::NotALibrary(_))));
        // But schema 1 with a `files` table and no id is an early
        // library of this crate's, and is rebuilt.
        // Not on the name alone: somebody's `files` at version 1
        // without this crate's columns is theirs, and keeps its rows.
        let path = dir.join("theirs-v1.sqlite");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE files (id INTEGER PRIMARY KEY, note TEXT); \
                 INSERT INTO files (note) VALUES ('precious');",
            )
            .unwrap();
            conn.pragma_update(None, "user_version", 1).unwrap();
        }
        assert!(matches!(Library::open(&path), Err(Error::NotALibrary(_))));
        let conn = Connection::open(&path).unwrap();
        let note: String = conn
            .query_row("SELECT note FROM files", [], |r| r.get(0))
            .unwrap();
        assert_eq!(note, "precious");
        drop(conn);
        let path = dir.join("early.sqlite");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE files (id INTEGER PRIMARY KEY, path TEXT, folder TEXT, hash TEXT);",
            )
            .unwrap();
            conn.pragma_update(None, "user_version", 1).unwrap();
        }
        let lib = Library::open(&path).unwrap();
        assert_eq!(lib.len().unwrap(), 0);
        let app: i32 = lib
            .conn
            .query_row("PRAGMA application_id", [], |r| r.get(0))
            .unwrap();
        assert_eq!(app, APPLICATION_ID);
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Two processes opening a library that is not there yet both
    /// make it, and both must come out with the one library. Four
    /// threads at once, on five fresh paths.
    #[test]
    fn a_library_can_be_made_by_several_at_once() {
        let dir = crate::index::tests::scratch("race");
        for round in 0..5 {
            let path = dir.join(format!("lib{round}")).join("library.sqlite");
            let openers: Vec<_> = (0..4)
                .map(|_| {
                    let path = path.clone();
                    std::thread::spawn(move || Library::open(&path).map(|l| l.len().unwrap()))
                })
                .collect();
            for opener in openers {
                let opened = opener.join().unwrap();
                assert!(opened.is_ok(), "round {round}: {:?}", opened.err());
                assert_eq!(opened.unwrap(), 0);
            }
            let lib = Library::open_read_only(&path).unwrap();
            let version: i32 = lib
                .conn
                .query_row("PRAGMA user_version", [], |r| r.get(0))
                .unwrap();
            assert_eq!(version, SCHEMA_VERSION);
            let mode: String = lib
                .conn
                .query_row("PRAGMA journal_mode", [], |r| r.get(0))
                .unwrap();
            assert_eq!(mode, "wal");
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A link to a file is listed by a folder pass under its own
    /// name, so a lookup by the link's path must key the same way:
    /// the folder canonical, the name kept.
    #[cfg(unix)]
    #[test]
    fn a_file_path_keeps_its_own_name_when_keyed() {
        let dir = crate::index::tests::scratch("key");
        std::fs::write(dir.join("target.tif"), b"x").unwrap();
        std::os::unix::fs::symlink(dir.join("target.tif"), dir.join("link.tif")).unwrap();
        let keyed = canonical_file(&dir.join("link.tif"));
        assert_eq!(keyed.file_name().unwrap(), "link.tif");
        assert_eq!(keyed.parent().unwrap(), canonical(&dir).unwrap());
        // A file that is not there keys the same way, so a row for a
        // file gone can still be found.
        assert_eq!(
            canonical_file(&dir.join("gone.tif")),
            canonical(&dir).unwrap().join("gone.tif")
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_path_round_trips_through_its_bytes() {
        use std::os::unix::ffi::OsStrExt;
        let odd = PathBuf::from(std::ffi::OsStr::from_bytes(b"/a/caf\xe9.tif"));
        assert_eq!(path_from_bytes(&path_bytes(&odd)), odd);
        assert_eq!(path_bytes(Path::new("/a/b")), b"/a/b");
    }
}
