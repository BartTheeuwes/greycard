// SPDX-License-Identifier: GPL-3.0-or-later
//! The rating a camera wrote into a raw, as bytes: the XMP packet the
//! file embeds, and the EXIF `Rating` tag (0x4746) in its first IFD;
//! the same packet of a JPEG or a TIFF another program wrote its words
//! into (Lightroom's keywords and caption). Only the standard,
//! documented places, and never a maker note:
//!
//! | Format | Where |
//! |---|---|
//! | CR3 | the XMP `uuid` box, which Canon writes after `moov` |
//! | TIFF (CR2, NEF, ARW, DNG, ORF, RW2, PEF, a TIFF picture) | IFD0's `XMLPacket` (700) and its `Rating` |
//! | RAF | the embedded JPEG's XMP segment, after its EXIF |
//! | JPEG | its XMP segment (APP1), the standard packet alone: an ExtendedXMP's segments are passed over |
//! | PNG | its uncompressed `iTXt` chunk keyed `XML:com.adobe.xmp`, before the image data |
//!
//! What the packet says is not read here: that is for a reader of XMP,
//! and this one only finds the bytes. Every length and offset is the file's word and is
//! bounded before it is believed: a packet past [`MOST`] is none, a
//! walk stops at so many boxes, entries or segments, and a piece past
//! the end of the file is an error, never a read beyond it.

use std::io::{Read, Seek};

use super::sparse::Sparse;

/// What a raw says of its rating, as the camera wrote it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CameraRating {
    /// The XMP packet the file embeds, as far as its root element's end
    /// (or [`MOST`] bytes at the most).
    pub packet: Option<Vec<u8>>,
    /// IFD0's EXIF `Rating` tag, the value as written.
    pub tag: Option<u16>,
}

/// The longest packet read. A camera's is a few hundred bytes in a box
/// or a tag of 64 KB at the most; one Lightroom writes into a DNG holds
/// its develop too, masks and all, and runs to some hundreds of KB. A
/// packet past this is none.
pub const MOST: u64 = 2 << 20;

/// How much of a packet is read first, and the factor each read after
/// grows by while the packet's end is not in what was read: Canon's
/// box is 64 KB of which the packet is the first few hundred bytes.
const FIRST: u64 = 4096;
const GROWTH: u64 = 4;

/// The most top-level boxes a CR3 walk visits, the most entries IFD0
/// may hold, and the most JPEG segments a RAF walk passes.
const MAX_BOXES: usize = 64;
const MAX_ENTRIES: u64 = 4096;
const MAX_SEGMENTS: usize = 64;

/// The XMP box's id in a CR3, as Adobe registered it for ISO media.
const XMP_UUID: [u8; 16] = [
    0xbe, 0x7a, 0xcf, 0xcb, 0x97, 0xa9, 0x42, 0xe8, 0x9c, 0x71, 0x99, 0x94, 0x91, 0xe3, 0xaf, 0xac,
];

/// What opens a JPEG's XMP segment.
const JPEG_XMP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";

/// The TIFF tags read.
const XML_PACKET: u16 = 700;
const RATING: u16 = 0x4746;

/// What a reader of a file's pieces gives: the file's length, and the
/// bytes at a place in it, an error for any past its end.
pub(crate) trait Pieces {
    fn size(&self) -> u64;
    fn piece(&mut self, at: u64, n: u64) -> std::io::Result<&[u8]>;
}

impl<R: Read + Seek> Pieces for Sparse<R> {
    fn size(&self) -> u64 {
        self.file_len()
    }

    fn piece(&mut self, at: u64, n: u64) -> std::io::Result<&[u8]> {
        Sparse::piece(self, at, n)
    }
}

/// A picture's file read a piece at a time, each piece in a buffer of
/// its own length and nothing more: what a JPEG's or a TIFF's packet is
/// read through, so a picture of hundreds of MB holds no buffer its
/// size for a read of a few KB. Every piece a walk asks for is bounded
/// (a header, IFD0's entries, a packet of [`MOST`] at the most).
pub(crate) struct Plain<R> {
    file: R,
    len: u64,
    buf: Vec<u8>,
    /// The first read the file failed (a share gone, no permission), as
    /// against a piece the walk asked for past its end: what tells a
    /// picture that says nothing from one that could not be read.
    failed: Option<std::io::Error>,
}

impl<R: Read + Seek> Plain<R> {
    pub(crate) fn new(file: R, len: u64) -> Self {
        Plain {
            file,
            len,
            buf: Vec::new(),
            failed: None,
        }
    }

    /// The first read the file failed, if any.
    pub(crate) fn failed(self) -> Option<std::io::Error> {
        self.failed
    }
}

impl<R: Read + Seek> Pieces for Plain<R> {
    fn size(&self) -> u64 {
        self.len
    }

    fn piece(&mut self, at: u64, n: u64) -> std::io::Result<&[u8]> {
        let end = at
            .checked_add(n)
            .filter(|&end| end <= self.len)
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::UnexpectedEof))?;
        let n = usize::try_from(end - at).map_err(std::io::Error::other)?;
        self.buf.clear();
        self.buf.resize(n, 0);
        let read = self
            .file
            .seek(std::io::SeekFrom::Start(at))
            .and_then(|_| self.file.read_exact(&mut self.buf));
        if let Err(e) = read {
            let again = std::io::Error::new(e.kind(), e.to_string());
            self.failed.get_or_insert(e);
            return Err(again);
        }
        Ok(&self.buf)
    }
}

/// A file held whole, or a [`Sparse`]'s buffer whose gaps are zeros.
impl Pieces for &[u8] {
    fn size(&self) -> u64 {
        self.len() as u64
    }

    fn piece(&mut self, at: u64, n: u64) -> std::io::Result<&[u8]> {
        let end = at
            .checked_add(n)
            .filter(|&end| end <= self.size())
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::UnexpectedEof))?;
        Ok(&self[at as usize..end as usize])
    }
}

/// The rating's bytes in `file`, by the format its head says it is;
/// nothing for a format that keeps none where this looks.
pub(crate) fn read<P: Pieces>(file: &mut P) -> CameraRating {
    let Ok(head) = file.piece(0, 16).map(<[u8]>::to_vec) else {
        return CameraRating::default();
    };
    if &head[4..8] == b"ftyp" && &head[8..12] == b"crx " {
        return CameraRating {
            packet: cr3(file),
            tag: None,
        };
    }
    if head.starts_with(super::rawler_backend::RAF_MAGIC) {
        return CameraRating {
            packet: raf(file),
            tag: None,
        };
    }
    if head.starts_with(&[0xff, 0xd8]) {
        let end = file.size();
        return CameraRating {
            packet: jpeg(file, 0, end),
            tag: None,
        };
    }
    if head.starts_with(b"II") || head.starts_with(b"MM") {
        return tiff(file).unwrap_or_default();
    }
    if head.starts_with(PNG) {
        return CameraRating {
            packet: png(file),
            tag: None,
        };
    }
    CameraRating::default()
}

/// What a PNG opens with.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

/// What opens a PNG's XMP chunk's data: an `iTXt` keyword, then the
/// compression flag and method, and the language and the translated
/// keyword, both empty in the packet's chunk as XMP's spec writes it.
const PNG_XMP: &[u8] = b"XML:com.adobe.xmp\0";

/// A PNG's chunks, walked to its XMP `iTXt` chunk; none at the image
/// data, which comes after every chunk a packet may be in, and none for
/// a packet compressed, which no exporter of ours writes.
fn png<P: Pieces>(file: &mut P) -> Option<Vec<u8>> {
    let mut at = PNG.len() as u64;
    for _ in 0..MAX_SEGMENTS {
        let header = file.piece(at, 8).ok()?;
        let n = u64::from(u32::from_be_bytes(header[..4].try_into().ok()?));
        let kind: [u8; 4] = header[4..8].try_into().ok()?;
        if matches!(&kind, b"IDAT" | b"IEND") {
            return None;
        }
        let body = at + 8;
        let end = body.checked_add(n)?;
        if end > file.size() {
            return None;
        }
        let lead = PNG_XMP.len() as u64 + 4;
        if &kind == b"iTXt"
            && n >= lead
            && file.piece(body, lead).ok()? == [PNG_XMP, b"\0\0\0\0"].concat()
        {
            return packet(file, body + lead, n - lead);
        }
        // The chunk, its type and length, and its CRC.
        at = end + 4;
    }
    None
}

/// A CR3's top-level boxes, walked to the XMP box; none past `mdat`,
/// whose samples are never read.
fn cr3<P: Pieces>(file: &mut P) -> Option<Vec<u8>> {
    let len = file.size();
    let mut at = 0u64;
    for _ in 0..MAX_BOXES {
        // The header with the packet's first read after it, in one read.
        let header = file.piece(at, ahead(at, len, 8, 32)?).ok()?;
        let size = u64::from(u32::from_be_bytes(header[..4].try_into().ok()?));
        let kind: [u8; 4] = header[4..8].try_into().ok()?;
        let (size, header_len) = match size {
            0 => (len - at, 8),
            1 => (
                u64::from_be_bytes(file.piece(at + 8, 8).ok()?.try_into().ok()?),
                16,
            ),
            n => (n, 8),
        };
        if size < header_len || at.checked_add(size)? > len || &kind == b"mdat" {
            return None;
        }
        if &kind == b"uuid" && size >= header_len + 16 {
            let id = file.piece(at + header_len, 16).ok()?;
            if id == XMP_UUID {
                let body = at + header_len + 16;
                return packet(file, body, size - header_len - 16);
            }
        }
        at += size;
        if at >= len {
            return None;
        }
    }
    None
}

/// A RAF's embedded JPEG, its segments walked to the XMP one.
fn raf<P: Pieces>(file: &mut P) -> Option<Vec<u8>> {
    let header = file.piece(84, 8).ok()?;
    let jpeg_at = u64::from(u32::from_be_bytes(header[..4].try_into().ok()?));
    let jpeg_len = u64::from(u32::from_be_bytes(header[4..8].try_into().ok()?));
    let end = jpeg_at.checked_add(jpeg_len)?.min(file.size());
    jpeg(file, jpeg_at, end)
}

/// The JPEG at `start`, ending at `end`, its segments walked to the XMP
/// one; none at the scan, whose data is the picture. An ExtendedXMP's
/// segments (another header) are passed over: what a reader of words
/// wants is in the standard packet.
fn jpeg<P: Pieces>(file: &mut P, start: u64, end: u64) -> Option<Vec<u8>> {
    if file.piece(start, 2).ok()? != [0xff, 0xd8] {
        return None;
    }
    let mut at = start + 2;
    for _ in 0..MAX_SEGMENTS {
        let marker = file
            .piece(at, ahead(at, end, 4, 4 + JPEG_XMP.len() as u64)?)
            .ok()?;
        let (code, n) = (
            marker[1],
            u64::from(u16::from_be_bytes([marker[2], marker[3]])),
        );
        if marker[0] != 0xff || matches!(code, 0xd9 | 0xda) || n < 2 || at + 2 + n > end {
            return None;
        }
        let tag_len = JPEG_XMP.len() as u64;
        if code == 0xe1 && n - 2 >= tag_len && file.piece(at + 4, tag_len).ok()? == JPEG_XMP {
            return packet(file, at + 4 + tag_len, n - 2 - tag_len);
        }
        at += 2 + n;
    }
    None
}

/// How many bytes from `at` a walk reads at a header: the header and
/// what comes before a packet after it (`before`), and the packet's
/// first read, as far as `end`, so a share answers them in one read.
/// None where not even the header's `least` bytes are left.
fn ahead(at: u64, end: u64, least: u64, before: u64) -> Option<u64> {
    let left = end.checked_sub(at)?;
    (left >= least).then(|| left.min(before + FIRST))
}

/// A TIFF's first IFD: its packet and its rating tag. None when there
/// is no IFD0 to read.
fn tiff<P: Pieces>(file: &mut P) -> Option<CameraRating> {
    let header = file.piece(0, 8).ok()?.to_vec();
    let little = &header[..2] == b"II";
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
    let at = u32_of(&header[4..8]);
    let count = u64::from(u16_of(file.piece(at, 2).ok()?));
    if count == 0 || count > MAX_ENTRIES {
        return None;
    }
    let entries = file.piece(at + 2, count * 12).ok()?.to_vec();
    let mut found = CameraRating::default();
    for entry in entries.as_chunks::<12>().0 {
        let (tag, kind, n) = (
            u16_of(&entry[0..2]),
            u16_of(&entry[2..4]),
            u32_of(&entry[4..8]),
        );
        match (tag, kind) {
            // BYTE or UNDEFINED, as the TIFF/EP and DNG specs have it.
            (XML_PACKET, 1 | 7) if found.packet.is_none() => {
                found.packet = if n <= 4 {
                    Some(entry[8..8 + n as usize].to_vec())
                } else {
                    packet(file, u32_of(&entry[8..12]), n)
                };
            }
            // A SHORT, as the EXIF spec has it.
            (RATING, 3) if n >= 1 => found.tag = Some(u16_of(&entry[8..10])),
            _ => {}
        }
    }
    Some(found)
}

/// The packet `n` bytes long at `at`, as far as its root element's end
/// in reads that grow until it is in them; none longer than [`MOST`].
fn packet<P: Pieces>(file: &mut P, at: u64, n: u64) -> Option<Vec<u8>> {
    if n == 0 || n > MOST {
        return None;
    }
    let mut want = n.min(FIRST);
    loop {
        let bytes = file.piece(at, want).ok()?;
        if let Some(end) = root_end(bytes) {
            return Some(bytes[..end].to_vec());
        }
        if want == n {
            return Some(bytes.to_vec());
        }
        want = (want * GROWTH).min(n);
    }
}

/// Where the packet's root element ends, just past `</x:xmpmeta>` or, a
/// packet with no wrapper, `</rdf:RDF>`.
fn root_end(bytes: &[u8]) -> Option<usize> {
    [b"</x:xmpmeta>".as_slice(), b"</rdf:RDF>"]
        .into_iter()
        .find_map(|close| {
            bytes
                .windows(close.len())
                .position(|w| w == close)
                .map(|i| i + close.len())
        })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Cursor;

    /// A camera's packet saying `rating` the way Canon spells one, as an
    /// element.
    pub(crate) fn canon_packet(rating: &str) -> Vec<u8> {
        format!(
            "<?xpacket begin='\u{feff}' id='W5M0MpCehiHzreSzNTczkc9d'?><x:xmpmeta \
             xmlns:x=\"adobe:ns:meta/\"><rdf:RDF \
             xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description \
             rdf:about=\"\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"><xmp:Rating>{rating}\
             </xmp:Rating></rdf:Description></rdf:RDF></x:xmpmeta>"
        )
        .into_bytes()
    }

    fn boxed(kind: &[u8], body: &[u8]) -> Vec<u8> {
        let mut b = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        b.extend_from_slice(kind);
        b.extend_from_slice(body);
        b
    }

    /// A CR3's head made up here: `ftyp`, a `moov` of `moov` bytes, the
    /// XMP box with `packet` padded to 64 KB as Canon pads it, another
    /// `uuid` box, and the `mdat` header with a few samples.
    pub(crate) fn cr3_head(moov: usize, packet: Option<&[u8]>) -> Vec<u8> {
        let mut file = boxed(b"ftyp", b"crx \0\0\0\x01crx isom");
        file.extend(boxed(b"moov", &vec![0; moov]));
        if let Some(packet) = packet {
            let mut body = XMP_UUID.to_vec();
            body.extend_from_slice(packet);
            body.resize(16 + 65_536, b' ');
            file.extend(boxed(b"uuid", &body));
        }
        file.extend(boxed(b"uuid", &[7; 64]));
        file.extend(boxed(b"mdat", &[9; 4096]));
        file
    }

    /// A little-endian TIFF with IFD0 holding `packet` as tag 700 and
    /// `rating` as tag 0x4746, as a CR2, NEF, ARW or DNG keeps them.
    pub(crate) fn tiff_head(packet: Option<&[u8]>, rating: Option<u16>) -> Vec<u8> {
        let mut entries: Vec<[u8; 12]> = Vec::new();
        let data_at = 8 + 2 + 12 * 2 + 4;
        if let Some(p) = packet {
            let mut e = [0u8; 12];
            e[..2].copy_from_slice(&XML_PACKET.to_le_bytes());
            e[2..4].copy_from_slice(&1u16.to_le_bytes());
            e[4..8].copy_from_slice(&(p.len() as u32).to_le_bytes());
            e[8..12].copy_from_slice(&(data_at as u32).to_le_bytes());
            entries.push(e);
        }
        if let Some(r) = rating {
            let mut e = [0u8; 12];
            e[..2].copy_from_slice(&RATING.to_le_bytes());
            e[2..4].copy_from_slice(&3u16.to_le_bytes());
            e[4..8].copy_from_slice(&1u32.to_le_bytes());
            e[8..10].copy_from_slice(&r.to_le_bytes());
            entries.push(e);
        }
        let mut file = b"II*\0\x08\0\0\0".to_vec();
        file.extend((entries.len() as u16).to_le_bytes());
        for e in &entries {
            file.extend(e);
        }
        file.resize(data_at, 0);
        file.extend(packet.unwrap_or_default());
        file.resize(file.len() + 4096, 0);
        file
    }

    /// A RAF's head: the header's JPEG pointer, the JPEG's EXIF segment
    /// (empty here), then its XMP segment.
    fn raf_head(packet: &[u8]) -> Vec<u8> {
        let mut file = vec![0u8; 148];
        file[..16].copy_from_slice(super::super::rawler_backend::RAF_MAGIC);
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
        let exif = vec![0u8; 60_000];
        jpeg.extend(((exif.len() + 2) as u16).to_be_bytes());
        jpeg.extend(&exif);
        jpeg.extend([0xff, 0xe1]);
        jpeg.extend(((packet.len() + JPEG_XMP.len() + 2) as u16).to_be_bytes());
        jpeg.extend(JPEG_XMP);
        jpeg.extend(packet);
        jpeg.extend([0xff, 0xda, 0, 2]);
        file[84..88].copy_from_slice(&148u32.to_be_bytes());
        file[88..92].copy_from_slice(&(jpeg.len() as u32).to_be_bytes());
        file.extend(jpeg);
        file
    }

    fn of(file: &[u8]) -> CameraRating {
        read(&mut &file[..])
    }

    #[test]
    fn each_format_gives_up_its_packet_and_its_tag() {
        let three = canon_packet("3");
        let found = of(&cr3_head(57_000, Some(&three))).packet.unwrap();
        assert_eq!(found, three, "the packet to its end, the padding left");
        assert_eq!(
            of(&tiff_head(Some(&three), None)).packet,
            Some(three.clone())
        );
        assert_eq!(of(&raf_head(&three)).packet, Some(three.clone()));
        let tagged = of(&tiff_head(None, Some(4)));
        assert_eq!(
            tagged,
            CameraRating {
                packet: None,
                tag: Some(4)
            }
        );
        // Nothing where nothing is kept.
        assert_eq!(of(&cr3_head(57_000, None)), CameraRating::default());
        assert_eq!(of(b"not a raw at all"), CameraRating::default());
        assert_eq!(of(b""), CameraRating::default());
    }

    /// A CR3 whose packet lies past the head the index read starts with:
    /// read through the same file, a block or two more, and nothing of
    /// the samples.
    #[test]
    fn a_cr3_s_packet_past_the_head_is_a_block_more() {
        let three = canon_packet("3");
        let file = cr3_head(70_000, Some(&three));
        let len = file.len() as u64;
        let mut sparse = Sparse::new(Cursor::new(file.clone()), len).unwrap();
        sparse.fetch(0, super::super::sparse::HEAD).unwrap();
        let before = sparse.into_parts().1;
        let mut sparse = Sparse::new(Cursor::new(file), len).unwrap();
        sparse.fetch(0, super::super::sparse::HEAD).unwrap();
        assert_eq!(read(&mut sparse).packet, Some(three));
        let after = sparse.into_parts().1;
        assert!(after - before <= 2 * 4096, "{} more bytes", after - before);
    }

    /// Lengths and offsets that lie end the read with nothing, and no
    /// panic: a box larger than the file, one smaller than its header,
    /// an IFD past the end, a count of garbage, a packet longer than
    /// [`MOST`], a segment that runs past the JPEG; and every byte of
    /// each head set to each of a few values in turn.
    #[test]
    fn bytes_that_lie_read_as_nothing_and_never_panic() {
        let three = canon_packet("3");
        let cr3 = cr3_head(1000, Some(&three));
        let xmp_box = 24 + 1008;
        let mut big = cr3.clone();
        big[xmp_box..xmp_box + 4].copy_from_slice(&u32::MAX.to_be_bytes());
        assert_eq!(of(&big).packet, None);
        let mut small = cr3.clone();
        small[xmp_box..xmp_box + 4].copy_from_slice(&4u32.to_be_bytes());
        assert_eq!(of(&small).packet, None);
        let mut tiff = tiff_head(Some(&three), Some(2));
        tiff[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(of(&tiff), CameraRating::default());
        let mut long = tiff_head(Some(&three), None);
        long[10 + 4..10 + 8].copy_from_slice(&(MOST as u32 + 1).to_le_bytes());
        assert_eq!(of(&long).packet, None);
        let mut raf = raf_head(&three);
        let segment = 148 + 4 + 60_000 + 2 + 2;
        raf[segment..segment + 2].copy_from_slice(&u16::MAX.to_be_bytes());
        assert_eq!(of(&raf).packet, None);
        for head in [cr3, tiff_head(Some(&three), Some(2)), raf_head(&three)] {
            for at in (0..head.len()).step_by(11) {
                for value in [0x00, 0x01, 0x7f, 0xff] {
                    let mut bent = head.clone();
                    bent[at] = value;
                    let _ = of(&bent);
                }
            }
        }
    }

    /// A JPEG made up here: its EXIF segment of `exif` bytes, an
    /// ExtendedXMP segment when `extended`, then its XMP segment with
    /// `packet`, a comment, and the scan with a few bytes of data.
    pub(crate) fn jpeg_head(exif: usize, extended: bool, packet: &[u8]) -> Vec<u8> {
        let segment = |code: u8, body: &[u8]| {
            let mut s = vec![0xff, code];
            s.extend(((body.len() + 2) as u16).to_be_bytes());
            s.extend(body);
            s
        };
        let mut file = vec![0xff, 0xd8];
        let mut exif_body = b"Exif\0\0".to_vec();
        exif_body.resize(exif, 0);
        file.extend(segment(0xe1, &exif_body));
        if extended {
            let mut body = b"http://ns.adobe.com/xmp/extension/\0".to_vec();
            body.extend([b'x'; 200]);
            file.extend(segment(0xe1, &body));
        }
        let mut body = JPEG_XMP.to_vec();
        body.extend(packet);
        file.extend(segment(0xe1, &body));
        file.extend(segment(0xfe, b"a comment"));
        file.extend([0xff, 0xda, 0, 8, 1, 2, 3, 4, 5, 6]);
        file.extend([0x55; 4096]);
        file.extend([0xff, 0xd9]);
        file
    }

    /// A JPEG's packet is its XMP segment's, past an EXIF segment as
    /// long as a segment can be and an ExtendedXMP one; a JPEG with
    /// none, or whose scan comes first, gives none; and a TIFF picture's
    /// is IFD0's, as a TIFF raw's is.
    #[test]
    fn a_jpeg_gives_up_its_standard_packet() {
        let three = canon_packet("3");
        assert_eq!(
            of(&jpeg_head(100, false, &three)).packet,
            Some(three.clone())
        );
        assert_eq!(
            of(&jpeg_head(65_000, true, &three)).packet,
            Some(three.clone())
        );
        let mut bare = vec![0xff, 0xd8, 0xff, 0xda, 0, 8];
        bare.extend([0u8; 64]);
        assert_eq!(of(&bare), CameraRating::default());
        // Read from the file, a few pieces of it.
        let file = jpeg_head(65_000, true, &three);
        let len = file.len() as u64;
        let mut sparse = Sparse::new(Cursor::new(file), len).unwrap();
        sparse.fetch(0, super::super::sparse::HEAD).unwrap();
        assert_eq!(read(&mut sparse).packet, Some(three));
    }

    /// A JPEG cut short anywhere, and one whose segments lie (one longer
    /// than the file, one shorter than its own length field, a packet
    /// segment whose packet runs past the file), gives none and never
    /// panics; one past [`MOST`] as a TIFF's tag says is none, never
    /// read.
    #[test]
    fn a_jpeg_cut_short_or_lying_reads_as_nothing() {
        let three = canon_packet("3");
        let whole = jpeg_head(300, false, &three);
        for cut in 0..whole.len().min(2048) {
            let found = of(&whole[..cut]).packet;
            assert!(
                found.is_none() || found.as_deref() == Some(&three[..]),
                "cut at {cut}"
            );
        }
        let xmp_segment = 2 + 4 + 300;
        let mut long = whole.clone();
        long[xmp_segment + 2..xmp_segment + 4].copy_from_slice(&u16::MAX.to_be_bytes());
        long.truncate(xmp_segment + 400);
        assert_eq!(of(&long).packet, None);
        let mut short = whole.clone();
        short[xmp_segment + 2..xmp_segment + 4].copy_from_slice(&1u16.to_be_bytes());
        assert_eq!(of(&short).packet, None);
        let mut tiff = tiff_head(Some(&three), None);
        tiff[10 + 4..10 + 8].copy_from_slice(&(MOST as u32 + 1).to_le_bytes());
        assert_eq!(of(&tiff).packet, None, "past the cap");
        for at in (0..whole.len()).step_by(7) {
            for value in [0x00, 0x01, 0xe1, 0xff] {
                let mut bent = whole.clone();
                bent[at] = value;
                let _ = of(&bent);
            }
        }
    }

    /// A picture read a piece at a time finds what the whole file
    /// finds, a JPEG's and a TIFF's, and a cut file errs, never reads past.
    #[test]
    fn a_picture_read_by_pieces_finds_its_packet() {
        let three = canon_packet("3");
        for file in [
            jpeg_head(65_000, true, &three),
            tiff_head(Some(&three), Some(2)),
        ] {
            let len = file.len() as u64;
            let mut plain = Plain::new(Cursor::new(file.clone()), len);
            assert_eq!(read(&mut plain), of(&file));
            assert!(plain.buf.len() <= 65_536, "{} bytes held", plain.buf.len());
        }
        let mut plain = Plain::new(Cursor::new(vec![0u8; 10]), 10);
        assert!(plain.piece(8, 4).is_err());
        assert!(plain.piece(u64::MAX, 2).is_err());
        assert!(plain.failed().is_none(), "past the end is no failed read");
        // A file shorter than its length said (cut under the read) is.
        let mut plain = Plain::new(Cursor::new(vec![0u8; 10]), 100);
        assert!(plain.piece(8, 4).is_err());
        assert!(plain.failed().is_some());
    }

    /// A PNG's packet is its `iTXt` chunk's, as an export of ours writes
    /// it after the header; one after the image data, one compressed,
    /// and a chunk that runs past the file give none.
    #[test]
    fn a_png_gives_up_its_itxt_packet() {
        let three = canon_packet("3");
        let chunk = |kind: &[u8], data: &[u8]| {
            let mut c = (data.len() as u32).to_be_bytes().to_vec();
            c.extend(kind);
            c.extend(data);
            c.extend([0; 4]);
            c
        };
        let xmp = |flag: u8| {
            let mut d = PNG_XMP.to_vec();
            d.extend([flag, 0, 0, 0]);
            d.extend(&three);
            chunk(b"iTXt", &d)
        };
        let png = |middle: &[Vec<u8>]| {
            let mut f = PNG.to_vec();
            f.extend(chunk(b"IHDR", &[0; 13]));
            for c in middle {
                f.extend(c);
            }
            f.extend(chunk(b"IEND", &[]));
            f
        };
        let idat = chunk(b"IDAT", &[1; 64]);
        let phys = chunk(b"pHYs", &[0; 9]);
        assert_eq!(
            of(&png(&[xmp(0), idat.clone()])).packet,
            Some(three.clone())
        );
        assert_eq!(
            of(&png(&[phys.clone(), xmp(0), idat.clone()])).packet,
            Some(three.clone())
        );
        assert_eq!(of(&png(&[idat.clone(), xmp(0)])).packet, None);
        assert_eq!(of(&png(&[xmp(1), idat.clone()])).packet, None);
        assert_eq!(of(&png(&[phys, idat])).packet, None);
        let mut long = png(&[xmp(0)]);
        long[8 + 25..8 + 29].copy_from_slice(&u32::MAX.to_be_bytes());
        assert_eq!(of(&long).packet, None);
        let whole = png(&[xmp(0)]);
        for cut in 0..whole.len() {
            let found = of(&whole[..cut]).packet;
            assert!(
                found.is_none() || found.as_deref() == Some(&three[..]),
                "cut at {cut}"
            );
        }
    }

    /// Which files are read for a packet: raws, JPEGs, TIFFs, and PNGs;
    /// never a HEIF.
    #[test]
    fn a_packet_is_looked_for_in_raws_jpegs_tiffs_and_pngs() {
        use std::path::Path;
        for yes in [
            "a.DNG", "a.cr3", "a.jpg", "a.JPEG", "a.tif", "a.TIFF", "a.png", "a.PNG",
        ] {
            assert!(super::super::embeds_packet(Path::new(yes)), "{yes}");
        }
        for no in ["a.heic", "a.hif", "a.xmp", "a"] {
            assert!(!super::super::embeds_packet(Path::new(no)), "{no}");
        }
        // Words are looked for in what Lightroom writes into alone.
        for yes in ["a.DNG", "a.jpg", "a.tiff"] {
            assert!(super::super::may_hold_words(Path::new(yes)), "{yes}");
        }
        for no in ["a.CR3", "a.nef", "a.ARW", "a.png"] {
            assert!(!super::super::may_hold_words(Path::new(no)), "{no}");
        }
    }
}
