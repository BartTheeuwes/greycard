//! A raw read only where its metadata is.
//!
//! The library's index wants a raw's camera, lens, exposure, date, kind
//! of mosaic, and maker's style, which sit in a few hundred KB at most
//! of a file of tens of MB. rawler reads from one buffer the file's
//! length, so the index gives it one: zeros, with the pieces the
//! format's own structure says the metadata is in read into place, in
//! a buffer from the pool (`decode::buffers`) the gaps of which are
//! never written. A
//! [`Sparse`] is that buffer and the file behind it; read through as a
//! stream, it fetches what is asked of it, so a reader that walks the
//! file itself (the maker's style, the CR3's boxes) is given the file's
//! own bytes and never a zero it did not ask for.
//!
//! What each format's pieces are:
//!
//! | Format | Pieces |
//! |---|---|
//! | All | the first 64 KB, the bytes the content hash reads |
//! | CR3 | the boxes' headers, the `moov` box, and the CTMD record its table points at |
//! | TIFF (NEF, ARW, DNG, ORF, RW2) | every IFD, every value stored outside its entry up to 256 KB, the maker note whole; an RW2's JPEG's EXIF segment |
//! | RAF | its header, the JPEG's EXIF as a TIFF, the RAF's own directory, and the TIFF at its CFA pointer |
//!
//! Never read: image data (strips, tiles, the samples a CR3's `mdat`
//! holds), the previews pointed at, and values over 256 KB (a DNG's
//! copy of the original raw and its look table, an RW2's JPEG but its
//! EXIF). Read all the same: a preview inside a maker note, as an
//! ORF's is, since the maker note is read whole.

use std::io::{Read, Seek, SeekFrom};

use ::rawler::formats::bmff::FileBox;

use super::buffers::{Buffers, Filled, Taken};
use super::tiff_budget::MOST_VALUES;

/// The blocks a [`Sparse`] reads in, so neighboring small reads (an
/// IFD and the values just past it) cost the file one read.
const BLOCK: u64 = 4096;

/// How much of the file's head is read first: what the content hash
/// reads, so a pass that hashes the file pays for these bytes once.
pub(crate) const HEAD: u64 = 64 * 1024;

/// The most IFDs a TIFF walk visits, and the most entries one may
/// hold: a file whose directories point at each other, or a count of
/// garbage, ends the walk instead of the read.
const MAX_IFDS: usize = 512;
const MAX_ENTRIES: u64 = 4096;

/// The largest value a walk reads: a maker note with a preview inside
/// it (Olympus's) is about a MB.
const MAX_VALUE: u64 = 16 << 20;

/// A file's length in zeros, with the pieces read so far in place.
pub(crate) struct Sparse<R> {
    file: R,
    len: u64,
    buf: Taken,
    /// Which [`BLOCK`]s are in `buf`: 1 for one that is, else 0.
    have: Vec<u8>,
    pos: u64,
    /// Bytes read from the file.
    read: u64,
    /// How many of `have` are 1: all of them, and a fetch is done
    /// before it looks.
    held: usize,
    /// Blocks looked at by fetches, for a test that a list of pieces
    /// costs its blocks and not its length.
    checks: u64,
    /// The first read the file failed (a share gone, no permission)
    /// since [`Sparse::take_failed`], as against a piece asked for past
    /// its end: for a walk that tells its caller nothing of an error.
    failed: Option<std::io::Error>,
}

impl<R: Read + Seek> Sparse<R> {
    /// A sparse copy of `file`, `len` bytes long, nothing read yet.
    /// An error for a file too long to hold as one buffer.
    /// Waits at the gate for its buffer ([`super::buffers`]).
    pub(crate) fn new(file: R, len: u64) -> std::io::Result<Self> {
        Self::new_in(file, len, super::buffers::global())
    }

    /// [`Sparse::new`] with its buffer from `buffers`.
    pub(crate) fn new_in(file: R, len: u64, buffers: &'static Buffers) -> std::io::Result<Self> {
        Self::with_buffer(file, len, |size| buffers.take(size))
    }

    /// [`Sparse::new`] with a buffer let go after, not pooled.
    pub(crate) fn unpooled(file: R, len: u64) -> std::io::Result<Self> {
        Self::with_buffer(file, len, |size| {
            super::buffers::global().take_unpooled(size)
        })
    }

    fn with_buffer(
        file: R,
        len: u64,
        take: impl FnOnce(usize) -> std::io::Result<Taken>,
    ) -> std::io::Result<Self> {
        let too_long = |_| std::io::Error::from(std::io::ErrorKind::OutOfMemory);
        let size = usize::try_from(len).map_err(too_long)?;
        let blocks = usize::try_from(len.div_ceil(BLOCK)).map_err(too_long)?;
        Ok(Sparse {
            file,
            len,
            // All zeros: pages never read are never written.
            buf: take(size)?,
            have: crate::fs::zeroed(blocks)?,
            pos: 0,
            read: 0,
            held: 0,
            checks: 0,
            failed: None,
        })
    }

    /// Read `n` bytes at `at` into place, as far as the file goes, in
    /// whole blocks, each run of blocks not yet read in one read.
    pub(crate) fn fetch(&mut self, at: u64, n: u64) -> std::io::Result<()> {
        let end = at.saturating_add(n).min(self.len);
        if at >= end || self.held == self.have.len() {
            return Ok(());
        }
        let (first, last) = (at / BLOCK, (end - 1) / BLOCK);
        let mut block = first;
        while block <= last {
            self.checks += 1;
            if self.have[block as usize] != 0 {
                block += 1;
                continue;
            }
            let run = block;
            while block <= last && self.have[block as usize] == 0 {
                block += 1;
            }
            let from = run * BLOCK;
            let to = (block * BLOCK).min(self.len);
            let read = self.file.seek(SeekFrom::Start(from)).and_then(|_| {
                self.file
                    .read_exact(self.buf.write(from as usize..to as usize))
            });
            if let Err(e) = read {
                self.failed
                    .get_or_insert_with(|| std::io::Error::new(e.kind(), e.to_string()));
                return Err(e);
            }
            self.read += to - from;
            self.have[run as usize..block as usize].fill(1);
            self.held += (block - run) as usize;
        }
        Ok(())
    }

    /// [`Sparse::fetch`] of each of `pieces`, `(offset, length)`, those
    /// that overlap or touch read as one: a list of many pieces over the
    /// same bytes costs the blocks they cover, once.
    pub(crate) fn fetch_all(&mut self, pieces: &[(u64, u64)]) -> std::io::Result<()> {
        let mut spans: Vec<(u64, u64)> = pieces
            .iter()
            .map(|&(at, n)| (at.min(self.len), at.saturating_add(n).min(self.len)))
            .filter(|(at, end)| at < end)
            .collect();
        spans.sort_unstable();
        let mut merged: Vec<(u64, u64)> = Vec::new();
        for (at, end) in spans {
            match merged.last_mut() {
                Some(last) if at <= last.1 => last.1 = last.1.max(end),
                _ => merged.push((at, end)),
            }
        }
        for (at, end) in merged {
            self.fetch(at, end - at)?;
        }
        Ok(())
    }

    /// Blocks looked at by fetches so far.
    #[cfg(test)]
    pub(crate) fn block_checks(&self) -> u64 {
        self.checks
    }

    /// `n` bytes at `at`, read first if they are not in place; an error
    /// for bytes past the end.
    pub(crate) fn piece(&mut self, at: u64, n: u64) -> std::io::Result<&[u8]> {
        let end = at
            .checked_add(n)
            .filter(|&end| end <= self.len)
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::UnexpectedEof))?;
        self.fetch(at, n)?;
        Ok(&self.buf[at as usize..end as usize])
    }

    /// The first read the file failed since this was last asked, if any.
    pub(crate) fn take_failed(&mut self) -> Option<std::io::Error> {
        self.failed.take()
    }

    /// The file's length.
    pub(crate) fn file_len(&self) -> u64 {
        self.len
    }

    /// The bytes read from the file so far.
    pub(crate) fn read_so_far(&self) -> u64 {
        self.read
    }

    /// `f` given what is read so far as rawler's source, of `path`; the
    /// buffer is this one's again after, to read more into.
    pub(crate) fn with_source<T>(
        &mut self,
        path: &std::path::Path,
        f: impl FnOnce(&::rawler::rawsource::RawSource) -> T,
    ) -> T {
        self.buf.shared(|shared| {
            f(&::rawler::rawsource::RawSource::new_from_shared_vec(shared).with_path(path))
        })
    }

    /// The buffer and the bytes read from the file into it.
    pub(crate) fn into_parts(self) -> (Filled, u64) {
        (self.buf.into_filled(), self.read)
    }

    /// The buffer with every block not read set to `byte`: a reader
    /// whose answer changes with it looked at bytes never read.
    #[cfg(test)]
    pub(crate) fn filled(&self, byte: u8) -> Vec<u8> {
        let mut buf = self.buf.to_vec();
        for (block, have) in self.have.iter().enumerate() {
            if *have == 0 {
                let from = block * BLOCK as usize;
                let to = (from + BLOCK as usize).min(buf.len());
                buf[from..to].fill(byte);
            }
        }
        buf
    }

    /// The buffer, to change what was read in a test.
    #[cfg(test)]
    pub(crate) fn buf_mut(&mut self) -> &mut [u8] {
        self.buf.write(0..self.len as usize)
    }
}

impl<R: Read + Seek> Read for Sparse<R> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let n = (out.len() as u64).min(self.len.saturating_sub(self.pos));
        if n == 0 {
            return Ok(0);
        }
        let at = self.pos;
        out[..n as usize].copy_from_slice(self.piece(at, n)?);
        self.pos += n;
        Ok(n as usize)
    }
}

impl<R: Read + Seek> Seek for Sparse<R> {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let pos = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(d) => self.len.checked_add_signed(d),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d),
        }
        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
        self.pos = pos;
        Ok(pos)
    }
}

/// Read into `sparse` the pieces of the file a probe and its image's
/// description are in, by the format its head says it is; false for a
/// format with no such pieces known, which is read whole.
pub(crate) fn fetch_metadata<R: Read + Seek>(sparse: &mut Sparse<R>) -> std::io::Result<bool> {
    sparse.fetch(0, HEAD)?;
    let head: [u8; 16] = match sparse.piece(0, 16) {
        Ok(b) => b.try_into().expect("16 bytes"),
        Err(_) => return Ok(false),
    };
    if &head[4..8] == b"ftyp" && &head[8..12] == b"crx " {
        return cr3(sparse);
    }
    if head.starts_with(super::rawler_backend::RAF_MAGIC) {
        return raf(sparse);
    }
    if head.starts_with(b"II") || head.starts_with(b"MM") {
        let walked = tiff(sparse, 0, &[])?.is_some();
        if walked && head.starts_with(RW2_MAGIC) {
            // A failed read fails the pieces, which its callers then
            // read on from (a whole read, or one tried again), so a
            // dropped share never gives a row without its GPS.
            rw2_jpeg_exif(sparse)?;
        }
        return Ok(walked);
    }
    Ok(false)
}

/// An RW2's head: a little-endian TIFF's with 0x55 for 42.
const RW2_MAGIC: &[u8] = b"IIU\0";

/// Panasonic's JpgFromRaw, the JPEG an RW2 embeds, in IFD0.
const RW2_JPEG: u16 = 0x002e;

/// The most segments before the JPEG's EXIF looked past: it is the
/// first, or follows a JFIF APP0.
const MAX_JPEG_SEGMENTS: usize = 8;

/// The APP1 EXIF segment of an RW2's embedded JPEG, read whole: some
/// bodies keep the GPS IFD and the maker note only there, and the JPEG
/// itself is too long for the walk ([`BULK`]). The index's read has it
/// already where the maker's style was read from it, but a probe
/// without the style (an import's, a Lightroom folder's) does not.
/// Its length is the segment's own, at most 64 KB. A JPEG that is
/// absent, out of the file, or has no such segment among its first
/// few reads nothing more.
fn rw2_jpeg_exif<R: Read + Seek>(sparse: &mut Sparse<R>) -> std::io::Result<()> {
    let Some((_, n, at)) = ifd0_entries(sparse)?
        .and_then(|(_, entries)| entries.into_iter().find(|e| e.0 == RW2_JPEG))
        .map(|(_, kind, n, value)| (kind, u64::from(n), u64::from(value)))
        .filter(|&(kind, n, _)| kind == 7 && n > 4)
    else {
        return Ok(());
    };
    let Some(end) = at.checked_add(n).filter(|&end| end <= sparse.len) else {
        return Ok(());
    };
    // Inside the file, checked above: a piece that fails is the disk's.
    if sparse.piece(at, 2)? != [0xff, 0xd8] {
        return Ok(());
    }
    let mut segment = at + 2;
    for _ in 0..MAX_JPEG_SEGMENTS {
        // A marker, an APPn's, and the length after it, which counts
        // itself and not the marker.
        if segment.checked_add(10).is_none_or(|e| e > end) {
            return Ok(());
        }
        let header = sparse.piece(segment, 10)?;
        let (marker, len) = (
            header[1],
            u64::from(u16::from_be_bytes([header[2], header[3]])),
        );
        if header[0] != 0xff || !(0xe0..=0xef).contains(&marker) || len < 2 {
            return Ok(());
        }
        let next = segment + 2 + len;
        if next > end {
            return Ok(());
        }
        if marker == 0xe1 && len >= 8 && &header[4..10] == b"Exif\0\0" {
            return sparse.fetch(segment, 2 + len);
        }
        segment = next;
    }
    Ok(())
}

/// Read into `sparse` a TIFF's every directory and its values as
/// [`fetch_metadata`] reads a TIFF's: false for a head that is no
/// TIFF's, or a walk that left out something rawler's TIFF reader
/// reads and a preview depends on ([`Walked::left_out`]), which that
/// reader would find zeros in.
pub(crate) fn fetch_tiff<R: Read + Seek>(sparse: &mut Sparse<R>) -> std::io::Result<bool> {
    sparse.fetch(0, HEAD)?;
    let Some(walked) = tiff(sparse, 0, &[])? else {
        return Ok(false);
    };
    if let Some((why, tag)) = walked.left_out {
        log::debug!("The TIFF walk left out {why} (tag {tag:#06x})");
    }
    Ok(walked.left_out.is_none())
}

/// A CR3's boxes, walked by rawler's own parser through the sparse
/// file so it reads the headers and the `moov` box it wants, and then
/// the CTMD record (the exposure and the focal length) where the CTMD
/// track's table says the first sample is.
fn cr3<R: Read + Seek>(sparse: &mut Sparse<R>) -> std::io::Result<bool> {
    let filebox = FileBox::parse(&mut *sparse).map_err(std::io::Error::other)?;
    let ctmd = filebox
        .moov
        .traks
        .iter()
        .find(|trak| trak.mdia.minf.stbl.stsd.ctmd.is_some())
        .and_then(|trak| trak.mdia.minf.stbl.get_sample_offset(1));
    if let Some((at, n)) = ctmd {
        sparse.fetch(at as u64, n as u64)?;
    }
    Ok(true)
}

/// A RAF: the header's pointers, the embedded JPEG's EXIF (a TIFF
/// twelve bytes into the JPEG), the RAF's directory, and the TIFF at
/// the CFA pointer with its Fujifilm sub-IFD; where that pointer holds
/// no TIFF it points at the samples, which are not read.
fn raf<R: Read + Seek>(sparse: &mut Sparse<R>) -> std::io::Result<bool> {
    let header = sparse.piece(0, 108)?.to_vec();
    let be = |at: usize| u64::from(u32::from_be_bytes(header[at..at + 4].try_into().unwrap()));
    let (jpeg, directory, directory_len, cfa) = (be(84), be(92), be(96), be(100));
    if tiff(sparse, jpeg + 12, &[])?.is_none() {
        return Ok(false);
    }
    sparse.fetch(directory, directory_len.min(MAX_VALUE))?;
    // The Fujifilm IFD rawler follows from the CFA's TIFF.
    const FUJI_IFD: u16 = 0xf000;
    tiff(sparse, cfa, &[FUJI_IFD])?;
    Ok(true)
}

/// Tags whose entries point at more IFDs.
const SUB_IFDS: [u16; 4] = [
    0x014a, // SubIFDs
    0x8769, // Exif
    0x8825, // GPS
    0xa005, // Interoperability
];

/// Sony's SR2Private: in an ARW, four bytes that point at an IFD; in
/// a DNG, Adobe's private data, a value longer than that.
const SR2_PRIVATE: u16 = 0xc634;

/// In SR2Private's IFD, where the encrypted block with the white
/// balance and the levels is, and how long it is.
const SONY_OFFSET: u16 = 0x7200;
const SONY_LENGTH: u16 = 0x7201;

/// Values longer than this are a file's or an image's, or tables a
/// probe has no use for, and are never read: a DNG's copy of the
/// original raw and its profile's look table, an RW2's JPEG and its
/// second image. The maker note and Adobe's private data (a DNG's
/// copy of the maker note) are read whatever their length.
const BULK: u64 = 256 * 1024;

/// The maker note's tag.
const MAKER_NOTE: u16 = 0x927c;

/// The most pointers to IFDs a walk holds at once, and the most it
/// takes from one entry.
const MAX_QUEUED: usize = MAX_IFDS;
const MAX_POINTERS: usize = 64;

/// The most bytes of lists of pointers a walk reads, an entry's list
/// counted for every entry that names it: what the budget rawler's
/// reads are judged by ([`super::tiff_budget`]) lets all such values
/// come to. A real file's lists are a few offsets each.
const MOST_LISTS: u64 = MOST_VALUES;

/// How a TIFF walk went: the IFDs it read, the most it held to read
/// at once, and whether it read all rawler's TIFF reader reads that a
/// preview depends on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Walked {
    pub(crate) ifds: usize,
    pub(crate) most_queued: usize,
    /// The first thing the walk left out that rawler reads, and its
    /// tag (0 for none), `None` for nothing: an
    /// IFD past [`MAX_IFDS`] or a full queue, one of more than
    /// [`MAX_ENTRIES`] (rawler reads its first 4096) or whose entries
    /// run past the file's end, a value inside the file not fetched
    /// but one of [`UNREAD_BULK`], all that comes after values or lists
    /// past the most read, or a sub-IFD pointer of a type
    /// rawler follows and the walk does not (UNDEFINED, or a type it
    /// does not know).
    pub(crate) left_out: Option<(&'static str, u16)>,
}

impl Walked {
    fn leave_out(&mut self, why: &'static str, tag: u16) {
        self.left_out.get_or_insert((why, tag));
    }
}

/// The bulk tags a DNG's preview never depends on: rawler's DNG
/// decoder reads none of them for its preview, its thumbnail, or its
/// metadata, only for its raw image or its own writer. A value of any
/// other tag the walk leaves out makes the walk incomplete.
const UNREAD_BULK: [u16; 19] = [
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
];

/// The tags rawler's TIFF reader follows to sub-IFDs: of type LONG or
/// IFD, as the walk does, and of type UNDEFINED or one it does not
/// know, at the value's own place, which the walk does not.
const RAWLER_SUB_IFDS: [u16; 3] = [0x014a, 0x8769, 0x8825];

/// The TIFF whose header is at `base`, its offsets counted from there:
/// every IFD (the chain, the sub-IFDs, `subs`), and every value stored
/// outside its entry but a [`BULK`] one, to [`MAX_IFDS`] IFDs. None
/// when `base` holds no TIFF header. A value is only fetched into
/// place, never copied out, but for the pointers the walk follows.
///
/// A real file's values each lie in their own bytes, so together they
/// come to less than the file. The walk ends where its lists of
/// pointers come to more than [`MOST_LISTS`], or its maker notes and
/// private data to more than the file and [`MOST_VALUES`] together:
/// entries that all name the same bytes.
pub(crate) fn tiff<R: Read + Seek>(
    sparse: &mut Sparse<R>,
    base: u64,
    subs: &[u16],
) -> std::io::Result<Option<Walked>> {
    let Ok(header) = sparse.piece(base, 8) else {
        return Ok(None);
    };
    let little = match &header[..2] {
        b"II" => true,
        b"MM" => false,
        _ => return Ok(None),
    };
    let u16_of = |b: &[u8]| {
        let b = [b[0], b[1]];
        if little {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        }
    };
    let u32_of = |b: &[u8]| {
        let b = [b[0], b[1], b[2], b[3]];
        u64::from(if little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    };
    let mut queue = vec![u32_of(&header[4..8])];
    let mut walked = Walked {
        ifds: 0,
        most_queued: 1,
        left_out: None,
    };
    let most_large = sparse.len.saturating_add(MOST_VALUES);
    let (mut large, mut listed) = (0u64, 0u64);
    let mut seen = std::collections::HashSet::new();
    while let Some(offset) = queue.pop() {
        if offset == 0 || !seen.insert(offset) {
            continue;
        }
        if walked.ifds >= MAX_IFDS {
            walked.leave_out("a directory past the most walked", 0);
            break;
        }
        let at = base + offset;
        let Ok(count) = sparse.piece(at, 2).map(u16_of) else {
            continue;
        };
        let count = u64::from(count);
        if count == 0 {
            continue;
        }
        if count > MAX_ENTRIES {
            walked.leave_out("a directory of too many entries", 0);
            continue;
        }
        // The next IFD's pointer may be cut off where the entries are
        // not: rawler takes that for the chain's end.
        let entries = match sparse.piece(at + 2, count * 12 + 4) {
            Ok(e) => e.to_vec(),
            Err(_) => match sparse.piece(at + 2, count * 12) {
                Ok(e) => [e, &[0u8; 4][..]].concat(),
                Err(_) => {
                    walked.leave_out("entries past the end", 0);
                    continue;
                }
            },
        };
        walked.ifds += 1;
        let mut pointers = Vec::new();
        let (mut sony_offset, mut sony_length) = (None, None);
        for entry in entries[..count as usize * 12].as_chunks::<12>().0 {
            let (tag, kind) = (u16_of(&entry[0..2]), u16_of(&entry[2..4]));
            let n = u32_of(&entry[4..8]);
            if RAWLER_SUB_IFDS.contains(&tag) && !matches!(kind, 1..=6 | 8..=13) {
                walked.leave_out("a sub-IFD pointer of a type not followed", tag);
            }
            // A type it does not know rawler reads as UNDEFINED, a byte
            // a value.
            let size = type_size(kind).unwrap_or(1) * n;
            let pointer = matches!(kind, 4 | 13);
            let follows = pointer && (SUB_IFDS.contains(&tag) || subs.contains(&tag) || kind == 13);
            let wanted =
                follows || (size == 4 && matches!(tag, SR2_PRIVATE | SONY_OFFSET | SONY_LENGTH));
            let inline = size <= 4;
            let value_at = base + u32_of(&entry[8..12]);
            if !inline {
                let bulk = size > BULK && !matches!(tag, MAKER_NOTE | SR2_PRIVATE);
                // Past the file's end, rawler passes it over too.
                let outside = value_at.checked_add(size).is_none_or(|e| e > sparse.len);
                if !bulk && size <= MAX_VALUE && !outside {
                    large += if size > BULK { size } else { 0 };
                    listed += if follows { size } else { 0 };
                    if large > most_large || listed > MOST_LISTS {
                        walked.leave_out("values past the most read", tag);
                        return Ok(Some(walked));
                    }
                }
                if bulk || size > MAX_VALUE || sparse.fetch(value_at, size).is_err() {
                    if !outside && !UNREAD_BULK.contains(&tag) {
                        walked.leave_out("a value", tag);
                    }
                    continue;
                }
            }
            if !wanted {
                continue;
            }
            // A follow's offsets, each once, at most so many, as
            // rawler takes them: the duplicates gone before the cap.
            let value = if inline {
                entry[8..12].to_vec()
            } else {
                match sparse.piece(value_at, size) {
                    Ok(v) => v.to_vec(),
                    Err(_) => continue,
                }
            };
            if follows {
                let mut once = std::collections::HashSet::new();
                pointers.extend(
                    value
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|v| u32_of(v))
                        .filter(|p| once.insert(*p))
                        .take(MAX_POINTERS),
                );
            }
            match tag {
                SR2_PRIVATE => pointers.push(u32_of(&value)),
                SONY_OFFSET => sony_offset = Some(u32_of(&value)),
                SONY_LENGTH => sony_length = Some(u32_of(&value)),
                _ => {}
            }
        }
        if let (Some(at), Some(n)) = (sony_offset, sony_length) {
            sparse.fetch(base + at, n.min(MAX_VALUE))?;
        }
        pointers.push(u32_of(&entries[count as usize * 12..]));
        for p in pointers {
            if queue.len() >= MAX_QUEUED {
                walked.leave_out("the queue past its most", 0);
                break;
            }
            queue.push(p);
        }
        walked.most_queued = walked.most_queued.max(queue.len());
    }
    Ok(Some(walked))
}

/// Where IFD0's one strip lies, as `(offset, length)`, from its
/// `StripOffsets` and `StripByteCounts` (each one SHORT or LONG): a
/// 3FR's preview, the JPEG the camera keeps there. None for anything
/// but a classic TIFF (a BigTIFF's offsets are eight bytes), and for
/// one whose IFD0 has no single strip, or none that lies past the
/// header and inside the file.
pub(crate) fn ifd0_strip<R: Read + Seek>(
    sparse: &mut Sparse<R>,
) -> std::io::Result<Option<(u64, u64)>> {
    let Some((magic, entries)) = ifd0_entries(sparse)? else {
        return Ok(None);
    };
    if magic != 42 {
        return Ok(None);
    }
    let (mut offset, mut length) = (None, None);
    for (tag, kind, n, value) in entries {
        let value = match (kind, n) {
            (3 | 4, 1) => u64::from(value),
            _ => continue,
        };
        match tag {
            0x0111 => offset = Some(value),
            0x0117 => length = Some(value),
            _ => {}
        }
    }
    Ok(match (offset, length) {
        (Some(at), Some(n))
            if at >= 8 && n > 0 && at.checked_add(n).is_some_and(|end| end <= sparse.len) =>
        {
            Some((at, n))
        }
        _ => None,
    })
}

/// An IFD's entry: its tag, type, count, and value.
type Entry = (u16, u16, u32, u32);

/// A classic TIFF's magic (42, an RW2's 0x55) and IFD0's entries,
/// `(tag, type, count, value)`, the value a lone SHORT's or the four
/// bytes' as a LONG. None for a head that is no TIFF's, or an IFD0
/// empty, of more than [`MAX_ENTRIES`], or past the file's end.
fn ifd0_entries<R: Read + Seek>(
    sparse: &mut Sparse<R>,
) -> std::io::Result<Option<(u16, Vec<Entry>)>> {
    let Ok(header) = sparse.piece(0, 8).map(<[u8]>::to_vec) else {
        return Ok(None);
    };
    let little = match &header[..2] {
        b"II" => true,
        b"MM" => false,
        _ => return Ok(None),
    };
    let u16_of = |b: &[u8]| {
        let b = [b[0], b[1]];
        if little {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        }
    };
    let u32_of = |b: &[u8]| {
        let b = [b[0], b[1], b[2], b[3]];
        if little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        }
    };
    let magic = u16_of(&header[2..4]);
    let at = u64::from(u32_of(&header[4..8]));
    let Ok(count) = sparse.piece(at, 2).map(u16_of) else {
        return Ok(None);
    };
    let count = u64::from(count);
    if count == 0 || count > MAX_ENTRIES {
        return Ok(None);
    }
    let Ok(entries) = sparse.piece(at + 2, count * 12).map(<[u8]>::to_vec) else {
        return Ok(None);
    };
    let entries = entries
        .as_chunks::<12>()
        .0
        .iter()
        .map(|entry| {
            let (tag, kind, n) = (
                u16_of(&entry[0..2]),
                u16_of(&entry[2..4]),
                u32_of(&entry[4..8]),
            );
            let value = match (kind, n) {
                (3, 1) => u32::from(u16_of(&entry[8..10])),
                _ => u32_of(&entry[8..12]),
            };
            (tag, kind, n, value)
        })
        .collect();
    Ok(Some((magic, entries)))
}

/// The bytes a TIFF type's value takes, by its number.
fn type_size(kind: u16) -> Option<u64> {
    Some(match kind {
        1 | 2 | 6 | 7 => 1,
        3 | 8 => 2,
        4 | 9 | 11 | 13 => 4,
        5 | 10 | 12 => 8,
        16..=18 => 8,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// A length no buffer can have is an error.
    #[test]
    fn a_length_no_buffer_can_have_is_an_error() {
        for len in [u64::MAX, u64::MAX / 2] {
            let sparse = Sparse::new(Cursor::new(vec![7u8; 100]), len);
            assert!(sparse.is_err(), "{len}");
        }
    }

    /// A file of `len` bytes, each its offset's low byte plus one, so
    /// a zero is a byte never read.
    fn pattern(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 255) as u8 + 1).collect()
    }

    #[test]
    fn a_sparse_file_reads_whole_blocks_once_and_streams_the_files_bytes() {
        let file = pattern(5 * BLOCK as usize + 100);
        let mut sparse = Sparse::new(Cursor::new(file.clone()), file.len() as u64).unwrap();
        sparse.fetch(10, 20).unwrap();
        sparse.fetch(BLOCK - 1, 2).unwrap();
        assert_eq!(sparse.read, 2 * BLOCK);
        // Past the end: as far as the file goes.
        sparse.fetch(5 * BLOCK, 1000).unwrap();
        assert_eq!(sparse.read, 2 * BLOCK + 100);
        assert!(sparse.piece(5 * BLOCK + 90, 20).is_err());
        sparse.seek(SeekFrom::Start(3 * BLOCK - 3)).unwrap();
        let mut six = [0u8; 6];
        sparse.read_exact(&mut six).unwrap();
        let at = 3 * BLOCK as usize - 3;
        assert_eq!(six, file[at..at + 6]);
        assert_eq!(
            sparse.seek(SeekFrom::End(-1)).unwrap(),
            file.len() as u64 - 1
        );
        let (buf, read) = sparse.into_parts();
        assert_eq!(read, 4 * BLOCK + 100);
        let block = BLOCK as usize;
        assert_eq!(buf[..4 * block], file[..4 * block]);
        assert!(buf[4 * block..5 * block].iter().all(|&b| b == 0));
        assert_eq!(buf[5 * block..], file[5 * block..]);
    }

    /// Sixteen lists of 60,000 pieces, each over the whole file, cost
    /// the file's blocks once and not their number times its length:
    /// counted in blocks looked at, not time; and a fetch with every
    /// block held looks at none.
    #[test]
    fn many_pieces_over_one_file_cost_its_blocks_once() {
        let file = pattern(4 << 20);
        let len = file.len() as u64;
        let blocks = len.div_ceil(BLOCK);
        let mut sparse = Sparse::new(Cursor::new(file), len).unwrap();
        let pieces = vec![(0u64, len); 60_000];
        for _ in 0..16 {
            sparse.fetch_all(&pieces).unwrap();
        }
        assert_eq!(sparse.read, len);
        assert!(sparse.block_checks() <= blocks, "{}", sparse.block_checks());
        // Overlapping and touching pieces merged: one read of each block.
        let mut other = Sparse::new(Cursor::new(pattern(1 << 20)), 1 << 20).unwrap();
        let shifted: Vec<_> = (0..1000u64).map(|i| (i * 1000, 5000)).collect();
        other.fetch_all(&shifted).unwrap();
        assert!(
            other.block_checks() <= (1 << 20) / BLOCK,
            "{}",
            other.block_checks()
        );
    }

    /// A little-endian TIFF: IFD0 with a strip and an Exif pointer, the
    /// Exif IFD with a maker note of 300 KB and 400 KB of undefined
    /// bytes. The walk reads the IFDs, the maker note, and the short
    /// value, and neither the strip nor the long value.
    #[test]
    fn a_tiff_walk_reads_its_directories_and_values_and_no_image() {
        let mut file = pattern(2 << 20);
        let put = |f: &mut Vec<u8>, at: usize, b: &[u8]| f[at..at + b.len()].copy_from_slice(b);
        let entry = |tag: u16, kind: u16, n: u32, value: u32| {
            let mut e = Vec::new();
            e.extend_from_slice(&tag.to_le_bytes());
            e.extend_from_slice(&kind.to_le_bytes());
            e.extend_from_slice(&n.to_le_bytes());
            e.extend_from_slice(&value.to_le_bytes());
            e
        };
        let ifd = |entries: &[Vec<u8>]| {
            let mut b = (entries.len() as u16).to_le_bytes().to_vec();
            entries.iter().for_each(|e| b.extend_from_slice(e));
            b.extend_from_slice(&0u32.to_le_bytes());
            b
        };
        put(&mut file, 0, b"II\x2a\x00\x00\x00\x01\x00");
        let (ifd0, exif, make, note, long, strip) =
            (0x1_0000, 0x2_0000, 0x3_0000, 0x4_0000, 0xa_0000, 0x18_0000);
        put(
            &mut file,
            ifd0,
            &ifd(&[
                entry(0x010f, 2, 12, make as u32),
                entry(0x0111, 4, 1, strip as u32),
                entry(0x0117, 4, 1, 0x4_0000),
                entry(0x8769, 4, 1, exif as u32),
            ]),
        );
        put(
            &mut file,
            exif,
            &ifd(&[
                entry(MAKER_NOTE, 7, 300_000, note as u32),
                entry(0x9999, 7, 400_000, long as u32),
            ]),
        );
        let mut sparse = Sparse::new(Cursor::new(file.clone()), file.len() as u64).unwrap();
        assert!(fetch_metadata(&mut sparse).unwrap());
        let (buf, read) = sparse.into_parts();
        let same = |at: usize, n: usize| buf[at..at + n] == file[at..at + n];
        assert!(same(0, HEAD as usize));
        assert!(same(ifd0, 2 + 4 * 12 + 4));
        assert!(same(exif, 2 + 2 * 12 + 4));
        assert!(same(make, 12));
        assert!(same(note, 300_000));
        let zeros = |at: usize, n: usize| buf[at..at + n].iter().all(|&b| b == 0);
        assert!(zeros(long + BLOCK as usize, 400_000 - 2 * BLOCK as usize));
        assert!(zeros(strip, 0x4_0000));
        assert!(read < 450_000, "{read}");
    }

    /// A little-endian TIFF header with IFD0 at 8 and `ifd0`'s entries,
    /// `(tag, kind, count, value)`, in a file `len` bytes long.
    fn a_tiff(len: usize, ifd0: &[(u16, u16, u32, u32)]) -> Vec<u8> {
        let mut file = pattern(len);
        file[..8].copy_from_slice(b"II\x2a\x00\x08\x00\x00\x00");
        file[8..10].copy_from_slice(&(ifd0.len() as u16).to_le_bytes());
        for (i, (tag, kind, n, value)) in ifd0.iter().enumerate() {
            let at = 10 + 12 * i;
            file[at..at + 2].copy_from_slice(&tag.to_le_bytes());
            file[at + 2..at + 4].copy_from_slice(&kind.to_le_bytes());
            file[at + 4..at + 8].copy_from_slice(&n.to_le_bytes());
            file[at + 8..at + 12].copy_from_slice(&value.to_le_bytes());
        }
        let next = 10 + 12 * ifd0.len();
        file[next..next + 4].copy_from_slice(&0u32.to_le_bytes());
        file
    }

    /// IFD0's 4096 entries each point at 64 of 1984 small IFDs: the
    /// walk reads [`MAX_IFDS`] of them and holds no more than
    /// [`MAX_QUEUED`] to read at once.
    #[test]
    fn a_tiff_walk_stops_at_its_bounds() {
        let (ifds, pointers) = (0x10_0000u32, 0x20_0000u32);
        let entries: Vec<_> = (0..4096u32)
            .map(|i| (0x014a, 4, 64, pointers + 256 * (i % 31)))
            .collect();
        let mut file = a_tiff(0x21_0000, &entries);
        for k in 0..1984u32 {
            let at = (ifds + 18 * k) as usize;
            file[at..at + 18]
                .copy_from_slice(&[1, 0, 0, 1, 3, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]);
            let p = (pointers + 4 * k) as usize;
            file[p..p + 4].copy_from_slice(&(ifds + 18 * k).to_le_bytes());
        }
        let mut sparse = Sparse::new(Cursor::new(file.clone()), file.len() as u64).unwrap();
        let walked = tiff(&mut sparse, 0, &[]).unwrap().unwrap();
        assert_eq!(walked.ifds, MAX_IFDS);
        assert!(walked.most_queued <= MAX_QUEUED, "{walked:?}");
    }

    /// 64 IFDs of 4096 entries, each a value of 256 KB over the same
    /// bytes: fetched into place once, never copied out, so the walk is
    /// quick where a copy a value was 64 GB.
    #[test]
    fn a_tiff_walk_copies_no_values() {
        let n = BULK as u32;
        let entries: Vec<_> = (0..4096u32).map(|i| (0x9000 + i as u16, 1, n, 8)).collect();
        let ifd = 2 + 12 * entries.len() + 4;
        let mut file = a_tiff(64 * ifd + BULK as usize + 8, &entries);
        // Each IFD a copy of IFD0, chained to the next.
        let first = file[8..8 + ifd].to_vec();
        for k in 1..64 {
            file[8 + k * ifd..8 + (k + 1) * ifd].copy_from_slice(&first);
            let link = 8 + k * ifd - 4;
            file[link..link + 4].copy_from_slice(&((8 + k * ifd) as u32).to_le_bytes());
        }
        let started = std::time::Instant::now();
        let mut sparse = Sparse::new(Cursor::new(file.clone()), file.len() as u64).unwrap();
        let walked = tiff(&mut sparse, 0, &[]).unwrap().unwrap();
        assert_eq!(walked.ifds, 64);
        assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
    }

    /// A directory of many entries that all name one long list of
    /// offsets, or one long maker note: the walk ends at its most, not
    /// after it has read the list for every entry, and says so.
    #[test]
    fn a_tiff_walk_reads_a_list_named_by_many_entries_to_its_most() {
        let n = BULK as u32;
        for entry in [(0x014a, 4, n / 4, 0xc010), (MAKER_NOTE, 7, 2 * n, 0xc010)] {
            let mut file = a_tiff((1 << 20) + 0xc010, &vec![entry; 4000]);
            file[0xc010..].fill(0);
            let len = file.len() as u64;
            let mut sparse = Sparse::new(Cursor::new(file), len).unwrap();
            let walked = tiff(&mut sparse, 0, &[]).unwrap().unwrap();
            let why = walked.left_out.map(|(why, _)| why);
            assert_eq!(why, Some("values past the most read"));
            // A value is looked at to be fetched and again to be read.
            let most = 2 * (MOST_VALUES + len) / BLOCK + 64;
            assert!(sparse.block_checks() <= most, "{}", sparse.block_checks());
        }
    }

    /// A TIFF whose IFD points at itself ends the walk, not the read.
    #[test]
    fn a_tiff_walk_ends_on_a_loop() {
        let mut file = pattern(256 * 1024);
        file[..8].copy_from_slice(b"II\x2a\x00\x08\x00\x00\x00");
        file[8..10].copy_from_slice(&1u16.to_le_bytes());
        file[10..22].copy_from_slice(&[0x69, 0x87, 4, 0, 1, 0, 0, 0, 8, 0, 0, 0]);
        file[22..26].copy_from_slice(&8u32.to_le_bytes());
        let mut sparse = Sparse::new(Cursor::new(file.clone()), file.len() as u64).unwrap();
        assert!(fetch_metadata(&mut sparse).unwrap());
        assert_eq!(sparse.into_parts().1, HEAD);
    }

    /// An RW2's JPEG, at `at` in a file of `len` bytes: IFD0 at 8 with
    /// its Make and a JpgFromRaw of `n` bytes at `at`, and there `jpeg`.
    fn an_rw2(len: usize, at: u32, n: u32, jpeg: &[u8]) -> Vec<u8> {
        let mut file = a_tiff(len, &[(0x010f, 2, 4, 0x0050_4150), (RW2_JPEG, 7, n, at)]);
        file[2] = 0x55;
        let end = (at as usize + jpeg.len()).min(len);
        file[at as usize..end].copy_from_slice(&jpeg[..end - at as usize]);
        file
    }

    /// A JPEG's head: SOI, `segments` as `(marker, length field,
    /// payload)`, then the pattern stands for its image data.
    fn a_jpeg(segments: &[(u8, u16, &[u8])]) -> Vec<u8> {
        let mut jpeg = vec![0xff, 0xd8];
        for (marker, len, payload) in segments {
            jpeg.extend([0xff, *marker]);
            jpeg.extend(len.to_be_bytes());
            jpeg.extend_from_slice(payload);
        }
        jpeg
    }

    /// An EXIF payload of `n` bytes, its TIFF a pattern after the mark.
    fn exif(n: usize) -> Vec<u8> {
        let mut p = b"Exif\0\0II\x2a\x00\x08\x00\x00\x00".to_vec();
        p.extend(pattern(n - p.len()));
        p
    }

    /// The JPEG's offset and length in [`an_rw2`]'s files: past the
    /// head, and too long for the walk to read.
    const JPEG_AT: u32 = 0x10_0000;
    const JPEG_LEN: u32 = 600_000;
    const RW2_LEN: usize = 0x20_0000;

    /// `file` read as the index reads it: its buffer and the bytes read.
    fn sparse_read(file: &[u8]) -> (Vec<u8>, u64) {
        let mut sparse = Sparse::new(Cursor::new(file.to_vec()), file.len() as u64).unwrap();
        assert!(fetch_metadata(&mut sparse).unwrap());
        assert!(sparse.take_failed().is_none());
        let (buf, read) = sparse.into_parts();
        (buf.to_vec(), read)
    }

    /// An RW2's JPEG's EXIF segment is read whole, after a JFIF APP0 or
    /// first, and the JPEG's image data is not: the head, one block at
    /// the JPEG, and the segment's.
    #[test]
    fn an_rw2s_jpeg_gives_its_exif_segment_and_nothing_else() {
        let payload = exif(52_000);
        let len = payload.len() as u16 + 2;
        for jfif in [false, true] {
            let mut segments = vec![(0xe1, len, &payload[..])];
            if jfif {
                segments.insert(0, (0xe0, 16, &b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0"[..]));
            }
            let jpeg = a_jpeg(&segments);
            let file = an_rw2(RW2_LEN, JPEG_AT, JPEG_LEN, &jpeg);
            let (buf, read) = sparse_read(&file);
            let at = JPEG_AT as usize;
            assert_eq!(buf[at..at + jpeg.len()], jpeg[..], "jfif {jfif}");
            // The image data past the segment's last block is zeros.
            let block = BLOCK as usize;
            let past = (at + jpeg.len()).div_ceil(block) * block;
            assert!(buf[past..at + JPEG_LEN as usize].iter().all(|&b| b == 0));
            let most = HEAD + (jpeg.len() as u64).div_ceil(BLOCK) * BLOCK + BLOCK;
            assert!(read <= most, "jfif {jfif}: {read}");
        }
    }

    /// No JpgFromRaw, a JPEG cut off by the file's end or its own
    /// length, no SOI, an EXIF segment whose length is zero, too short,
    /// or longer than the JPEG, an EXIF segment past the first few, or
    /// a JpgFromRaw in a TIFF that is no RW2 or of a type not
    /// UNDEFINED: no error, and no more of the JPEG read than its first
    /// block (or, under 256 KB, the walk's whole value).
    #[test]
    fn an_rw2s_broken_jpeg_reads_no_more() {
        let payload = exif(52_000);
        let len = payload.len() as u16 + 2;
        let good = a_jpeg(&[(0xe1, len, &payload)]);
        // Eight segments, then an EXIF one past the most looked at.
        let mut app2 = vec![(0xe2, 6, &b"abcd"[..]); MAX_JPEG_SEGMENTS];
        app2.push((0xe1, len, &payload));
        // A plain TIFF's JpgFromRaw, and one of another type than 7.
        let mut plain = an_rw2(RW2_LEN, JPEG_AT, JPEG_LEN, &good);
        plain[2] = 0x2a;
        let mut typed = an_rw2(RW2_LEN, JPEG_AT, JPEG_LEN, &good);
        typed[24..26].copy_from_slice(&1u16.to_le_bytes());
        let cases: Vec<(&str, Vec<u8>)> = vec![
            ("no JPEG", a_tiff(RW2_LEN, &[(0x010f, 2, 4, 0x0050_4150)])),
            (
                "past the end",
                an_rw2(JPEG_AT as usize + 1000, JPEG_AT, JPEG_LEN, &good),
            ),
            ("cut short", an_rw2(RW2_LEN, JPEG_AT, 30_000, &good)),
            ("no SOI", an_rw2(RW2_LEN, JPEG_AT, JPEG_LEN, &good[1..])),
            (
                "length zero",
                an_rw2(RW2_LEN, JPEG_AT, JPEG_LEN, &a_jpeg(&[(0xe1, 0, &payload)])),
            ),
            (
                "length one",
                an_rw2(RW2_LEN, JPEG_AT, JPEG_LEN, &a_jpeg(&[(0xe1, 1, &payload)])),
            ),
            (
                "length past the JPEG",
                an_rw2(
                    RW2_LEN,
                    JPEG_AT,
                    40_000,
                    &a_jpeg(&[(0xe1, 0xffff, &payload)]),
                ),
            ),
            (
                "EXIF past the first few",
                an_rw2(RW2_LEN, JPEG_AT, JPEG_LEN, &a_jpeg(&app2)),
            ),
            ("plain TIFF", plain),
            ("not UNDEFINED", typed),
        ];
        for (case, mut file) in cases {
            if case == "no JPEG" {
                file[2] = 0x55;
            }
            // A JPEG under 256 KB the walk reads whole, as any value.
            let walked = match case {
                "cut short" => 30_000,
                "length past the JPEG" => 40_000,
                _ => 0,
            };
            let (buf, read) = sparse_read(&file);
            let blocks = (walked as u64).div_ceil(BLOCK).max(1);
            assert!(read <= HEAD + blocks * BLOCK, "{case}: {read}");
            let from = JPEG_AT as usize + blocks as usize * BLOCK as usize;
            let to = buf.len().min(JPEG_AT as usize + 60_000);
            assert!(buf[from.min(to)..to].iter().all(|&b| b == 0), "{case}");
        }
    }

    /// A file whose reads fail from `from` on, as a share that drops.
    struct FailsFrom {
        file: Cursor<Vec<u8>>,
        from: u64,
    }

    impl Read for FailsFrom {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            let at = self.file.position();
            if at >= self.from {
                return Err(std::io::Error::other("the share is gone"));
            }
            let n = out.len().min((self.from - at) as usize);
            self.file.read(&mut out[..n])
        }
    }

    impl Seek for FailsFrom {
        fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
            self.file.seek(to)
        }
    }

    /// An RW2 whose reads fail at its JPEG, past the JPEG's first
    /// block in its EXIF segment, or at that segment's header, fails
    /// the pieces, which its callers read on from, rather than giving
    /// them a file without its EXIF.
    #[test]
    fn an_rw2_whose_jpeg_will_not_read_fails_its_pieces() {
        let payload = exif(52_000);
        let exif_len = payload.len() as u16 + 2;
        let jpeg = a_jpeg(&[(0xe1, exif_len, &payload)]);
        let file = an_rw2(RW2_LEN, JPEG_AT, JPEG_LEN, &jpeg);
        // A long APP2 first: the EXIF segment's header is in the JPEG's
        // second block, the read that fails.
        let app2 = vec![7u8; 5000];
        let late = a_jpeg(&[(0xe2, 5002, &app2), (0xe1, exif_len, &payload)]);
        let late = an_rw2(RW2_LEN, JPEG_AT, JPEG_LEN, &late);
        let cases = [
            (&file, JPEG_AT as u64),
            (&file, JPEG_AT as u64 + BLOCK),
            (&late, JPEG_AT as u64 + BLOCK),
        ];
        for (file, from) in cases {
            let len = file.len() as u64;
            let reader = FailsFrom {
                file: Cursor::new(file.clone()),
                from,
            };
            let mut sparse = Sparse::new(reader, len).unwrap();
            assert!(fetch_metadata(&mut sparse).is_err(), "{from}");
        }
    }

    /// IFD0's one strip is found in a classic TIFF where it lies past
    /// the header and inside the file; a strip in the header, one past
    /// the end, a BigTIFF, or another format's magic is none.
    #[test]
    fn ifd0s_strip_lies_past_the_header_of_a_classic_tiff() {
        // IFD0 at 8 with StripOffsets and StripByteCounts as LONGs.
        let file = |magic: u16, at: u32, n: u32| {
            let mut f = b"II".to_vec();
            f.extend(magic.to_le_bytes());
            f.extend(8u32.to_le_bytes());
            f.extend(2u16.to_le_bytes());
            for (tag, v) in [(0x0111u16, at), (0x0117, n)] {
                f.extend(tag.to_le_bytes());
                f.extend(4u16.to_le_bytes());
                f.extend(1u32.to_le_bytes());
                f.extend(v.to_le_bytes());
            }
            f.extend(0u32.to_le_bytes());
            f.resize(200, 7);
            f
        };
        let strip = |f: Vec<u8>| {
            let len = f.len() as u64;
            let mut sparse = Sparse::new(Cursor::new(f), len).unwrap();
            let got = ifd0_strip(&mut sparse).unwrap();
            (got, sparse.into_parts().1)
        };
        assert_eq!(strip(file(42, 100, 50)).0, Some((100, 50)));
        for at in [0, 4, 7] {
            assert_eq!(strip(file(42, at, 50)).0, None, "{at}");
        }
        assert_eq!(strip(file(42, 8, 50)).0, Some((8, 50)));
        assert_eq!(strip(file(42, 190, 11)).0, None);
        // A BigTIFF, and an RW2's magic.
        for magic in [43, 0x55] {
            assert_eq!(strip(file(magic, 100, 50)).0, None, "{magic}");
        }
    }
}
