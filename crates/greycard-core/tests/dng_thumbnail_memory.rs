//! A DNG whose root thumbnail's tags claim a picture its bytes cannot
//! hold reads as no preview, from its pieces and whole, without the
//! allocation the tags ask for. rawler sizes the thumbnail's buffer by
//! its tags before it reads a sample; the weekly fuzz run of
//! 2026-12-20 found a 24-row thumbnail 436 million pixels wide in an
//! 18 KB file, a 62.8 GB request and an abort. A binary of its own:
//! its allocator refuses any one request over [`MOST`], which aborts
//! the process, and records the largest it let through.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use greycard_core::decode::rawler_backend::PreviewSize;
use greycard_core::decode::{dng_preview_in_pieces_from, preview_whole_from};

/// The largest one request let through: past a thumbnail's 200 MB
/// at the most, far under the tags' tens of GB.
const MOST: usize = 1 << 30;

struct Refusing;

static LARGEST: AtomicUsize = AtomicUsize::new(0);

impl Refusing {
    fn admit(size: usize) -> bool {
        LARGEST.fetch_max(size, Ordering::SeqCst);
        size <= MOST
    }
}

unsafe impl GlobalAlloc for Refusing {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if !Self::admit(layout.size()) {
            return std::ptr::null_mut();
        }
        // SAFETY: the caller's contract, passed on.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if !Self::admit(layout.size()) {
            return std::ptr::null_mut();
        }
        // SAFETY: the caller's contract, passed on.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if !Self::admit(new_size) {
            return std::ptr::null_mut();
        }
        // SAFETY: the caller's contract, passed on.
        unsafe { System.realloc(ptr, layout, new_size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller's contract, passed on.
        unsafe { System.dealloc(ptr, layout) };
    }
}

#[global_allocator]
static REFUSING: Refusing = Refusing;

/// A TIFF entry: tag, type (2 ASCII, 3 SHORT, 4 LONG, 1 BYTE, 7
/// UNDEFINED), values.
type Entry = (u16, u16, Vec<u32>);

/// A little-endian TIFF built a piece at a time: bytes, and directories
/// with their values after their entries.
struct Tiff(Vec<u8>);

impl Tiff {
    fn new() -> Self {
        Tiff(b"II*\0\0\0\0\0".to_vec())
    }

    /// `bytes` at the end, and where.
    fn blob(&mut self, bytes: &[u8]) -> u32 {
        let at = self.0.len() as u32;
        self.0.extend_from_slice(bytes);
        at
    }

    /// A directory of `entries` at the end, and where.
    fn ifd(&mut self, entries: &[Entry]) -> u32 {
        let mut entries = entries.to_vec();
        entries.sort_by_key(|e| e.0);
        let size = |kind: u16| match kind {
            3 => 2,
            4 => 4,
            _ => 1,
        };
        let at = self.0.len() as u32;
        let mut values_at = at + 2 + 12 * entries.len() as u32 + 4;
        let mut values = Vec::new();
        self.0.extend((entries.len() as u16).to_le_bytes());
        for (tag, kind, v) in &entries {
            let mut bytes: Vec<u8> = v
                .iter()
                .flat_map(|&x| x.to_le_bytes()[..size(*kind)].to_vec())
                .collect();
            self.0.extend(tag.to_le_bytes());
            self.0.extend(kind.to_le_bytes());
            self.0.extend((v.len() as u32).to_le_bytes());
            if bytes.len() <= 4 {
                bytes.resize(4, 0);
                self.0.extend(bytes);
            } else {
                self.0.extend(values_at.to_le_bytes());
                values_at += bytes.len() as u32;
                values.extend(bytes);
            }
        }
        self.0.extend(0u32.to_le_bytes());
        self.0.extend(values);
        at
    }

    /// The file, `root` its first directory.
    fn with_root(mut self, root: u32) -> Vec<u8> {
        self.0[4..8].copy_from_slice(&root.to_le_bytes());
        self.0
    }
}

fn ascii(s: &str) -> Vec<u32> {
    s.bytes().chain([0]).map(u32::from).collect()
}

/// A DNG of one directory, its root: a thumbnail of `thumb`'s entries
/// (`NewSubFileType` 1), its samples `data` at the offset `at` the
/// entries are given.
fn dng(thumb: impl Fn(u32) -> Vec<Entry>, data: &[u8]) -> Vec<u8> {
    let mut t = Tiff::new();
    let at = t.blob(data);
    let mut root: Vec<Entry> = vec![
        (0x00fe, 4, vec![1]),
        (0x010f, 2, ascii("Hand")),
        (0x0110, 2, ascii("Thumb")),
        (0xc612, 1, vec![1, 4, 0, 0]),
        (0xc614, 2, ascii("Hand Thumb")),
    ];
    root.extend(thumb(at));
    let root = t.ifd(&root);
    t.with_root(root)
}

/// A NEF as rawler takes one, of a camera it knows: a raw of 14 bits
/// in a `SubIFDs` entry, a Nikon maker note, and no JPEG preview, so
/// rawler's `preview_image` decodes the root, its entries `root`'s
/// with its samples `data` at the offset `at` they are given.
fn nef(root: impl Fn(u32) -> Vec<Entry>, data: &[u8]) -> Vec<u8> {
    let mut t = Tiff::new();
    let at = t.blob(data);
    let raw_at = t.blob(&[0; 16 * 16 * 2]);
    let raw = t.ifd(&[
        (0x00fe, 4, vec![0]),
        (0x0100, 4, vec![16]),
        (0x0101, 4, vec![16]),
        (0x0102, 3, vec![14]),
        (0x0103, 3, vec![1]),
        (0x0106, 3, vec![32803]),
        (0x0111, 4, vec![raw_at]),
        (0x0115, 3, vec![1]),
        (0x0116, 4, vec![16]),
        (0x0117, 4, vec![16 * 16 * 2]),
        (0x828d, 3, vec![2, 2]),
        (0x828e, 1, vec![0, 1, 1, 2]),
    ]);
    let mut note = b"Nikon\0\x02\x10\0\0II*\0\x08\0\0\0".to_vec();
    note.extend(1u16.to_le_bytes());
    note.extend([0x02, 0x00, 0x03, 0x00, 0x01, 0, 0, 0, 0x64, 0, 0, 0]);
    note.extend(0u32.to_le_bytes());
    let exif = t.ifd(&[(0x927c, 7, note.into_iter().map(u32::from).collect())]);
    let mut entries: Vec<Entry> = vec![
        (0x010f, 2, ascii("NIKON CORPORATION")),
        (0x0110, 2, ascii("NIKON D850")),
        (0x014a, 4, vec![raw]),
        (0x8769, 4, vec![exif]),
    ];
    entries.extend(root(at));
    let root = t.ifd(&entries);
    t.with_root(root)
}

/// What the `dng_preview_pieces` fuzz target asks of `bytes`:
/// the preview from its pieces and whole alike, and its size.
fn previews(bytes: &[u8]) -> Option<(u32, u32)> {
    let len = bytes.len() as u64;
    let (pieces, read) =
        dng_preview_in_pieces_from(std::io::Cursor::new(bytes), len, PreviewSize::Largest)
            .expect("the pieces read");
    assert!(read <= len, "read {read} of {len}");
    let pieces = pieces.expect("read in pieces");
    let whole = preview_whole_from(bytes, PreviewSize::Largest).expect("the whole file reads");
    let size = |p: &Option<(image::RgbImage, _)>| p.as_ref().map(|(i, _)| i.dimensions());
    assert_eq!(
        size(&pieces),
        size(&whole),
        "the pieces' preview, the whole's"
    );
    size(&whole)
}

/// The thumbnail entries of `w` by `h` RGB pixels, 8 bits a sample,
/// in strips of `rows` rows of `count` bytes each at `at`.
fn strips(w: u32, h: u32, rows: u32, count: u32, n: u32, at: u32) -> Vec<Entry> {
    vec![
        (0x0100, 4, vec![w]),
        (0x0101, 4, vec![h]),
        (0x0102, 3, vec![8, 8, 8]),
        (0x0103, 3, vec![1]),
        (0x0106, 3, vec![2]),
        (0x0111, 4, (0..n).map(|i| at + i * count).collect()),
        (0x0115, 3, vec![3]),
        (0x0116, 4, vec![rows]),
        (0x0117, 4, vec![count; n as usize]),
    ]
}

/// The fuzz input's facts: a root thumbnail 436,207,615 pixels wide
/// and 24 rows high, RGB, 8 bits, uncompressed, in three strips of 8
/// rows that hold 768 bytes each. rawler asked for 62.8 GB.
#[test]
fn a_thumbnail_wider_than_its_strips_is_no_preview() {
    let bytes = dng(|at| strips(0x19FF_FFFF, 24, 8, 768, 3, at), &[7; 3 * 768]);
    assert_eq!(previews(&bytes), None);
    assert!(LARGEST.load(Ordering::SeqCst) < 64 << 20);
}

/// One tile of 65536 pixels square over a 64-pixel thumbnail: rawler's
/// buffer holds the tiles whole, 25 GB for 12 KB of samples.
#[test]
fn a_thumbnail_of_one_vast_tile_is_no_preview() {
    let bytes = dng(
        |at| {
            vec![
                (0x0100, 4, vec![64]),
                (0x0101, 4, vec![64]),
                (0x0102, 3, vec![8, 8, 8]),
                (0x0103, 3, vec![1]),
                (0x0106, 3, vec![2]),
                (0x0115, 3, vec![3]),
                (0x0142, 4, vec![1 << 16]),
                (0x0143, 4, vec![1 << 16]),
                (0x0144, 4, vec![at]),
                (0x0145, 4, vec![64 * 64 * 3]),
            ]
        },
        &[7; 64 * 64 * 3],
    );
    assert_eq!(previews(&bytes), None);
    assert!(LARGEST.load(Ordering::SeqCst) < 64 << 20);
}

/// A compressed thumbnail's bytes say nothing of its size, so its tags
/// are believed up to a full-size picture's pixels: one of 30000
/// pixels square, deflated into 64 bytes, would be 5.4 GB.
#[test]
fn a_compressed_thumbnail_past_a_pictures_pixels_is_no_preview() {
    let bytes = dng(
        |at| {
            let mut e = strips(30_000, 30_000, 30_000, 64, 1, at);
            e.retain(|e| e.0 != 0x0103);
            e.push((0x0103, 3, vec![8]));
            e
        },
        &[7; 64],
    );
    assert_eq!(previews(&bytes), None);
    assert!(LARGEST.load(Ordering::SeqCst) < 64 << 20);
}

/// A NEF's root decoded by rawler's `preview_image` where it has no
/// JPEG, the same tags of the fuzz input's: no preview, and no thumbnail
/// to fall back on.
#[test]
fn a_nefs_root_wider_than_its_strips_is_no_preview() {
    let bytes = nef(|at| strips(0x19FF_FFFF, 24, 8, 768, 3, at), &[7; 3 * 768]);
    let whole = preview_whole_from(&bytes, PreviewSize::Largest).expect("the whole file reads");
    assert!(whole.is_none());
    assert!(LARGEST.load(Ordering::SeqCst) < 64 << 20);
}

/// A sound root of the same shape is a NEF's preview.
#[test]
fn a_nefs_sound_root_is_the_preview() {
    let bytes = nef(|at| strips(16, 24, 8, 16 * 8 * 3, 3, at), &[7; 16 * 24 * 3]);
    let whole = preview_whole_from(&bytes, PreviewSize::Largest).expect("the whole file reads");
    assert_eq!(whole.map(|(i, _)| i.dimensions()), Some((16, 24)));
}

/// A sound thumbnail of the same shape is still read, from its
/// pieces as from the whole file.
#[test]
fn a_sound_thumbnail_is_the_preview() {
    let bytes = dng(|at| strips(16, 24, 8, 16 * 8 * 3, 3, at), &[7; 16 * 24 * 3]);
    assert_eq!(previews(&bytes), Some((16, 24)));
}
