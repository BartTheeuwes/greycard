//! The mark a sidecar keeps of the XMP beside its frame. Reading and
//! writing the XMP itself is greycard-edit-io's.

use std::path::Path;

use serde::{Deserialize, Serialize};

use greycard_core::raw::Orientation;

use crate::meta::Meta;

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
#[derive(Debug, Clone, Serialize, Deserialize)]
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
    /// Whether the packet was taken by a build that reads who made the
    /// frame and its rights (`dc:creator`, `dc:rights`, and the rest of
    /// [`crate::meta::Credit`]), as every mark this build makes says. A
    /// mark without it was taken by an earlier build, which read none:
    /// they are still to be taken, once, as [`Self::place`]'s are.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub credit: bool,
    /// Whether the packet was taken by a build that reads the creator's
    /// phone and address and the data mining, the credit's later fields,
    /// as every mark this build makes says. A mark without it was taken
    /// by an earlier build, which left them in the file unread: they are
    /// still to be taken, once, as [`Self::place`]'s are.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub contact: bool,
    /// The packet says how the frame stands, and the camera's own tag could
    /// not be read to take the turn out of it: the frame's quarter turns
    /// then. Its turn is still to be taken, by the first read or save that
    /// has the tag, unless the frame was turned here since. An earlier
    /// build drops the key, and leaves the turn untaken as it always did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unturned: Option<u8>,
    /// What the packet said, laid over the frame's own meta where it was
    /// silent, so a field it says later is a change there: what a save
    /// that finds the file changed since tells its own changes by
    /// ([`Meta::rebased`]). Not written, not part of equality; none in a
    /// mark only read from a sidecar.
    #[serde(skip)]
    pub said: Option<Box<Meta>>,
    /// How the packet said the frame stands (`tiff:Orientation`), kept
    /// as [`Self::said`] is and for the same: none where it was silent.
    #[serde(skip)]
    pub stood: Option<Orientation>,
}

/// What a frame and the XMP beside it last agreed on, which a save that
/// finds the file changed since tells its own changes from the other
/// program's by.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Base {
    pub meta: Meta,
    /// How the packet said the frame stands, where that is known.
    pub stood: Option<Orientation>,
    /// The frame's quarter turns as the file was last looked at, for
    /// where it is not.
    pub quarters: u8,
}

impl Base {
    /// `read`, the frame as the file was last looked at, with what the
    /// file's `mark` says it said over it; none when neither says.
    pub fn of(mark: Option<&Adopted>, read: Option<&Base>) -> Option<Base> {
        let said = mark.and_then(|m| m.said.as_deref());
        let stood = mark.and_then(|m| m.stood);
        let unturned = mark.and_then(|m| m.unturned);
        if said.is_none() && stood.is_none() && unturned.is_none() {
            return read.cloned();
        }
        let mut base = read.cloned().unwrap_or_default();
        if let Some(said) = said {
            base.meta.clone_from(said);
        }
        match unturned {
            Some(quarters) => (base.stood, base.quarters) = (stood, quarters % 4),
            None => base.stood = stood.or(base.stood),
        }
        Some(base)
    }
}

/// What a save of the XMP took of another program's: the meta written,
/// and the frame's quarter turns where that program turned it.
#[derive(Debug, Clone, PartialEq)]
pub struct Taken {
    pub meta: Meta,
    pub quarters: Option<u8>,
}

impl PartialEq for Adopted {
    fn eq(&self, other: &Self) -> bool {
        let Adopted {
            file: _,
            len: _,
            hash: _,
            place,
            paths,
            credit,
            contact,
            unturned,
            said: _,
            stood: _,
        } = self;
        self.same_file(other)
            && (*place, *paths, *credit, *contact, *unturned)
                == (
                    other.place,
                    other.paths,
                    other.credit,
                    other.contact,
                    other.unturned,
                )
    }
}

impl Eq for Adopted {}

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
            credit: true,
            contact: true,
            unturned: None,
            said: None,
            stood: None,
        }
    }

    /// A mark no file matches, of a frame whose meta was `meta`, and which
    /// stood as `stood` says, when it was written into the packet at
    /// `path`: the packet has more to say than the frame took, so the next
    /// read takes it, and the next save tells its own changes from these.
    pub fn behind(path: &Path, meta: &Meta, stood: Option<Orientation>) -> Adopted {
        Adopted {
            len: 0,
            hash: String::new(),
            said: Some(Box::new(meta.clone())),
            stood,
            ..Adopted::of(path, &[])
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
