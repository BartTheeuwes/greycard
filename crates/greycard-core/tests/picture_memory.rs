//! What a picture is counted at against what reading it holds, by the
//! allocator, for each format and depth: refused where half the machine's
//! memory is under what the read holds, and read where it is a quarter
//! over. A binary of its own: what the machine has and what is held are
//! the whole process's.

use std::alloc::{GlobalAlloc, Layout, System};
use std::io::Cursor;
use std::sync::atomic::{AtomicU64, Ordering};

use greycard_core::decode::set_physical_memory;
use greycard_core::picture::{
    ToSrgb, decode_picture, decode_picture_path, heif_samples_path, picture_decoder,
};
use image::{DynamicImage, ImageFormat};

struct Counting;

static LIVE: AtomicU64 = AtomicU64::new(0);
static PEAK: AtomicU64 = AtomicU64::new(0);

fn grew(by: usize) {
    let now = LIVE.fetch_add(by as u64, Ordering::SeqCst) + by as u64;
    PEAK.fetch_max(now, Ordering::SeqCst);
}

// SAFETY: the system's allocator, counted.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        grew(layout.size());
        // SAFETY: the caller's contract, passed on.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        grew(layout.size());
        // SAFETY: the caller's contract, passed on.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller's contract, passed on.
        unsafe { System.dealloc(ptr, layout) };
        LIVE.fetch_sub(layout.size() as u64, Ordering::SeqCst);
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// The most `f` holds at once, what it gives counted.
fn peak_of<T>(f: impl FnOnce() -> T) -> u64 {
    let before = LIVE.load(Ordering::SeqCst);
    PEAK.store(before, Ordering::SeqCst);
    drop(f());
    PEAK.load(Ordering::SeqCst) - before
}

const W: u32 = 2000;
const H: u32 = 1500;
const PIXELS: u64 = W as u64 * H as u64;
/// Curves' tables, read buffers, and the harness's own.
const SLACK: u64 = 1 << 20;
const AMPLE: u64 = 1 << 40;

fn encoded(image: impl Into<DynamicImage>, format: ImageFormat) -> Vec<u8> {
    let mut file = Cursor::new(Vec::new());
    image.into().write_to(&mut file, format).unwrap();
    file.into_inner()
}

/// A TIFF of `samples`, uncompressed or under Deflate, turned by its
/// orientation tag or not.
fn tiff<C>(samples: &[C::Inner], deflate: bool, turned: bool) -> Vec<u8>
where
    C: tiff::encoder::colortype::ColorType,
    [C::Inner]: tiff::encoder::TiffValue,
{
    use tiff::encoder::{Compression, TiffEncoder};
    let mut file = Cursor::new(Vec::new());
    let mut e = TiffEncoder::new(&mut file).unwrap();
    if deflate {
        e = e.with_compression(Compression::Deflate(Default::default()));
    }
    let mut image = e.new_image::<C>(W, H).unwrap();
    let orientation = if turned { 6u16 } else { 1 };
    image
        .encoder()
        .write_tag(tiff::tags::Tag::Orientation, orientation)
        .unwrap();
    image.write_data(samples).unwrap();
    file.into_inner()
}

/// `jpeg` with an EXIF block that turns it.
fn turned(jpeg: &[u8]) -> Vec<u8> {
    let mut exif = b"Exif\0\0II*\0\x08\0\0\0\x01\0".to_vec();
    exif.extend([0x12, 1, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0]);
    let mut file = jpeg[..2].to_vec();
    file.extend([0xFF, 0xE1, 0, exif.len() as u8 + 2]);
    file.extend(exif);
    file.extend(&jpeg[2..]);
    file
}

/// A flat progressive JPEG of `n` components of full size: one scan,
/// each block's one bit saying no change.
fn progressive(n: u8) -> Vec<u8> {
    let mut f = vec![0xFF, 0xD8, 0xFF, 0xDB, 0, 67, 0];
    f.extend([1; 64]);
    f.extend([0xFF, 0xC2, 0, 8 + 3 * n, 8]);
    f.extend((H as u16).to_be_bytes());
    f.extend((W as u16).to_be_bytes());
    f.push(n);
    f.extend((1..=n).flat_map(|id| [id, 0x11, 0]));
    // One code of one bit, for a difference of no bits.
    f.extend([0xFF, 0xC4, 0, 20, 0, 1]);
    f.extend([0; 16]);
    f.extend([0xFF, 0xDA, 0, 6 + 2 * n, n]);
    f.extend((1..=n).flat_map(|id| [id, 0]));
    f.extend([0, 0, 0]);
    let blocks = W.div_ceil(8) as usize * H.div_ceil(8) as usize * n as usize;
    f.extend(vec![0; blocks / 8 + 1]);
    f.extend([0xFF, 0xD9]);
    f
}

/// A profile that is not sRGB's: every colorant one value and every
/// curve gamma 2, each held once and named by three tags.
fn profile() -> Vec<u8> {
    let mut icc = vec![0; 128];
    icc[16..24].copy_from_slice(b"RGB XYZ ");
    icc.extend(6u32.to_be_bytes());
    for (sigs, at, len) in [
        ([b"rXYZ", b"gXYZ", b"bXYZ"], 204u32, 20u32),
        ([b"rTRC", b"gTRC", b"bTRC"], 224, 14),
    ] {
        for sig in sigs {
            icc.extend(sig);
            icc.extend(at.to_be_bytes());
            icc.extend(len.to_be_bytes());
        }
    }
    icc.extend(b"XYZ \0\0\0\0\0\0\x40\0\0\0\x40\0\0\0\x40\0");
    icc.extend(b"curv\0\0\0\0\0\0\0\x01\x02\0");
    icc
}

/// The picture at `path` as 8-bit sRGB, by `to`.
fn srgb8(path: &std::path::Path, to: &ToSrgb) -> greycard_core::Result<()> {
    let decoder = picture_decoder(image::ImageReader::open(path)?.with_guessed_format()?)?;
    decoder.beside_srgb8(to)?;
    drop(to.rgb8(&DynamicImage::from_decoder(decoder).unwrap()));
    Ok(())
}

/// One way to read a picture.
type Read<'a> = &'a dyn Fn() -> greycard_core::Result<()>;

#[test]
fn a_picture_is_counted_at_what_reading_it_holds() {
    let px = PIXELS as usize;
    let rgb8 = || DynamicImage::new_rgb8(W, H);
    let jpeg = encoded(rgb8(), ImageFormat::Jpeg);
    let jxl = jixel::encode_image(
        &vec![90; px * 3],
        W as usize,
        H as usize,
        &jixel::EncodeConfig::default(),
    )
    .unwrap();
    use tiff::encoder::colortype as c;
    let files: Vec<(&str, Vec<u8>)> = vec![
        ("jpeg turned", turned(&jpeg)),
        ("jpeg", jpeg),
        ("jpeg progressive", progressive(3)),
        ("jpeg progressive cmyk", progressive(4)),
        (
            "jpeg grey",
            encoded(DynamicImage::new_luma8(W, H), ImageFormat::Jpeg),
        ),
        ("png", encoded(rgb8(), ImageFormat::Png)),
        (
            "png grey",
            encoded(DynamicImage::new_luma8(W, H), ImageFormat::Png),
        ),
        (
            "png rgba16",
            encoded(DynamicImage::new_rgba16(W, H), ImageFormat::Png),
        ),
        ("tiff 8", tiff::<c::RGB8>(&vec![9; px * 3], false, false)),
        ("tiff 16", tiff::<c::RGB16>(&vec![9; px * 3], false, false)),
        (
            "tiff 16 deflate",
            tiff::<c::RGB16>(&vec![9; px * 3], true, false),
        ),
        (
            "tiff 16 turned",
            tiff::<c::RGB16>(&vec![9; px * 3], false, true),
        ),
        (
            "tiff cmyk",
            tiff::<c::CMYK8>(&vec![9; px * 4], false, false),
        ),
        (
            "tiff float",
            tiff::<c::RGB32Float>(&vec![0.5; px * 3], false, false),
        ),
        (
            "tiff float rgba",
            tiff::<c::RGBA32Float>(&vec![0.5; px * 4], false, false),
        ),
        (
            "tiff float rgba turned",
            tiff::<c::RGBA32Float>(&vec![0.5; px * 4], true, true),
        ),
        ("jxl", jxl),
    ];
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("picture-memory");
    let own = ToSrgb::of_profile(None).unwrap();
    let other = ToSrgb::of_profile(Some(&profile())).unwrap();
    assert!(own.is_srgb() && !other.is_srgb());
    for (name, file) in files {
        std::fs::write(&path, &file).unwrap();
        let of_path = || decode_picture_path(&path).map(drop);
        let of_bytes = || decode_picture(&file).map(drop);
        let samples = || heif_samples_path(&path, None).map(drop);
        let as_srgb = || srgb8(&path, &own);
        let profiled = || srgb8(&path, &other);
        let reads: [(&str, Read, u64); 5] = [
            ("path", &of_path, 0),
            // The caller's bytes are held through it too.
            ("bytes", &of_bytes, file.len() as u64),
            ("samples", &samples, 0),
            ("8-bit sRGB", &as_srgb, 0),
            ("8-bit sRGB by a profile", &profiled, 0),
        ];
        for (read, run, beside) in reads {
            set_physical_memory(AMPLE);
            run().unwrap_or_else(|e| panic!("{name}, {read}: {e}"));
            let held = peak_of(|| run().unwrap()) + beside;
            let a_pixel = held as f64 / PIXELS as f64;
            eprintln!(
                "{name}, {read}: {a_pixel:.1} bytes a pixel, {:.2} in the file",
                file.len() as f64 / PIXELS as f64
            );
            set_physical_memory(2 * (held - SLACK));
            let refused = run().err().map(|e| e.to_string());
            assert!(
                refused
                    .as_deref()
                    .is_some_and(|e| e.contains("pixels is too large for")),
                "{name}, {read}: held {a_pixel:.1} bytes a pixel, counted less: {refused:?}"
            );
            // A JPEG XL is counted at the most its decoder may hold.
            if name != "jxl" {
                set_physical_memory(2 * (held + held / 4 + SLACK));
                run().unwrap_or_else(|e| {
                    panic!("{name}, {read}: held {a_pixel:.1} bytes a pixel, counted more: {e}")
                });
            }
        }
    }
    std::fs::remove_file(&path).unwrap();
}
