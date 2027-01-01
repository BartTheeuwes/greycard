//! The sidecar: what sits beside a frame, where it is kept, and how it
//! is read, written, and settled.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::VERSION;
use crate::migration::{migrate_line, refused};
use crate::{
    Edit, Exported, HandedOver, Line, Measured, Meta, Result, Start, Starting, Version, mask, meta,
    retouch, sync, versions, xmp,
};

/// What sits beside a file: the current edit, the ones before it,
/// the states given a name, and the meta.
///
/// The meta is in the file and outside the edit, both on purpose.
/// In the file, because a rating belongs to the frame and one file
/// beside a frame is the whole library (§72); outside the edit,
/// because the history is the edit's and a star is not a step in
/// developing a picture. Nothing in [`Sidecar::record`],
/// [`Sidecar::undo`], [`Sidecar::redo`] or a snapshot touches it,
/// and setting it is not a state to undo.
///
/// The edit and its history are a [`Line`]: the file's own, version 0,
/// is the `line` field, and each further version in [`Self::versions`]
/// holds one of its own. The meta, the turn, the XMP mark, the save
/// count and the revisions are the file's and shared by every version.
// Read only through the readers below, each given the start (§724):
// `remote = "Self"` makes the derive an inherent function rather than
// `Deserialize`, so no other reader can make one without a start.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, remote = "Self")]
pub struct Sidecar {
    /// Version 0's line, the file's own: its keys at the top level of
    /// the file, first. The sidecar derefs to it, so `sidecar.current`
    /// and the line's methods read and act on version 0.
    #[serde(flatten, deserialize_with = "crate::line::read_line")]
    pub line: Line,
    /// The write floor of a file a newer build wrote, past this build's
    /// schema: the file is read, and never written ([`Self::read_only`],
    /// §724). Never written itself: a file this build writes says its
    /// own floors ([`Floors`]). Set by the read alone; a test may set it
    /// to stand for such a file.
    #[serde(skip)]
    pub newer: Option<u32>,
    /// The rating, the flag, the label, the keywords and the words:
    /// see [`meta`]. Absent from every sidecar written before it
    /// existed, and the default there; left out again when it says
    /// nothing, so developing a frame does not grow an empty block.
    /// Read through [`meta::loose_meta`], so that nothing written
    /// under it can cost the edit beside it.
    #[serde(
        skip_serializing_if = "Meta::is_empty",
        deserialize_with = "meta::loose_meta"
    )]
    pub meta: Meta,
    /// When each field of [`Self::meta`] was last set: see
    /// [`meta::Times`]. Stamped by the save against the meta the file
    /// held when it was read. Left out while nothing has been stamped,
    /// and read loosely.
    #[serde(
        rename = "meta_at",
        default,
        skip_serializing_if = "meta::Times::is_empty",
        deserialize_with = "meta::loose"
    )]
    pub meta_at: meta::Times,
    /// The meta and the turn as the file had them when it was read or
    /// last saved, which is what the save stamps [`Self::meta_at`]
    /// against; none for a sidecar that was never read from a file,
    /// whose every set field is then new. Not written, not part of
    /// equality, and public only so a struct update from
    /// `Sidecar::default()` works outside this crate; nothing else
    /// should set it.
    #[serde(skip)]
    pub baseline: Option<meta::Facts>,
    /// The meta and the turn as they were when the XMP beside the frame was last looked
    /// at ([`Self::xmp_met`]), or as the sidecar was read where nobody
    /// has looked, whatever has been saved here since: what a
    /// save tells its own changes by where the XMP's mark does not say
    /// what the file said ([`Self::xmp_base`]). Not written, not part of
    /// equality, public as [`Self::baseline`] is.
    #[serde(skip)]
    pub xmp_read: Option<Box<xmp::Base>>,
    /// When the file this was read from was last written, seconds
    /// since the Unix epoch, as [`Self::read`] found it: the time a
    /// copy from before revisions is taken to have been saved at
    /// ([`Self::written_at`], [`Self::pin_times`]). Not written, not
    /// part of equality, public as [`Self::baseline`] is.
    #[serde(skip)]
    pub modified: Option<u64>,
    /// What this sidecar last read or wrote ([`OnDisk`]): the file as a
    /// stat found it, and the lines and the meta as they stood then.
    /// What [`Self::save_checked`] asks the disk about before it writes,
    /// so a save never goes over a file another writer changed since,
    /// and what tells this sidecar's own changes from the file's. None
    /// for a sidecar never read, written, or made fresh for a frame
    /// that had none. Not written, not part of equality, public as
    /// [`Self::baseline`] is.
    #[serde(skip)]
    pub on_disk: Option<OnDisk>,
    /// The content as this copy's last revision took it, against that
    /// revision's own previous ([`crate::sync::revision_hash`]), as of
    /// the last read or save here: what [`Self::at_its_revision`] holds
    /// the copy to. A read takes it only in a debug build, which alone
    /// asks. Not written, not part of equality; public as
    /// [`Self::on_disk`] is, so a sidecar can be built with
    /// `..Default::default()` elsewhere.
    #[serde(skip)]
    pub as_revised: Option<String>,
    /// The start the reader that holds the frame gave this sidecar
    /// (§724), before any seed: what a line nobody developed that this
    /// copy does not have at all (a version made on another machine)
    /// starts at when a copy of the file is read for a save or a join.
    /// A line this copy has keeps its own: a line nobody developed is
    /// its start, the ISO's seed included, and a version waits for its
    /// seed on its own ([`Self::keep_starts_of`]). Not written, not part
    /// of equality, public as [`Self::baseline`] is.
    #[serde(skip)]
    pub start: Start,
    /// Quarter turns clockwise on top of the camera's orientation
    /// tag, 0 to 3: the frames a camera got wrong (shot straight
    /// down, a body with no sensor for it, a scan).
    ///
    /// Beside the edit for the same reason the meta is (§117): it is
    /// a fact about the picture the file got wrong, not a step in
    /// developing one, so undo never takes it back, a preset never
    /// carries one frame's turn onto the next, and a snapshot
    /// restores an exposure without restoring which way up the
    /// picture was. Read loosely and left out when it is 0, so a
    /// sidecar written before it existed loads unchanged and
    /// developing a frame nobody has turned does not grow a field.
    ///
    /// A turn changes this and nothing else (§724): each state says the
    /// turn it was placed under ([`Edit::placed_under`]) and is shown
    /// under this one, made again from what was written at every turn.
    #[serde(
        default,
        skip_serializing_if = "is_no_turn",
        deserialize_with = "meta::loose_turn"
    )]
    pub turn: u8,
    /// The frame's developed picture's shape, as the file says it or as
    /// something with the frame said it ([`Self::frame_known`], a turn,
    /// [`Self::settle_shape`]): what a state placed under another turn
    /// with something placed on the picture is shown by.
    ///
    /// Written after the turn while the file needs it to show a state
    /// ([`Self::needs_shape`]): a frame turned with work placed under
    /// the turn before carries the shape its turn was made by, so every
    /// reader shows that work as the writer did, with or without the
    /// frame's file to measure. Left out otherwise, so a sidecar nobody
    /// turned writes what it always wrote; read loosely, and a shape
    /// that is not one is none. Part of equality as written.
    #[serde(default, deserialize_with = "meta::loose")]
    pub shape: Option<Measured>,
    /// What was last taken from an XMP beside the frame, so a load
    /// can ask whether that file has changed rather than compare two
    /// files' clocks: see [`xmp::Adopted`]. Read loosely, as the
    /// meta is, and left out when there is nothing to say.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "meta::loose"
    )]
    pub xmp: Option<xmp::Adopted>,
    /// What was last taken from a culling tool's `IMG.xmp` that the
    /// raw shares with its JPEG and reads but never writes: see
    /// [`xmp::Culled`]. Kept apart from [`Sidecar::xmp`] so the two
    /// files' clocks are never compared. Read loosely, and left out
    /// when there is nothing to say.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "meta::loose"
    )]
    pub xmp_shared: Option<xmp::Culled>,
    /// The turn an XMP beside the frame asked for that nothing could
    /// measure the frame to make (§724), owed until a read can: kept
    /// apart from [`Self::xmp`], so the packet's meta is taken once and
    /// marked as taken, and a write of the packet by this build, which
    /// says the sidecar's own turn, does not lose it. Left out when
    /// none, and read loosely.
    #[serde(default, deserialize_with = "meta::loose")]
    pub turn_owed: Option<u8>,
    /// The meta a Lightroom import laid, at the values it laid: see
    /// [`meta::Laid`]. Left out when empty, and read loosely.
    #[serde(
        default,
        skip_serializing_if = "meta::Laid::is_empty",
        deserialize_with = "meta::loose"
    )]
    pub lightroom: meta::Laid,
    /// How many times this sidecar, or the one it grew out of, has
    /// been written: [`Self::save_checked`] and [`Self::save_unchecked`] increment
    /// it before every write, by a saturating add so a field this
    /// large is never the one thing that fails a save. [`Self::find`]
    /// reads it from both copies when a frame has one in each place,
    /// and takes the higher *only when both are counted* — both
    /// nonzero — since a copy tool, a backup restore or two clocks
    /// can make one file's mtime lie about which save is newer but
    /// cannot make it lie about how many saves it has seen. A copy
    /// with no count, or an equal count, is not decided by the
    /// counter: mtime is the fallback, exactly as before this field
    /// existed. That "no count" case is not only a sidecar from
    /// before this field existed: 0.1.1 does not know this field
    /// either, so a sidecar it saves — even one that started as a
    /// counted copy this build wrote — comes back out with no
    /// `saved` at all, serde dropping what that build does not know,
    /// and must lose to nothing just for having gone through a build
    /// that cannot count. Read loosely, as [`Self::turn`] and
    /// [`Self::meta`] are: anything that is not a plain non-negative
    /// integer reads as 0 rather than failing the whole sidecar.
    #[serde(default, deserialize_with = "meta::loose")]
    pub saved: u64,
    /// Every save of this sidecar, oldest first, the last
    /// [`sync::REVISIONS`] of them: see [`sync::Revision`]. What tells
    /// two copies of one frame's sidecar apart when one has only
    /// undone, or only changed a rating, since neither makes a state
    /// (§233). Each save makes one ([`Self::save_unchecked`]); left out while
    /// there are none, and read loosely, a line at a time.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "sync::loose_revisions"
    )]
    pub revisions: Vec<sync::Revision>,
    /// The latest revisions of the copies a join took in
    /// ([`sync::join`]), the hashes alone, the last [`sync::ABSORBED`]
    /// of them. A copy left stale, its latest revision long since
    /// dropped from [`Self::revisions`] by the cap, is still known to
    /// be behind by this; a save never ages it. Left out while empty,
    /// and read loosely.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "sync::loose_hashes"
    )]
    pub absorbed: Vec<String>,
    /// The latest revisions of other writers' files a checked save kept
    /// beside the frame and wrote this over, the last
    /// [`sync::ABSORBED`] of them. Never lineage: only that save's own rule reads it, so the
    /// writer whose file was kept takes this one at its next save rather
    /// than keep it in turn ([`Sidecar::checked_against`]). Left out
    /// while empty, and read loosely; a build that does not know it drops
    /// it, and the two keep each other's files again, as before it.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "sync::loose_hashes"
    )]
    pub set_aside: Vec<String>,
    /// The frame's further versions, each a line of its own under a
    /// name, in the order they were made. Left out while empty; a list
    /// that is not a list is none, and a version with no id is left out
    /// ([`versions::loose`]).
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "versions::loose"
    )]
    pub versions: Vec<Version>,
    /// The ids of versions deleted, each with when (§724): a tombstone,
    /// carried through a join. A join that keeps the version (one copy
    /// edited it, as §243 has it) drops its tombstone, so a file never
    /// holds one for a version it holds. At most
    /// [`crate::line::TOMBSTONES`], the oldest going first. The time is
    /// this machine's clock. Left out while empty, and read loosely.
    #[serde(
        default,
        skip_serializing_if = "std::collections::BTreeMap::is_empty",
        deserialize_with = "meta::loose"
    )]
    pub removed: std::collections::BTreeMap<String, u64>,
    /// When the original was last swapped with a version, seconds since
    /// the Unix epoch; 0, and not written, while it never was (§724).
    /// The original is [`Self::line`], by its id ([`Line::line_id`]); a
    /// join takes the original of the copy that swapped later.
    #[serde(
        default,
        skip_serializing_if = "skip::zero",
        deserialize_with = "meta::loose"
    )]
    pub original_at: u64,
}

fn is_no_turn(turn: &u8) -> bool {
    turn.rem_euclid(4) == 0
}

/// What the written file leaves out, for [`Sidecar`]'s serializer, whose
/// fields are borrowed.
mod skip {
    pub(super) fn zero(n: &u64) -> bool {
        *n == 0
    }

    use super::{Meta, meta};

    pub(super) fn meta(m: &&Meta) -> bool {
        m.is_empty()
    }

    pub(super) fn times(t: &&meta::Times) -> bool {
        t.is_empty()
    }

    pub(super) fn turn(t: &&u8) -> bool {
        super::is_no_turn(t)
    }

    pub(super) fn none<T>(o: &&Option<T>) -> bool {
        o.is_none()
    }

    pub(super) fn laid(l: &&meta::Laid) -> bool {
        l.is_empty()
    }

    pub(super) fn empty<T>(v: &&Vec<T>) -> bool {
        v.is_empty()
    }
}

/// Everything the file holds, and the redo stack: not the baseline
/// the save stamps the meta's times against, nor the file's time,
/// which are notes about when the struct was read rather than a part
/// of what it says. Every field is named, so a field added later has
/// to be placed here on purpose.
impl PartialEq for Sidecar {
    fn eq(&self, other: &Self) -> bool {
        let Sidecar {
            line,
            newer,
            meta,
            meta_at,
            baseline: _,
            xmp_read: _,
            modified: _,
            on_disk: _,
            as_revised: _,
            start: _,
            turn,
            shape: _,
            xmp,
            xmp_shared,
            turn_owed,
            lightroom,
            saved,
            revisions,
            absorbed,
            set_aside,
            versions,
            removed,
            original_at,
        } = self;
        *line == other.line
            && *newer == other.newer
            && *meta == other.meta
            && *meta_at == other.meta_at
            && *turn == other.turn
            && self.written_shape() == other.written_shape()
            && *xmp == other.xmp
            && *xmp_shared == other.xmp_shared
            && *turn_owed == other.turn_owed
            && *lightroom == other.lightroom
            && *saved == other.saved
            && *revisions == other.revisions
            && *absorbed == other.absorbed
            && *set_aside == other.set_aside
            && *versions == other.versions
            && *removed == other.removed
            && *original_at == other.original_at
    }
}

/// What may read a file, and what may write it (§724): the oldest
/// schema a build must know to read it, and to write it. Written at the
/// top of every file, as low as what it holds allows ([`Floors::OURS`],
/// raised by [`Sidecar::floors`]). A later build raises `write` when it
/// writes what an earlier one would lose on a write (a field it does
/// not know), and `read` when it writes what that one cannot show at
/// all. A file with none says nothing, and is judged by its states'
/// versions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct Floors {
    pub read: u32,
    pub write: u32,
}

impl Floors {
    /// A file's that holds nothing a build at this schema would lose:
    /// this schema for both.
    pub const OURS: Floors = Floors {
        read: VERSION,
        write: VERSION,
    };

    /// The highest floor this build reads and writes under: the last
    /// of the feature levels ([`crate::levels`]). A file whose floors
    /// pass it is a newer build's.
    pub const KNOWN: u32 = crate::levels::KNOWN;

    /// The floors `v` says, loosely: a floor that is not a whole number
    /// is none (0).
    fn read(v: &serde_json::Value) -> Floors {
        let floor = |k: &str| {
            v.get(k)
                .and_then(serde_json::Value::as_u64)
                .map_or(0, |n| u32::try_from(n).unwrap_or(u32::MAX))
        };
        Floors {
            read: floor("read"),
            write: floor("write"),
        }
    }
}

impl Sidecar {
    /// The floors this file is written with: [`Floors::OURS`], its
    /// write floor raised to the highest feature level any state it
    /// writes holds ([`crate::levels::write_floor`]), or any field
    /// outside the states ([`crate::levels::file_floor`]: the meta's
    /// location, for one). Only what is written counts: a line nobody
    /// developed writes no state, so its start (a seed, an import's or
    /// a preset's) raises nothing.
    ///
    /// The revision hash ([`sync::revision_hash`]) takes the meta's
    /// times out before it serializes, so a file whose only location is
    /// a time (a word set and cleared) hashes at floor 10 and is written
    /// at 11. That is consistent: the times are out of the hash on
    /// purpose, the floor they raise goes with them, and every hash is
    /// made and compared by this same rule, never read off the file's
    /// floors.
    pub fn floors(&self) -> Floors {
        let states = crate::levels::write_floor(self.lines().flat_map(Line::written_edits));
        Floors {
            write: states.max(crate::levels::file_floor(self)),
            ..Floors::OURS
        }
    }
}

/// The schema that first wrote floors. A build before it (0.12, at 9)
/// knows none, and tells a newer file only by a state past its schema.
const FLOORS_SINCE: u32 = 10;

/// The keys a build at schema 9 reads, and so writes back: at the top
/// of the file, on a line (the file's own, at its top, or a version's),
/// and on a version. Fixed, as that build is.
const KEYS_AT_NINE: &[&str] = &[
    "meta",
    "meta_at",
    "turn",
    "xmp",
    "xmp_shared",
    "lightroom",
    "saved",
    "revisions",
    "absorbed",
    "versions",
];
const LINE_KEYS_AT_NINE: &[&str] = &[
    "current",
    "step",
    "exported",
    "last_export",
    "id",
    "history",
    "snapshots",
];
const VERSION_KEYS_AT_NINE: &[&str] = &["id", "name", "made", "line"];

/// Whether a build at schema 9 would lose any of the file `value` on a
/// write: a key it does not know, or a write floor past the first,
/// which says something it would lose or read wrongly (a key inside one
/// it knows, as the meta's location). Two it drops cost nothing: the
/// floors (a file with none is judged by its states), and the copies
/// set aside ([`Sidecar::set_aside`] says why).
fn lost_at_nine(value: &serde_json::Value) -> bool {
    let unknown = |v: &serde_json::Value, known: &[&[&str]], skip: &[&str]| {
        v.as_object().is_some_and(|o| {
            o.keys().any(|k| {
                !skip.contains(&k.as_str()) && !known.iter().any(|ks| ks.contains(&k.as_str()))
            })
        })
    };
    let versions = value.get("versions").and_then(|v| v.as_array());
    let floors = value.get("floors").map(Floors::read).unwrap_or_default();
    floors.write > FLOORS_SINCE
        || unknown(
            value,
            &[KEYS_AT_NINE, LINE_KEYS_AT_NINE],
            &["floors", "set_aside"],
        )
        || versions.is_some_and(|vs| {
            vs.iter().any(|v| {
                unknown(v, &[VERSION_KEYS_AT_NINE], &[])
                    || v.get("line")
                        .is_some_and(|l| unknown(l, &[LINE_KEYS_AT_NINE], &[]))
            })
        })
}

/// What stops a build before floors from writing a file: one state at
/// the first schema with floors, as the file's history. That build
/// refuses a file with any state past its schema; this one, and every
/// build with floors, reads no history on a line with no current state.
/// Always at [`FLOORS_SINCE`], never this build's schema: a later build
/// whose floors let us read and write its file must not stop us with a
/// state past ours.
#[derive(Serialize)]
struct Stop {
    version: u32,
}

impl Stop {
    const AT: Stop = Stop {
        version: FLOORS_SINCE,
    };
}

/// The file as written: its keys, the census's (`sidecar/census.rs`)
/// as well as the struct's.
#[derive(Serialize)]
struct SidecarOut<'a> {
    floors: Floors,
    #[serde(flatten)]
    line: &'a Line,
    // A line with no state writes no history of its own.
    #[serde(rename = "history", skip_serializing_if = "Option::is_none")]
    stop: Option<[Stop; 1]>,
    #[serde(skip_serializing_if = "skip::meta")]
    meta: &'a Meta,
    #[serde(skip_serializing_if = "skip::times")]
    meta_at: &'a meta::Times,
    #[serde(skip_serializing_if = "skip::turn")]
    turn: &'a u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    shape: Option<Measured>,
    #[serde(skip_serializing_if = "skip::none")]
    xmp: &'a Option<xmp::Adopted>,
    #[serde(skip_serializing_if = "skip::none")]
    xmp_shared: &'a Option<xmp::Culled>,
    #[serde(skip_serializing_if = "skip::none")]
    turn_owed: &'a Option<u8>,
    #[serde(skip_serializing_if = "skip::laid")]
    lightroom: &'a meta::Laid,
    saved: u64,
    #[serde(skip_serializing_if = "skip::empty")]
    revisions: &'a Vec<sync::Revision>,
    #[serde(skip_serializing_if = "skip::empty")]
    absorbed: &'a Vec<String>,
    #[serde(skip_serializing_if = "skip::empty")]
    set_aside: &'a Vec<String>,
    #[serde(skip_serializing_if = "skip::empty")]
    versions: &'a Vec<Version>,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    removed: &'a std::collections::BTreeMap<String, u64>,
    #[serde(skip_serializing_if = "skip::zero")]
    original_at: u64,
}

/// The file's keys, in the order they have always been written: the
/// fields' own, and the shape where the file needs it
/// ([`Sidecar::written_shape`]), which is no field's alone.
///
/// A file with no state would be read by a build before floors, and
/// written back at its schema. Where that would lose something, the
/// file carries a [`Stop`] so that build refuses it, as it refuses a
/// file with states.
impl Serialize for Sidecar {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        let mut out = SidecarOut {
            floors: self.floors(),
            line: &self.line,
            stop: None,
            meta: &self.meta,
            meta_at: &self.meta_at,
            turn: &self.turn,
            shape: self.written_shape(),
            xmp: &self.xmp,
            xmp_shared: &self.xmp_shared,
            turn_owed: &self.turn_owed,
            lightroom: &self.lightroom,
            saved: self.saved,
            revisions: &self.revisions,
            absorbed: &self.absorbed,
            set_aside: &self.set_aside,
            versions: &self.versions,
            removed: &self.removed,
            original_at: self.original_at,
        };
        // A file with a state has every state at this build's schema,
        // which a build before floors refuses already. A line with no
        // state writes no history (`LineOut`), so the stop is the
        // file's only `history` key.
        if !self.lines().any(Line::recorded)
            && let Ok(value) = serde_json::to_value(&out)
            && lost_at_nine(&value)
        {
            debug_assert!(value.get("history").is_none(), "a second history");
            out.stop = Some([Stop::AT]);
        }
        out.serialize(serializer)
    }
}

/// Version 0's line is the sidecar's: `sidecar.current`, `.history`,
/// `.record_as(..)` and the rest read and act on it, as they did
/// before there were versions.
impl std::ops::Deref for Sidecar {
    type Target = Line;

    fn deref(&self) -> &Line {
        &self.line
    }
}

/// Reached for anything that acts on version 0's line, so the line is
/// shown under the sidecar's turn first: a line put on a sidecar under
/// another turn than it was made for is never acted on as it stood
/// ([`Sidecar::show_if_stale`]).
impl std::ops::DerefMut for Sidecar {
    fn deref_mut(&mut self) -> &mut Line {
        self.show_if_stale();
        &mut self.line
    }
}

/// Where a frame's sidecar is kept: beside the frame, which is the
/// default and the rule of §72 and §117, or in a hidden folder
/// inside the frame's own folder, for a tester who finds a `.gcd`
/// between every pair of raws cluttering. Either way the sidecar
/// travels with the shoot's folder; a parallel tree elsewhere would
/// not, and a copied shoot would arrive without its edits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Placement {
    /// `IMG_0001.CR3.gcd` beside `IMG_0001.CR3`.
    #[default]
    Beside,
    /// `.greycard/IMG_0001.CR3.gcd` under the frame's folder.
    Folder,
}

impl Placement {
    /// The other place.
    pub fn other(self) -> Self {
        match self {
            Self::Beside => Self::Folder,
            Self::Folder => Self::Beside,
        }
    }

    /// The placement `raw`'s sidecar has now, beside when it has
    /// none: for a tool without the setting, which writes a sidecar
    /// back where it found it.
    pub fn of(raw: &Path) -> Self {
        match Sidecar::find(raw) {
            Some(p) => Self::at(&p),
            None => Self::Beside,
        }
    }

    /// The placement of the sidecar at `sidecar`, a path
    /// [`Sidecar::find`] gave.
    pub fn at(sidecar: &Path) -> Self {
        if under_folder(sidecar) {
            Self::Folder
        } else {
            Self::Beside
        }
    }
}

/// Whether a sidecar's path is under the hidden folder.
fn under_folder(sidecar: &Path) -> bool {
    sidecar.parent().and_then(Path::file_name) == Some(std::ffi::OsStr::new(SIDECAR_FOLDER))
}

/// Just [`Sidecar::saved`], read without building the rest of the
/// file: a struct of one field, so [`Sidecar::find`] does not build
/// the edit, the history and the snapshots — walk them into `Edit`s
/// and `Vec`s, intern the strings, and so on — twice over just to
/// compare two counters. `serde_json` still has to scan every byte
/// of the file to know what to skip, so this is not a second read of
/// less data; it is a read of the same data that stops at parsing
/// instead of going on to build. Anything that keeps it from reading
/// as a number — the file gone, not JSON, an object with no such
/// field, a sidecar from before the field existed — reads as 0, which
/// is exactly what [`Sidecar::find`] wants: an uncounted copy that
/// mtime, not the counter, decides between.
#[derive(Deserialize, Default)]
struct SavedCount {
    #[serde(default)]
    saved: u64,
}

fn saved_count(path: &Path) -> u64 {
    Sidecar::bytes_at(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<SavedCount>(&bytes).ok())
        .map_or(0, |s| s.saved)
}

/// The hidden folder's name under a shoot's folder.
pub const SIDECAR_FOLDER: &str = ".greycard";

/// Whether a look's error says the file is not there: not found, a
/// folder on its way that is a file, or a name too long for any file
/// to have. Windows has errors of its own for a drive letter, a server,
/// or a share that is not there, which std calls "not found" too: they
/// say nothing of the file.
pub fn looked_not_there(e: &std::io::Error) -> bool {
    not_there(e.kind(), e.raw_os_error(), cfg!(windows))
}

/// [`looked_not_there`] of an error's kind and number, on Windows or
/// not, so a test can ask it as Windows would.
fn not_there(kind: std::io::ErrorKind, code: Option<i32>, windows: bool) -> bool {
    // ERROR_INVALID_DRIVE, ERROR_BAD_NETPATH, and ERROR_BAD_NET_NAME.
    let away = windows && matches!(code, Some(15 | 53 | 67));
    !away
        && matches!(
            kind,
            std::io::ErrorKind::NotFound
                | std::io::ErrorKind::NotADirectory
                | std::io::ErrorKind::InvalidFilename
        )
}

impl Sidecar {
    /// The sidecar's path for a RAW: the file's name with `.gcd` on the end,
    /// so `IMG_0001.CR3` keeps its edit in `IMG_0001.CR3.gcd` (JSON inside).
    /// The `Beside` placement; `path_in` is the general form.
    pub fn path_for(raw: &Path) -> PathBuf {
        Self::path_in(raw, Placement::Beside)
    }

    /// Where `raw`'s sidecar goes under `placement`: beside it, or
    /// under the `.greycard` folder in its own folder, with the same
    /// name either way.
    pub fn path_in(raw: &Path, placement: Placement) -> PathBuf {
        let mut name = raw
            .file_name()
            .map(|n| n.to_os_string())
            .unwrap_or_default();
        name.push(".gcd");
        match placement {
            Placement::Beside => raw.with_file_name(name),
            Placement::Folder => raw.with_file_name(SIDECAR_FOLDER).join(name),
        }
    }

    /// The sidecar `raw` has, wherever it is: both places are read
    /// whatever the setting says, so flipping the setting never
    /// loses an edit. When both are there and *both* carry a nonzero
    /// [`Self::saved`], the higher one wins; a copy tool, a backup
    /// restore or two clocks can leave the older save with the newer
    /// mtime, but not with the higher count. A pair where either side
    /// reads 0 is not decided by the counter at all, even when the
    /// other side counts higher: 0 means either a sidecar from before
    /// this field existed, or one a build that does not know the
    /// field — 0.1.1, say — saved and so dropped it from, and neither
    /// is "no saves", so the count cannot be trusted to mean anything
    /// for that pair. mtime is the fallback for every such pair,
    /// beside on a tie there too, exactly the rule before this field
    /// existed. The counters are read only when both places have a
    /// file, so the common one-copy case costs nothing beyond the
    /// metadata call it already made.
    pub fn find(raw: &Path) -> Option<PathBuf> {
        Self::look(raw).ok().flatten()
    }

    /// [`Self::find`], saying when it could not tell: a place whose look
    /// failed otherwise than "not there" ([`looked_not_there`]) while the other
    /// holds no sidecar is the error. One place that holds a sidecar is
    /// found whatever the other's look said: an unreadable hidden folder
    /// does not hold up the `.gcd` beside the frame. The same two looks
    /// as [`Self::find`]'s, no more.
    pub fn look(raw: &Path) -> std::io::Result<Option<PathBuf>> {
        let modified = |p: &Path| match p.metadata() {
            Ok(m) => Ok(Some(m.modified().unwrap_or(std::time::UNIX_EPOCH))),
            Err(e) if looked_not_there(&e) => Ok(None),
            Err(e) => Err(e),
        };
        let (beside, under) = (
            Self::path_in(raw, Placement::Beside),
            Self::path_in(raw, Placement::Folder),
        );
        Ok(match (modified(&beside), modified(&under)) {
            (Err(e), Ok(None) | Err(_)) | (Ok(None), Err(e)) => return Err(e),
            (Ok(None), Ok(None)) => None,
            (Ok(Some(_)), Ok(None) | Err(_)) => Some(beside),
            (Ok(None) | Err(_), Ok(Some(_))) => Some(under),
            (Ok(Some(b)), Ok(Some(u))) => {
                // A newer build's copy is the frame's while this build's
                // is not (§724): it opens read-only, and nothing this
                // build saves goes over it.
                match (by_newer_build(&beside), by_newer_build(&under)) {
                    (true, false) => return Ok(Some(beside)),
                    (false, true) => return Ok(Some(under)),
                    _ => {}
                }
                let (bc, uc) = (saved_count(&beside), saved_count(&under));
                if bc > 0 && uc > 0 && bc != uc {
                    Some(if bc > uc { beside } else { under })
                } else if u > b {
                    Some(under)
                } else {
                    Some(beside)
                }
            }
        })
    }

    /// Whether `raw` surely has no sidecar now, as against one out of
    /// reach this moment, by the listings of its folder (`beside`) and of
    /// the hidden folder in it (`hidden`), each [`Listing::of`] once for
    /// every frame of the folder: the frame itself answers a stat; each
    /// place's `.gcd` answers "not found" (never a permission error, a
    /// timeout, or a path that is not a folder); the frame's folder lists,
    /// and the hidden one lists or is not there; and neither listing holds
    /// the `.gcd`'s name (a stat's stale "not found") or a write of it on
    /// its way ([`Names::on_its_way`]). [`Self::find`] takes any failed
    /// stat for none; this is for a reader that must tell a sidecar
    /// deleted on purpose from one a moment's trouble hides. It asks the
    /// disk: never on the window's thread.
    pub fn surely_none_in(raw: &Path, beside: &Listing, hidden: &Listing) -> bool {
        if !raw.symlink_metadata().is_ok_and(|m| !m.is_dir()) {
            return false;
        }
        let Some(names) = Names::of(raw) else {
            return false;
        };
        let listed = |listing: &Listing, may_be_missing: bool| match listing {
            Listing::Names(all) => !all.iter().any(|n| names.stands_for(n)),
            Listing::Missing => may_be_missing,
            Listing::Failed => false,
        };
        let gone = |placement| {
            matches!(
                Self::path_in(raw, placement).symlink_metadata(),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound
            )
        };
        gone(Placement::Beside)
            && gone(Placement::Folder)
            && listed(beside, false)
            && listed(hidden, true)
    }

    /// [`Self::surely_none_in`] with both folders listed now.
    pub fn surely_none(raw: &Path) -> bool {
        let folder = raw.parent().unwrap_or(Path::new("."));
        Self::surely_none_in(
            raw,
            &Listing::of(folder),
            &Listing::of(&folder.join(SIDECAR_FOLDER)),
        )
    }

    /// Which of two copies of one frame's sidecar was saved later, by
    /// the rule [`Self::find`] uses between the two places: the counter
    /// when both carry one and they differ, the mtime otherwise.
    /// `Greater` when `a` is the newer, `Equal` when neither rule can
    /// tell them apart (equal counts or none, and the same mtime). For
    /// two copies in different places altogether: a frame here and its
    /// copy on an archive (notes §197, §216).
    pub fn compare_copies(a: &Path, b: &Path) -> std::cmp::Ordering {
        let (ac, bc) = (saved_count(a), saved_count(b));
        if ac > 0 && bc > 0 && ac != bc {
            return ac.cmp(&bc);
        }
        let modified = |p: &Path| p.metadata().and_then(|m| m.modified()).ok();
        modified(a).cmp(&modified(b))
    }

    /// The sidecar `raw` has, if there is one, wherever it is, a line
    /// nobody developed started at `start` (§724): the reader's, which
    /// holds the frame and the settings ([`Self::set_start`]).
    pub fn load(raw: &Path, start: &dyn Starting) -> Result<Option<Self>> {
        let Some(path) = Self::find(raw) else {
            return Ok(None);
        };
        Self::read(&path, start).map(Some)
    }

    /// [`Self::load`] by what the file is and no setting
    /// ([`Self::start_of`]): for a reader with no editor's settings (the
    /// library, the command line).
    pub fn load_as_file(raw: &Path) -> Result<Option<Self>> {
        Self::load(raw, &Self::start_of(raw))
    }

    /// [`Self::read`] by what the frame the file is named for is, and no
    /// setting ([`Self::start_of`]): the name up to its `.gcd`, so a copy
    /// kept beside it (`X.JPG.gcd.other`) is a picture's too.
    pub fn read_as_file(path: &Path) -> Result<Self> {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let frame = path.with_file_name(match name.rfind(".gcd") {
            Some(at) => &name[..at],
            None => name.as_str(),
        });
        Self::read(path, &Self::start_of(&frame))
    }

    /// The bytes of the sidecar at `path`, a `.gcd` or a copy kept of
    /// one: only a regular file of at most [`checked::READ_MOST`] bytes
    /// is read, and anything else is an error at once. A pipe in the
    /// sidecar's place would hold the reader for good, and a device
    /// fill the memory.
    pub fn bytes_at(path: &Path) -> std::io::Result<Vec<u8>> {
        greycard_core::fs::read_regular(path, checked::READ_MOST)
    }

    /// The sidecar at `path`, the file itself and not the frame's:
    /// for a copy found elsewhere, on an archive. Every state of every
    /// version is brought up to the current schema; a state with no id
    /// gets one, the first read of a sidecar from before ids being the
    /// one time an id is computed from a file; a meta field with no
    /// time gets the file's ([`Self::pin_times`]); and the meta and the
    /// turn as read are kept to stamp their times against at the next
    /// save. A line nobody developed is started at `start` (§724).
    /// Read as [`Self::bytes_at`] reads it.
    pub fn read(path: &Path, start: &dyn Starting) -> Result<Self> {
        // Before the read: a write landing between the two leaves a stat
        // older than the bytes, which the next checked save takes for a
        // change and compares, at the cost of a read.
        let meta = path.metadata().ok();
        let modified = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs());
        let json = String::from_utf8(Self::bytes_at(path)?)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let mut sidecar = Self::from_json(&json, start)?;
        sidecar.modified = modified;
        sidecar.fill_ids();
        sidecar.pin_times();
        sidecar.baseline = Some(sidecar.facts());
        sidecar.xmp_met();
        let stat = meta.map(|m| FileStat::from_meta(path, &m));
        sidecar.remember_bytes(stat, Some(Bytes::of(json.as_bytes())), false);
        Ok(sidecar)
    }

    /// The sidecar `json` spells, every edit of every line brought up
    /// to the current schema first, and the whole refused
    /// ([`Error::Newer`]) when any edit is from a schema past it.
    ///
    /// [`Error::Newer`]: crate::Error::Newer
    ///
    /// Every state is shown under the file's turn, from the turn it
    /// was placed under ([`Line::show`]), by the shape the file writes
    /// beside its turn when it needs one ([`Self::shape`]). A state the
    /// file has no shape for (one from before version 4, or from a join
    /// with a copy turned by a build before version 10) waits for one
    /// ([`Self::needs_frame`]): the reader that holds the frame asks it
    /// ([`Self::settle_shape`]). Nothing here reads the frame's file.
    ///
    /// A line nobody developed holds no state (§724): it is started at
    /// `start`, the reader's ([`Self::set_start`]). Every reader says it,
    /// so none hands on a start it made up.
    pub fn from_json(json: &str, start: &dyn Starting) -> Result<Self> {
        Self::from_value(serde_json::from_str(json)?, start)
    }

    /// [`Self::from_json`] of JSON already parsed, for a reader that
    /// looks at the value itself first (the library's pass) and need
    /// not parse it twice.
    ///
    /// A file's floors ([`Floors`]) say what may read it and what may
    /// write it. One whose `read` floor is past this build's schema is
    /// refused ([`Error::Newer`]); one whose `write` floor is, is read,
    /// its states past this schema as they are and an enum's value this
    /// build does not know as its default ([`crate::meta::newer_loose`]),
    /// and is never written ([`Self::read_only`]). A file with no floors
    /// is refused when any state is past this schema, as before them.
    pub fn from_value(mut value: serde_json::Value, start: &dyn Starting) -> Result<Self> {
        let floors = value.get("floors").map(Floors::read).unwrap_or_default();
        if floors.read > Floors::KNOWN {
            return Err(crate::Error::Newer(floors.read));
        }
        let newer = (floors.write > Floors::KNOWN).then_some(floors.write);
        if let Some(obj) = value.as_object_mut() {
            // The turn as the struct reads it, loosely: every state a
            // build before version 10 wrote was turned to it in place.
            let turn = obj
                .get("turn")
                .map_or(Ok(0), |t| meta::loose_turn(t.clone()))
                .unwrap_or(0);
            let mut budget = crate::sparse::BUDGET;
            let budget = &mut budget;
            let newer_ok = newer.is_some();
            migrate_line(obj, turn, budget, newer_ok)?;
            if let Some(serde_json::Value::Array(versions)) = obj.get_mut("versions") {
                for version in versions.iter_mut() {
                    // A line that is not an object would be read as a
                    // list of its fields, its edits unmigrated (see
                    // `migrate`). An entry with no id, an entry that is
                    // not an object among them, is left out by
                    // `versions::loose` and is passed over here too.
                    let has_id = version
                        .get("id")
                        .and_then(|i| i.as_str())
                        .is_some_and(|i| !i.trim().is_empty());
                    if !has_id {
                        continue;
                    }
                    match version.get_mut("line") {
                        Some(serde_json::Value::Object(line)) => {
                            migrate_line(line, turn, budget, newer_ok)?
                        }
                        Some(_) => return Err(refused("a version's line is an object")),
                        None => {}
                    }
                }
            }
        }
        let mut sidecar = meta::reading_newer(newer.is_some(), || Self::deserialize(value))?;
        sidecar.newer = newer;
        sidecar.shape = sidecar.shape.and_then(|m| Measured::new(m.turn, m.aspect));
        sidecar.show();
        sidecar.set_start(start);
        if cfg!(debug_assertions) {
            sidecar.as_revised = sidecar.content_key();
        }
        Ok(sidecar)
    }
}

/// What holds for the whole file, every version's line at once: a turn,
/// a look renamed, the frame's shape, the repair sources. A method here
/// that a [`Line`] also has (`take_sources`, `rename_look`, `fill_ids`)
/// is the line's applied to every line, and is what a call on a
/// sidecar reaches.
impl Sidecar {
    // Version 0's steps, said again here so that a call on a sidecar
    // borrows the sidecar and not its line: `s.record_export(&s.current
    // .clone(), ..)` reads the sidecar while the call's borrow waits,
    // which a borrow taken through the deref does not allow.

    /// [`Line::record`] on version 0, placed under the sidecar's turn.
    pub fn record(&mut self, edit: Edit) -> bool {
        self.record_as(edit, None)
    }

    /// [`Line::record_as`] on version 0, placed under the sidecar's
    /// turn: the turn `edit` is in is the one the frame stands at as it
    /// is recorded, whatever line was put on the sidecar since its last
    /// show. False while the current state waits on the frame's shape
    /// ([`Line::current_waits`]): the frame is read-only until something
    /// can measure it.
    pub fn record_as(&mut self, edit: Edit, label: Option<String>) -> bool {
        if self.read_only() {
            log::warn!("a step on a read-only sidecar is not recorded: a newer build made it");
            return false;
        }
        self.show_if_stale();
        if self.line.current_waits() {
            log::warn!(
                "a step on a frame whose masks wait on its shape is not recorded: \
                 nothing has measured the frame yet"
            );
            return false;
        }
        let turn = self.turn;
        self.line.record_as(edit, label, turn)
    }

    /// [`Line::record_export`] on version 0.
    pub fn record_export(&mut self, edit: &Edit, exported: Exported) -> bool {
        self.line.record_export(edit, exported)
    }

    /// [`Line::record_handed`] on version 0.
    pub fn record_handed(&mut self, edit: &Edit, handed: HandedOver) -> bool {
        self.line.record_handed(edit, handed)
    }

    /// [`Line::go_to`] on version 0.
    pub fn go_to(&mut self, index: usize) -> bool {
        self.show_if_stale();
        self.line.go_to(index)
    }

    /// [`Line::take_snapshot`] on version 0.
    pub fn take_snapshot(&mut self, name: impl Into<String>, taken: u64) -> usize {
        self.show_if_stale();
        self.line.take_snapshot(name, taken)
    }

    /// [`Line::restore_snapshot`] on version 0.
    pub fn restore_snapshot(&mut self, index: usize) -> bool {
        self.show_if_stale();
        self.line.restore_snapshot(index)
    }

    /// [`Line::undo`] on version 0.
    pub fn undo(&mut self) -> bool {
        self.show_if_stale();
        self.line.undo()
    }

    /// [`Line::redo`] on version 0.
    pub fn redo(&mut self) -> bool {
        self.show_if_stale();
        self.line.redo()
    }

    /// [`Line::clear_history`] on version 0.
    pub fn clear_history(&mut self) -> bool {
        self.show_if_stale();
        self.line.clear_history()
    }

    /// [`Line::compress_history`] on version 0.
    pub fn compress_history(&mut self, held: &[Edit]) -> bool {
        self.show_if_stale();
        self.line.compress_history(held)
    }

    /// Version 0's line and every version's, version 0 first.
    /// How many of the file's states could not be read (§724): while
    /// there are any, nothing writes the sidecar, which would hide
    /// their loss.
    pub fn unread(&self) -> usize {
        self.lines().map(|l| l.unread).sum()
    }

    /// Whether the sidecar may be written: refused with what keeps it
    /// from being written, a newer build's floor ([`Self::newer`]) or
    /// states it could not read ([`Self::unread`]). Every write of the
    /// file asks it, and so does every write beside it (an XMP of its
    /// meta) a caller makes from it.
    pub fn writable(&self) -> Result<()> {
        if let Some(floor) = self.newer {
            return Err(crate::Error::ReadOnly(floor));
        }
        match self.unread() {
            0 => Ok(()),
            n => Err(crate::Error::Unread(n)),
        }
    }

    /// Whether the sidecar is read-only (§724): made with a newer build,
    /// whose write floor is past this one's schema, or holding states
    /// this build could not read. Nothing writes it, or anything beside
    /// it from it; a reader that holds it says so.
    pub fn read_only(&self) -> bool {
        self.writable().is_err()
    }

    pub fn lines(&self) -> impl Iterator<Item = &Line> {
        std::iter::once(&self.line).chain(self.versions.iter().map(|v| &v.line))
    }

    /// [`Self::lines`], to change in place, each shown under the
    /// sidecar's turn first ([`Self::show_if_stale`]).
    pub fn lines_mut(&mut self) -> impl Iterator<Item = &mut Line> {
        self.show_if_stale();
        self.each_line_mut()
    }

    /// The start a line nobody developed holds for the frame at `raw`
    /// (§724), by what the file is and no setting: a picture's own
    /// default, a raw's with its lens section on. A reader that holds
    /// the editor's settings makes its own (`on_disk::fresh_sidecar`).
    pub fn start_of(raw: &Path) -> Edit {
        if greycard_core::picture::is_picture_path(raw) {
            Edit::for_picture()
        } else {
            Edit::default()
        }
    }

    /// Every line nobody developed (§724) given `start` as its start,
    /// shown under the sidecar's turn; a line with a recorded state is
    /// left as it is. What a reader does as it reads, and only then: a
    /// line read holds no start yet, and one started may have been
    /// seeded since, which a start given again would undo.
    pub(crate) fn set_start(&mut self, start: &dyn Starting) {
        self.start = Start::over(start.plain().clone(), start.start().clone());
        for line in self.each_line_mut() {
            line.set_start(start.start(), start.plain());
        }
    }

    /// A sidecar nothing has been written for, started at `start`
    /// (§724): no state recorded, and nothing of the line written until
    /// something records one.
    pub fn starting_at(start: &dyn Starting) -> Self {
        let mut sidecar = Self::default();
        sidecar.set_start(start);
        sidecar
    }

    /// Every line here nobody developed takes the one `local` holds for
    /// it when that one holds no state either (§724), unless this one has
    /// taken its seed and `local`'s has not: a line nobody developed is
    /// its start, the ISO's seed included, and it is the local reader's,
    /// so a copy read for a save or a join never undoes a seed or gives a
    /// line a start no reader of the frame made. A line `local` has
    /// developed, or does not have (a version made elsewhere), keeps the
    /// start it was read with: [`Self::start`].
    pub(crate) fn keep_starts_of(&mut self, local: &Sidecar) {
        self.line.keep_start_of(&local.line);
        for v in &mut self.versions {
            if let Some(there) = local.version(&v.id) {
                v.line.keep_start_of(&there.line);
            }
        }
    }

    /// [`Self::lines_mut`] as they stand.
    fn each_line_mut(&mut self) -> impl Iterator<Item = &mut Line> {
        std::iter::once(&mut self.line).chain(self.versions.iter_mut().map(|v| &mut v.line))
    }

    /// Every edit of every line: see [`Line::edits`].
    pub fn edits(&self) -> impl Iterator<Item = &Edit> {
        self.lines().flat_map(Line::edits)
    }

    /// Whether any state of any version waits on the frame's shape to
    /// be shown ([`Line::waits`]): one placed under another turn with
    /// something placed on the picture, or one still wanting version 4's
    /// step ([`Edit::needs_frame`]), and no shape known to show it by:
    /// not the file's ([`Self::shape`]), and not the frame's, asked by
    /// the reader that holds it ([`Self::settle_shape`]). Such a state
    /// saves back as it was written; while the current one waits, the
    /// line is read-only ([`Line::current_waits`]) and hands out no
    /// edit to develop or copy ([`Line::ready`]).
    pub fn needs_frame(&self) -> bool {
        self.lines().any(Line::waits)
    }

    /// Whether showing any state of any version takes the frame's shape:
    /// one placed under another turn than the sidecar's, or one wanting
    /// version 4's step. The file writes its shape while this holds
    /// ([`Self::written_shape`]).
    pub fn needs_shape(&self) -> bool {
        self.lines().any(Line::needs_shape)
    }

    /// The shape as the file writes it: [`Self::shape`] while a state
    /// needs it to be shown ([`Self::needs_shape`]), or while a turn is
    /// owed ([`Self::turn_owed`]), which a later read makes by it; none
    /// otherwise, so a frame nobody turned writes no shape for having
    /// been measured.
    pub fn written_shape(&self) -> Option<Measured> {
        self.shape
            .filter(|_| self.needs_shape() || self.turn_owed.is_some())
    }

    /// The XMP beside the frame was written, and is marked by `mark`:
    /// `took` what is written there when that took anything of another
    /// program's, which is the frame's too. A turn of its is owed, as one
    /// read that nothing could measure the frame for
    /// ([`Self::turn_owed`]).
    pub fn xmp_written(&mut self, mark: xmp::Adopted, took: Option<xmp::Taken>) {
        self.xmp = Some(mark);
        if let Some(xmp::Taken { meta, quarters }) = took {
            self.meta = meta;
            self.turn_owed = quarters.or(self.turn_owed);
        }
    }

    /// The XMP beside the frame was just looked at, and the meta holds
    /// what it had to say ([`Self::xmp_read`]).
    pub fn xmp_met(&mut self) {
        self.xmp_read = Some(Box::new(xmp::Base {
            meta: self.meta.clone(),
            stood: self.xmp.as_ref().and_then(|m| m.stood),
            quarters: self.xmp_turn(),
        }));
    }

    /// What the XMP and the frame last agreed on: what the mark says the
    /// file said, or the frame's as the file was last looked at.
    pub fn xmp_base(&self) -> Option<xmp::Base> {
        xmp::Base::of(self.xmp.as_ref(), self.xmp_read.as_deref())
    }

    /// The XMP beside the frame last looked at when `held` looked, the
    /// sidecar this one takes the place of: one come from another
    /// machine's copy (or joined with it) was read beside the XMP there.
    /// Its mark stays, though it is of that XMP: the mark is part of
    /// equality, and one of our own here would make this another sidecar
    /// than the copy it was taken from, joined and written back for
    /// nothing.
    pub fn xmp_met_as(&mut self, held: &Sidecar) {
        self.xmp_read = held.xmp_base().map(Box::new);
    }

    /// The turn an XMP written beside the frame says: an owed one
    /// ([`Self::turn_owed`]) while there is one, so the other program's
    /// rotation stays in the packet until it is made; the frame's own
    /// otherwise.
    pub fn xmp_turn(&self) -> u8 {
        self.turn_owed.unwrap_or(self.turn) % 4
    }

    /// The frame's developed picture is `aspect` wide for each unit of
    /// its height under this sidecar's [`Self::turn`] (the camera's tag
    /// and the frame's own turn applied, the edit's quarter turns not;
    /// what `Stance::shown_size` reports): every state shown again by
    /// it, so what waited on it is shown, version 4's step done in the
    /// shown copies (§724). The states as written keep what they hold.
    /// An aspect that is not a positive number says nothing.
    pub fn frame_known(&mut self, aspect: f32) {
        let Some(shape) = Measured::new(self.turn, aspect) else {
            return;
        };
        self.shape = Some(shape);
        self.show();
        self.as_read_knowing_the_shape();
    }

    /// [`Self::as_revised`] taken again, after a step that makes what a
    /// read that knew the frame's shape would have made: the copy is as
    /// its revision left it, if it was before. A copy holding none (a
    /// release build's read) holds none still.
    fn as_read_knowing_the_shape(&mut self) {
        if self.as_revised.is_some() {
            self.as_revised = self.content_key();
        }
    }

    /// [`Self::shape`] from another copy of this frame's sidecar, when
    /// this one has none: the picture is the same whichever copy says
    /// it. Shown again when it was not known.
    pub fn take_shape(&mut self, shape: Option<Measured>) {
        if self.shape.is_none() && shape.is_some() {
            self.shape = shape;
            self.show();
            self.as_read_knowing_the_shape();
        }
    }

    /// Every state of every line shown under [`Self::turn`], made again
    /// from the state as written ([`Line::show`]), by the shape as it
    /// stands. One that waits on a shape nothing has said waits until
    /// the reader that holds the frame says it ([`Self::settle_shape`]).
    pub(crate) fn show(&mut self) {
        let (turn, shape) = (self.turn % 4, self.shape);
        for line in self.each_line_mut() {
            line.show(turn, shape);
        }
    }

    /// [`Self::show`], when a line here is shown under another turn than
    /// the sidecar's: one put on the sidecar, or a turn set by hand, since
    /// the last show. Called before anything acts on a line, so a state
    /// is never recorded, undone, or redone in a frame it is not in.
    pub(crate) fn show_if_stale(&mut self) {
        let turn = self.turn;
        if self.lines().any(|l| l.shown_elsewhere(turn)) {
            self.show();
        }
    }

    /// Where a state still waits on the frame's shape, `ask` is asked
    /// for it under the frame's turn, and every state shown by what it
    /// says ([`Self::frame_known`]); nothing is asked of a sidecar with
    /// nothing waiting. The edit crate reads no file: `ask` is the
    /// reader's, which holds the frame (a header read, the window's
    /// develop, nothing at all), and says none when it cannot say now.
    pub fn settle_shape(&mut self, ask: impl FnOnce(u8) -> Option<f32>) {
        self.show_if_stale();
        if self.needs_frame()
            && let Some(aspect) = ask(self.turn % 4)
        {
            self.frame_known(aspect);
        }
    }

    /// [`Line::take_sources`] on every version's line; true when any
    /// changed.
    pub fn take_sources(&mut self, done: &[retouch::Patch]) -> bool {
        let mut took = false;
        for line in self.lines_mut() {
            took |= line.take_sources(done);
        }
        took
    }

    /// Turn the frame `quarters` more quarter turns clockwise: the
    /// file's [`Self::turn`] changes and nothing else in it (§724). None
    /// when nothing turned; turned, the map positions on the picture
    /// were carried round by, for what is placed on it outside the
    /// sidecar (a Fill's strokes waiting to be recorded), when the shape
    /// was known.
    ///
    /// Every state, of every version, is then shown under the new turn
    /// from the turn it was placed under: the crop, the keystone and a
    /// held aspect, and the masks and the repair patches by the
    /// frame's shape (see [`Edit::turn`]). A turn is not a step in
    /// developing the picture — no state is recorded for it, and an
    /// undo that took the crop back but left the frame on its side
    /// would be worse than one that does neither — and that promise
    /// holds because what undo, redo and a snapshot hand back is shown
    /// under the same turn the current state is.
    ///
    /// A turn takes the frame's shape: `aspect`, the picture's width over
    /// its height under the turn it stands at now, as the caller measured
    /// it (the open develop's, the file's), or failing one the shape
    /// known ([`Self::turn_by_asking`] asks for one). The shape
    /// the turn was made by is written beside it ([`Self::written_shape`]),
    /// so every reader shows what was placed before it as this one does.
    /// A frame nothing can measure turns only when no state of it has
    /// anything a shape is wanted for ([`Self::wants_shape`]); one that
    /// has is not turned, and nothing changes: turned, a mask placed
    /// under the turn before would wait on a shape no reader has.
    pub fn turn_by(&mut self, quarters: i32, aspect: Option<f32>) -> Option<Option<mask::Turned>> {
        if quarters.rem_euclid(4) == 0 {
            return None;
        }
        if let Some(shape) = aspect.and_then(|a| Measured::new(self.turn, a)) {
            self.shape = Some(shape);
        }
        let positions = match self.shape {
            Some(shape) => Some(mask::Turned::new(quarters, shape.aspect_at(self.turn % 4))),
            None if !self.wants_shape() => None,
            None => return None,
        };
        self.turn = (i32::from(self.turn) + quarters).rem_euclid(4) as u8;
        // A turn made, by hand or by an XMP, is the word on the turn: one
        // owed is not made over it at the next read.
        if self.turn_owed.take().is_some() {
            self.owed_taken_off();
        }
        self.show();
        Some(positions)
    }

    /// [`Self::turn_by`] for a caller with no measure in hand: `ask` is
    /// asked for the shape under the turn the frame stands at now, and
    /// only when the turn has something to carry by it and no shape is
    /// known, so a frame with nothing placed turns without a read (the
    /// library's pass and a folder's open adopt an XMP's turn this way).
    pub fn turn_by_asking(
        &mut self,
        quarters: i32,
        ask: impl FnOnce(u8) -> Option<f32>,
    ) -> Option<Option<mask::Turned>> {
        let aspect = if quarters.rem_euclid(4) != 0 && self.shape.is_none() && self.wants_shape() {
            ask(self.turn % 4)
        } else {
            None
        };
        self.turn_by(quarters, aspect)
    }

    /// The turn an XMP asked for that nothing could measure the frame to
    /// make ([`Self::turn_owed`]), made now by the frame's shape: the
    /// sidecar's, or `ask`'s ([`Self::turn_by_asking`]). The quarters it
    /// turned, 0 when the frame stood there already; None when nothing
    /// was owed or it still cannot be made.
    pub fn make_owed_turn(&mut self, ask: impl FnOnce(u8) -> Option<f32>) -> Option<i32> {
        let owed = self.turn_owed?;
        let by = i32::from(owed % 4) - i32::from(self.turn % 4);
        if by == 0 {
            self.turn_owed = None;
            self.owed_taken_off();
            self.as_read_knowing_the_shape();
            return Some(0);
        }
        self.turn_by_asking(by, ask)?;
        self.turn_owed = None;
        self.as_read_knowing_the_shape();
        Some(by)
    }

    /// An owed turn taken off: the next save stamps the turn as set,
    /// even when it stands where it was read (made and turned back, or
    /// owed where it stood), so a join tells this copy, which said the
    /// turn, from one that took the packet and could not read its turn
    /// (`sync::join`). Nothing written says it but the stamp: the
    /// baseline's turn is put a whole turn round, which no file holds.
    fn owed_taken_off(&mut self) {
        let base = self.baseline.get_or_insert_with(meta::Facts::default);
        base.turn = base.turn % 4 + 4;
    }

    /// The rating `stars` as a read found it, not as one set here: a
    /// camera's, laid as a frame with no `.gcd` is loaded. The next save
    /// stamps no time on it, and a file another writer saved meanwhile
    /// with a rating set, none included, is told from what this one
    /// read, so that rating is believed over these stars (§233).
    pub fn rating_as_read(&mut self, stars: u8) {
        self.known_as_changed(|s| s.meta.set_rating(stars));
        let base = self.baseline.get_or_insert_with(meta::Facts::default);
        base.meta.set_rating(stars);
    }

    /// The words `inside` says (title, caption, keywords, label) as a
    /// read found them, each where the meta says nothing for it, as
    /// [`Self::rating_as_read`] lays a camera's stars: the packet a
    /// picture embeds, laid as a frame with no `.gcd` and no XMP beside
    /// it is loaded. They ride to the frame's next real save unstamped,
    /// so the `.gcd` that save writes holds them as read, and a word
    /// changed here after is stamped as set and stands.
    pub fn words_as_read(&mut self, inside: &meta::Meta) {
        let mut moved = false;
        self.known_as_changed(|s| moved = s.meta.fill_words(inside));
        if moved {
            let base = self.baseline.get_or_insert_with(meta::Facts::default);
            base.meta.fill_words(inside);
        }
    }

    /// Whether any of the words a file's packet may give over a `.gcd`
    /// is open ([`Self::open_words`]): said by nothing, and never set.
    pub fn words_open(&self) -> bool {
        let (m, t) = (&self.meta, &self.meta_at);
        (m.title.is_empty() && t.title.is_unset())
            || (m.caption.is_empty() && t.caption.is_unset())
            || (m.keywords.is_empty() && t.keywords.is_unset())
            || (m.label == meta::Label::None && t.label.is_unset())
    }

    /// The fields of `inside`'s words this sidecar may take from a
    /// file's packet over a `.gcd` it was read from: each the meta says
    /// nothing for and nobody ever set ([`Self::meta_at`] unset), so a
    /// word cleared here stays clear and a `.gcd`'s own keywords stand
    /// whole. Empty when none is open.
    pub fn open_words(&self, inside: &meta::Meta) -> meta::Meta {
        let t = &self.meta_at;
        let mut open = meta::Meta::default();
        if t.title.is_unset() {
            open.title = inside.title.clone();
        }
        if t.caption.is_unset() {
            open.caption = inside.caption.clone();
        }
        if t.keywords.is_unset() {
            open.keywords = inside.keywords.clone();
        }
        if t.label.is_unset() {
            open.label = inside.label;
        }
        let mut probe = self.meta.clone();
        if probe.fill_words(&open) {
            open
        } else {
            meta::Meta::default()
        }
    }

    /// Whether any state of any version has something a turn needs the
    /// frame's shape for: work placed on the picture ([`Edit::placed`]),
    /// or version 4's step still to do ([`Edit::needs_frame`]).
    pub fn wants_shape(&self) -> bool {
        self.edits().any(|e| e.placed() || e.needs_frame())
    }

    /// Whether any state of any version has work placed on the picture
    /// itself; see [`Edit::placed`].
    pub fn placed(&self) -> bool {
        self.edits().any(Edit::placed)
    }

    /// Whether any state of any version names the look `name`: the
    /// current one, the history, what was undone, or a snapshot.
    pub fn names_look(&self, name: &str) -> bool {
        self.edits().any(|e| e.look_lut.names(name))
    }

    /// Every look any state of any version names, `none` aside.
    pub fn looks_named(&self) -> std::collections::BTreeSet<String> {
        self.edits()
            .filter(|e| !e.look_lut.lut.is_none())
            .map(|e| e.look_lut.lut.name().to_string())
            .collect()
    }

    /// [`Line::rename_look`] on every version's line; true when any
    /// state changed.
    pub fn rename_look(&mut self, from: &str, to: &str) -> bool {
        let mut renamed = false;
        for line in self.lines_mut() {
            renamed |= line.rename_look(from, to);
        }
        renamed
    }

    /// The hidden folder under `shoot`, made and hidden: every time
    /// and not only the first, so a folder unhidden by hand, or
    /// copied to a disk that dropped the attribute, goes hidden
    /// again. The edit matters more than the attribute, so a failure
    /// to hide is said and not returned.
    pub fn folder_under(shoot: &Path) -> std::io::Result<PathBuf> {
        let folder = shoot.join(SIDECAR_FOLDER);
        std::fs::create_dir_all(&folder)?;
        if let Err(e) = hide_folder(&folder) {
            log::warn!("{}: not hidden: {e}", folder.display());
        }
        Ok(folder)
    }

    /// [`Self::save_unchecked`] beside `raw`: a test's, which writes a
    /// frame's sidecar before anything reads it. A save of an edit
    /// another writer may have saved over since is
    /// [`Self::save_checked`].
    #[cfg(any(test, feature = "testing"))]
    pub fn save(&mut self, raw: &Path) -> Result<()> {
        self.save_unchecked(raw, Placement::Beside)
    }

    /// Write the sidecar where `placement` says, whole, through a
    /// temporary file, without asking whether the file is still the one
    /// this sidecar read or last wrote: whatever another writer saved
    /// there since is gone. For a writer that knows none can have, or
    /// whose own check stands in for it (§233's join of two copies, read
    /// both just before), and says why where it calls this; every other
    /// save is [`Self::save_checked`]. The hidden folder made, and
    /// hidden, when it is not there yet. A copy in the other place goes: what was
    /// loaded was the newer of the two and what is written came from
    /// it, so the other is superseded either way, and a frame keeps
    /// one sidecar after a save. That is how a folder migrates when
    /// the setting flips, a frame at its next edit; the rest wait for
    /// a move asked for by name.
    ///
    /// [`Self::saved`] is incremented before the write, so the copy
    /// that lands is always the one [`Self::find`] will prefer over
    /// whatever it replaces. The save is stamped with this machine
    /// and the time: see [`Self::save_unchecked_stamped`].
    pub fn save_unchecked(&mut self, raw: &Path, placement: Placement) -> Result<()> {
        self.save_unchecked_stamped(raw, placement, &sync::Stamp::now())
    }

    /// [`Self::save_unchecked`] as made at `stamp`'s time on `stamp`'s host:
    /// every state has its id, the save is a revision
    /// ([`Self::revisions`]) of that time and host, and every field of
    /// the meta and the turn that differs from the file as read is
    /// stamped with the time and that revision ([`Self::meta_at`]), so
    /// the copy written can be told from the one it replaces and from
    /// a copy elsewhere (§233).
    pub fn save_unchecked_stamped(
        &mut self,
        raw: &Path,
        placement: Placement,
        stamp: &sync::Stamp,
    ) -> Result<()> {
        self.advance(stamp);
        self.write_known(raw, placement)
    }

    /// The first half of a save already advanced ([`Self::advance`]):
    /// the file written and synced under a temporary name where
    /// `placement` puts it, the hidden folder made when it is not there
    /// yet, and nothing renamed. A batch stages every frame's before it
    /// commits any; [`Self::drop_other`] follows each commit.
    pub fn stage_in(&self, raw: &Path, placement: Placement) -> Result<Staged> {
        self.writable()?;
        let path = Self::path_in(raw, placement);
        let shoot = (placement == Placement::Folder)
            .then(|| path.parent())
            .flatten()
            .map(|folder| folder.parent().unwrap_or(Path::new("")));
        if let Some(shoot) = shoot {
            Self::folder_made_once(shoot)?;
        }
        let text = self.to_json();
        checked::say_long(&path, text.len());
        let mut staged = match Staged::write(&path, text.as_bytes()) {
            // The folder went since this run made it: made again, once.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && shoot.is_some() => {
                let shoot = shoot.expect("just asked");
                FOLDERS_MADE
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(shoot);
                Self::folder_made_once(shoot)?;
                Staged::write(&path, text.as_bytes())?
            }
            staged => staged?,
        };
        staged.bytes = Some(Bytes::of(text.as_bytes()));
        Ok(staged)
    }

    /// [`Self::folder_under`] `shoot`, once a run: a save after the
    /// first into a folder asks the disk nothing for it. Over a share
    /// the making was a round trip or two of every save, a tenth of one
    /// in a catalog import's write. A folder unhidden by hand goes
    /// hidden again at the next run's first save there, not at the next
    /// save; one removed since is made again when the write misses it
    /// ([`Self::stage_in`]).
    fn folder_made_once(shoot: &Path) -> std::io::Result<()> {
        let made = FOLDERS_MADE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(shoot);
        if !made {
            Self::folder_under(shoot)?;
            FOLDERS_MADE
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(shoot.to_path_buf());
        }
        Ok(())
    }

    /// The copy in the place `placement` does not name removed, after a
    /// save to the one it does: superseded either way (see
    /// [`Self::save_unchecked`]). A failure is said and not returned.
    ///
    /// A copy this build may not write over is kept whatever the save
    /// decided ([`must_keep`]): a newer build's, or one that will not
    /// read, is somebody's data (§724).
    pub fn drop_other(raw: &Path, placement: Placement) {
        let other = Self::path_in(raw, placement.other());
        if !other.exists() || Self::set_aside_if_broken(&other) {
            return;
        }
        if Self::must_keep(&other) {
            log::warn!(
                "{}: a newer greycard's, or one that will not open: kept",
                other.display()
            );
            return;
        }
        if let Err(e) = std::fs::remove_file(&other) {
            log::warn!("{}: superseded but not removed: {e}", other.display());
        }
    }

    /// What a save does to the struct before the file is written: the
    /// save count up by one, every state given its id, and this save's
    /// revision made at `stamp`, the meta's fields that changed stamped
    /// with it. For a save whose file is written elsewhere, on another
    /// thread or to another place ([`Self::write_to`]): the editor's
    /// write to an archive's copy (§233).
    pub fn advance(&mut self, stamp: &sync::Stamp) {
        self.saved = self.saved.saturating_add(1);
        self.fill_ids();
        self.revise(stamp);
    }

    /// The sidecar as it is written: pretty-printed JSON, a list of
    /// numbers kept on one line ([`crate::layout`]). Only the file
    /// takes this form; an edit's own JSON, which keys develop, does
    /// not.
    pub fn to_json(&self) -> String {
        crate::layout::lay_out(&serde_json::to_string(self).expect("a sidecar serializes"))
    }

    /// Write the sidecar as it is to `path`, through a temporary file
    /// beside it, with no new revision and nothing stamped: the same
    /// file again in another place, a copy of one frame on an archive
    /// (§233). [`Self::save_unchecked`] is the save; this is only the write.
    pub fn write_to(&self, path: &Path) -> Result<()> {
        self.write_text_to(path).map(drop)
    }

    /// [`Self::write_to`], the file written then the one this sidecar
    /// knows: for a copy's sidecar written over the frame's own, which
    /// the frame's next save asks the disk about.
    pub fn write_to_known(&mut self, path: &Path) -> Result<()> {
        let (bytes, stat) = self.write_text_to(path)?;
        self.remember_written(stat, bytes);
        Ok(())
    }

    /// The write, and what was written: its bytes, and the file as a
    /// stat of it found it before the rename.
    fn write_text_to(&self, path: &Path) -> Result<(Bytes, Option<FileStat>)> {
        self.writable()?;
        // A copy's hidden folder may not be there yet: the archive's
        // shoot was copied before the folder was, or made by another
        // tool. Made and hidden as a save makes its own.
        if under_folder(path)
            && let Some(shoot) = path.parent().and_then(Path::parent)
        {
            Self::folder_under(shoot)?;
        }
        let text = self.to_json();
        checked::say_long(path, text.len());
        let staged = Staged::write(path, text.as_bytes())?;
        let stat = staged.stat().ok();
        staged.commit()?;
        Ok((Bytes::of(text.as_bytes()), stat))
    }

    /// Whether `raw` has a sidecar in the place `placement` does not
    /// name: one a [`Sidecar::settle`] would move or remove.
    pub fn misplaced(raw: &Path, placement: Placement) -> bool {
        Self::path_in(raw, placement.other()).exists()
    }

    /// Put `raw`'s sidecar where `placement` says, without reading or
    /// rewriting it: the move a folder asks for by name when the
    /// setting has flipped, rather than waiting for each frame's next
    /// save. The copy in the other place is renamed into this one
    /// when it is the one [`Sidecar::find`] would pick — by
    /// [`Sidecar::saved`], falling back to mtime the same way — and
    /// removed when it is not, since a save would have superseded it
    /// the same way. The hidden folder is made, and hidden, first.
    pub fn settle(raw: &Path, placement: Placement) -> std::io::Result<Settled> {
        let (here, other) = (
            Self::path_in(raw, placement),
            Self::path_in(raw, placement.other()),
        );
        // One that will not parse is set aside first, out of the way
        // (§724).
        if here.exists() && other.exists() {
            Self::set_aside_if_broken(&here);
            Self::set_aside_if_broken(&other);
        }
        if !other.exists() {
            return Ok(Settled::InPlace);
        }
        // With a copy in each place, one would be moved over or
        // removed: neither, when either is a newer build's (§724). One
        // alone is only renamed, nothing lost.
        if here.exists() && (Self::must_keep(&here) || Self::must_keep(&other)) {
            log::warn!(
                "{}: a newer greycard's sidecar is beside it; both left where they are",
                raw.display()
            );
            return Ok(Settled::Kept);
        }
        if Self::find(raw).as_deref() == Some(other.as_path()) {
            if placement == Placement::Folder {
                let shoot = raw.parent().unwrap_or(Path::new(""));
                Self::folder_under(shoot)?;
            }
            greycard_core::fs::rename_into_place(&other, &here)?;
            Ok(Settled::Moved)
        } else {
            std::fs::remove_file(&other)?;
            Ok(Settled::Dropped)
        }
    }
}

/// What [`Sidecar::settle`] did with a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settled {
    /// Nothing was in the other place.
    InPlace,
    /// The copy in the other place, the one read, was renamed into
    /// this one.
    Moved,
    /// The copy in the other place was the older of two and was
    /// removed; the one read was already in place.
    Dropped,
    /// One of the two is a newer build's, or will not open (§724): both
    /// left where they were.
    Kept,
}

/// Whether the file at `path` says a floor past this build's schema
/// ([`Floors`]): a newer build's, read-only here. Read from its head
/// alone: every build that writes floors writes them first, so a file
/// that does not start with them was written before there were any,
/// and is no newer build's.
fn by_newer_build(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 256];
    let Ok(n) = greycard_core::fs::open_regular(path).and_then(|mut f| f.read(&mut head)) else {
        return false;
    };
    let head = String::from_utf8_lossy(&head[..n]);
    let Some(rest) = head.trim_start().strip_prefix('{') else {
        return false;
    };
    let Some(rest) = rest.trim_start().strip_prefix("\"floors\"") else {
        return false;
    };
    let Some(close) = rest.find('}') else {
        return false;
    };
    let Some(open) = rest.find('{').filter(|o| *o < close) else {
        return false;
    };
    serde_json::from_str::<serde_json::Value>(&rest[open..=close])
        .ok()
        .map(|v| Floors::read(&v))
        .is_some_and(|f| f.read > Floors::KNOWN || f.write > Floors::KNOWN)
}

/// What a copy of a frame's sidecar is to this build, for whether it
/// may be removed, moved over, or written over (§724).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyIs {
    /// One this build reads and writes.
    Ours,
    /// A newer build's (its floors past ours, or states this build
    /// cannot read), or one that will not open: left as it is.
    Kept,
    /// One that will not parse, with no floors past ours: set aside as
    /// `<name>.bad` ([`set_aside`]), its bytes kept, so it stops
    /// standing in the way.
    Broken,
}

impl Sidecar {
    /// What the copy at `path` is to this build ([`CopyIs`]), read now,
    /// never remembered: every caller removes or renames on it, and a
    /// file can change under the same length and time. A head that shows
    /// floors past ours is a newer build's whatever follows (one cut off
    /// mid-sync too), and costs no whole read.
    pub fn copy_is(path: &Path) -> CopyIs {
        if by_newer_build(path) {
            return CopyIs::Kept;
        }
        Self::copy_is_read(path)
    }

    fn copy_is_read(path: &Path) -> CopyIs {
        let Ok(bytes) = Self::bytes_at(path) else {
            return CopyIs::Kept;
        };
        match Self::read_as_file(path) {
            Ok(s) if s.read_only() => CopyIs::Kept,
            Ok(_) => CopyIs::Ours,
            Err(_) => match serde_json::from_slice::<serde_json::Value>(&bytes) {
                Ok(v)
                    if v.get("floors")
                        .map(Floors::read)
                        .is_some_and(|f| f.read > Floors::KNOWN || f.write > Floors::KNOWN) =>
                {
                    CopyIs::Kept
                }
                _ => CopyIs::Broken,
            },
        }
    }

    /// Whether the sidecar at `path` is one this build may not write
    /// over, move over, or remove (§724): [`CopyIs::Kept`].
    pub fn must_keep(path: &Path) -> bool {
        Self::copy_is(path) == CopyIs::Kept
    }

    /// The copy at `path` set aside as `<name>.bad` when it is
    /// [`CopyIs::Broken`], said in the log; true when it was.
    pub fn set_aside_if_broken(path: &Path) -> bool {
        if !path.exists() || Self::copy_is(path) != CopyIs::Broken {
            return false;
        }
        match checked::set_aside(path) {
            Ok(to) => {
                log::warn!(
                    "{}: will not read; set aside as {}",
                    path.display(),
                    to.display()
                );
                true
            }
            Err(e) => {
                log::warn!("{}: will not read, and not set aside: {e}", path.display());
                false
            }
        }
    }
}

/// A folder's names as one listing found them, for
/// [`Sidecar::surely_none_in`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Listing {
    Names(Vec<std::ffi::OsString>),
    /// The folder is not there.
    Missing,
    /// It would not list, or a name in it would not read.
    Failed,
}

impl Listing {
    /// `folder` listed now, keeping only the names that hold `.gcd`
    /// (without regard to ASCII case on Windows and macOS) or start as a
    /// staged write's, which a long name's cut may leave without it
    /// ([`staged_start`]): every name that can stand for a sidecar does
    /// one or the other, so a large folder's raws are dropped once here,
    /// not matched against each frame.
    pub fn of(folder: &Path) -> Self {
        let holds_gcd = |n: &std::ffi::OsStr| {
            let n = n.as_encoded_bytes();
            n.starts_with(STAGED.as_bytes())
                || n.windows(EXTENSION.len())
                    .any(|w| same(w, EXTENSION.as_bytes()))
        };
        match std::fs::read_dir(folder) {
            Ok(entries) => entries
                .filter_map(|e| match e {
                    Ok(e) => holds_gcd(&e.file_name()).then(|| Ok(e.file_name())),
                    Err(e) => Some(Err(e)),
                })
                .collect::<std::io::Result<Vec<_>>>()
                .map_or(Listing::Failed, Listing::Names),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Listing::Missing,
            Err(_) => Listing::Failed,
        }
    }
}

/// What every sidecar's name ends with.
const EXTENSION: &str = ".gcd";

/// The names that stand for a frame's sidecar in a folder's listing,
/// made once for every entry they are matched against.
struct Names {
    /// The `.gcd`'s own name.
    name: String,
    /// The starts of a name that is a write of it on its way, or a
    /// placeholder standing in for it.
    starts: [String; 5],
}

impl Names {
    /// What follows the `.gcd`'s name in a write's temporary file.
    const AFTER: [&str; 5] = [".part", ".partial", ".tmp", ".download", ".!sync"];

    fn of(raw: &Path) -> Option<Self> {
        let name = Sidecar::path_for(raw).file_name()?.to_str()?.to_string();
        Some(Names {
            starts: [
                staged_start(&name),
                format!(".{name}."),
                format!(".syncthing.{name}"),
                format!("~syncthing~{name}"),
                format!(".unison.{name}"),
            ],
            name,
        })
    }

    /// Whether the entry `other` is the `.gcd` itself, or a write of it
    /// on its way ([`Self::on_its_way`]).
    fn stands_for(&self, other: &std::ffi::OsStr) -> bool {
        let other = other.as_encoded_bytes();
        same(other, self.name.as_bytes()) || self.on_its_way(other)
    }

    /// Whether the entry `other` is a write of the `.gcd` on its way, or a
    /// placeholder standing in for it, by its name: our own staged write
    /// (`.~<name>.<pid>-<n>.tmp`, [`Staged::write`]); `.<name>.*` (ours
    /// in 0.14 and before, which a temporary left by an older build or
    /// another machine may still have; rsync's in
    /// place of it, `.<name>.XXXXXX`, without `--partial-dir` or
    /// `--temp-dir`; Nextcloud's `.<name>.~XXXX`; an iCloud placeholder,
    /// `.<name>.icloud`), Syncthing's (`.syncthing.<name>.tmp`, and
    /// `~syncthing~<name>.tmp` on Windows), Unison's (`.unison.<name>.*`),
    /// and `<name>` followed by `.part`, `.partial`, `.tmp`, `.download`, or
    /// `.!sync` (Resilio). Without regard to ASCII case on Windows and
    /// macOS.
    fn on_its_way(&self, other: &[u8]) -> bool {
        let starts = |p: &str| other.len() >= p.len() && same(&other[..p.len()], p.as_bytes());
        self.starts.iter().any(|p| starts(p))
            || (starts(&self.name)
                && Self::AFTER
                    .iter()
                    .any(|a| same(&other[self.name.len()..], a.as_bytes())))
    }
}

/// Whether two names are the same, as this platform's folders compare
/// them: without regard to ASCII case on Windows and macOS.
fn same(a: &[u8], b: &[u8]) -> bool {
    if cfg!(any(windows, target_os = "macos")) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

/// Replace the file at `path` with `bytes`, whole: written and synced
/// under a temporary name beside it, then renamed over it
/// ([`Staged`]). A crash leaves the old file or the new one, never an
/// empty one, and a failure leaves the old one and no temporary file.
/// The sidecars are written so, and every other file whose loss would
/// lose the user something. A link at `path` is replaced by the file;
/// [`rewrite_synced`] writes through one.
pub fn replace_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    Staged::write(path, bytes)?.commit()
}

/// [`replace_synced`] for a file the user may have linked elsewhere or
/// closed to others: a link at `path` stays, and the file it leads to
/// is the one replaced, by one with its permissions. A link that leads
/// nowhere is replaced.
pub fn rewrite_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let staged = Staged::write(&path, bytes)?;
    if let Ok(old) = std::fs::metadata(&path) {
        std::fs::set_permissions(staged.temp(), old.permissions())?;
    }
    staged.commit()
}

/// A file written whole and synced under a temporary name beside the
/// one it is to replace, and not yet renamed over it: the first half
/// of [`replace_synced`], for a batch that writes and syncs every file
/// before it renames any. Dropped uncommitted, the temporary file goes.
#[derive(Debug)]
pub struct Staged {
    temp: PathBuf,
    path: PathBuf,
    done: bool,
    /// The length and hash of what was written, when it is a sidecar's
    /// ([`Sidecar::stage_in`]): what the sidecar knows of its file once
    /// this is in place.
    bytes: Option<Bytes>,
}

impl Staged {
    /// `bytes` written to a temporary file beside `path` and synced
    /// ([`write_synced`]). The temporary name is this write's own, so
    /// two writes to one path at once (a write given up and going on
    /// alone, and the next one) never share a file and rename a torn
    /// one into place.
    pub fn write(path: &Path, bytes: &[u8]) -> std::io::Result<Self> {
        static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let temp = path.with_file_name(staged_name(&name, std::process::id(), n));
        write_synced(&temp, bytes).map_err(|(step, e)| {
            log::warn!("{}", failed_words(step, &temp, path, &e));
            e
        })?;
        Ok(Self {
            temp,
            path: path.to_path_buf(),
            done: false,
            bytes: None,
        })
    }

    /// The length and hash of the sidecar this writes, when it is one's.
    pub fn bytes(&self) -> Option<Bytes> {
        self.bytes
    }

    /// The file this writes, as a stat of the temporary one finds it,
    /// under the name it replaces: what the file is once renamed, since a
    /// rename over another file keeps the inode and the mtime (POSIX
    /// `rename`, and on Windows `MoveFileEx`, which keeps the last write
    /// time; there is no inode there).
    pub fn stat(&self) -> std::io::Result<FileStat> {
        Ok(FileStat::from_meta(&self.path, &self.temp.metadata()?))
    }

    /// The file this replaces.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The temporary file, until it is renamed.
    pub fn temp(&self) -> &Path {
        &self.temp
    }

    /// Rename the temporary file over the one it replaces, waiting out
    /// a moment's hold on it ([`greycard_core::fs::rename_into_place`]).
    /// On a failure the old file is as it was and the temporary one
    /// goes.
    pub fn commit(self) -> std::io::Result<()> {
        self.commit_while(|| true).map(drop)
    }

    /// [`Self::commit`] while `still` holds, asked before each try
    /// ([`greycard_core::fs::rename_into_place_while`]). False once it
    /// does not: the file there stays, and the temporary one goes.
    pub fn commit_while(mut self, still: impl FnMut() -> bool) -> std::io::Result<bool> {
        self.done = greycard_core::fs::rename_into_place_while(&self.temp, &self.path, still)
            .inspect_err(|e| {
                log::warn!("{}", failed_words(Step::Rename, &self.temp, &self.path, e))
            })?;
        Ok(self.done)
    }

    /// [`Self::commit`] onto a name nothing is at: an error of kind
    /// `AlreadyExists` when a file came there first, which stays as it
    /// is ([`crate::rename_noreplace`]), and the temporary one goes.
    pub fn commit_new(mut self) -> std::io::Result<()> {
        let renamed = greycard_core::fs::when_let_go(
            || crate::rename_noreplace(&self.temp, &self.path).map(drop),
            &self.path,
        );
        greycard_core::kept::forget(&self.temp);
        greycard_core::kept::forget(&self.path);
        if let Err(e) = &renamed
            && e.kind() != std::io::ErrorKind::AlreadyExists
        {
            log::warn!("{}", failed_words(Step::Rename, &self.temp, &self.path, e));
        }
        self.done = renamed.is_ok();
        renamed
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if !self.done {
            let _ = std::fs::remove_file(&self.temp);
        }
    }
}

#[cfg(feature = "testing")]
thread_local! {
    static SYNCED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many writes [`write_synced`] has made on this thread: a test's
/// proof that a file went through it.
#[cfg(feature = "testing")]
pub fn synced_writes() -> u64 {
    SYNCED.with(std::cell::Cell::get)
}

#[cfg(any(test, feature = "testing"))]
thread_local! {
    static FAIL_NEXT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Have this thread's next [`write_synced`] stop half way with a full
/// disk's error: a test's failed write, the same on every system and
/// for every user, where a read-only folder is not. True when the last
/// one asked for was still waiting, so no write came.
#[cfg(any(test, feature = "testing"))]
pub fn fail_next_write(fail: bool) -> bool {
    FAIL_NEXT.replace(fail)
}

/// The start of a staged write's temporary name, before the name of the
/// file it replaces: hidden by its dot on unix, and never `._`, which is
/// an AppleDouble name a Mac's SMB client and Samba's `veto files =
/// /._*/` treat as no file of ours (a raw named `_DSC1234.NEF`). The
/// import's, the backup's, and a move's temporaries start with it too
/// (the editor's `import::temporary_ending`).
pub const STAGED: &str = ".~";

/// The temporary name a staged write of the file named `name` takes:
/// `.~<name>.<pid>-<n>.tmp`, this process's `n`th.
fn staged_name(name: &str, pid: u32, n: u64) -> String {
    format!("{}{pid}-{n}.tmp", staged_start(name))
}

/// [`staged_name`] up to the process: `.~<name>.`, the name cut where
/// the whole would be past the 255 bytes a file name may have, so a file
/// whose own name just fits can still be written.
fn staged_start(name: &str) -> String {
    const MOST: usize = 255 - ".~.4294967295-18446744073709551615.tmp".len();
    let mut end = name.len().min(MOST);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    format!("{STAGED}{}.", &name[..end])
}

/// The name of the file a staged write named `temp` was to replace, by
/// [`staged_name`]; none for any other name. For a folder whose
/// leftovers, a killed process's, are cleared.
pub fn staged_for(temp: &str) -> Option<&str> {
    let (name, tag) = temp
        .strip_prefix(STAGED)?
        .strip_suffix(".tmp")?
        .rsplit_once('.')?;
    let (pid, n) = tag.split_once('-')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    (digits(pid) && digits(n)).then_some(name)
}

/// A step of a staged write, as the log names the one that failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Create,
    Write,
    Flush,
    Rename,
}

impl std::fmt::Display for Step {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Step::Create => "create",
            Step::Write => "write",
            Step::Flush => "flush",
            Step::Rename => "rename",
        })
    }
}

/// The log's line for a staged write of `target` that failed at `step`
/// on its temporary file `temp`: both paths, the error, and the OS's own
/// code for it.
fn failed_words(step: Step, temp: &Path, target: &Path, e: &std::io::Error) -> String {
    let code = e
        .raw_os_error()
        .map_or_else(|| "none".to_string(), |c| c.to_string());
    format!(
        "{}: not saved, the {step} step failed on {}: {e} (OS code {code}, {:?})",
        target.display(),
        temp.display(),
        e.kind()
    )
}

/// Write `bytes` to a new file at `path` and wait until they are on
/// the disk: the temporary half of a write renamed into place, which
/// must be whole before it takes the old file's name, or a crash
/// before the filesystem flushes could keep the rename and lose the
/// data. The contents are what must land (`sync_data`); the directory
/// entry goes with the rename. A volume that refuses the full flush,
/// as network shares on macOS do, gets the plain one
/// ([`greycard_core::fs::sync_file`]); any other failure is the
/// write's, and the file is removed.
/// The error comes with the step that failed: the file's create, the
/// write, or the flush.
fn write_synced(path: &Path, bytes: &[u8]) -> std::result::Result<(), (Step, std::io::Error)> {
    use std::io::Write;
    #[cfg(feature = "testing")]
    SYNCED.with(|n| n.set(n.get() + 1));
    let mut f = std::fs::File::create(path).map_err(|e| (Step::Create, e))?;
    #[cfg(any(test, feature = "testing"))]
    let cut = FAIL_NEXT.take().then_some(bytes.len() / 2);
    #[cfg(not(any(test, feature = "testing")))]
    let cut: Option<usize> = None;
    let written = f
        .write_all(&bytes[..cut.unwrap_or(bytes.len())])
        .and_then(|()| match cut {
            Some(_) => Err(std::io::ErrorKind::StorageFull.into()),
            None => Ok(()),
        })
        .map_err(|e| (Step::Write, e))
        .and_then(|()| greycard_core::fs::sync_file(&f, path, false).map_err(|e| (Step::Flush, e)));
    drop(f);
    if written.is_err() {
        let _ = std::fs::remove_file(path);
    }
    written
}

/// The shoots whose hidden folder this run has made, or found made
/// ([`Sidecar::folder_made_once`]).
static FOLDERS_MADE: std::sync::Mutex<std::collections::BTreeSet<PathBuf>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

/// Mark a folder hidden where a leading dot does not do it. Windows
/// keeps that in a file attribute rather than in the name, and the
/// attribute set is written whole, so the ones the folder has are
/// read first and kept. Nothing to do elsewhere.
fn hide_folder(dir: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_HIDDEN, GetFileAttributesW, INVALID_FILE_ATTRIBUTES, SetFileAttributesW,
        };
        let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: `wide` is a null-terminated UTF-16 path that outlives
        // both calls, which read it and nothing else.
        unsafe {
            let have = GetFileAttributesW(wide.as_ptr());
            if have == INVALID_FILE_ATTRIBUTES {
                return Err(std::io::Error::last_os_error());
            }
            if have & FILE_ATTRIBUTE_HIDDEN == 0
                && SetFileAttributesW(wide.as_ptr(), have | FILE_ATTRIBUTE_HIDDEN) == 0
            {
                return Err(std::io::Error::last_os_error());
            }
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = dir;
        Ok(())
    }
}

mod checked;
#[cfg(feature = "testing")]
pub use checked::changed_reads;
pub use checked::{
    Asides, Bytes, Checked, FileStat, NotSaved, OnDisk, Saved, aside_at, asides_among, asides_of,
};

/// A sidecar as serde alone reads `json`, with no migration, no show,
/// and no start: for a test of what the derive itself does.
#[cfg(test)]
pub(crate) fn plain(json: &str) -> serde_json::Result<Sidecar> {
    Sidecar::deserialize(&mut serde_json::Deserializer::from_str(json))
}

/// [`plain`] of JSON already parsed.
#[cfg(test)]
pub(crate) fn plain_value(value: serde_json::Value) -> serde_json::Result<Sidecar> {
    Sidecar::deserialize(value)
}

#[cfg(test)]
mod census;
#[cfg(test)]
mod checked_matrix;
#[cfg(test)]
mod checked_tests;
#[cfg(test)]
mod floors_tests;
#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod location_tests;
#[cfg(test)]
mod nine_tests;
#[cfg(test)]
mod parent_tests;
#[cfg(test)]
pub(crate) mod placed_tests;
#[cfg(test)]
mod start_tests;
#[cfg(test)]
mod v012_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::scratch;
    use crate::{Adjustment, Snapshot, geometry, preset};

    /// Windows' errors for a drive or a share that went, which std calls
    /// "not found", are not a file not there; its plain one is, and the
    /// same numbers elsewhere are other errors.
    #[test]
    fn a_share_gone_is_not_a_file_not_there() {
        use std::io::ErrorKind::NotFound;
        for code in [15, 53, 67] {
            assert!(!not_there(NotFound, Some(code), true), "{code}");
        }
        assert!(not_there(NotFound, Some(2), true));
        assert!(not_there(NotFound, Some(2), false));
        assert!(not_there(NotFound, None, true));
    }

    /// A staged write's temporary name is hidden and never AppleDouble's
    /// `._`, a name starting with `_` included; this build's and the one
    /// before it both read as a write on its way.
    #[test]
    fn a_staged_name_is_never_apple_double_s() {
        for raw in ["_DSC1234.NEF", "IMG_0001.CR3", "_", ".hidden.CR3"] {
            let name = format!("{raw}.gcd");
            let temp = staged_name(&name, 4242, 7);
            assert!(temp.starts_with('.'), "{temp}");
            assert!(!temp.starts_with("._"), "{temp}");
            let names = Names::of(Path::new(raw)).unwrap();
            assert!(names.on_its_way(temp.as_bytes()), "{temp}");
            let old = format!(".{name}.4242-7.tmp");
            assert!(names.on_its_way(old.as_bytes()), "{old}");
        }
        // A real write takes the name.
        let dir = scratch("staged-name");
        let path = dir.join("_DSC1234.NEF.gcd");
        let staged = Staged::write(&path, b"{}").unwrap();
        let temp = staged
            .temp()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert!(temp.starts_with(".~_DSC1234.NEF.gcd."), "{temp}");
        staged.commit().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"{}");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A name just inside a file system's limit still has a temporary
    /// one, cut at a character, which reads as a write on its way; and a
    /// temporary name says what it was to replace.
    #[test]
    fn a_long_name_is_staged_and_a_staged_name_read_back() {
        let dir = scratch("staged-long");
        for name in [
            format!("{}.cube", "x".repeat(250)),
            format!("{}.cube", "\u{e9}".repeat(125)),
        ] {
            assert_eq!(name.len(), 255);
            assert!(staged_name(&name, u32::MAX, u64::MAX).len() <= 255);
            let path = dir.join(&name);
            replace_synced(&path, b"one").unwrap();
            replace_synced(&path, b"two").unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), b"two");
        }
        let raw = format!("{}.CR3", "y".repeat(240));
        let temp = staged_name(&format!("{raw}.gcd"), 1, 0);
        let names = Names::of(Path::new(&raw)).unwrap();
        assert!(names.on_its_way(temp.as_bytes()));
        // And by the folder's listing, though the cut took its `.gcd`.
        assert!(!temp.contains(EXTENSION), "{temp}");
        let raw = dir.join(raw);
        std::fs::write(&raw, b"raw").unwrap();
        assert!(Sidecar::surely_none(&raw));
        std::fs::write(dir.join(&temp), b"").unwrap();
        assert!(!Sidecar::surely_none(&raw), "a write on its way");

        assert_eq!(staged_for(&staged_name("a.json", 42, 7)), Some("a.json"));
        for other in [
            "a.json",
            ".~a.json.tmp",
            ".~a.json.42.tmp",
            ".~a.json.42-x.tmp",
            ".~a.json.42-7.part",
            ".a.json.42-7.tmp",
        ] {
            assert_eq!(staged_for(other), None, "{other}");
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A write that stops half way leaves the old file whole and no
    /// temporary one, by either writer.
    #[test]
    fn a_write_cut_short_leaves_the_old_file() {
        let dir = scratch("staged-cut");
        let path = dir.join("a.json");
        replace_synced(&path, b"the old").unwrap();
        for write in [replace_synced, rewrite_synced] {
            fail_next_write(true);
            let e = write(&path, b"the new").unwrap_err();
            assert_eq!(e.kind(), std::io::ErrorKind::StorageFull);
            assert_eq!(std::fs::read(&path).unwrap(), b"the old");
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        }
        rewrite_synced(&path, b"the new").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"the new");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Writers at once: every read finds one of them whole, and so does
    /// the end.
    #[test]
    fn writers_at_once_never_mix() {
        let dir = scratch("staged-race");
        let path = dir.join("a.json");
        let whole = |b: &[u8]| b.len() == 4096 && b.iter().all(|x| *x == b[0]);
        replace_synced(&path, &[b'0'; 4096]).unwrap();
        std::thread::scope(|s| {
            for w in *b"12" {
                let path = &path;
                s.spawn(move || {
                    for _ in 0..20 {
                        replace_synced(path, &[w; 4096]).unwrap();
                    }
                });
            }
            for _ in 0..50 {
                // On Windows a read may meet the rename, and is refused.
                if let Ok(b) = std::fs::read(&path) {
                    assert!(whole(&b));
                }
            }
        });
        assert!(whole(&std::fs::read(&path).unwrap()));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A linked file: [`rewrite_synced`] writes where the link leads,
    /// with that file's permissions, and the link stays;
    /// [`replace_synced`] puts a file in the link's place, and what it
    /// led to is untouched.
    #[cfg(unix)]
    #[test]
    fn a_link_is_written_through_or_replaced() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("staged-link");
        let away = dir.join("away");
        std::fs::create_dir_all(&away).unwrap();
        let (real, link) = (away.join("real.json"), dir.join("a.json"));
        std::fs::write(&real, b"old").unwrap();
        std::fs::set_permissions(&real, PermissionsExt::from_mode(0o600)).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        rewrite_synced(&link, b"new").unwrap();
        assert!(link.is_symlink());
        assert_eq!(std::fs::read(&real).unwrap(), b"new");
        let mode = real.metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        replace_synced(&link, b"mine").unwrap();
        assert!(!link.is_symlink());
        assert_eq!(std::fs::read(&link).unwrap(), b"mine");
        assert_eq!(std::fs::read(&real).unwrap(), b"new");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Where there is no file to write through to: a link that leads
    /// nowhere is replaced, a relative one is followed from its own
    /// folder, and a loop, a folder, and a folder not there leave what
    /// was there, with no temporary file.
    #[cfg(unix)]
    #[test]
    fn links_and_folders_in_the_way_of_a_rewrite() {
        use std::os::unix::fs::symlink;
        let dir = scratch("staged-odd");
        let away = dir.join("away");
        std::fs::create_dir_all(&away).unwrap();
        let count = |d: &Path| std::fs::read_dir(d).unwrap().count();

        let relative = dir.join("relative.json");
        std::fs::write(away.join("real.json"), b"old").unwrap();
        symlink("away/real.json", &relative).unwrap();
        rewrite_synced(&relative, b"new").unwrap();
        assert!(relative.is_symlink());
        assert_eq!(std::fs::read(away.join("real.json")).unwrap(), b"new");
        assert_eq!(count(&away), 1);

        let nowhere = dir.join("nowhere.json");
        symlink(away.join("gone").join("x.json"), &nowhere).unwrap();
        rewrite_synced(&nowhere, b"new").unwrap();
        assert!(!nowhere.is_symlink());
        assert_eq!(std::fs::read(&nowhere).unwrap(), b"new");

        // A loop leads nowhere too.
        let (a, b) = (dir.join("a.json"), dir.join("b.json"));
        symlink(&a, &b).unwrap();
        symlink(&b, &a).unwrap();
        rewrite_synced(&a, b"new").unwrap();
        assert_eq!(std::fs::read(&b).unwrap(), b"new");

        let before = count(&dir);
        let to_folder = dir.join("folder.json");
        symlink(&away, &to_folder).unwrap();
        assert!(rewrite_synced(&to_folder, b"new").is_err());
        assert!(rewrite_synced(&away, b"new").is_err());
        assert!(rewrite_synced(&dir.join("none").join("a.json"), b"new").is_err());
        assert!(to_folder.is_symlink() && away.is_dir());
        assert_eq!((count(&dir), count(&away)), (before + 1, 1));
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A staged write that fails says which step, on which files, with
    /// the OS's code; the error itself is as it was.
    #[test]
    fn a_failed_staged_write_names_its_step_and_paths() {
        let dir = scratch("staged-failed");
        let gone = dir.join("gone").join("a.CR3.gcd");
        let temp = gone.with_file_name(staged_name("a.CR3.gcd", 1, 0));
        let (step, e) = write_synced(&temp, b"{}").unwrap_err();
        assert_eq!(step, Step::Create);
        assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
        let said = failed_words(step, &temp, &gone, &e);
        assert!(
            said.starts_with(&format!(
                "{}: not saved, the create step failed on {}: ",
                gone.display(),
                temp.display()
            )),
            "{said}"
        );
        let code = e.raw_os_error().unwrap();
        assert!(
            said.contains(&format!("(OS code {code}, NotFound)")),
            "{said}"
        );
        let err = Staged::write(&gone, b"{}").unwrap_err();
        assert_eq!(
            err.to_string(),
            e.to_string(),
            "the error's words as they were"
        );
        // A rename over a folder that holds a file fails at the rename.
        let target = dir.join("b.CR3.gcd");
        std::fs::create_dir_all(target.join("inside")).unwrap();
        // Onto a name taken since: the file there stays, and only it.
        let taken = target.with_file_name("taken");
        let staged = Staged::write(&taken, b"ours").unwrap();
        let temp = staged.temp().to_path_buf();
        std::fs::write(&taken, b"theirs").unwrap();
        let e = staged.commit_new().unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&taken).unwrap(), b"theirs");
        assert!(!temp.exists());
        std::fs::remove_file(&taken).unwrap();

        let staged = Staged::write(&target, b"{}").unwrap();
        let temp = staged.temp().to_path_buf();
        let e = staged.commit().unwrap_err();
        let said = failed_words(Step::Rename, &temp, &target, &e);
        assert!(said.contains("the rename step failed on"), "{said}");
        assert!(!temp.exists(), "the temporary goes");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A sidecar deleted beside a frame that answers is surely none; a
    /// frame that does not answer, a sidecar in either place, a write of
    /// one on its way, or a place that is no folder is not.
    #[test]
    fn surely_none_tells_a_deleted_sidecar_from_one_out_of_reach() {
        let dir = scratch("surely-none");
        let raw = dir.join("IMG_0001.CR3");
        assert!(!Sidecar::surely_none(&raw), "no frame to answer");
        std::fs::write(&raw, b"raw").unwrap();
        assert!(Sidecar::surely_none(&raw), "nothing beside it");
        for placement in [Placement::Beside, Placement::Folder] {
            let path = Sidecar::path_in(&raw, placement);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, b"{}").unwrap();
            assert!(!Sidecar::surely_none(&raw), "{}", path.display());
            std::fs::remove_file(&path).unwrap();
        }
        assert!(Sidecar::surely_none(&raw), "an empty hidden folder");
        let name = "IMG_0001.CR3.gcd";
        for writing in [
            staged_name(name, 4242, 0),
            format!(".{name}.4242-0.tmp"),
            format!(".{name}.a1B2c3"),
            format!(".{name}.~1f2e"),
            format!(".{name}.icloud"),
            format!(".syncthing.{name}.tmp"),
            format!("~syncthing~{name}.tmp"),
            format!(".unison.{name}.1a2b.unison.tmp"),
            format!("{name}.part"),
            format!("{name}.partial"),
            format!("{name}.tmp"),
            format!("{name}.download"),
            format!("{name}.!sync"),
        ] {
            for folder in [dir.to_path_buf(), dir.join(SIDECAR_FOLDER)] {
                let at = folder.join(&writing);
                std::fs::write(&at, b"").unwrap();
                assert!(!Sidecar::surely_none(&raw), "{}", at.display());
                std::fs::remove_file(&at).unwrap();
            }
        }
        // Kept copies and the sidecars of other frames are no write.
        for stray in [
            format!("{name}.other"),
            format!("{name}.1.bad"),
            "IMG_0002.CR3.gcd".to_string(),
            ".IMG_0002.CR3.gcd.4242-0.tmp".to_string(),
            staged_name("IMG_0002.CR3.gcd", 4242, 0),
        ] {
            std::fs::write(dir.join(stray), b"").unwrap();
        }
        assert!(Sidecar::surely_none(&raw), "strays only");
        // The listing keeps only names holding `.gcd`, in any case where
        // folders ignore it, and staged writes.
        std::fs::write(dir.join("IMG_0003.CR3"), b"").unwrap();
        std::fs::write(dir.join("IMG_0004.CR3.GCD"), b"").unwrap();
        let Listing::Names(kept) = Listing::of(&dir) else {
            panic!("a listing");
        };
        assert!(
            !kept
                .iter()
                .any(|n| n == "IMG_0003.CR3" || n == "IMG_0001.CR3")
        );
        assert_eq!(
            kept.iter().any(|n| n == "IMG_0004.CR3.GCD"),
            cfg!(any(windows, target_os = "macos"))
        );
        assert!(kept.iter().any(|n| n == "IMG_0002.CR3.gcd"));
        // A stat's stale "not found" while a listing holds the name, and
        // a name of another case where folders ignore it.
        let stale = |beside: &[&str], hidden: &[&str]| {
            let names = |n: &[&str]| Listing::Names(n.iter().map(Into::into).collect());
            Sidecar::surely_none_in(&raw, &names(beside), &names(hidden))
        };
        assert!(stale(&[], &[]));
        assert!(!stale(&[name], &[]), "the name beside");
        assert!(!stale(&[], &[name]), "the name in the hidden folder");
        let upper = name.to_ascii_uppercase();
        let syncing = format!(".SYNCTHING.{upper}.TMP");
        let ignored = cfg!(any(windows, target_os = "macos"));
        assert_eq!(stale(&[upper.as_str()], &[]), !ignored, "{upper}");
        assert_eq!(stale(&[syncing.as_str()], &[]), !ignored, "{syncing}");
        // A frame's folder that would not list, or a hidden one.
        let names = Listing::Names(Vec::new());
        assert!(!Sidecar::surely_none_in(&raw, &Listing::Failed, &names));
        assert!(!Sidecar::surely_none_in(&raw, &Listing::Missing, &names));
        assert!(!Sidecar::surely_none_in(&raw, &names, &Listing::Failed));
        assert!(Sidecar::surely_none_in(&raw, &names, &Listing::Missing));
        // The hidden folder's place is a file: not "not found".
        std::fs::remove_dir(dir.join(SIDECAR_FOLDER)).unwrap();
        std::fs::write(dir.join(SIDECAR_FOLDER), b"").unwrap();
        #[cfg(unix)]
        assert!(!Sidecar::surely_none(&raw), "a place that is no folder");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_sidecar_with_the_old_tone_curve_switch_off_still_reads() {
        // The curve had a switch once; a file saved with it off keeps
        // its sliders and loses only the switch, which is gone.
        let old = r#"{"version": 3, "light": {"exposure": 0.5,
            "tone": {"enabled": false, "contrast": 1.2, "shadows": 0.3}}}"#;
        let e = Edit::from_json(old).unwrap();
        assert_eq!(e.light.exposure, 0.5);
        assert_eq!(e.light.tone.contrast, 1.2);
        assert_eq!(e.light.tone.shadows, 0.3);
        let written: serde_json::Value = serde_json::from_str(&e.to_json()).unwrap();
        let tone = written["light"]["tone"].as_object().unwrap();
        assert!(!tone.contains_key("enabled"), "{tone:?}");
        assert!(tone.contains_key("contrast"));

        // The same through a sidecar on disk, current and history.
        let dir = scratch("old-tone-switch");
        let raw = dir.join("IMG_0001.CR3");
        std::fs::write(
            Sidecar::path_for(&raw),
            format!(r#"{{"current": {old}, "history": [{old}]}}"#),
        )
        .unwrap();
        let sidecar = Sidecar::load_as_file(&raw).unwrap().unwrap();
        assert_eq!(sidecar.current, e);
        greycard_core::testing::remove_dir_retry(&dir);

        // And through a preset.
        let preset = format!(r#"{{"name": "Old", "sections": ["light"], "edit": {old}}}"#);
        let p = preset::Preset::from_json(&preset).unwrap();
        assert_eq!(p.edit.light.tone, e.light.tone);
    }

    /// A write that goes through is whole; one that cannot begin
    /// leaves nothing behind. The flush's fallback is
    /// `greycard_core::fs`'s, tested there.
    #[test]
    fn a_synced_write_is_whole_or_absent() {
        let dir = scratch("synced");
        let path = dir.join("a.json");
        write_synced(&path, b"{}").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"{}");
        // One that cannot begin leaves nothing behind.
        let nowhere = dir.join("no such folder").join("b.json");
        assert!(write_synced(&nowhere, b"{}").is_err());
        assert!(!nowhere.exists());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    fn set_modified(path: &Path, secs: u64) {
        let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
        std::fs::File::options()
            .write(true)
            .open(path)
            .expect("the file opens")
            .set_modified(t)
            .expect("the time is set");
    }

    #[test]
    fn the_sidecar_has_one_name_in_two_places() {
        let raw = Path::new("/shoot/IMG_0001.CR3");
        assert_eq!(
            Sidecar::path_in(raw, Placement::Beside),
            Path::new("/shoot/IMG_0001.CR3.gcd")
        );
        assert_eq!(
            Sidecar::path_in(raw, Placement::Beside),
            Sidecar::path_for(raw)
        );
        assert_eq!(
            Sidecar::path_in(raw, Placement::Folder),
            Path::new("/shoot/.greycard/IMG_0001.CR3.gcd")
        );
        // A bare name has a folder too: the current one.
        assert_eq!(
            Sidecar::path_in(Path::new("IMG_0001.CR3"), Placement::Folder),
            Path::new(".greycard/IMG_0001.CR3.gcd")
        );
    }

    #[test]
    fn find_reads_both_places_and_takes_the_newer() {
        let dir = scratch("find");
        let raw = dir.join("IMG_0001.CR3");
        std::fs::write(&raw, b"raw").unwrap();
        assert_eq!(Sidecar::find(&raw), None);

        let beside = Sidecar::path_in(&raw, Placement::Beside);
        let under = Sidecar::path_in(&raw, Placement::Folder);
        std::fs::write(&beside, b"{}").unwrap();
        assert_eq!(Sidecar::find(&raw), Some(beside.clone()));

        std::fs::remove_file(&beside).unwrap();
        std::fs::create_dir_all(under.parent().unwrap()).unwrap();
        std::fs::write(&under, b"{}").unwrap();
        assert_eq!(Sidecar::find(&raw), Some(under.clone()));

        // Both there, neither with a `saved` count (both read as 0,
        // an equal tie): mtime decides, the one written last,
        // whichever place it is in.
        std::fs::write(&beside, b"{}").unwrap();
        set_modified(&beside, 1_000_000_000);
        set_modified(&under, 2_000_000_000);
        assert_eq!(Sidecar::find(&raw), Some(under.clone()));
        set_modified(&beside, 3_000_000_000);
        assert_eq!(Sidecar::find(&raw), Some(beside.clone()));
        // A tie is beside: the older rule.
        set_modified(&under, 3_000_000_000);
        assert_eq!(Sidecar::find(&raw), Some(beside));
    }

    #[test]
    fn saving_three_times_counts_three() {
        let dir = scratch("counter");
        let raw = dir.join("IMG_0001.CR3");
        std::fs::write(&raw, b"raw").unwrap();
        let mut sidecar = Sidecar::default();
        for n in 0..3 {
            let mut e = Edit::default();
            e.light.exposure = n as f32;
            sidecar.record(e);
            sidecar.save(&raw).unwrap();
        }
        assert_eq!(sidecar.saved, 3);
        assert_eq!(Sidecar::load_as_file(&raw).unwrap().unwrap().saved, 3);
    }

    #[test]
    fn find_prefers_the_higher_count_over_a_newer_mtime() {
        let dir = scratch("count-over-mtime");
        let raw = dir.join("IMG_0001.CR3");
        std::fs::write(&raw, b"raw").unwrap();
        let (beside, under) = (
            Sidecar::path_in(&raw, Placement::Beside),
            Sidecar::path_in(&raw, Placement::Folder),
        );
        std::fs::create_dir_all(under.parent().unwrap()).unwrap();
        // The beside copy has the higher count but the older mtime —
        // a copy tool or a restore could produce exactly this. It
        // still wins: the count says it is the later save.
        std::fs::write(&beside, r#"{"saved":5}"#).unwrap();
        std::fs::write(&under, r#"{"saved":2}"#).unwrap();
        set_modified(&beside, 1_000_000_000);
        set_modified(&under, 2_000_000_000);
        assert_eq!(Sidecar::find(&raw), Some(beside));
    }

    /// Two copies in two places altogether, a frame's here and its
    /// copy's on an archive, by the same rule.
    #[test]
    fn two_copies_compare_by_count_then_mtime() {
        use std::cmp::Ordering;
        let dir = scratch("compare-copies");
        let (a, b) = (dir.join("a.gcd"), dir.join("b.gcd"));
        std::fs::write(&a, r#"{"saved":5}"#).unwrap();
        std::fs::write(&b, r#"{"saved":2}"#).unwrap();
        set_modified(&a, 1_000_000_000);
        set_modified(&b, 2_000_000_000);
        assert_eq!(Sidecar::compare_copies(&a, &b), Ordering::Greater);
        assert_eq!(Sidecar::compare_copies(&b, &a), Ordering::Less);
        // One uncounted: the mtime decides.
        std::fs::write(&a, r#"{}"#).unwrap();
        set_modified(&a, 1_000_000_000);
        assert_eq!(Sidecar::compare_copies(&a, &b), Ordering::Less);
        // Equal counts and times: no telling them apart.
        std::fs::write(&a, r#"{"saved":2}"#).unwrap();
        set_modified(&a, 2_000_000_000);
        assert_eq!(Sidecar::compare_copies(&a, &b), Ordering::Equal);
    }

    #[test]
    fn find_falls_back_to_mtime_when_counts_are_equal() {
        let dir = scratch("count-tie");
        let raw = dir.join("IMG_0001.CR3");
        std::fs::write(&raw, b"raw").unwrap();
        let (beside, under) = (
            Sidecar::path_in(&raw, Placement::Beside),
            Sidecar::path_in(&raw, Placement::Folder),
        );
        std::fs::create_dir_all(under.parent().unwrap()).unwrap();
        // Equal, non-zero counts: not before the field existed, a
        // genuine tie (a `settle` that renamed rather than wrote,
        // for instance). mtime is what is left to decide with.
        std::fs::write(&beside, r#"{"saved":4}"#).unwrap();
        std::fs::write(&under, r#"{"saved":4}"#).unwrap();
        set_modified(&beside, 1_000_000_000);
        set_modified(&under, 2_000_000_000);
        assert_eq!(Sidecar::find(&raw), Some(under.clone()));
        set_modified(&beside, 3_000_000_000);
        assert_eq!(Sidecar::find(&raw), Some(beside));
    }

    #[test]
    fn a_sidecar_without_the_saved_field_loads_as_zero() {
        let dir = scratch("no-field");
        let raw = dir.join("IMG_0001.CR3");
        std::fs::write(&raw, b"raw").unwrap();
        let beside = Sidecar::path_in(&raw, Placement::Beside);
        // What this build's own sidecars looked like before this
        // field existed, and what an older build still writes.
        std::fs::write(&beside, r#"{"current":{"version":4}}"#).unwrap();
        let loaded = Sidecar::load_as_file(&raw).unwrap().unwrap();
        assert_eq!(loaded.saved, 0);
    }

    #[test]
    fn a_saved_field_that_will_not_parse_costs_that_field_and_nothing_else() {
        let dir = scratch("bad-saved");
        let raw = dir.join("IMG_0001.CR3");
        std::fs::write(&raw, b"raw").unwrap();
        let beside = Sidecar::path_in(&raw, Placement::Beside);
        // `saved` is read loosely, the way `turn`, `meta` and `xmp`
        // are: a value that is not a plain non-negative integer must
        // cost only this field, not the whole sidecar, the way
        // `"turn":"x"` already does not fail a load.
        std::fs::write(
            &beside,
            r#"{"current":{"version":4,"light":{"exposure":2.0}},"saved":-1}"#,
        )
        .unwrap();
        let loaded = Sidecar::load_as_file(&raw).unwrap().unwrap();
        assert_eq!(loaded.saved, 0);
        assert_eq!(
            loaded.current.light.exposure, 2.0,
            "the edit beside the bad field survives"
        );
    }

    #[test]
    fn find_treats_an_uncounted_copy_as_mtime_only_however_high_the_other_counts() {
        let dir = scratch("uncounted");
        let raw = dir.join("IMG_0001.CR3");
        std::fs::write(&raw, b"raw").unwrap();
        let (beside, under) = (
            Sidecar::path_in(&raw, Placement::Beside),
            Sidecar::path_in(&raw, Placement::Folder),
        );
        std::fs::create_dir_all(under.parent().unwrap()).unwrap();
        // The shape that loses an edit under a plain "higher count
        // wins" rule: this build saved under the folder three times
        // (`saved: 3`); 0.1.1, which does not know the field and
        // reads beside only, then starts from the default and saves
        // beside with no `saved` key at all and a newer mtime. The
        // beside copy is not "uncounted and behind" — it is the
        // sidecar with the actual latest edit — so mtime, not the
        // counter, must decide.
        std::fs::write(&under, r#"{"saved":3}"#).unwrap();
        set_modified(&under, 1_000_000_000);
        std::fs::write(&beside, r#"{"current":{"version":4}}"#).unwrap();
        set_modified(&beside, 2_000_000_000);
        assert_eq!(Sidecar::find(&raw), Some(beside));
    }

    #[test]
    fn settle_agrees_with_find_when_the_count_beats_mtime() {
        let dir = scratch("settle-count");
        let raw = dir.join("IMG_0001.CR3");
        std::fs::write(&raw, b"raw").unwrap();
        let (beside, under) = (
            Sidecar::path_in(&raw, Placement::Beside),
            Sidecar::path_in(&raw, Placement::Folder),
        );
        std::fs::create_dir_all(under.parent().unwrap()).unwrap();
        // Same shape as `find_prefers_the_higher_count_over_a_newer_mtime`:
        // the beside copy is the higher count but the older mtime.
        std::fs::write(&beside, r#"{"saved":5}"#).unwrap();
        std::fs::write(&under, r#"{"saved":2}"#).unwrap();
        set_modified(&beside, 1_000_000_000);
        set_modified(&under, 2_000_000_000);

        assert_eq!(Sidecar::find(&raw), Some(beside.clone()));
        // Settling into `Folder` should keep the copy `find` picked,
        // beside, and drop the other: they must never disagree.
        assert_eq!(
            Sidecar::settle(&raw, Placement::Folder).unwrap(),
            Settled::Moved
        );
        assert!(under.exists());
        assert!(!beside.exists());
        assert_eq!(std::fs::read_to_string(&under).unwrap(), r#"{"saved":5}"#);
    }

    /// The hidden folder is made by a run's first save into it and not
    /// asked for after; removed since, it is made again by the save
    /// that misses it, each time it goes.
    #[test]
    fn a_hidden_folder_removed_since_its_first_save_is_made_again() {
        let dir = scratch("folder-removed");
        let (a, b) = (dir.join("IMG_0001.CR3"), dir.join("IMG_0002.CR3"));
        for raw in [&a, &b] {
            std::fs::write(raw, b"raw").unwrap();
        }
        let mut first = Sidecar::default();
        let mut e = Edit::default();
        e.light.exposure = 1.0;
        first.record(e);
        first.save_unchecked(&a, Placement::Folder).unwrap();
        let folder = dir.join(SIDECAR_FOLDER);
        for raw in [&b, &a] {
            greycard_core::testing::remove_dir_retry(&folder);
            let mut next = first.clone();
            next.save_unchecked(raw, Placement::Folder).unwrap();
            assert!(Sidecar::path_in(raw, Placement::Folder).exists());
            assert_eq!(Sidecar::load_as_file(raw).unwrap().unwrap(), next);
        }
        // The temporaries are gone with the renames.
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
    }

    #[test]
    fn a_sidecar_under_the_folder_loads_and_saves() {
        let dir = scratch("folder");
        let raw = dir.join("IMG_0001.CR3");
        std::fs::write(&raw, b"raw").unwrap();
        let mut sidecar = Sidecar::default();
        let mut e = Edit::default();
        e.light.exposure = 1.0;
        sidecar.record(e);

        // Saved under the folder: the folder is made, nothing lands
        // beside the raw, and a load finds it without being told.
        sidecar.save_unchecked(&raw, Placement::Folder).unwrap();
        let under = dir.join(SIDECAR_FOLDER).join("IMG_0001.CR3.gcd");
        assert!(under.exists(), "{}", under.display());
        assert!(!Sidecar::path_for(&raw).exists());
        // The write's temporary is gone with the rename.
        assert!(
            std::fs::read_dir(dir.join(SIDECAR_FOLDER))
                .unwrap()
                .all(|e| e.unwrap().path().extension() != Some(std::ffi::OsStr::new("tmp")))
        );
        assert_eq!(Sidecar::load_as_file(&raw).unwrap().unwrap(), sidecar);

        // Saved beside afterwards: the folder's copy is superseded
        // and goes, so the frame has one sidecar, and it loads.
        let mut later = sidecar.clone();
        let mut e = Edit::default();
        e.light.exposure = 2.0;
        later.record(e);
        later.save(&raw).unwrap();
        assert!(!under.exists(), "the folder's copy is superseded");
        assert!(Sidecar::path_for(&raw).exists());
        assert_eq!(Sidecar::load_as_file(&raw).unwrap().unwrap(), later);

        // And back under the folder: the beside copy goes the same way.
        later.save_unchecked(&raw, Placement::Folder).unwrap();
        assert!(under.exists());
        assert!(
            !Sidecar::path_for(&raw).exists(),
            "the beside copy is superseded"
        );
        assert_eq!(Sidecar::load_as_file(&raw).unwrap().unwrap(), later);
    }

    #[test]
    fn a_write_into_a_missing_hidden_folder_makes_it() {
        let dir = scratch("write-into-folder");
        let raw = dir.join("IMG_0001.CR3");
        std::fs::write(&raw, b"raw").unwrap();
        let mut sidecar = Sidecar::default();
        let mut e = Edit::default();
        e.light.exposure = 1.0;
        sidecar.record(e);

        // A copy's sidecar written under a folder that is not there:
        // the folder is made, and the file lands.
        let under = Sidecar::path_in(&raw, Placement::Folder);
        assert!(!under.parent().unwrap().exists());
        sidecar.write_to(&under).unwrap();
        assert_eq!(Sidecar::read_as_file(&under).unwrap(), sidecar);

        // Beside, the shoot folder is what there is; nothing made.
        let beside = Sidecar::path_in(&raw, Placement::Beside);
        sidecar.write_to(&beside).unwrap();
        assert_eq!(Sidecar::read_as_file(&beside).unwrap(), sidecar);
    }

    #[test]
    fn settle_moves_the_newer_copy_and_drops_the_stale_one() {
        let dir = scratch("settle");
        let (a, b, c, d) = (
            dir.join("A.CR3"),
            dir.join("B.CR3"),
            dir.join("C.CR3"),
            dir.join("D.CR3"),
        );
        // Each a sidecar that reads, told apart by a key no build reads.
        let place = |raw: &Path, placement, text: &str| {
            let path = Sidecar::path_in(raw, placement);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, format!(r#"{{"told": "{text}"}}"#)).unwrap();
            path
        };
        // A beside only; B under the folder only; C in both, the one
        // beside newer; D with none.
        place(&a, Placement::Beside, "a");
        place(&b, Placement::Folder, "b");
        let c_beside = place(&c, Placement::Beside, "c new");
        let c_under = place(&c, Placement::Folder, "c old");
        set_modified(&c_under, 1_000_000_000);
        set_modified(&c_beside, 2_000_000_000);

        let to = Placement::Folder;
        assert!(Sidecar::misplaced(&a, to));
        assert!(!Sidecar::misplaced(&b, to));
        assert!(Sidecar::misplaced(&c, to));
        assert!(!Sidecar::misplaced(&d, to));

        assert_eq!(Sidecar::settle(&a, to).unwrap(), Settled::Moved);
        assert_eq!(Sidecar::settle(&b, to).unwrap(), Settled::InPlace);
        assert_eq!(Sidecar::settle(&c, to).unwrap(), Settled::Moved);
        assert_eq!(Sidecar::settle(&d, to).unwrap(), Settled::InPlace);

        let read = |raw: &Path, placement| {
            let text = std::fs::read_to_string(Sidecar::path_in(raw, placement)).ok()?;
            let v: serde_json::Value = serde_json::from_str(&text).unwrap();
            Some(v["told"].as_str().unwrap().to_string())
        };
        assert_eq!(read(&a, to).as_deref(), Some("a"));
        assert_eq!(read(&a, Placement::Beside), None);
        assert_eq!(read(&b, to).as_deref(), Some("b"));
        // The newer copy won, over the one that was in place.
        assert_eq!(read(&c, to).as_deref(), Some("c new"));
        assert_eq!(read(&c, Placement::Beside), None);
        assert!(!Sidecar::path_in(&d, to).exists());

        // And back: a stale copy in the other place is dropped, not
        // moved over the one that is read.
        let stale = place(&a, Placement::Beside, "a stale");
        set_modified(&stale, 1_000_000_000);
        assert_eq!(Sidecar::settle(&a, to).unwrap(), Settled::Dropped);
        assert_eq!(read(&a, to).as_deref(), Some("a"));
        assert!(!stale.exists());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn the_sidecar_keeps_history_and_survives_a_round_trip() {
        let dir = std::env::temp_dir().join(format!("greycard-edit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let raw = dir.join("IMG_0001.CR3");
        assert!(Sidecar::load_as_file(&raw).unwrap().is_none());
        let mut sidecar = Sidecar::default();
        let mut e = Edit::default();
        e.light.exposure = 1.0;
        assert!(sidecar.record(e.clone()));
        assert!(!sidecar.record(e.clone())); // the same again is not a new state
        e.light.exposure = 2.0;
        sidecar.record(e.clone());
        assert_eq!(sidecar.history.len(), 2);
        sidecar.save(&raw).unwrap();
        assert!(Sidecar::path_for(&raw).ends_with("IMG_0001.CR3.gcd"));
        let back = Sidecar::load_as_file(&raw).unwrap().unwrap();
        assert_eq!(back, sidecar);
        assert_eq!(back.current.light.exposure, 2.0);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn the_sidecar_carries_the_meta_beside_the_edit_and_the_history_leaves_it_alone() {
        use meta::{Flag, Label};
        let dir = std::env::temp_dir().join(format!("greycard-meta-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let raw = dir.join("IMG_0002.CR3");
        let mut sidecar = Sidecar::default();
        // An edit, then a rating: the rating is not a state.
        let mut e = Edit::default();
        e.light.exposure = 1.0;
        assert!(sidecar.record(e.clone()));
        let states = sidecar.states();
        sidecar.meta.set_rating(4);
        sidecar.meta.flag = Flag::Pick;
        sidecar.meta.label = Label::Green;
        sidecar.meta.add_keyword("harbor");
        sidecar.meta.title = "Low tide".into();
        assert_eq!(sidecar.states(), states);
        assert!(!sidecar.history.is_empty());
        sidecar.save(&raw).unwrap();
        let back = Sidecar::load_as_file(&raw).unwrap().unwrap();
        assert_eq!(back, sidecar);
        assert_eq!(back.meta.rating, 4);
        assert_eq!(back.meta.flag, Flag::Pick);
        assert_eq!(back.meta.label, Label::Green);
        assert_eq!(back.meta.keywords, ["harbor"]);
        assert_eq!(back.meta.title, "Low tide");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The caption and the location ride in the meta as the title does:
    /// saved and read back, each stamped in `meta_at` under its own key,
    /// and never a state of the edit.
    #[test]
    fn the_caption_and_the_location_round_trip_beside_the_edit() {
        use meta::Text;
        let dir = std::env::temp_dir().join(format!("greycard-location-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let raw = dir.join("IMG_0003.CR3");
        let mut sidecar = Sidecar::default();
        let mut e = Edit::default();
        e.light.exposure = 0.5;
        assert!(sidecar.record(e));
        sidecar.save(&raw).unwrap();
        let states = sidecar.states();
        let history = sidecar.history.len();
        let caption = "Boats & nets at <dusk>, \"the\" last;\nsecond line: 港の夕暮れ";
        for (field, text) in [
            (Text::Caption, caption),
            (Text::Sublocation, "Bryggen"),
            (Text::City, "Bergen"),
            (Text::State, "Vestland"),
            (Text::Country, "Norway"),
        ] {
            sidecar.meta.set_text(field, text);
        }
        assert_eq!(sidecar.states(), states, "no state");
        assert_eq!(sidecar.history.len(), history, "no step");
        sidecar.save(&raw).unwrap();
        let back = Sidecar::load_as_file(&raw).unwrap().unwrap();
        assert_eq!(back.meta, sidecar.meta);
        assert_eq!(back.meta.caption, caption);
        assert_eq!(back.meta.text(Text::State), "Vestland");
        for set in [
            &back.meta_at.caption,
            &back.meta_at.sublocation,
            &back.meta_at.city,
            &back.meta_at.state,
            &back.meta_at.country,
        ] {
            assert!(!set.rev.is_empty(), "stamped by the save: {set:?}");
        }
        assert!(back.meta_at.title.is_unset(), "the title was never set");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_meta_that_says_nothing_is_not_written_and_a_bad_one_costs_no_edit() {
        // A developed frame nobody has rated: no meta block at all.
        let mut sidecar = Sidecar::default();
        {
            let mut e = sidecar.current().clone();
            e.light.exposure = 1.0;
            sidecar.record(e);
        }
        let json = serde_json::to_string(&sidecar).unwrap();
        assert!(!json.contains("meta"), "{json}");
        assert_eq!(crate::sidecar::plain(&json).unwrap(), sidecar);
        sidecar.meta.set_rating(1);
        assert!(serde_json::to_string(&sidecar).unwrap().contains("meta"));

        // A meta this build cannot read at all does not take the edit
        // and the history down with it: that would open the frame as
        // a fresh one and let the next slider write over both.
        let json = r#"{"current":{"version":3,"light":{"exposure":0.5}},"meta":"picked"}"#;
        let back: Sidecar = crate::sidecar::plain(json).unwrap();
        assert_eq!(back.current.light.exposure, 0.5);
        assert!(back.meta.is_empty());
        // Nor does one field of it: a label from a later build leaves
        // the rating, and the edit, where they are.
        let json = r#"{"current":{"version":3,"light":{"exposure":0.5}},
                       "meta":{"rating":3,"label":"grey"}}"#;
        let back: Sidecar = crate::sidecar::plain(json).unwrap();
        assert_eq!(back.current.light.exposure, 0.5);
        assert_eq!(back.meta.rating, 3);
        assert_eq!(back.meta.label, meta::Label::None);
    }

    #[test]
    fn undo_after_a_rating_takes_back_the_edit_and_not_the_rating() {
        let mut sidecar = Sidecar::default();
        let mut e = Edit::default();
        e.light.exposure = 1.0;
        sidecar.record(e.clone());
        sidecar.meta.set_rating(3);
        e.light.exposure = 2.0;
        sidecar.record(e);
        sidecar.meta.set_rating(5);
        assert!(sidecar.undo());
        assert_eq!(sidecar.current.light.exposure, 1.0);
        assert_eq!(sidecar.meta.rating, 5);
        assert!(sidecar.undo());
        assert_eq!(sidecar.current, Edit::default());
        assert_eq!(sidecar.meta.rating, 5);
        // And a redo, and a snapshot restored, leave it where it is.
        assert!(sidecar.redo());
        assert_eq!(sidecar.meta.rating, 5);
        sidecar.take_snapshot("one", 0);
        assert!(sidecar.undo());
        assert!(sidecar.restore_snapshot(0));
        assert_eq!(sidecar.meta.rating, 5);
    }

    #[test]
    fn the_turn_round_trips_beside_the_edit_and_is_absent_at_none() {
        let dir = std::env::temp_dir().join(format!("greycard-turn-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let raw = dir.join("IMG_0002.CR3");
        let mut sidecar = Sidecar::default();
        {
            let mut e = sidecar.current().clone();
            e.light.exposure = 0.25;
            sidecar.record(e);
        }

        // Nothing to say: no field in the file at all, so a sidecar
        // written before the turn existed and one written now for an
        // unturned frame are the same bytes.
        let json = serde_json::to_string(&sidecar).unwrap();
        assert!(!json.contains(r#""turn":"#), "{json}");

        sidecar.turn_by(-1, Some(1.5));
        assert_eq!(sidecar.turn, 3);
        sidecar.save(&raw).unwrap();
        let back = Sidecar::load_as_file(&raw).unwrap().unwrap();
        assert_eq!(back.turn, 3);
        assert_eq!(back.current.light.exposure, 0.25);
        greycard_core::testing::remove_dir_retry(&dir);

        // Four turns are none, and the field goes again.
        let mut sidecar = Sidecar::default();
        for _ in 0..4 {
            sidecar.turn_by(1, Some(1.5));
        }
        assert_eq!(sidecar.turn, 0);
        assert!(
            !serde_json::to_string(&sidecar)
                .unwrap()
                .contains(r#""turn":"#)
        );

        // A turn is no part of an edit: a preset made from this one
        // cannot carry it onto the next frame.
        let mut sidecar = Sidecar::default();
        sidecar.turn_by(1, Some(1.5));
        assert!(!sidecar.current.to_json().contains(r#""turn":"#));
    }

    #[test]
    fn a_turn_this_build_cannot_read_is_no_turn_and_costs_no_edit() {
        // Loose, as the meta is (§117): a word, a number past three,
        // a list. None of them takes the edit down with it.
        for value in ["\"left\"", "[1]", "null", "-2", "true", "1.5"] {
            let json = format!(
                r#"{{"current":{{"version":3,"light":{{"exposure":0.5}}}},"turn":{value}}}"#
            );
            let back: Sidecar = crate::sidecar::plain(&json).unwrap();
            assert_eq!(back.turn, 0, "{value}");
            assert_eq!(back.current.light.exposure, 0.5, "{value}");
        }
        // A turn past three is the turn it comes to, not a refusal.
        let back: Sidecar = crate::sidecar::plain(r#"{"turn":6}"#).unwrap();
        assert_eq!(back.turn, 2);
        let back: Sidecar = crate::sidecar::plain(r#"{"turn":7}"#).unwrap();
        assert_eq!(back.turn, 3);
    }

    #[test]
    fn undo_after_a_turn_takes_back_the_edit_and_not_the_turn() {
        let mut sidecar = Sidecar::default();
        // A crop on the state that undo will hand back: every state
        // has to mean the same pixels as the current one, or undo
        // puts a pre-turn rectangle onto a turned frame.
        sidecar.current.geometry.crop = Some(geometry::Crop {
            x: 0.0,
            y: 0.0,
            w: 0.5,
            h: 0.5,
        });
        let mut edit = sidecar.current.clone();
        edit.light.exposure = 1.0;
        sidecar.record(edit);
        sidecar.turn_by(1, Some(1.5));
        assert!(sidecar.undo());
        assert_eq!(sidecar.current.light.exposure, 0.0);
        assert_eq!(sidecar.turn, 1, "the frame is still the way up it was");
        assert_eq!(
            sidecar.current.geometry.crop,
            Some(geometry::Crop {
                x: 0.5,
                y: 0.0,
                w: 0.5,
                h: 0.5
            }),
            "the state undo handed back is the turned frame's"
        );
        // And a snapshot restored leaves it alone too.
        sidecar.take_snapshot("before", 0);
        sidecar.turn_by(1, Some(1.5));
        let mut later = Edit::default();
        later.light.exposure = 2.0;
        sidecar.record(later);
        assert!(sidecar.restore_snapshot(0));
        assert_eq!(sidecar.current.light.exposure, 0.0);
        assert_eq!(sidecar.turn, 2);
    }

    /// A mask and a repair patch cover the same pixels through every
    /// turn, on a landscape frame and on a portrait one, and in every
    /// state the sidecar holds. Positions are in units of the
    /// picture's *width*, both ways, so leaving them alone would
    /// slide them down the frame and change their size.
    #[test]
    fn a_mask_and_a_patch_cover_the_same_pixels_through_a_turn() {
        use mask::{Component, Mask, Shape};
        use retouch::{Method, Patch};

        // The reference: a pixel of a `w` by `h` picture, turned `q`
        // quarters clockwise about the picture, and the size it is
        // then in.
        fn turn_pixel(p: (f32, f32), w: f32, h: f32, q: i32) -> ((f32, f32), (f32, f32)) {
            let (mut p, mut w, mut h) = (p, w, h);
            for _ in 0..q.rem_euclid(4) {
                p = (h - p.1, p.0);
                std::mem::swap(&mut w, &mut h);
            }
            (p, (w, h))
        }

        let face = [0.48, 0.42];
        let spot = [0.31, 0.77];
        let make = || {
            let mut edit = Edit::default();
            edit.adjustments.push(Adjustment {
                id: 1,
                name: "Face".into(),
                mask: Mask {
                    components: vec![Component {
                        shape: Shape::Radial {
                            center: face,
                            radius: [0.12, 0.09],
                            angle: 20.0,
                            feather: 0.5,
                        },
                        ..Component::default()
                    }],
                    ..Mask::default()
                },
                ..Adjustment::default()
            });
            edit.retouch.patches.push(Patch {
                id: 1,
                method: Method::Heal,
                points: vec![spot],
                radius: 0.02,
                source: Some([0.05, -0.03]),
                ..Patch::default()
            });
            edit
        };

        for (w, h) in [(6000.0f32, 4000.0f32), (4000.0f32, 6000.0f32)] {
            for q in 1..4i32 {
                let mut sidecar = Sidecar {
                    line: Line::of(make(), 0).unwrap(),
                    ..Sidecar::default()
                };
                // One state behind it, one undone in front of it and
                // one kept by name: every state `edits_mut` covers
                // has to land on the same pixels.
                sidecar.history.push(make().into());
                sidecar.redo.push(make().into());
                sidecar.snapshots.push(Snapshot::new("before", 0, make()));
                sidecar.frame_known(w / h);
                sidecar.turn_by(q, None);

                let (_, (nw, _)) = turn_pixel((0.0, 0.0), w, h, q);
                let want = |p: [f32; 2]| {
                    let (px, _) = turn_pixel((p[0] * w, p[1] * w), w, h, q);
                    [px.0 / nw, px.1 / nw]
                };
                let (wanted_face, wanted_spot) = (want(face), want(spot));
                let scale = w / nw;

                for edit in std::iter::once(&sidecar.current)
                    .chain(sidecar.history.iter().map(|s| &s.edit))
                    .chain(sidecar.redo.iter().map(|s| &s.edit))
                    .chain(sidecar.snapshots.iter().map(|s| &s.edit))
                {
                    let Shape::Radial {
                        center,
                        radius,
                        angle,
                        ..
                    } = &edit.adjustments[0].mask.components[0].shape
                    else {
                        panic!("the shape is still a radial");
                    };
                    assert!(
                        (center[0] - wanted_face[0]).abs() < 1e-4
                            && (center[1] - wanted_face[1]).abs() < 1e-4,
                        "{w}x{h} + {q}: {center:?} vs {wanted_face:?}"
                    );
                    assert!(
                        (radius[0] - 0.12 * scale).abs() < 1e-4
                            && (radius[1] - 0.09 * scale).abs() < 1e-4,
                        "{w}x{h} + {q}: {radius:?}"
                    );
                    // The ellipse turns with the picture: the angle
                    // grows clockwise on the screen, as `Shape::at`
                    // reads it, and stays within a half turn either
                    // way of level.
                    let wanted = {
                        let a = (20.0 + 90.0 * q as f32).rem_euclid(360.0);
                        if a > 180.0 { a - 360.0 } else { a }
                    };
                    assert!(
                        (angle - wanted).abs() < 1e-4,
                        "{w}x{h} + {q}: {angle} vs {wanted}"
                    );
                    let patch = &edit.retouch.patches[0];
                    assert!(
                        (patch.points[0][0] - wanted_spot[0]).abs() < 1e-4
                            && (patch.points[0][1] - wanted_spot[1]).abs() < 1e-4,
                        "{w}x{h} + {q}: {:?} vs {wanted_spot:?}",
                        patch.points[0]
                    );
                    assert!((patch.radius - 0.02 * scale).abs() < 1e-5);
                    // The source is an offset, so it turns without
                    // being moved: the healed pixels keep their
                    // source pixels.
                    let d = patch.source.expect("the source is kept");
                    let turned = mask::Turned::new(q, w / h).offset([0.05, -0.03]);
                    assert!((d[0] - turned[0]).abs() < 1e-5 && (d[1] - turned[1]).abs() < 1e-5);
                }
            }
        }

        // And all the way round is where it started.
        let mut sidecar = Sidecar {
            line: Line::of(make(), 0).unwrap(),
            ..Sidecar::default()
        };
        let (w, h) = (6000.0f32, 4000.0f32);
        sidecar.frame_known(w / h);
        for _ in 0..4 {
            sidecar.turn_by(1, None);
        }
        assert_eq!(sidecar.turn, 0);
        // To the bit: each turn shows the state as written again, never
        // the copy shown the turn before (§724).
        assert_eq!(sidecar.current, make());
        let Shape::Radial {
            center,
            radius,
            angle,
            ..
        } = &sidecar.current.adjustments[0].mask.components[0].shape
        else {
            panic!("a radial");
        };
        assert!((center[0] - face[0]).abs() < 1e-4 && (center[1] - face[1]).abs() < 1e-4);
        assert!((radius[0] - 0.12).abs() < 1e-5 && (radius[1] - 0.09).abs() < 1e-5);
        assert!((angle - 20.0).abs() < 1e-4);
    }

    /// A turn nothing can measure turns nothing (§724): turned, a mask
    /// placed under the turn before would wait on a shape no reader of
    /// the file has. Measured by the caller, the turn shows the mask
    /// where a turn that knew the shape all along would, keeps the state
    /// as written, and writes the shape it was made by beside it.
    #[test]
    fn a_turn_nothing_can_measure_turns_nothing() {
        use mask::{Component, Mask};
        let mut sidecar = Sidecar::default();
        sidecar.line.record_root();
        sidecar.current.geometry.crop = Some(geometry::Crop {
            x: 0.0,
            y: 0.0,
            w: 0.5,
            h: 0.5,
        });
        sidecar.current.adjustments.push(Adjustment {
            id: 1,
            mask: Mask {
                components: vec![Component::default()],
                ..Mask::default()
            },
            ..Adjustment::default()
        });
        sidecar.current.adjustments[0].mask.components[0].shape = mask::Shape::Radial {
            center: [0.3, 0.4],
            radius: [0.1, 0.05],
            angle: 10.0,
            feather: 0.5,
        };
        let written = sidecar.current.clone();
        let before = sidecar.clone();
        assert!(sidecar.turn_by(1, None).is_none());
        assert_eq!(sidecar, before, "nothing changes");
        assert_eq!(sidecar.current, written);
        assert_eq!(sidecar.written_shape(), None);

        // The picture is 1.5 wide before the turn.
        assert_eq!(
            sidecar.turn_by(1, Some(1.5)),
            Some(Some(mask::Turned::new(1, 1.5)))
        );
        assert_eq!(sidecar.turn, 1);
        assert!(!sidecar.needs_frame());
        let mut known = written.clone();
        known.turn(1, Some(mask::Turned::new(1, 1.5)));
        assert_eq!(sidecar.current, known);
        assert_eq!(
            sidecar.current.geometry.crop,
            Some(geometry::Crop {
                x: 0.5,
                y: 0.0,
                w: 0.5,
                h: 0.5
            })
        );
        assert_eq!(*sidecar.current_written(), written);
        assert_eq!(
            sidecar.written_shape(),
            Some(Measured {
                turn: 0,
                aspect: 1.5
            })
        );
        // Read back with no frame to measure, it shows the same.
        let back = Sidecar::from_json(&sidecar.to_json(), &crate::Edit::default()).unwrap();
        assert_eq!(back, sidecar);
        assert_eq!(back.current, known);
    }

    #[test]
    fn a_turn_carries_the_crop_with_the_frame() {
        let mut sidecar = Sidecar::default();
        sidecar.current.geometry.crop = Some(geometry::Crop {
            x: 0.0,
            y: 0.0,
            w: 0.5,
            h: 0.5,
        });
        sidecar.turn_by(1, Some(1.5));
        assert_eq!(
            sidecar.current.geometry.crop,
            Some(geometry::Crop {
                x: 0.5,
                y: 0.0,
                w: 0.5,
                h: 0.5
            })
        );
        assert_eq!(sidecar.current.geometry.turns, 0);
    }

    #[test]
    fn a_sidecar_can_hold_meta_with_no_edit_and_an_edit_with_no_meta() {
        // Rated before it was ever developed: the frame opens at the
        // default edit.
        let only_meta: Sidecar = crate::sidecar::plain(r#"{"meta":{"rating":2}}"#).unwrap();
        assert_eq!(only_meta.meta.rating, 2);
        assert_eq!(only_meta.current, Edit::default());
        assert!(only_meta.history.is_empty());
        // Written before there was a meta section at all.
        let only_edit: Sidecar =
            crate::sidecar::plain(r#"{"current":{"version":3,"light":{"exposure":0.5}}}"#).unwrap();
        assert_eq!(only_edit.current.light.exposure, 0.5);
        assert!(only_edit.meta.is_empty());
        // And the meta is no part of an edit: a preset or a look
        // never sees one, since the field is not on `Edit`.
        let json = Edit::default().to_json();
        assert!(!json.contains("meta"), "{json}");
    }
}

#[cfg(test)]
mod before_versions {
    use super::*;
    use crate::{VERSION, baseline};

    pub(crate) fn pinned() -> Sidecar {
        let mut s = Sidecar::default();
        let exposed = |stops: f32| {
            let mut e = Edit::default();
            e.light.exposure = stops;
            e
        };
        s.record(exposed(0.5));
        s.record_as(exposed(1.0), Some("Preset: Faded film".into()));
        s.take_snapshot("Snapshot 1", 1_700_000_100);
        s.record_export(
            &exposed(1.0),
            Exported {
                file: "/shoot/IMG_0001.jpg".into(),
                preset: Some("Web".into()),
                at: 1_700_000_200,
                fingerprint: None,
                bytes: None,
                hash: None,
            },
        );
        s.record_as(exposed(1.5), Some("Sync from IMG_0002.CR3".into()));
        s.record_export(
            &exposed(1.5),
            Exported {
                file: "/shoot/IMG_0001-1.jpg".into(),
                preset: None,
                at: 1_700_000_300,
                fingerprint: None,
                bytes: None,
                hash: None,
            },
        );
        s.meta.rating = 3;
        s.meta.keywords = vec!["harbor".into(), "dusk".into()];
        s.turn_by(1, Some(1.5));
        s.xmp = Some(xmp::Adopted {
            file: "IMG_0001.xmp".into(),
            len: 1234,
            hash: "0123456789abcdef".into(),
            // A mark from before the location was read.
            place: false,
            paths: false,
            credit: false,
            contact: false,
            unturned: None,
            said: None,
            stood: None,
        });
        s.absorbed = vec!["00112233445566778899aabbccddeeff".into()];
        s.advance(&sync::Stamp {
            at: 1_700_000_400,
            host: "desk".into(),
        });
        s.meta.title = "Harbor".into();
        s.advance(&sync::Stamp {
            at: 1_700_000_500,
            host: "laptop".into(),
        });
        s
    }

    const BEFORE_VERSIONS: &str = include_str!("../fixtures/sidecar-before-versions.gcd");

    /// The states of a line as (edit, label, exports), the current last.
    fn states(l: &Line) -> Vec<(Edit, Option<String>, Vec<Exported>)> {
        l.history
            .iter()
            .map(|h| (h.edit.clone(), h.label.clone(), h.exports.clone()))
            .chain([(
                l.current.clone(),
                l.current_label.clone(),
                l.current_exports.clone(),
            )])
            .collect()
    }

    #[test]
    fn a_schema_four_sidecar_reads_whole_and_writes_at_five() {
        let dir = std::env::temp_dir().join(format!("gc-before-versions-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("IMG_0001.CR3.gcd");
        std::fs::write(&path, BEFORE_VERSIONS).unwrap();
        let read = Sidecar::read_as_file(&path).unwrap();
        greycard_core::testing::remove_dir_retry(&dir);

        // What a build at schema 4 wrote, the same today: the states and
        // their words and records, the snapshots, the file's own facts.
        let made = pinned();
        assert!(read.edits().all(|e| e.version == VERSION));
        // Every state that develops something keeps the zero it was
        // made against; the default state takes its body's.
        let kept_zero = |mut e: Edit| {
            if !e.develops_as(&Edit::default()) {
                e.light.baseline = Some(baseline::BEFORE_BODIES);
            }
            // Made before there was a process: the first.
            e.process = 1;
            // Written whole at the sharpen's twenty and the Strength's
            // 1.5, which it keeps.
            e.sharpen.iterations = crate::Sharpen::ITERATIONS_LEFT_OUT;
            e.noise.strength = crate::Noise::STRENGTH_LEFT_OUT;
            e
        };
        let made_states: Vec<_> = states(&made.line)
            .into_iter()
            .map(|(e, l, x)| (kept_zero(e), l, x))
            .collect();
        assert_eq!(states(&read.line), made_states);
        // Their ids are made at the read, of each as this build writes
        // it: so of the edit with its zero kept.
        let mut made_snapshots = made.snapshots.clone();
        for s in &mut made_snapshots {
            s.edit = kept_zero(s.edit.clone());
            s.id = crate::line::snapshot_id(&s.written.edit(&s.edit), s.taken, 0);
        }
        assert_eq!(read.snapshots, made_snapshots);
        assert_eq!(read.last_export, made.last_export);
        assert_eq!(read.meta, made.meta);
        let raw: Sidecar = crate::sidecar::plain(BEFORE_VERSIONS).unwrap();
        assert_eq!(read.meta_at, raw.meta_at);
        assert_eq!(read.turn, made.turn);
        assert_eq!(read.xmp, made.xmp);
        assert_eq!(read.saved, made.saved);
        assert_eq!(read.revisions, raw.revisions);
        assert_eq!(read.revisions.len(), 2);
        assert_eq!(read.absorbed, made.absorbed);
        assert!(read.versions.is_empty());
        // The stored ids are kept as they were, never made again.
        let value: serde_json::Value = serde_json::from_str(BEFORE_VERSIONS).unwrap();
        assert_eq!(read.current_id.as_deref(), value["id"].as_str());
        for (h, v) in read
            .history
            .iter()
            .zip(value["history"].as_array().unwrap())
        {
            assert_eq!(h.id.as_deref(), v["id"].as_str());
        }

        // Written, every edit says the current version; read again and
        // written again, the same bytes.
        let written = read.to_json();
        assert!(written.contains(&format!("\"version\": {VERSION}")));
        assert!(!written.contains("\"version\": 4"));
        let again = Sidecar::from_json(&written, &crate::Edit::default()).unwrap();
        assert_eq!(again, read);
        assert_eq!(again.to_json(), written);
    }

    /// The file's text against `serde_json`'s pretty form of the same
    /// sidecar: the same document read back, the compact form's bytes
    /// once the whitespace is taken out, and no line a lone number.
    fn laid_out_as_pretty(s: &Sidecar) {
        let ours = s.to_json();
        let pretty = serde_json::to_string_pretty(s).unwrap();
        assert_eq!(
            Sidecar::from_json(&ours, &crate::Edit::default()).unwrap(),
            Sidecar::from_json(&pretty, &crate::Edit::default()).unwrap()
        );
        let tree = |t: &str| serde_json::from_str::<serde_json::Value>(t).unwrap();
        assert_eq!(tree(&ours), tree(&pretty));
        let squeezed: String = ours.split('\n').map(str::trim_start).collect();
        assert_eq!(
            squeezed.replace("\": ", "\":"),
            serde_json::to_string(s).unwrap()
        );
        assert!(ours.lines().count() <= pretty.lines().count());
        assert!(
            !ours
                .lines()
                .any(|l| l.trim_end_matches(',').trim().parse::<f64>().is_ok()),
            "a number on a line of its own"
        );
    }

    #[test]
    fn the_file_keeps_a_list_of_numbers_on_one_line_and_reads_the_same() {
        use crate::Adjustment;
        use crate::brush::{Op, Stroke};
        use crate::mask::{Component, Mask, Pick, Shape};
        use crate::retouch::{Method, Patch};

        // The fixture, from before versions, as read.
        let old = Sidecar::from_json(BEFORE_VERSIONS, &crate::Edit::default()).unwrap();
        laid_out_as_pretty(&old);

        let stroke = |n: usize, op| Stroke {
            points: (0..n)
                .map(|i| [0.05054598 + i as f32 * 1e-3, 0.1175683 - i as f32 * 7e-4])
                .collect(),
            radius: 0.031,
            feather: 0.5,
            flow: 1.0,
            op,
        };
        let pick = |x, positive| Pick {
            pos: [x, 0.25],
            positive,
        };
        let shapes = vec![
            Shape::Linear {
                from: [0.1, 0.2],
                to: [0.3, 0.9],
                curvature: 0.0,
            },
            Shape::Radial {
                center: [0.48, 0.42],
                radius: [0.12, 0.09],
                angle: 20.0,
                feather: 0.5,
            },
            Shape::Brush {
                strokes: vec![stroke(138, Op::Add), stroke(1, Op::Add), stroke(0, Op::Add)],
            },
            Shape::Subject { fine: false },
            Shape::Background { fine: false },
            Shape::Sky {
                picks: vec![pick(0.2, true), pick(0.7, false)],
            },
            Shape::Object {
                picks: vec![pick(0.5, true)],
                boxes: vec![[[0.1, 0.1], [0.4, 0.6]]],
                fine: true,
            },
            Shape::LUMINANCE,
        ];
        let mut edit = Edit::default();
        edit.light.exposure = 0.3;
        edit.adjustments.push(Adjustment {
            id: 1,
            name: "Every shape".into(),
            mask: Mask {
                components: shapes
                    .into_iter()
                    .map(|shape| Component {
                        shape,
                        ..Component::default()
                    })
                    .collect(),
                ..Mask::default()
            },
            ..Adjustment::default()
        });
        for (id, method, source) in [
            (1, Method::Heal, Some([0.05, -0.03])),
            (2, Method::Clone, Some([-0.1, 0.2])),
            (3, Method::Fill, None),
        ] {
            edit.retouch.patches.push(Patch {
                id,
                method,
                points: vec![[0.31, 0.77], [0.32, 0.78], [0.33, 0.8]],
                radius: 0.02,
                source,
                ..Patch::default()
            });
        }
        let mut s = old.clone();
        s.record(edit.clone());
        s.take_snapshot("Masked", 1_700_000_500);
        edit.light.exposure = 0.6;
        s.record(edit);
        s.new_version(None, None).unwrap();
        laid_out_as_pretty(&s);

        laid_out_as_pretty(&Sidecar::default());

        // A stroke's points on one line, as the compact form writes them.
        let points = serde_json::to_string(&stroke(138, Op::Add).points).unwrap();
        assert!(s.to_json().contains(&format!("\"points\": {points}")));
    }
}
