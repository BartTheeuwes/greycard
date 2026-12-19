//! The mark a sidecar keeps of the XMP beside its frame. Reading and
//! writing the XMP itself is greycard-edit-io's.

use std::path::Path;

use serde::{Deserialize, Serialize};

/// What was last taken from the XMP beside a frame: which file it
/// was, how long it was, and a hash of its bytes.
///
/// The `.gcd` keeps this beside the meta so that a load can ask the
/// only question worth asking — *has the XMP changed since it was
/// last read?* — rather than comparing two files' modification times
/// and guessing. Times are the wrong instrument here: a `.gcd`
/// written for an exposure would then hide a later rating from
/// Lightroom, a rating cleared here would be undone by an untouched
/// XMP that happens to be newer, and a folder copied without `-p`
/// would have neither. A hash compares the XMP to itself, and
/// survives the copy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Adopted {
    /// The name, not the path: a folder that moves keeps its mark.
    pub file: String,
    pub len: u64,
    /// FNV-1a over the packet's bytes, in hex. Not a cryptographic
    /// question: nobody is trying to forge a sidecar.
    pub hash: String,
    /// Whether the packet was taken by a build that reads the location
    /// (`photoshop:City` and the rest), as every mark this build makes
    /// says. A mark without it was taken by an earlier build, which read
    /// no location from the packet: its location is still to be taken,
    /// once. An earlier build writing the sidecar again drops the key,
    /// and so says the same of its own mark.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub place: bool,
    /// Whether the packet was taken by a build that reads the keyword
    /// paths (`lr:hierarchicalSubject`, `digiKam:TagsList`), as every
    /// mark this build makes says. A mark without it was taken by an
    /// earlier build, which read `dc:subject` alone, so a Lightroom
    /// path came in as its leaf: the keywords are to be taken again,
    /// once, while the frame's are still what that build read.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub paths: bool,
}

impl Adopted {
    /// The mark for the packet `bytes` read from or written to `path`.
    pub fn of(path: &Path, bytes: &[u8]) -> Adopted {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for b in bytes {
            hash ^= u64::from(*b);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        Adopted {
            file: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            len: bytes.len() as u64,
            hash: format!("{hash:016x}"),
            place: true,
            paths: true,
        }
    }

    /// Whether `self` and `other` mark the same bytes of the same file,
    /// whichever build took them.
    pub fn same_file(&self, other: &Adopted) -> bool {
        (&self.file, self.len, &self.hash) == (&other.file, other.len, &other.hash)
    }
}

/// What was last taken from a culling tool's `IMG.xmp` that a raw
/// shares with its JPEG: each field as the file said it, none where
/// it was silent. A field is taken again only when the file says
/// something else for it, so a tool that rewrites its file for a
/// field of its own (a tag, a color class) or for the label alone
/// does not put back a rating given here since.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Culled {
    /// The rating as the file gave it, `-1` for a reject.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rating: Option<i8>,
    /// The label's name as the file gave it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}
