//! A picture we exported, told from the camera's JPEG of the same name.
//! A raw and a JPEG of one stem in one folder are a pair, the JPEG the
//! raw's companion (`greycard_library::pairs`); an export of ours named
//! like its raw (renamed, or moved in beside it) is not one, and is never
//! taken with the raw, folded under it, or counted against its short XMP.
//!
//! Two words say a picture is ours. Its packet's `greycard:Source`
//! ([`xmp::made_from`]), which every export carries but one under
//! Metadata None: read from the file's head, a few small pieces, and
//! kept by the file's size and time so a folder asked about again is not
//! read again ([`made_from_on_disk`]). And the raw's sidecar, which
//! records each export by its path, size, and hash
//! ([`recorded_beside`]): the one word for an export with no packet,
//! asked where a raw's companions are about to move or go.
//!
//! A listing asks neither of a picture written within a minute of its
//! raw ([`marked_beside`], [`written_together`]): a camera writes its
//! JPEG with its raw, so the picture is shown as the camera's and
//! nothing is read; at worst an export copied in with its raw, the copy
//! giving both one time, is folded under the raw until the index has
//! read it. What a delete or a move takes never trusts the times
//! ([`export_of`]): a copy that does not keep them would make an
//! export the camera's JPEG, to be deleted with its raw.
//!
//! One rule for what a delete or a move takes: a picture we cannot tell
//! is not ours stays. A camera's JPEG left behind is an annoyance; an
//! export deleted is a loss. So a head that will not read
//! ([`may_be_marked`]), a raw's sidecar that will not read or that a
//! newer build wrote and that speaks of an export, and a picture that
//! will not open to be hashed against a record of its size
//! ([`recorded_beside`]) each say the picture may be ours, and it is
//! left. A listing asks [`made_from_seen`], where such a file counts as
//! the camera's and may still be shown folded under its raw.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use crate::xmp;

/// What a head read found, by the file's size and time when read.
type Seen = (u64, Option<SystemTime>, Option<String>);

/// The marks read, by path, and the order they were read in: the
/// oldest goes first past [`KEPT`], a cache for the folders being
/// looked at, not a record.
#[derive(Default)]
struct Read {
    by_path: HashMap<PathBuf, Seen>,
    order: VecDeque<PathBuf>,
}

static READ: Mutex<Option<Read>> = Mutex::new(None);

/// The most marks kept: above the pictures of a large folder's pairs
/// written apart, a few megabytes at most.
const KEPT: usize = 32_768;

/// How far apart a picture and its raw are written for the picture to
/// be asked whether it is ours: within it, the camera wrote both.
pub const TOGETHER: Duration = Duration::from_secs(60);

/// Whether two files' times, as stat'ed, say they were written
/// together, as a camera writes a raw and its JPEG: within
/// [`TOGETHER`]. A time missing says nothing, so they are not.
pub fn written_together(a: Option<SystemTime>, b: Option<SystemTime>) -> bool {
    let (Some(a), Some(b)) = (a, b) else {
        return false;
    };
    let apart = a.duration_since(b).or_else(|_| b.duration_since(a));
    apart.is_ok_and(|d| d <= TOGETHER)
}

/// The size and time of a file, none for one that is not there.
fn stat(path: &Path) -> Option<(u64, Option<SystemTime>)> {
    let meta = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
    Some((meta.len(), meta.modified().ok()))
}

/// The time of the file at `path`, none for one that will not stat.
fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

/// The frame the picture at `path` was made from, when it is an export
/// of ours by its packet ([`xmp::made_from`]); none for any other file,
/// one with no packet where the reader looks
/// (`greycard_core::decode::embeds_packet`: a raw is never read here),
/// and one that cannot be read. A file asked about again with its size
/// and time unchanged is answered from what was read, at the cost of a
/// stat.
pub fn made_from_on_disk(path: &Path) -> Option<String> {
    let (len, modified) = stat(path)?;
    made_from_seen(path, len, modified)
}

/// [`made_from_on_disk`] for a file whose size and time a listing has
/// stat'ed already.
pub fn made_from_seen(path: &Path, len: u64, modified: Option<SystemTime>) -> Option<String> {
    read_mark(path, len, modified).unwrap_or(None)
}

/// [`made_from_seen`], with a head that would not read said (`Err`),
/// and not kept, so it is read again next time.
fn read_mark(path: &Path, len: u64, modified: Option<SystemTime>) -> Result<Option<String>, ()> {
    if greycard_core::decode::is_raw_path(path) || !greycard_core::decode::embeds_packet(path) {
        return Ok(None);
    }
    {
        let read = READ.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((l, m, made)) = read.as_ref().and_then(|r| r.by_path.get(path))
            && *l == len
            && *m == modified
        {
            return Ok(made.clone());
        }
    }
    let found = match read_head(path) {
        Ok(found) => found,
        Err(e) => {
            log::warn!("{}: not read for an export's mark: {e}", path.display());
            return Err(());
        }
    };
    let made = xmp::inside(&found).made_from;
    let mut read = READ.lock().unwrap_or_else(|e| e.into_inner());
    let read = read.get_or_insert_with(Read::default);
    if read
        .by_path
        .insert(path.to_path_buf(), (len, modified, made.clone()))
        .is_none()
    {
        read.order.push_back(path.to_path_buf());
    }
    while read.by_path.len() > KEPT {
        let Some(oldest) = read.order.pop_front() else {
            break;
        };
        read.by_path.remove(&oldest);
    }
    Ok(made)
}

/// The packet in `path`'s head ([`greycard_core::decode::camera_rating_read`]),
/// or, in the tests, the failure a test has set for it.
fn read_head(path: &Path) -> std::io::Result<greycard_core::decode::CameraRating> {
    #[cfg(any(test, feature = "testing"))]
    if FAIL
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|p| p == path)
    {
        return Err(std::io::Error::other("a test's failure"));
    }
    greycard_core::decode::camera_rating_read(path)
}

/// The paths whose head and whose hash a test has made fail to read.
#[cfg(any(test, feature = "testing"))]
static FAIL: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Make the head and the hash of the file at `path` fail to read, for a
/// test, until [`read_again`].
#[cfg(any(test, feature = "testing"))]
pub fn fail_reads_of(path: &Path) {
    FAIL.lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(path.to_path_buf());
}

/// Undo [`fail_reads_of`].
#[cfg(any(test, feature = "testing"))]
pub fn read_again(path: &Path) {
    FAIL.lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|p| p != path);
}

/// Whether the picture at `path` may be an export of ours, for what a
/// delete or a move takes: by its packet ([`made_from_on_disk`]), or
/// because its head would not read, so we cannot say it is not. None
/// for a file not there, a raw, or a kind with no packet.
pub fn may_be_marked(path: &Path) -> bool {
    let Some((len, modified)) = stat(path) else {
        return false;
    };
    !matches!(read_mark(path, len, modified), Ok(None))
}

/// Whether the picture at `path` is an export of ours by its packet
/// ([`made_from_on_disk`]), wherever it is.
pub fn marked(path: &Path) -> bool {
    made_from_on_disk(path).is_some()
}

/// Whether `picture`, of `raw`'s stem beside it, is an export of ours by
/// its packet: never one written together with the raw
/// ([`written_together`]), which is not read; a raw that will not stat
/// says nothing, and the picture is read.
pub fn marked_beside(raw: &Path, picture: &Path) -> bool {
    let Some((len, at)) = stat(picture) else {
        return false;
    };
    marked_beside_seen(modified(raw), picture, len, at)
}

/// [`marked_beside`] for files a listing has stat'ed already: the raw's
/// time, and the picture's size and time.
pub fn marked_beside_seen(
    raw_modified: Option<SystemTime>,
    picture: &Path,
    len: u64,
    modified: Option<SystemTime>,
) -> bool {
    !written_together(raw_modified, modified) && made_from_seen(picture, len, modified).is_some()
}

/// Whether `raw`'s sidecar records an export written under `picture`'s
/// file name, in any folder (the shoot's folder renamed or copied since),
/// of the size and the BLAKE3 the file has now: an export of ours
/// whatever its packet says, one under Metadata None among them. The
/// sidecar is read only when there is one, and the picture is hashed
/// only when a record of its name is of its size. False for a raw with
/// no sidecar or no such record. True, the picture left as one that may
/// be ours, for a sidecar that will not read, one a newer build wrote
/// that speaks of an export, and a picture of a record's size that will
/// not open to be hashed.
pub fn recorded_beside(raw: &Path, picture: &Path) -> bool {
    #[cfg(any(test, feature = "testing"))]
    RECORD_READS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(raw.to_path_buf());
    let sidecar = match greycard_edit::Sidecar::load_as_file(raw) {
        Ok(Some(sidecar)) => sidecar,
        Ok(None) => return false,
        Err(e) => {
            log::warn!(
                "{}: its sidecar not read for its exports: {e:#}",
                raw.display()
            );
            return true;
        }
    };
    // A newer build may keep its records where this one does not look.
    if sidecar.newer.is_some() && speaks_of_export(raw) {
        return true;
    }
    let (Some((len, _)), Some(name)) = (stat(picture), picture.file_name()) else {
        return false;
    };
    let hash = std::cell::OnceCell::new();
    let hash = || {
        hash.get_or_init(|| {
            #[cfg(any(test, feature = "testing"))]
            if FAIL
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .any(|p| p == picture)
            {
                return None;
            }
            let mut hasher = blake3::Hasher::new();
            std::fs::File::open(picture)
                .and_then(|mut f| std::io::copy(&mut f, &mut hasher))
                .inspect_err(|e| log::warn!("{}: not hashed: {e}", picture.display()))
                .ok()
                .map(|_| hasher.finalize().to_hex().to_string())
        })
        .clone()
    };
    sidecar
        .lines()
        .flat_map(|line| line.exports_named(name))
        .filter(|r| r.bytes == Some(len) && r.hash.is_some())
        .any(|r| hash().is_none_or(|h| r.hash.as_deref() == Some(h.as_str())))
}

/// Whether `raw`'s `.gcd`, as its bytes stand, names an export anywhere
/// in it, or will not read.
fn speaks_of_export(raw: &Path) -> bool {
    greycard_edit::Sidecar::find(raw)
        .and_then(|p| std::fs::read(p).ok())
        .is_none_or(|bytes| bytes.windows(6).any(|w| w == b"export"))
}

/// Every raw whose sidecar [`recorded_beside`] read, for the tests that
/// say a delete of ordinary pairs reads none.
#[cfg(any(test, feature = "testing"))]
pub static RECORD_READS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Whether `picture` beside `raw` is an export of ours: by its packet,
/// or by the raw's record of it ([`recorded_beside`]), whatever the two
/// files' times say, or one we cannot tell is not ([`may_be_marked`],
/// [`recorded_beside`]). For what a delete or a move takes: the head is
/// read once and kept, and the raw's sidecar asked only of a picture with
/// no packet of ours.
pub fn export_of(raw: &Path, picture: &Path) -> bool {
    may_be_marked(picture) || recorded_beside(raw, picture)
}

#[cfg(test)]
mod tests {
    use super::*;
    use greycard_core::testing::{Scratch, exports};

    #[test]
    fn an_export_is_told_by_its_packet_and_a_cameras_jpeg_is_not() {
        let dir = Scratch::new("ours-mark");
        let write = |name: &str, bytes: Vec<u8>| {
            let p = dir.join(name);
            std::fs::write(&p, bytes).unwrap();
            p
        };
        let jpeg = write("IMG_1.jpg", exports::marked_jpeg("IMG_1.CR3"));
        let tiff = write("IMG_1.tif", exports::marked_tiff("IMG_1.CR3"));
        let png = write("IMG_1.png", exports::marked_png("IMG_1.CR3"));
        let camera = write("IMG_2.JPG", exports::plain_jpeg());
        for p in [&jpeg, &tiff, &png] {
            assert_eq!(made_from_on_disk(p).as_deref(), Some("IMG_1.CR3"), "{p:?}");
        }
        assert!(!marked(&camera));
        assert!(!marked(&dir.join("gone.jpg")));
        // Read again once the file changes, not from what was kept.
        std::fs::write(&jpeg, exports::plain_jpeg()).unwrap();
        assert!(!marked(&jpeg));
    }

    #[test]
    fn an_export_with_no_packet_is_told_by_the_raws_record() {
        let dir = Scratch::new("ours-record");
        let raw = dir.join("IMG_1.CR3");
        std::fs::write(&raw, b"raw").unwrap();
        let out = dir.join("IMG_1.jpg");
        let bytes = exports::plain_jpeg();
        exports::write_later(&out, &bytes);
        assert!(!export_of(&raw, &out), "no sidecar, no packet");
        let mut sidecar = greycard_edit::Sidecar::default();
        let record = greycard_edit::Exported {
            file: out.to_string_lossy().into_owned(),
            preset: None,
            at: 1,
            fingerprint: None,
            bytes: Some(bytes.len() as u64),
            hash: Some(blake3::hash(&bytes).to_hex().to_string()),
        };
        let edit = sidecar.current().clone();
        assert!(sidecar.record_export(&edit, record));
        sidecar.save(&raw).unwrap();
        assert!(recorded_beside(&raw, &out));
        assert!(export_of(&raw, &out));
        // The camera's JPEG at the path since: another file.
        let mut other = bytes.clone();
        other[bytes.len() / 2] ^= 1;
        exports::write_later(&out, &other);
        assert!(!export_of(&raw, &out));
    }

    /// Issue 469: the raw's record of an export is matched by the
    /// export's file name, size, and hash, not its folder: the shoot's
    /// folder renamed, or copied whole, keeps the export with no packet
    /// as ours on either path.
    #[test]
    fn a_record_follows_its_export_through_a_renamed_or_copied_folder() {
        let dir = Scratch::new("ours-renamed");
        let before = dir.join("shoot");
        std::fs::create_dir_all(&before).unwrap();
        let (raw, out) = (before.join("IMG_1.CR3"), before.join("IMG_1.jpg"));
        std::fs::write(&raw, b"raw").unwrap();
        let bytes = exports::plain_jpeg();
        std::fs::write(&out, &bytes).unwrap();
        let mut sidecar = greycard_edit::Sidecar::default();
        let edit = sidecar.current().clone();
        assert!(sidecar.record_export(
            &edit,
            greycard_edit::Exported {
                file: out.to_string_lossy().into_owned(),
                preset: None,
                at: 1,
                fingerprint: None,
                bytes: Some(bytes.len() as u64),
                hash: Some(blake3::hash(&bytes).to_hex().to_string()),
            }
        ));
        sidecar.save(&raw).unwrap();
        let after = dir.join("renamed");
        std::fs::rename(&before, &after).unwrap();
        let (raw, out) = (after.join("IMG_1.CR3"), after.join("IMG_1.jpg"));
        assert!(recorded_beside(&raw, &out), "the folder renamed");
        let copy = dir.join("copy");
        std::fs::create_dir_all(&copy).unwrap();
        for e in std::fs::read_dir(&after).unwrap().flatten() {
            if e.file_type().unwrap().is_file() {
                std::fs::copy(e.path(), copy.join(e.file_name())).unwrap();
            }
        }
        let hidden = after.join(greycard_edit::SIDECAR_FOLDER);
        if hidden.is_dir() {
            let to = copy.join(greycard_edit::SIDECAR_FOLDER);
            std::fs::create_dir_all(&to).unwrap();
            for e in std::fs::read_dir(&hidden).unwrap().flatten() {
                std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
            }
        }
        assert!(recorded_beside(
            &copy.join("IMG_1.CR3"),
            &copy.join("IMG_1.jpg")
        ));
        assert!(recorded_beside(&raw, &out), "and the first still");
        // Another file of the name in the copy: not the record's.
        let mut other = bytes.clone();
        other[bytes.len() / 2] ^= 1;
        std::fs::write(copy.join("IMG_1.jpg"), &other).unwrap();
        assert!(!recorded_beside(
            &copy.join("IMG_1.CR3"),
            &copy.join("IMG_1.jpg")
        ));
    }

    /// Issue 469: whatever we cannot read leaves the picture as one that
    /// may be ours, for what a delete or a move takes: a head that will
    /// not read, a sidecar that will not read, a newer build's sidecar
    /// that speaks of an export, and a picture of a record's size that
    /// will not open to be hashed. A listing still takes the head that
    /// will not read for the camera's.
    #[test]
    fn what_will_not_read_leaves_the_picture_as_ours() {
        let dir = Scratch::new("ours-unread");
        let raw = dir.join("IMG_1.CR3");
        let jpeg = dir.join("IMG_1.JPG");
        std::fs::write(&raw, b"raw").unwrap();
        let bytes = exports::plain_jpeg();
        std::fs::write(&jpeg, &bytes).unwrap();
        assert!(!export_of(&raw, &jpeg), "the camera's, read");
        // The head will not read.
        let fail = |p: &Path| FAIL.lock().unwrap().push(p.to_path_buf());
        let unfail = |p: &Path| FAIL.lock().unwrap().retain(|f| f != p);
        let other = dir.join("IMG_2.JPG");
        std::fs::write(&other, &bytes).unwrap();
        fail(&other);
        assert!(may_be_marked(&other));
        assert!(export_of(&dir.join("IMG_2.CR3"), &other));
        assert_eq!(made_from_on_disk(&other), None, "a listing's word");
        unfail(&other);
        assert!(!may_be_marked(&other), "read again once it reads");
        // The sidecar will not read.
        let gcd = greycard_edit::Sidecar::path_in(&raw, greycard_edit::Placement::Beside);
        std::fs::write(&gcd, b"{ not a sidecar").unwrap();
        assert!(export_of(&raw, &jpeg), "a sidecar that will not read");
        // A newer build's: one that speaks of an export, one that does
        // not, and one this build may not read at all.
        let newer = |body: &str| {
            std::fs::write(
                &gcd,
                format!(r#"{{"floors":{{"read":1,"write":999999}}{body}}}"#),
            )
            .unwrap();
        };
        newer(r#","exports_elsewhere":[{"file":"IMG_1.JPG"}]"#);
        assert!(export_of(&raw, &jpeg), "a newer build's, of an export");
        newer("");
        assert!(!export_of(&raw, &jpeg), "a newer build's, of none");
        std::fs::write(&gcd, r#"{"floors":{"read":999999,"write":999999}}"#).unwrap();
        assert!(export_of(&raw, &jpeg), "one this build may not read");
        // A record of the picture's size, the picture not to be hashed.
        std::fs::remove_file(&gcd).unwrap();
        let mut sidecar = greycard_edit::Sidecar::default();
        let edit = sidecar.current().clone();
        assert!(sidecar.record_export(
            &edit,
            greycard_edit::Exported {
                file: jpeg.to_string_lossy().into_owned(),
                preset: None,
                at: 1,
                fingerprint: None,
                bytes: Some(bytes.len() as u64),
                hash: Some("another file's".into()),
            }
        ));
        sidecar.save(&raw).unwrap();
        assert!(!export_of(&raw, &jpeg), "hashed, and not the record's");
        fail(&jpeg);
        assert!(recorded_beside(&raw, &jpeg), "not hashed");
        unfail(&jpeg);
    }

    /// A listing takes a picture written within a minute of its raw for
    /// the camera's, its head unread; what a delete or a move takes
    /// reads it all the same, so an export copied in with its raw, the
    /// copy giving both one time, is still ours. Its head is read once
    /// and kept; the raw's sidecar is asked only of a picture with no
    /// packet of ours.
    #[test]
    fn a_picture_written_with_its_raw_is_read_only_for_what_a_delete_takes() {
        use greycard_core::kept::{reads_of, unwatch_reads_under, watch_reads_under};
        let dir = Scratch::new("ours-together");
        let raw = dir.join("IMG_1.CR3");
        std::fs::write(&raw, b"raw").unwrap();
        greycard_edit::Sidecar::default().save(&raw).unwrap();
        let jpeg = dir.join("IMG_1.jpg");
        std::fs::write(&jpeg, exports::marked_jpeg("IMG_1.CR3")).unwrap();
        let sidecar_reads = || {
            RECORD_READS
                .lock()
                .unwrap()
                .iter()
                .filter(|p| **p == raw)
                .count()
        };
        watch_reads_under(&dir, std::time::Duration::ZERO);
        assert!(!marked_beside(&raw, &jpeg), "listed as the camera's");
        assert_eq!(reads_of(&jpeg), 0);
        assert!(export_of(&raw, &jpeg), "but never deleted as it");
        assert!(export_of(&raw, &jpeg));
        assert_eq!(
            (reads_of(&jpeg), sidecar_reads()),
            (1, 0),
            "read once, no sidecar"
        );
        // Written apart, a listing reads it too, from what was kept.
        exports::write_later(&jpeg, &exports::marked_jpeg("IMG_1.CR3"));
        assert!(marked_beside(&raw, &jpeg));
        assert_eq!(reads_of(&jpeg), 2, "changed, so read again, once");
        unwatch_reads_under(&dir);
        // The camera's JPEG: no packet, so the record asked.
        std::fs::write(&jpeg, exports::plain_jpeg()).unwrap();
        assert!(!export_of(&raw, &jpeg));
        assert_eq!(sidecar_reads(), 1);
        let at = SystemTime::UNIX_EPOCH;
        assert!(written_together(Some(at), Some(at + TOGETHER)));
        assert!(!written_together(Some(at + TOGETHER * 2), Some(at)));
        assert!(!written_together(None, Some(at)));
    }
}
