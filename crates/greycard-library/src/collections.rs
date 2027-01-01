//! Collections and smart collections on disk: frames gathered by hand
//! from anywhere in the library, and the filter bar's question kept
//! under a name.
//!
//! Neither can be rebuilt from the disk, so neither lives in the index,
//! which can be deleted and rebuilt at any time. They live in a folder
//! of their own beside it, `collections/` under the library's data
//! directory, one small file a collection: `<id>.json` for one filled
//! by hand, `<id>.smart.json` for a saved filter. The id is made at
//! random when the collection is, so a rename never moves the file and
//! two machines never make the same one; deleting a collection deletes
//! its file. Each is written through a part file renamed over it, as
//! the roots file is.
//!
//! A collection holds pictures, not paths. A reference is the frame's
//! content hash, the index's own (the first 64 KB and the size), with
//! the path it was last seen at as a hint. A reference may name a
//! version of the picture by its id in the sidecar; none is the file's
//! own. A file with a version in it is written at shape 2, which an
//! older build leaves alone; one without stays at 1.
//!
//! This is the files and their one writer, for the editor and the
//! command line alike: the editor's store, which joins a file another
//! editor changed and heals references the index found rewritten, is
//! `greycard-ui`'s `collections`, and the Lightroom import writes here
//! too.

use std::collections::{HashMap, HashSet, hash_map::Entry};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::carry::Lineage;
use crate::filter::{Facet, Saved};

/// The folder the collections are kept in, beside the library.
pub const DIR: &str = "collections";

/// What the files say their shape is: a later build that changes it
/// bumps this, and this build leaves a file of a later one alone. 2 is
/// a collection holding a version of a picture, 3 a smart collection
/// holding out a chip, 4 a smart collection with a chip of a facet the
/// builds before it did not have; a file with none of them is written
/// at 1 as before, so an older build goes on reading every file it can
/// read whole.
pub const VERSION: u32 = 4;

/// The shape of a collection that holds a version of a picture.
pub const PICTURE_VERSION: u32 = 2;

/// The shape of a smart collection whose filter holds a chip out: a
/// build that knows no held-out chips would drop them and list what
/// they hide.
pub const HELD_OUT_VERSION: u32 = 3;

/// The shape of a smart collection with a chip, on or held out, of a
/// facet that builds reading only up to shape 3 do not have
/// ([`Facet::in_first_shapes`]): they would drop the chip and list more
/// than the filter asks for. A build that reads this shape leaves alone
/// a file with a facet it does not know, so a facet added later is
/// written at this shape too and needs no new one.
pub const FACET_VERSION: u32 = 4;

/// The shape a file without a version in it is written at.
pub const PLAIN_VERSION: u32 = 1;

pub(crate) const SMART_END: &str = ".smart.json";
pub(crate) const PLAIN_END: &str = ".json";

/// One frame of a collection: the picture by its content hash, the
/// version of it, and the path it was last seen at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reference {
    pub hash: String,
    /// The path as the index keys it, as text: a hint, and what a file
    /// rewritten in place is found by.
    pub hint: String,
    /// The version's id in the sidecar, none for the file's own: left
    /// out of the file then, so a collection with no version in it is
    /// the file it always was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

/// A frame as a collection names it: its picture's hash and its
/// version, none for the file's own.
pub type Pair<'a> = (&'a str, Option<&'a str>);

/// A frame to add: its picture's hash, the path it is at, and its
/// version, none for the file's own.
pub type Frame = (String, PathBuf, Option<String>);

impl Reference {
    pub fn pair(&self) -> Pair<'_> {
        (self.hash.as_str(), self.version.as_deref())
    }

    pub fn owned_pair(&self) -> (String, Option<String>) {
        (self.hash.clone(), self.version.clone())
    }
}

/// A collection filled by hand.
#[derive(Debug, Clone, PartialEq)]
pub struct Collection {
    pub id: String,
    pub name: String,
    /// The sets it sits in, as a slash path (`Clients/2026`); empty for
    /// none.
    pub set: String,
    /// When it was made, seconds since the epoch.
    pub made: u64,
    /// The frames, in the collection's own order.
    pub refs: Vec<Reference>,
    /// Its revisions, for the copies carried beside its frames
    /// (`carry`).
    pub lineage: Lineage,
}

/// A smart collection: the filter bar's question under a name.
#[derive(Debug, Clone, PartialEq)]
pub struct Smart {
    pub id: String,
    pub name: String,
    pub set: String,
    pub made: u64,
    /// The bar as the settings keep it: the chips and the text, the
    /// text in the filter language.
    pub filter: Saved,
    /// The one root it looks under; none for all of them.
    pub root: Option<PathBuf>,
    pub lineage: Lineage,
}

/// A collection's file as it is written.
#[derive(Serialize, Deserialize)]
pub struct CollectionFile {
    pub version: u32,
    pub name: String,
    #[serde(default)]
    pub set: String,
    #[serde(default)]
    pub made: u64,
    #[serde(default)]
    pub refs: Vec<Reference>,
    /// Left out while there is none, so a build that keeps none writes
    /// the file it always wrote.
    #[serde(default, skip_serializing_if = "Lineage::is_empty")]
    pub lineage: Lineage,
}

/// A smart collection's file as it is written.
#[derive(Serialize, Deserialize)]
pub(crate) struct SmartFile {
    pub(crate) version: u32,
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) set: String,
    #[serde(default)]
    pub(crate) made: u64,
    #[serde(default)]
    pub(crate) filter: Saved,
    #[serde(default)]
    pub(crate) root: Option<String>,
    #[serde(default, skip_serializing_if = "Lineage::is_empty")]
    pub(crate) lineage: Lineage,
}

impl SmartFile {
    /// Why a build that reads files up to shape `up_to` leaves this one
    /// alone. None when it reads it whole.
    pub(crate) fn left_alone(&self, up_to: u32) -> Option<String> {
        if self.version > up_to {
            return Some(format!("version {} is a later build's", self.version));
        }
        self.filter
            .unknown_facet()
            .map(|field| format!("its filter has {field:?}, which this build does not know"))
    }
}

/// What an add did: frames added at the end, and members whose hint
/// moved to the copy given.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Added {
    pub added: usize,
    pub moved: usize,
}

/// A name as typed, split at its last slash into the sets and the
/// name: `Clients/2026/Cover` is the collection `Cover` in the set
/// `Clients/2026`. Empty pieces go.
pub fn split_name(typed: &str) -> (String, String) {
    let parts: Vec<&str> = typed
        .split('/')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    match parts.split_last() {
        None => (String::new(), String::new()),
        Some((name, sets)) => (sets.join("/"), name.to_string()),
    }
}

/// The name as it is typed back: the sets and the name, slashed.
pub fn full_name(set: &str, name: &str) -> String {
    if set.is_empty() {
        name.to_string()
    } else {
        format!("{set}/{name}")
    }
}

pub(crate) fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// A new id: 32 hex digits from the standard library's random hasher
/// keys, the time and the process mixed in.
pub(crate) fn new_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut a = std::collections::hash_map::RandomState::new().build_hasher();
    a.write_u128(nanos);
    a.write_u32(std::process::id());
    let a = a.finish();
    let mut b = std::collections::hash_map::RandomState::new().build_hasher();
    b.write_u64(a);
    b.write_u128(nanos);
    format!("{a:016x}{:016x}", b.finish())
}

/// A path as a reference keeps it.
pub fn hint_of(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

impl Collection {
    /// A new, empty collection named as typed (`Sets/Name`).
    pub fn new(typed: &str) -> Collection {
        let (set, name) = split_name(typed);
        Collection {
            id: new_id(),
            name,
            set,
            made: now(),
            refs: Vec::new(),
            lineage: Lineage::default(),
        }
    }

    /// Whether the frame `pair` is in it: that version of that picture.
    pub fn has(&self, pair: Pair<'_>) -> bool {
        self.refs.iter().any(|r| r.pair() == pair)
    }

    /// How many of the frames `pairs` are in it, a frame named twice in
    /// the file counted once. One look through the collection, not a
    /// scan of it for each frame asked about.
    pub fn count_of(&self, pairs: &HashSet<Pair<'_>>) -> usize {
        self.refs
            .iter()
            .filter_map(|r| pairs.get(&r.pair()))
            .collect::<HashSet<_>>()
            .len()
    }

    /// Frames added, each by its hash, the path it is at and its
    /// version: a frame not in the collection goes at the end, in the
    /// order given; one that is moves its hint to this path, and keeps
    /// its place. Two versions of one picture are two frames.
    pub fn add(&mut self, frames: &[Frame]) -> Added {
        let mut out = Added::default();
        // A catalog may hold any number of empty collections of one
        // name: none of them costs a look through the one they join.
        if frames.is_empty() {
            return out;
        }
        // Where each frame of it is, the first of one the file names
        // twice: not a scan of the collection a frame added, which for
        // one of tens of thousands was their square.
        let mut at: HashMap<(String, Option<String>), usize> =
            HashMap::with_capacity(self.refs.len() + frames.len());
        for (i, r) in self.refs.iter().enumerate() {
            at.entry(r.owned_pair()).or_insert(i);
        }
        for (hash, path, version) in frames {
            let hint = hint_of(path);
            match at.entry((hash.clone(), version.clone())) {
                Entry::Occupied(i) => {
                    let r = &mut self.refs[*i.get()];
                    if r.hint != hint {
                        r.hint = hint;
                        out.moved += 1;
                    }
                }
                Entry::Vacant(new) => {
                    new.insert(self.refs.len());
                    self.refs.push(Reference {
                        hash: hash.clone(),
                        hint,
                        version: version.clone(),
                    });
                    out.added += 1;
                }
            }
        }
        out
    }

    /// Frame `frame` put just after the frame `after`, or at the end when
    /// that is not in it; a frame in it already stays where it is. True
    /// when it went in.
    pub fn insert_after(&mut self, after: Pair<'_>, frame: &Frame) -> bool {
        let (hash, path, version) = frame;
        if self.has((hash.as_str(), version.as_deref())) {
            return false;
        }
        let at = self
            .refs
            .iter()
            .position(|r| r.pair() == after)
            .map_or(self.refs.len(), |i| i + 1);
        self.refs.insert(
            at,
            Reference {
                hash: hash.clone(),
                hint: hint_of(path),
                version: version.clone(),
            },
        );
        true
    }

    /// The references of these frames taken out; how many frames were,
    /// a frame named twice in the file counted once.
    pub fn remove(&mut self, pairs: &HashSet<Pair<'_>>) -> usize {
        let n = self.count_of(pairs);
        self.refs.retain(|r| !pairs.contains(&r.pair()));
        n
    }

    /// How many frames it holds, each (hash, version) once however many
    /// times the file names it.
    pub fn count(&self) -> usize {
        self.refs
            .iter()
            .map(Reference::pair)
            .collect::<HashSet<_>>()
            .len()
    }

    /// The references of `moving` put, in the order they have now, just
    /// before the reference of `before`, or at the end for none. A
    /// `before` that is itself moving is the first reference after it
    /// that is not. True when the order changed.
    pub fn reorder(&mut self, moving: &HashSet<Pair<'_>>, before: Option<Pair<'_>>) -> bool {
        let was = self.refs.clone();
        let anchor = before.and_then(|b| {
            let at = self.refs.iter().position(|r| r.pair() == b)?;
            self.refs[at..]
                .iter()
                .find(|r| !moving.contains(&r.pair()))
                .map(Reference::owned_pair)
        });
        let (taken, mut kept): (Vec<Reference>, Vec<Reference>) = self
            .refs
            .drain(..)
            .partition(|r| moving.contains(&r.pair()));
        let at = anchor
            .and_then(|(h, v)| kept.iter().position(|r| r.pair() == (&h, v.as_deref())))
            .unwrap_or(kept.len());
        kept.splice(at..at, taken);
        self.refs = kept;
        self.refs != was
    }

    /// The reference of `old` (that version of the old picture) takes
    /// `new` and the hint `path`. When another reference holds that
    /// version of `new` already, taking it would put that frame in the
    /// collection twice, and this reference is never dropped for it:
    /// while a copy of its own picture survives (`survivor`, that copy's
    /// path) its hint moves to the copy; with none known it stays as it
    /// is, on its old hash, missing until found. True when anything
    /// changed.
    pub fn take_hash(
        &mut self,
        old: Pair<'_>,
        new: &str,
        path: &str,
        survivor: Option<&str>,
    ) -> bool {
        let Some(at) = self.refs.iter().position(|r| r.pair() == old) else {
            return false;
        };
        let (old_hash, version) = (old.0.to_string(), old.1.map(str::to_string));
        if old_hash == new {
            if self.refs[at].hint == path {
                return false;
            }
            self.refs[at].hint = path.to_string();
            return true;
        }
        match (
            self.has((new, version.as_deref())),
            survivor.filter(|c| !c.is_empty()),
        ) {
            (true, None) => return false,
            (true, Some(copy)) => {
                if self.refs[at].hint == copy {
                    return false;
                }
                self.refs[at].hint = copy.to_string();
            }
            (false, _) => {
                self.refs[at] = Reference {
                    hash: new.to_string(),
                    hint: path.to_string(),
                    version,
                };
            }
        }
        true
    }

    /// The shape its file is written at: 2 when a reference names a
    /// version, else 1, so a build that knows no versions reads it.
    pub(crate) fn file_version(&self) -> u32 {
        if self.refs.iter().any(|r| r.version.is_some()) {
            PICTURE_VERSION
        } else {
            PLAIN_VERSION
        }
    }

    fn to_file(&self) -> CollectionFile {
        CollectionFile {
            version: self.file_version(),
            name: self.name.clone(),
            set: self.set.clone(),
            made: self.made,
            refs: self.refs.clone(),
            lineage: self.lineage.clone(),
        }
    }

    /// Written to its file in the folder `dir`, through the part file;
    /// the hash of what was written, the stamp a later save compares
    /// the file on disk against.
    pub fn write(&self, dir: &Path) -> std::io::Result<Stamp> {
        let text = serde_json::to_string_pretty(&self.to_file()).map_err(std::io::Error::other)?;
        write_atomic(&file_of(dir, &self.id, false), &text)?;
        Ok(blake3::hash(text.as_bytes()))
    }
}

impl Smart {
    /// A new smart collection named as typed, of the filter given.
    pub fn new(typed: &str, filter: Saved, root: Option<PathBuf>) -> Smart {
        let (set, name) = split_name(typed);
        Smart {
            id: new_id(),
            name,
            set,
            made: now(),
            filter,
            root,
            lineage: Lineage::default(),
        }
    }

    /// The shape its file is written at: the lowest that keeps a build
    /// which would drop part of the filter from reading it.
    fn file_version(&self) -> u32 {
        let f = &self.filter;
        let later_facet = f
            .asked_facets()
            .any(|field| !Facet::from_field(field).is_some_and(Facet::in_first_shapes));
        if later_facet {
            FACET_VERSION
        } else if !(f.not_flags.is_empty() && f.not_labels.is_empty() && f.not_facets.is_empty()) {
            HELD_OUT_VERSION
        } else {
            PLAIN_VERSION
        }
    }

    pub(crate) fn to_file(&self) -> SmartFile {
        SmartFile {
            version: self.file_version(),
            name: self.name.clone(),
            set: self.set.clone(),
            made: self.made,
            filter: self.filter.clone(),
            root: self.root.as_deref().map(hint_of),
            lineage: self.lineage.clone(),
        }
    }

    /// Written to its file in the folder `dir`, as
    /// [`Collection::write`] writes a collection.
    pub fn write(&self, dir: &Path) -> std::io::Result<Stamp> {
        let text = serde_json::to_string_pretty(&self.to_file()).map_err(std::io::Error::other)?;
        write_atomic(&file_of(dir, &self.id, true), &text)?;
        Ok(blake3::hash(text.as_bytes()))
    }
}

/// A hash of a file's contents.
pub type Stamp = blake3::Hash;

/// The largest collection's or stack's file read: about two million
/// frames in one.
const MOST_FILE: u64 = 512 << 20;

/// The bytes of a collection's or a stack's file, a regular one of at
/// most [`MOST_FILE`]. One refused is an error as a damaged one is, and
/// left as it is.
pub(crate) fn bytes_of(path: &Path) -> std::io::Result<Vec<u8>> {
    greycard_core::fs::read_regular(path, MOST_FILE)
}

/// The hash of the file at `path`, none when it cannot be read.
pub fn stamp_of(path: &Path) -> Option<Stamp> {
    let bytes = bytes_of(path).ok()?;
    Some(blake3::hash(&bytes))
}

/// A collection's file read, whatever its shape says.
pub fn read_collection(path: &Path) -> Result<CollectionFile, String> {
    let bytes = bytes_of(path).map_err(|e| e.to_string())?;
    serde_json::from_slice::<CollectionFile>(&bytes).map_err(|e| e.to_string())
}

/// The file of collection `id` in the folder `dir`, the smart one's or
/// the plain one's.
pub fn file_of(dir: &Path, id: &str, smart: bool) -> PathBuf {
    let end = if smart { SMART_END } else { PLAIN_END };
    dir.join(format!("{id}{end}"))
}

/// Write `text` to `path` whole ([`greycard_edit::replace_synced`]),
/// its folder made if it is not there yet.
pub(crate) fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    greycard_edit::replace_synced(path, text.as_bytes())
}

/// The collections of a folder as read: each one, and each file's
/// stamp as it was read.
#[derive(Debug, Default)]
pub struct Folder {
    pub list: Vec<Collection>,
    pub smart: Vec<Smart>,
    pub stamps: HashMap<String, Stamp>,
}

/// Every collection in `dir`, by a build that reads files up to shape
/// `up_to` ([`VERSION`] for this one). A file that will not read, one a
/// later build wrote, or a smart collection whose filter has a facet
/// this build does not know is said and left where it is: nothing here
/// writes to a file it did not read. A folder not there yet is none.
pub fn read_folder(dir: &Path, up_to: u32) -> Folder {
    let mut folder = Folder::default();
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return folder,
        Err(e) => {
            log::warn!("collections {}: {e}", dir.display());
            return folder;
        }
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(file) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let read = || bytes_of(&path);
        if let Some(id) = file.strip_suffix(SMART_END) {
            match read()
                .map_err(|e| e.to_string())
                .and_then(|b| serde_json::from_slice::<SmartFile>(&b).map_err(|e| e.to_string()))
            {
                Ok(f) => {
                    if let Some(why) = f.left_alone(up_to) {
                        log::warn!("collection {}: {why}; left alone", path.display());
                        continue;
                    }
                    if let Some(stamp) = stamp_of(&path) {
                        folder.stamps.insert(id.to_string(), stamp);
                    }
                    let mut smart = Smart {
                        id: id.to_string(),
                        name: f.name,
                        set: f.set,
                        made: f.made,
                        filter: f.filter,
                        root: f.root.map(PathBuf::from),
                        lineage: f.lineage,
                    };
                    smart.seed();
                    folder.smart.push(smart)
                }
                Err(e) => log::warn!("collection {}: {e}; left alone", path.display()),
            }
        } else if let Some(id) = file.strip_suffix(PLAIN_END) {
            match read_collection(&path) {
                Ok(f) if f.version <= up_to => {
                    if let Some(stamp) = stamp_of(&path) {
                        folder.stamps.insert(id.to_string(), stamp);
                    }
                    let mut c = Collection {
                        id: id.to_string(),
                        name: f.name,
                        set: f.set,
                        made: f.made,
                        refs: f.refs,
                        lineage: f.lineage,
                    };
                    c.seed();
                    folder.list.push(c)
                }
                Ok(f) => log::warn!(
                    "collection {}: version {} is a later build's; left alone",
                    path.display(),
                    f.version
                ),
                Err(e) => log::warn!("collection {}: {e}; left alone", path.display()),
            }
        }
    }
    folder
}

/// The file in the folder that keeps the collections added to last, by
/// id, one a line, the latest first: those the editor's Add to
/// collection names first. A library's own, beside its collections, so
/// two libraries keep two lists and a reload of the folder (a Lightroom
/// import's) keeps it. Its name has neither end a collection's file
/// has, so [`read_folder`] passes it over.
pub const RECENT_FILE: &str = "recent.txt";

/// How many ids [`RECENT_FILE`] keeps.
pub const RECENT: usize = 10;

/// The ids in the folder's [`RECENT_FILE`], at most [`RECENT`]; none
/// when there is no file or it will not read. An id no collection has
/// (one deleted since) is kept: a reader passes it over.
pub fn read_recent(dir: &Path) -> Vec<String> {
    use std::io::Read;
    // The file is ours and small; a damaged one is read no further
    // than this, and no further than the ids wanted.
    const MOST: u64 = 64 * 1024;
    let Ok(file) = greycard_core::fs::open_regular(&dir.join(RECENT_FILE)) else {
        return Vec::new();
    };
    let mut bytes = Vec::new();
    if file.take(MOST).read_to_end(&mut bytes).is_err() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut list: Vec<String> = Vec::new();
    for id in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if list.len() == RECENT {
            break;
        }
        if !list.iter().any(|i| i == id) {
            list.push(id.to_string());
        }
    }
    list
}

/// `id` put first in `list`, taken from wherever it was further down,
/// and the list cut to [`RECENT`].
pub fn push_recent(list: &mut Vec<String>, id: &str) {
    list.retain(|i| i != id);
    list.insert(0, id.to_string());
    list.truncate(RECENT);
}

/// `list` as the folder's [`RECENT_FILE`], at most [`RECENT`] of it,
/// through a part file; the folder made if it is not there yet.
pub fn write_recent(dir: &Path, list: &[String]) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let kept = &list[..list.len().min(RECENT)];
    write_atomic(&dir.join(RECENT_FILE), &format!("{}\n", kept.join("\n")))
}

/// Collection `id` added to: first in the folder's [`RECENT_FILE`],
/// read afresh just before so another window's adds are kept; the list
/// as written.
pub fn added_to(dir: &Path, id: &str) -> std::io::Result<Vec<String>> {
    let mut list = read_recent(dir);
    push_recent(&mut list, id);
    write_recent(dir, &list)?;
    Ok(list)
}

/// The folder for a library at `library`: beside it.
pub fn dir_beside(library: &Path) -> PathBuf {
    library
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .join(DIR)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Frames added are placed and counted as a scan of the collection
    /// for each places them: one there already moved, one new put at the
    /// end, one named twice in the file moved at its first place, and
    /// one added twice in a call added once.
    #[test]
    fn frames_added_land_where_a_scan_puts_them() {
        let scanned = |c: &mut Collection, frames: &[Frame]| {
            let mut out = Added::default();
            for (hash, path, version) in frames {
                let hint = hint_of(path);
                let pair = (hash.as_str(), version.as_deref());
                match c.refs.iter_mut().find(|r| r.pair() == pair) {
                    Some(r) if r.hint != hint => {
                        r.hint = hint;
                        out.moved += 1;
                    }
                    Some(_) => {}
                    None => {
                        c.refs.push(Reference {
                            hash: hash.clone(),
                            hint,
                            version: version.clone(),
                        });
                        out.added += 1;
                    }
                }
            }
            out
        };
        let frame = |n: usize| -> Frame {
            (
                format!("h{}", n % 23),
                PathBuf::from(format!("/p/{}.CR3", n % 29)),
                n.is_multiple_of(3).then(|| format!("v{}", n % 2)),
            )
        };
        let mut ours = Collection::new("Set/Picks");
        // As a file edited by hand may have it: a frame named twice.
        ours.refs = [1, 2, 1, 24]
            .map(|n| {
                let (hash, path, version) = frame(n);
                Reference {
                    hash,
                    hint: hint_of(&path),
                    version,
                }
            })
            .to_vec();
        let mut theirs = ours.clone();
        for call in 0..4 {
            let frames: Vec<Frame> = (0..60).map(|i| frame(i * i + 7 * call)).collect();
            let (a, b) = (ours.add(&frames), scanned(&mut theirs, &frames));
            assert_eq!((a.added, a.moved), (b.added, b.moved), "call {call}");
            assert_eq!(ours.refs, theirs.refs, "call {call}");
        }
        assert!(ours.refs.len() > 30);
    }

    /// Adding no frames costs nothing, however large the collection: a
    /// catalog of very many empty collections of one large one's name
    /// is joined to it at once.
    #[test]
    fn no_frames_added_cost_no_look_through_the_collection() {
        let mut c = Collection::new("Set/Large");
        c.refs = (0..50_000)
            .map(|n| Reference {
                hash: format!("{n:064}"),
                hint: format!("p/{n}.CR3"),
                version: None,
            })
            .collect();
        let started = std::time::Instant::now();
        for _ in 0..2_000 {
            assert_eq!(c.add(&[]).added, 0);
        }
        let took = started.elapsed();
        assert!(took < std::time::Duration::from_secs(5), "{took:?}");
        assert_eq!(c.refs.len(), 50_000);
    }

    /// Frames are counted and taken out as a scan of the collection for
    /// each would: one named twice in the file counted once and both its
    /// places gone, one not in it not counted, and two versions of one
    /// picture told apart.
    #[test]
    fn frames_taken_out_are_counted_once_each() {
        let mut c = Collection::new("Set/Picks");
        c.refs = [
            ("a", None),
            ("b", None),
            ("a", None),
            ("a", Some("v")),
            ("c", None),
        ]
        .map(|(hash, version)| Reference {
            hash: hash.into(),
            hint: format!("/p/{hash}.CR3"),
            version: version.map(str::to_string),
        })
        .to_vec();
        let out: HashSet<Pair<'_>> = [("a", None), ("c", None), ("c", Some("v")), ("z", None)]
            .into_iter()
            .collect();
        assert_eq!(c.count_of(&out), out.iter().filter(|&&p| c.has(p)).count());
        assert_eq!(c.count_of(&HashSet::new()), 0);
        assert_eq!(c.remove(&out), 2);
        let left: Vec<Pair<'_>> = c.refs.iter().map(Reference::pair).collect();
        assert_eq!(left, [("b", None), ("a", Some("v"))]);
        assert_eq!(c.count_of(&out), 0);
    }

    /// Taking a large selection out of a large collection looks through
    /// it a fixed number of times, not once for each frame.
    #[test]
    fn many_frames_taken_out_cost_no_scan_each() {
        let mut c = Collection::new("Set/Large");
        c.refs = (0..60_000)
            .map(|n| Reference {
                hash: format!("{n:064}"),
                hint: format!("p/{n}.CR3"),
                version: None,
            })
            .collect();
        let hashes: Vec<String> = (0..60_000).map(|n| format!("{n:064}")).collect();
        let out: HashSet<Pair<'_>> = hashes.iter().map(|h| (h.as_str(), None)).collect();
        let started = std::time::Instant::now();
        assert_eq!(c.remove(&out), 60_000);
        let took = started.elapsed();
        assert!(took < std::time::Duration::from_secs(5), "{took:?}");
        assert!(c.refs.is_empty());
    }

    /// A write a full disk cuts short leaves the file that was there: a
    /// collection's, a smart one's, and the recent list; and a temporary
    /// file a killed write left in the folder is no collection.
    #[test]
    fn a_failed_write_leaves_the_folder_as_it_was() {
        let dir = crate::index::tests::scratch("collections-write-fails");
        let mut c = Collection::new("Picks");
        let mut s = Smart::new("Best", Default::default(), None);
        c.write(&dir).unwrap();
        s.write(&dir).unwrap();
        write_recent(&dir, &["a".into()]).unwrap();
        c.name = "Other".into();
        s.name = "Other".into();
        greycard_edit::fail_next_write(true);
        assert!(c.write(&dir).is_err());
        greycard_edit::fail_next_write(true);
        assert!(s.write(&dir).is_err());
        greycard_edit::fail_next_write(true);
        assert!(write_recent(&dir, &["b".into()]).is_err());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 3);

        for (id, end) in [(&c.id, PLAIN_END), (&s.id, SMART_END)] {
            let kept = std::fs::read(dir.join(format!("{id}{end}"))).unwrap();
            std::fs::write(dir.join(format!(".~{id}{end}.4242-0.tmp")), kept).unwrap();
        }
        let read = read_folder(&dir, VERSION);
        let names: Vec<_> = read.list.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["Picks"]);
        let names: Vec<_> = read.smart.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Best"]);
        assert_eq!(read_recent(&dir), ["a"]);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A pipe in the place of a collection's file, or a file past the size
    /// one is read to, is refused at once and left where it is.
    #[cfg(unix)]
    #[test]
    fn a_file_that_is_no_collection_is_refused() {
        let dir = crate::index::tests::scratch("refused");
        let (file, folder) = (file_of(&dir, "a", false), dir.to_path_buf());
        let (read, whole) = greycard_core::testing::read_of_a_pipe(&file, move || {
            let read = read_collection(&file_of(&folder, "a", false));
            (read.is_err(), read_folder(&folder, VERSION))
        });
        assert!(read && whole.list.is_empty() && whole.stamps.is_empty());
        let large = file_of(&dir, "b", true);
        let made = std::fs::File::create(&large).unwrap();
        made.set_len(MOST_FILE + 1).unwrap();
        assert!(stamp_of(&large).is_none());
        assert!(large.exists() && file.symlink_metadata().is_ok());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A smart collection's shape goes by what its filter asks: the
    /// facets 0.15.0 has at 1, a chip held out at 3, and any other facet
    /// at 4, on or held out. This build reads every one it writes.
    #[test]
    fn a_smart_collections_shape_goes_by_its_filter() {
        let on = |field: &str, values: &[&str]| {
            let values = values.iter().map(|v| v.to_string()).collect();
            [(field.to_string(), values)].into()
        };
        let shape = |filter: Saved| {
            let file = Smart::new("S", filter, None).to_file();
            assert_eq!(file.left_alone(VERSION), None);
            file.version
        };
        // Written out, so a change to `in_first_shapes` fails here.
        let in_0_15 = [
            "camera", "lens", "kind", "style", "iso", "focal", "date", "keyword",
        ];
        for facet in Facet::ALL {
            let first = in_0_15.contains(&facet.field());
            let picked = Saved {
                facets: on(facet.field(), &["yes"]),
                ..Saved::default()
            };
            let held_out = Saved {
                not_facets: on(facet.field(), &["yes"]),
                ..Saved::default()
            };
            let name = facet.field();
            assert_eq!(shape(picked), if first { 1 } else { 4 }, "{name}");
            assert_eq!(shape(held_out), if first { 3 } else { 4 }, "{name}");
        }
        // Another name for a facet, or another case, is that facet.
        for (field, version) in [("mm", 1), ("GPS", 4)] {
            let filter = Saved {
                facets: on(field, &["yes"]),
                ..Saved::default()
            };
            assert_eq!(shape(filter), version, "{field}");
        }
        // A facet with nothing on asks nothing, so it raises nothing.
        let nothing_on = Saved {
            facets: on("gps", &[]),
            ..Saved::default()
        };
        assert_eq!(shape(nothing_on), 1);
        // Both at once take the higher.
        let both = Saved {
            facets: on("gps", &["yes"]),
            not_facets: on("camera", &["R5"]),
            ..Saved::default()
        };
        assert_eq!(shape(both), 4);
    }

    /// A smart collection whose filter has a facet this build does not
    /// know is left alone at a shape it reads, whether the facet is on
    /// or held out, and its file is not touched. One that names such a
    /// facet with nothing on is read, since nothing asked is lost.
    #[test]
    fn a_smart_collection_on_an_unknown_facet_is_left_alone() {
        let dir = crate::index::tests::scratch("collections-unknown-facet");
        let text = |filter: &str| {
            format!(r#"{{"version": {VERSION}, "name": "S", "filter": {{{filter}}}}}"#)
        };
        let files = [
            ("a", text(r#""facets": {"later": ["yes"]}"#)),
            ("b", text(r#""not_facets": {"later": ["yes"]}"#)),
            ("c", text(r#""facets": {"later": []}"#)),
        ];
        for (id, text) in &files {
            write_atomic(&file_of(&dir, id, true), text).unwrap();
        }
        let read = read_folder(&dir, VERSION);
        let ids: Vec<_> = read.smart.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["c"]);
        for (id, text) in &files {
            let kept = std::fs::read_to_string(file_of(&dir, id, true)).unwrap();
            assert_eq!(&kept, text);
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }
}
