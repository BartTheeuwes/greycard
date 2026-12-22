//! What rawler's TIFF reader would hold of a file's directories, told
//! from the directories alone before rawler reads them.
//!
//! rawler reads into memory every value a directory's entries point at
//! as it parses the directory, whatever the value is wanted for, so
//! long as the value lies inside the stream (`Entry::parse` in its
//! `formats/tiff/entry.rs`): up to 4096 entries a directory, each up to
//! the stream's length, kept for as long as the directory is. A damaged
//! directory, or bytes taken for one, of a few hundred entries each
//! claiming a hundred MB of a 300 MB file asks for tens of GB, which no
//! allocator refuses in time. A real file's values each lie in their
//! own bytes, so together they come to less than the file, and those
//! of all but a few tags (the bulk ones: a DNG's copy of its original
//! raw, its tables, a Photoshop layer stack, an RW2's two previews)
//! came to 68 KB at the most (a NEF's) on the 35 raws of our test set. So a file is read only when its
//! values other than the bulk ones come to no more than
//! [`MOST_VALUES`], its bulk ones to no more than the file, and its
//! directories to no more than [`MOST_IFDS`]: what rawler then holds of
//! its directories is at most 32 MB more than the file's length.
//!
//! The walk follows what rawler's TIFF reader follows: the chain of
//! directories from the header, each one's SubIFDs, EXIF, and GPS
//! directories and a DNG's extra camera profiles, and the EXIF
//! directory's maker note where rawler's
//! `parse_makernote` looks for its directory, where the note begins
//! with a maker's name rawler knows. It counts an entry as
//! rawler reads it, by its count and the size of its type, and every
//! entry a directory holds up to rawler's 4096, whether or not rawler
//! would stop at its errors first. Maker notes whose values count from
//! elsewhere are counted by their size alone, wherever they point.
//!
//! This is no complete bound: rawler parses more than the walk
//! follows, and none of these is judged. A CR3's CMT boxes; formats
//! with no TIFF at their head but a RAF; a maker note with no name
//! rawler knows at its head (Sony's, Samsung's, Canon's); the
//! sub-directories of an ORF's maker note; the Nikon maker note read
//! again as a TIFF of its own; a RAF's directory at 0xF000; an RW2's
//! CameraIFD (0x0120); the Kodak IFD (0x8290); and an ARW's SR2
//! directories. A sound bound on those is rawler's to set, in its
//! directory reader.

use std::collections::HashSet;

/// The most bytes the values of a file's directories, the bulk tags'
/// apart, may come to. The largest on the 35 raws of our test set, a
/// NEF's, is 68 KB; a damaged directory asks for GBs.
pub(crate) const MOST_VALUES: u64 = 32 << 20;

/// The most directories rawler is let parse of one file: it follows a
/// chain without end but for a loop.
pub(crate) const MOST_IFDS: usize = 1024;

/// rawler's own limits: the entries of a directory it reads, and the
/// directories one tag's offsets give.
const MOST_ENTRIES: usize = 4096;
const MOST_SUBS: usize = 64;

/// The longest list of offsets to directories the walk reads whole.
/// rawler reads such a list whole and keeps its first 64 distinct
/// offsets, wherever in the list they are, so the walk must see the
/// same ones: a longer list, 4 MB of offsets, which no real file
/// holds, is refused.
const MOST_LISTED: u64 = 1 << 20;

/// rawler's shift of a count to a value's bytes, by type; a type it
/// does not know it reads as UNDEFINED.
const SHIFTS: [u8; 14] = [0, 0, 0, 1, 2, 3, 0, 0, 1, 2, 3, 2, 3, 2];

/// The tags whose values may be large in a real file: counted against
/// the file's length, not [`MOST_VALUES`].
const BULK: [u16; 25] = [
    0x002e, // JpgFromRaw (a Panasonic RW2's preview, 6 MB and more)
    0x0127, // JpgFromRaw2 (a newer Panasonic body's second preview, 5 MB)
    0x02bc, // XMP
    0x83bb, // IPTC
    0x8649, // ImageResources (Photoshop)
    0x8773, // ICC profile
    0x927c, // MakerNote
    0x935c, // ImageSourceData (Photoshop's layers)
    0xc634, // DNGPrivateData
    0xc68c, // OriginalRawFileData
    0xc68f, // AsShotICCProfile
    0xc691, // CurrentICCProfile
    0xc6fa, // ProfileHueSatMapData1
    0xc6fb, // ProfileHueSatMapData2
    0xc726, // ProfileLookTableData
    0xc740, // OpcodeList1
    0xc741, // OpcodeList2
    0xc74e, // OpcodeList3
    0xcd2d, // ProfileGainTableMap
    0xcd39, // ProfileHueSatMapData3
    0xcd40, // ProfileGainTableMap2
    0x0111, // StripOffsets
    0x0117, // StripByteCounts
    0x0144, // TileOffsets
    0x0145, // TileByteCounts
];

/// The tags rawler's TIFF reader follows to more directories from a
/// directory of the chain: SubIFDs, EXIF, GPS.
const SUBS: [u16; 3] = [0x014a, 0x8769, 0x8825];

const MAKER_NOTE: u16 = 0x927c;

/// A DNG's ExtraCameraProfiles, and the magic of a profile's header.
const EXTRA_PROFILES: u16 = 0xc692;
const PROFILE_MAGIC: u16 = 0x4352;

/// What the walk found rawler would hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Held {
    /// Bytes of values but the bulk tags'.
    pub(crate) values: u64,
    /// Bytes of the bulk tags' values.
    pub(crate) bulk: u64,
    /// Directories parsed.
    pub(crate) ifds: usize,
    /// A list of offsets to directories longer than [`MOST_LISTED`].
    pub(crate) long_list: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// The chain from the header: its sub-directories followed.
    Chain,
    /// A sub-directory: its maker note looked for.
    Sub,
    /// A maker note's directory, its values counted by size alone.
    Note,
}

/// A directory to walk: where it is, the base its offsets count from,
/// its byte order, and its kind.
#[derive(Debug, Clone, Copy)]
struct Dir {
    at: u64,
    base: u64,
    little: bool,
    kind: Kind,
}

/// Whether rawler may read the file of `len` bytes whose pieces
/// `piece` gives: an error saying why not.
pub(crate) fn judge(
    len: u64,
    piece: impl FnMut(u64, u64) -> Option<Vec<u8>>,
) -> std::result::Result<Held, String> {
    judge_within(len, MOST_VALUES, piece)
}

/// A refusal as an I/O error's inner error, for a reader that returns
/// one, told apart from a failed read by [`refused`].
#[derive(Debug)]
pub(crate) struct Refused(pub(crate) String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

/// [`judge`] of a file read through `file` as rawler would be given
/// it, each piece the walk looks at read into place: an I/O error
/// holding a [`Refused`] for a file refused.
pub(crate) fn judge_sparse<R: std::io::Read + std::io::Seek>(
    sparse: &mut super::sparse::Sparse<R>,
) -> std::io::Result<()> {
    let len = sparse.file_len();
    judge(len, |at, n| sparse.piece(at, n).ok().map(<[u8]>::to_vec))
        .map(|_| ())
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, Refused(e)))
}

/// The refusal an I/O error from [`judge_sparse`] holds, if it is one.
pub(crate) fn refused(e: &std::io::Error) -> Option<String> {
    e.get_ref()
        .and_then(|inner| inner.downcast_ref::<Refused>())
        .map(|r| r.0.clone())
}

/// [`judge`] of a file held whole.
pub(crate) fn judge_bytes(bytes: &[u8]) -> std::result::Result<Held, String> {
    judge(bytes.len() as u64, |at, n| slice(bytes, at, n))
}

/// [`judge_bytes`] as a decode error, for a reader that returns one.
pub(crate) fn gate_bytes(bytes: &[u8]) -> crate::error::Result<()> {
    judge_bytes(bytes)
        .map(|_| ())
        .map_err(crate::error::Error::Decode)
}

/// The `n` bytes at `at` of `bytes`, as a walk reads a file held whole.
pub(crate) fn slice(bytes: &[u8], at: u64, n: u64) -> Option<Vec<u8>> {
    let from = usize::try_from(at).ok()?;
    let to = from.checked_add(usize::try_from(n).ok()?)?;
    bytes.get(from..to).map(<[u8]>::to_vec)
}

/// [`judge`] with `most` for [`MOST_VALUES`].
pub(crate) fn judge_within(
    len: u64,
    most: u64,
    piece: impl FnMut(u64, u64) -> Option<Vec<u8>>,
) -> std::result::Result<Held, String> {
    let held = walk(len, piece, None);
    if held.long_list {
        return Err(format!(
            "its TIFF directories list over {MOST_LISTED} offsets to more; not read"
        ));
    }
    if held.ifds > MOST_IFDS {
        return Err(format!(
            "its TIFF structure holds over {MOST_IFDS} directories; not read"
        ));
    }
    if held.values > most {
        return Err(format!(
            "its TIFF directories ask for {} MB of values, over the {} MB read; not read",
            held.values >> 20,
            most >> 20
        ));
    }
    if held.bulk > len {
        return Err(format!(
            "its TIFF directories ask for {} MB of bulk values, more than the file holds; not read",
            held.bulk >> 20
        ));
    }
    Ok(held)
}

/// Where a TIFF-based raw's main raw data lies: the end of its last
/// strip or tile, and the bytes of all of them; and where the last of
/// every image the directories name ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RawData {
    pub(crate) end: u64,
    pub(crate) bytes: u64,
    pub(crate) images_end: u64,
}

/// The images the directories of the chain and their sub-directories
/// name, each its NewSubfileType and its strips' or tiles' (offset,
/// length) pairs; `gave_up` once their lists came to more than
/// [`MOST_PIECE_BYTES`].
#[derive(Debug, Default)]
struct Images {
    found: Vec<(u64, Vec<(u64, u64)>)>,
    budget_used: u64,
    gave_up: bool,
}

/// The most bytes of strip and tile lists [`raw_data`] reads of one
/// file. A real raw's come to a few KB (an uncompressed NEF's strip a
/// row, some 64 KB); a damaged one may list millions.
const MOST_PIECE_BYTES: u64 = 4 << 20;

const NEW_SUBFILE_TYPE: u16 = 0x00fe;
const STRIP_OFFSETS: u16 = 0x0111;
const STRIP_COUNTS: u16 = 0x0117;
const TILE_OFFSETS: u16 = 0x0144;
const TILE_COUNTS: u16 = 0x0145;

/// Where an RW2's raw data starts, which rawler reads it from before
/// its StripOffsets; in any other TIFF this tag is MinSampleValue.
const RW2_RAW_DATA_OFFSET: u16 = 0x0118;

/// What an RW2 opens with: a little-endian TIFF of magic 85.
const RW2_MAGIC: &[u8] = b"IIU\0";

/// Where the main raw data of the TIFF-based file of `len` bytes lies:
/// of the images its directories name with a NewSubfileType of 0 (or
/// none), the one of the most bytes, as a NEF's raw, a CR2's fourth
/// directory, or a DNG's main image is. Found by the same bounded
/// walk as [`judge`]; `None` for a file with no TIFF at its head (a
/// RAF, a CR3), or one where no such image is named whole with some
/// bytes.
pub(crate) fn raw_data(
    len: u64,
    mut piece: impl FnMut(u64, u64) -> Option<Vec<u8>>,
) -> Option<RawData> {
    let head = piece(0, 2)?;
    if head != b"II" && head != b"MM" {
        return None;
    }
    let mut images = Images::default();
    walk(len, piece, Some(&mut images));
    if images.gave_up {
        return None;
    }
    let total = |pieces: &[(u64, u64)]| {
        pieces
            .iter()
            .fold(0u64, |sum, &(_, n)| sum.saturating_add(n))
    };
    let (_, raw) = images
        .found
        .iter()
        .filter(|(subfile, _)| *subfile == 0)
        .max_by_key(|(_, pieces)| total(pieces))?;
    let end = |pieces: &[(u64, u64)]| pieces.iter().map(|&(at, n)| at.saturating_add(n)).max();
    Some(RawData {
        end: end(raw)?,
        bytes: total(raw),
        images_end: images.found.iter().filter_map(|(_, p)| end(p)).max()?,
    })
}

/// The SHORT or LONG values of an entry, read inline or where it
/// points, counted against the [`Images`] budget; `None` for another
/// type, none at all, or a list past the budget or the file.
fn numbers_of(
    dir: &Dir,
    entry: &[u8; 12],
    piece: &mut impl FnMut(u64, u64) -> Option<Vec<u8>>,
    images: &mut Images,
) -> Option<Vec<u64>> {
    let size = match u16_of(&entry[2..4], dir.little) {
        3 => 2,
        4 => 4,
        _ => return None,
    };
    let n = u32_of(&entry[4..8], dir.little);
    let bytes = n.checked_mul(size)?;
    if n == 0 {
        return None;
    }
    let raw = if bytes <= 4 {
        entry[8..8 + bytes as usize].to_vec()
    } else {
        images.budget_used = images.budget_used.saturating_add(bytes);
        if images.budget_used > MOST_PIECE_BYTES {
            images.gave_up = true;
            return None;
        }
        piece(dir.base + u32_of(&entry[8..12], dir.little), bytes)?
    };
    Some(
        raw.chunks_exact(size as usize)
            .map(|c| {
                if size == 2 {
                    u64::from(u16_of(c, dir.little))
                } else {
                    u32_of(c, dir.little)
                }
            })
            .collect(),
    )
}

/// What rawler would hold of the file's directories; nothing for a
/// file with no TIFF at its head and no RAF. With `images`, the images
/// the chain and its sub-directories name are gathered into it too.
fn walk(
    len: u64,
    mut piece: impl FnMut(u64, u64) -> Option<Vec<u8>>,
    mut images: Option<&mut Images>,
) -> Held {
    let mut held = Held::default();
    let Some(head) = piece(0, 16) else {
        return held;
    };
    let bases: Vec<u64> = if head.starts_with(b"II") || head.starts_with(b"MM") {
        vec![0]
    } else if head.starts_with(super::rawler_backend::RAF_MAGIC) {
        // The JPEG's EXIF and the TIFF at the CFA pointer, as rawler's
        // RAF decoder reads them.
        let Some(header) = piece(84, 20) else {
            return held;
        };
        let be = |at: usize| u64::from(u32::from_be_bytes(header[at..at + 4].try_into().unwrap()));
        vec![be(0) + 12, be(16)]
    } else {
        return held;
    };
    let rw2 = head.starts_with(RW2_MAGIC);
    let mut queue = Vec::new();
    for base in bases {
        let Some(header) = piece(base, 8) else {
            continue;
        };
        let little = match &header[..2] {
            b"II" => true,
            b"MM" => false,
            _ => continue,
        };
        // As rawler's reader: another magic is no TIFF (a Phase One
        // IIQ's `IIII`).
        if !matches!(u16_of(&header[2..4], little), 42 | 85 | 21330 | 20306) {
            continue;
        }
        let first = u32_of(&header[4..8], little);
        if first != 0 {
            queue.push(Dir {
                at: base + first,
                base,
                little,
                kind: Kind::Chain,
            });
        }
    }
    let mut chained = HashSet::new();
    while let Some(dir) = queue.pop() {
        if dir.kind == Kind::Chain && !chained.insert(dir.at) {
            continue;
        }
        held.ifds += 1;
        if held.ifds > MOST_IFDS {
            break;
        }
        let Some(count) = piece(dir.at, 2) else {
            continue;
        };
        let count = usize::from(u16_of(&count, dir.little));
        let read = count.min(MOST_ENTRIES);
        // rawler reads entries as far as the stream goes.
        let fits = (len.saturating_sub(dir.at + 2) / 12) as usize;
        let Some(entries) = piece(dir.at + 2, read.min(fits) as u64 * 12) else {
            continue;
        };
        let (mut subfile, mut offsets, mut counts) = (0, None, None);
        let mut rw2_offset = None;
        for (i, entry) in entries.as_chunks::<12>().0.iter().enumerate() {
            let tag = u16_of(&entry[0..2], dir.little);
            if let Some(images) = images.as_deref_mut()
                && dir.kind != Kind::Note
            {
                match tag {
                    NEW_SUBFILE_TYPE => {
                        subfile = numbers_of(&dir, entry, &mut piece, images)
                            .and_then(|v| v.first().copied())
                            .unwrap_or(0)
                    }
                    STRIP_OFFSETS | TILE_OFFSETS => {
                        offsets = numbers_of(&dir, entry, &mut piece, images)
                    }
                    STRIP_COUNTS | TILE_COUNTS => {
                        counts = numbers_of(&dir, entry, &mut piece, images)
                    }
                    RW2_RAW_DATA_OFFSET if rw2 && dir.kind == Kind::Chain => {
                        rw2_offset = numbers_of(&dir, entry, &mut piece, images)
                    }
                    _ => {}
                }
            }
            let kind = u16_of(&entry[2..4], dir.little);
            let n = u32_of(&entry[4..8], dir.little);
            let known = if kind == 0 || kind > 13 { 7 } else { kind };
            let bytes = n << SHIFTS[usize::from(known)];
            let value_at = u32_of(&entry[8..12], dir.little);
            let inside =
                bytes <= len && (dir.kind == Kind::Note || dir.base + value_at + bytes <= len);
            if bytes > 4 && inside {
                // A rational is read twice over: its words, then its pairs.
                let alloc = if matches!(kind, 5 | 10) {
                    bytes * 2
                } else {
                    bytes
                };
                if BULK.contains(&tag) {
                    held.bulk = held.bulk.saturating_add(alloc);
                } else {
                    held.values = held.values.saturating_add(alloc);
                }
            }
            let entry_at = dir.at + 2 + i as u64 * 12;
            if dir.kind == Kind::Chain && SUBS.contains(&tag) {
                for at in sub_offsets(
                    &dir,
                    entry_at,
                    (kind, n, bytes, value_at),
                    MOST_SUBS,
                    &mut piece,
                    &mut held,
                ) {
                    queue.push(Dir {
                        at: dir.base + at,
                        kind: Kind::Sub,
                        ..dir
                    });
                }
            }
            // A DNG's extra camera profiles, each a header of its own
            // with its directory's offset counted from it.
            if dir.kind == Kind::Chain && tag == EXTRA_PROFILES && matches!(kind, 4 | 13) {
                let offsets = sub_offsets(
                    &dir,
                    entry_at,
                    (kind, n, bytes, value_at),
                    MOST_IFDS,
                    &mut piece,
                    &mut held,
                );
                for at in offsets.into_iter().map(|o| dir.base + o) {
                    let Some(header) = piece(at, 8) else {
                        continue;
                    };
                    let little = match &header[..2] {
                        b"II" => true,
                        b"MM" => false,
                        _ => continue,
                    };
                    let ifd = u32_of(&header[4..8], little);
                    if u16_of(&header[2..4], little) == PROFILE_MAGIC && ifd >= 8 {
                        queue.push(Dir {
                            at: at + ifd,
                            base: at,
                            little,
                            kind: Kind::Sub,
                        });
                    }
                }
            }
            if dir.kind == Kind::Sub && tag == MAKER_NOTE && kind == 7 && bytes > 4 && inside {
                queue.extend(note_dirs(&dir, value_at, &mut piece));
            }
        }
        // A Panasonic DC-S1R's StripOffsets is 0xFFFFFFFF, beside a real
        // StripByteCounts: the raw data is where its RawDataOffset says.
        if let (Some(images), Some(offsets), Some(counts)) =
            (images.as_deref_mut(), rw2_offset.or(offsets), counts)
            && offsets.len() == counts.len()
        {
            // A piece of no length names nothing (a Panasonic RW2's
            // StripByteCounts are 0, its StripOffsets anything).
            let pieces: Vec<_> = offsets
                .iter()
                .zip(&counts)
                .filter(|&(_, &n)| n > 0)
                .map(|(&at, &n)| (dir.base + at, n))
                .collect();
            if !pieces.is_empty() {
                images.found.push((subfile, pieces));
            }
        }
        // rawler ends the chain at a directory it stopped short in.
        if dir.kind == Kind::Chain && count <= MOST_ENTRIES {
            let next =
                piece(dir.at + 2 + count as u64 * 12, 4).map_or(0, |b| u32_of(&b, dir.little));
            if next != 0 {
                queue.push(Dir {
                    at: dir.base + next,
                    ..dir
                });
            }
        }
    }
    held
}

/// The offsets of the directories a sub-directory tag points at, as
/// rawler takes them: a LONG or IFD value's each, once, the first
/// `most`;
/// an UNDEFINED one, or one of a type it does not know, at the value's
/// own place.
fn sub_offsets(
    dir: &Dir,
    entry_at: u64,
    (kind, n, bytes, value_at): (u16, u64, u64, u64),
    most: usize,
    piece: &mut impl FnMut(u64, u64) -> Option<Vec<u8>>,
    held: &mut Held,
) -> Vec<u64> {
    match kind {
        4 | 13 => {
            let words = if bytes <= 4 {
                piece(entry_at + 8, 4)
            } else if n > MOST_LISTED {
                // rawler reads it if it lies in the file; a list past
                // the file's end it passes over, as the walk does.
                held.long_list |= piece(dir.base + value_at + bytes - 1, 1).is_some();
                return Vec::new();
            } else {
                piece(dir.base + value_at, bytes)
            };
            let Some(words) = words else {
                return Vec::new();
            };
            let mut once = HashSet::new();
            words
                .as_chunks::<4>()
                .0
                .iter()
                .take(n as usize)
                .map(|w| u32_of(w, dir.little))
                .filter(|o| once.insert(*o))
                .take(most)
                .collect()
        }
        0 | 7 | 14.. if bytes <= 4 => vec![(entry_at + 8).saturating_sub(dir.base)],
        0 | 7 | 14.. => vec![value_at],
        _ => Vec::new(),
    }
}

/// Where rawler's `parse_makernote` looks for the directory of the
/// maker note at `value_at`, by the maker's name at its head; nothing
/// for a note with no name rawler knows there. rawler parses a note
/// only for some formats, and a note of another maker's (Panasonic's,
/// Leica's) read where it would look holds no directory but bytes
/// that would be taken for a damaged one: a note without a name is
/// not judged.
fn note_dirs(
    dir: &Dir,
    value_at: u64,
    piece: &mut impl FnMut(u64, u64) -> Option<Vec<u8>>,
) -> Vec<Dir> {
    let at = dir.base + value_at;
    let Some(head) = piece(at, 16) else {
        return Vec::new();
    };
    let order = |off: usize, or: bool| match head.get(off..off + 2) {
        Some(b"II") => true,
        Some(b"MM") => false,
        _ => or,
    };
    let note = |at: u64, little: bool| Dir {
        at,
        base: dir.base,
        little,
        kind: Kind::Note,
    };
    let mut off = 0;
    if head.starts_with(b"OLYMP") {
        off += 8;
        if head.starts_with(b"OLYMPUS") {
            off += 4;
        }
    }
    if head.starts_with(b"EPSON") {
        off += 8;
    }
    if head.starts_with(b"FUJIFILM") {
        off += 12;
    }
    if head.starts_with(b"SONY DSC ") {
        off += 12;
    }
    if head.starts_with(b"AOC\0") {
        off += 4;
    }
    if head.starts_with(b"PENTAX") {
        off += 8;
        return vec![note(at + 10, order(off, false))];
    }
    if head.starts_with(b"Nikon\0\x02") {
        off += 10;
        return vec![note(at + 18, order(off, false))];
    }
    if off == 0 {
        return Vec::new();
    }
    let mut little = dir.little;
    if head.get(off..off + 2) == Some(b"II") {
        off += 2;
        little = true;
    }
    if head.get(off..off + 2) == Some(b"MM") {
        off += 2;
        little = false;
    }
    vec![note(at + off as u64, little)]
}

fn u16_of(b: &[u8], little: bool) -> u16 {
    let b = [b[0], b[1]];
    if little {
        u16::from_le_bytes(b)
    } else {
        u16::from_be_bytes(b)
    }
}

fn u32_of(b: &[u8], little: bool) -> u64 {
    let b = [b[0], b[1], b[2], b[3]];
    u64::from(if little {
        u32::from_le_bytes(b)
    } else {
        u32::from_be_bytes(b)
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// `tiff` with a directory chained after its last one: `entries`
    /// entries of unknown tags, each a BYTE value of `each` bytes at
    /// the file's ninth byte, inside the file once it is padded to
    /// hold one. A damaged directory as rawler meets one: every value
    /// it points at read whole.
    pub(crate) fn with_garbage_ifd(mut tiff: Vec<u8>, entries: u16, each: u32) -> Vec<u8> {
        assert!(tiff.starts_with(b"II"));
        let u32_at = |t: &[u8], at: usize| u32::from_le_bytes(t[at..at + 4].try_into().unwrap());
        let mut at = u32_at(&tiff, 4) as usize;
        loop {
            let count = u16::from_le_bytes([tiff[at], tiff[at + 1]]) as usize;
            let next_at = at + 2 + count * 12;
            match u32_at(&tiff, next_at) {
                0 => {
                    at = next_at;
                    break;
                }
                next => at = next as usize,
            }
        }
        let need = 8 + each as usize;
        if tiff.len() < need {
            tiff.resize(need, 0);
        }
        if tiff.len() % 2 == 1 {
            tiff.push(0);
        }
        let ifd = tiff.len() as u32;
        tiff[at..at + 4].copy_from_slice(&ifd.to_le_bytes());
        tiff.extend_from_slice(&entries.to_le_bytes());
        for i in 0..entries {
            tiff.extend_from_slice(&(0xd000 + i).to_le_bytes());
            tiff.extend_from_slice(&1u16.to_le_bytes());
            tiff.extend_from_slice(&each.to_le_bytes());
            tiff.extend_from_slice(&8u32.to_le_bytes());
        }
        tiff.extend_from_slice(&0u32.to_le_bytes());
        tiff
    }

    /// A TIFF of one directory: `entries` of (tag, type, count, value).
    fn a_tiff(len: usize, entries: &[(u16, u16, u32, u32)]) -> Vec<u8> {
        let mut t = vec![0u8; len];
        t[..8].copy_from_slice(&[b'I', b'I', 42, 0, 8, 0, 0, 0]);
        t[8..10].copy_from_slice(&(entries.len() as u16).to_le_bytes());
        for (i, &(tag, kind, n, v)) in entries.iter().enumerate() {
            let at = 10 + i * 12;
            t[at..at + 2].copy_from_slice(&tag.to_le_bytes());
            t[at + 2..at + 4].copy_from_slice(&kind.to_le_bytes());
            t[at + 4..at + 8].copy_from_slice(&n.to_le_bytes());
            t[at + 8..at + 12].copy_from_slice(&v.to_le_bytes());
        }
        t
    }

    /// What rawler's own reader holds of a file's directories: the
    /// bytes of every value it keeps, the chain's and their
    /// sub-directories'.
    pub(crate) fn rawler_holds(bytes: &[u8]) -> u64 {
        use ::rawler::formats::tiff::reader::TiffReader;
        use ::rawler::formats::tiff::{GenericTiffReader, IFD, Value};
        fn value_bytes(e: &::rawler::formats::tiff::Entry) -> u64 {
            u64::from(e.count())
                * match &e.value {
                    Value::Short(_) | Value::SShort(_) => 2,
                    Value::Long(_) | Value::SLong(_) | Value::Float(_) => 4,
                    Value::Rational(_) | Value::SRational(_) | Value::Double(_) => 8,
                    _ => 1,
                }
        }
        fn of(ifd: &IFD) -> u64 {
            let own: u64 = ifd.entries().values().map(value_bytes).sum();
            own + ifd.sub_ifds().values().flatten().map(of).sum::<u64>()
        }
        let reader = GenericTiffReader::new_with_buffer(bytes, 0, 0, None).unwrap();
        reader.file().chain.iter().map(of).sum()
    }

    /// The hole: a damaged directory of 200 entries each pointing at
    /// the same 256 KB of a file of 256 KB has rawler hold 50 MB, 200
    /// times the file, and the judge counts what rawler holds.
    #[test]
    fn a_damaged_directory_has_rawler_hold_its_every_value() {
        let tiff = with_garbage_ifd(a_tiff(64, &[(0x0100, 3, 1, 16)]), 200, 256 << 10);
        let holds = rawler_holds(&tiff);
        assert!(holds >= 200 * (256 << 10), "{holds}");
        assert!(holds > 150 * tiff.len() as u64, "{holds} of {}", tiff.len());
        let held = walk(tiff.len() as u64, |at, n| slice(&tiff, at, n), None);
        assert!(held.values >= 200 * (256 << 10), "{held:?} against {holds}");
        assert!(judge_bytes(&tiff).is_err());
    }

    /// A real file's values stand: a value of its own bytes, under the
    /// budget, and a bulk tag's of most of the file.
    #[test]
    fn a_tiff_whose_values_lie_apart_is_read() {
        let tiff = a_tiff(4 << 20, &[(0x0100, 3, 1, 16), (0xd000, 1, 1 << 20, 1024)]);
        let held = judge_within(tiff.len() as u64, 2 << 20, |at, n| slice(&tiff, at, n)).unwrap();
        assert_eq!(held.values, 1 << 20);
        let tiff = a_tiff(4 << 20, &[(0xc68c, 7, 3 << 20, 1024)]);
        let held = judge_within(tiff.len() as u64, 1 << 20, |at, n| slice(&tiff, at, n)).unwrap();
        assert_eq!((held.values, held.bulk), (0, 3 << 20));
    }

    /// Values past the budget, bulk values past the file's length, and
    /// a chain longer than the most are each refused; a value that does
    /// not fit in the file is one rawler passes over, and is not counted.
    #[test]
    fn a_tiff_past_its_bounds_is_refused() {
        let tiff = a_tiff(
            1 << 20,
            &[(0xd000, 1, 600 << 10, 16), (0xd001, 4, 150 << 10, 16)],
        );
        assert!(judge_within(tiff.len() as u64, 1 << 20, |at, n| slice(&tiff, at, n)).is_err());
        let tiff = a_tiff(
            1 << 20,
            &[(0xc68c, 7, 900 << 10, 16), (0xc740, 7, 900 << 10, 16)],
        );
        assert!(judge_bytes(&tiff).unwrap_err().contains("bulk"));
        let tiff = a_tiff(1 << 20, &[(0xd000, 1, 900 << 10, 200 << 10)]);
        assert_eq!(judge_bytes(&tiff).unwrap().values, 0);
        // A chain of directories each pointing at the next.
        let mut tiff = vec![0u8; 8 + (MOST_IFDS + 2) * 18];
        tiff[..8].copy_from_slice(&[b'I', b'I', 42, 0, 8, 0, 0, 0]);
        for i in 0..=MOST_IFDS + 1 {
            let at = 8 + i * 18;
            tiff[at..at + 2].copy_from_slice(&1u16.to_le_bytes());
            tiff[at + 2..at + 4].copy_from_slice(&0x0100u16.to_le_bytes());
            tiff[at + 4..at + 6].copy_from_slice(&3u16.to_le_bytes());
            tiff[at + 6..at + 10].copy_from_slice(&1u32.to_le_bytes());
            let next = if i == MOST_IFDS + 1 { 0 } else { at + 18 };
            tiff[at + 14..at + 18].copy_from_slice(&(next as u32).to_le_bytes());
        }
        assert!(judge_bytes(&tiff).unwrap_err().contains("directories"));
    }

    /// A SubIFDs list whose first million offsets are one directory's
    /// and whose last few are damaged ones': rawler reads the list
    /// whole and parses all four directories, so the walk refuses the
    /// list rather than see only the first; a list within the most read
    /// is seen whole, its last offsets too.
    #[test]
    fn a_long_list_of_sub_directories_hides_none_from_the_walk() {
        let list_of = |repeats: usize| {
            let len = 6 << 20;
            let list_at = 4096;
            let n = repeats + 3;
            let empty = list_at + n * 4;
            let mut tiff = a_tiff(len, &[(0x014a, 4, n as u32, list_at as u32)]);
            let damaged: Vec<usize> = (0..3).map(|d| empty + 16 + d * 1300).collect();
            let offsets = std::iter::repeat_n(empty, repeats).chain(damaged.iter().copied());
            for (i, o) in offsets.enumerate() {
                let at = list_at + i * 4;
                tiff[at..at + 4].copy_from_slice(&(o as u32).to_le_bytes());
            }
            tiff[empty..empty + 2].copy_from_slice(&1u16.to_le_bytes());
            tiff[empty + 2..empty + 4].copy_from_slice(&0x0100u16.to_le_bytes());
            tiff[empty + 4..empty + 6].copy_from_slice(&3u16.to_le_bytes());
            tiff[empty + 6..empty + 10].copy_from_slice(&1u32.to_le_bytes());
            for d in damaged {
                tiff[d..d + 2].copy_from_slice(&100u16.to_le_bytes());
                for i in 0..100usize {
                    let at = d + 2 + i * 12;
                    tiff[at..at + 2].copy_from_slice(&(0xd000 + i as u16).to_le_bytes());
                    tiff[at + 2..at + 4].copy_from_slice(&1u16.to_le_bytes());
                    tiff[at + 4..at + 8].copy_from_slice(&(200u32 << 10).to_le_bytes());
                    tiff[at + 8..at + 12].copy_from_slice(&8u32.to_le_bytes());
                }
            }
            tiff
        };
        let hidden = list_of(MOST_LISTED as usize);
        assert!(rawler_holds(&hidden) > MOST_VALUES);
        let why = judge_bytes(&hidden).unwrap_err();
        assert!(why.contains("offsets"), "{why}");
        let seen = list_of(60_000);
        let why = judge_bytes(&seen).unwrap_err();
        assert!(why.contains("MB of values"), "{why}");
    }

    /// A damaged directory in the EXIF directory's maker note, where
    /// rawler's DNG and NEF readers parse one, is counted as one there.
    #[test]
    fn a_damaged_maker_note_is_counted() {
        let len = 1 << 20;
        // IFD0 points at the EXIF directory at 200, whose maker note at
        // 400, Fujifilm's, holds a directory at 412 of 100 entries of
        // 600 KB each.
        let mut tiff = a_tiff(len, &[(0x8769, 4, 1, 200)]);
        tiff[200..202].copy_from_slice(&1u16.to_le_bytes());
        tiff[202..214].copy_from_slice(
            &[
                0x927cu16.to_le_bytes().as_slice(),
                &7u16.to_le_bytes(),
                &2000u32.to_le_bytes(),
                &400u32.to_le_bytes(),
            ]
            .concat(),
        );
        tiff[400..412].copy_from_slice(b"FUJIFILM\x0c\0\0\0");
        let empty = judge_bytes(&tiff).unwrap();
        tiff[412..414].copy_from_slice(&100u16.to_le_bytes());
        for i in 0..100usize {
            let at = 414 + i * 12;
            tiff[at..at + 2].copy_from_slice(&(0x0100 + i as u16).to_le_bytes());
            tiff[at + 2..at + 4].copy_from_slice(&1u16.to_le_bytes());
            tiff[at + 4..at + 8].copy_from_slice(&(600u32 << 10).to_le_bytes());
            tiff[at + 8..at + 12].copy_from_slice(&0x7000_0000u32.to_le_bytes());
        }
        assert_eq!(empty.ifds, 3);
        let held = judge_bytes(&tiff).unwrap_err();
        assert!(held.contains("MB of values"), "{held}");
        // The same note with no maker's name rawler knows is not judged.
        tiff[400..412].fill(0);
        tiff[400..402].copy_from_slice(&100u16.to_le_bytes());
        assert!(judge_bytes(&tiff).is_ok());
    }
}
