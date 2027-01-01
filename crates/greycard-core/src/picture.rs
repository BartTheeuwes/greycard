//! Pictures that are not raws: a JPEG, PNG, TIFF, or JPEG XL taken into the
//! working space as if it had just been developed.
//!
//! Such a file is somebody's rendering already: white balanced, color
//! matrixed, tone curved and encoded. The engine cannot undo that, so
//! it does not try. It takes the samples through the file's own
//! transfer curve and primaries (an embedded matrix/TRC ICC profile
//! when there is one, sRGB otherwise) into linear
//! [`crate::color::WORKING_SPACE`], turns the picture upright by its
//! EXIF orientation, and hands it on at the point a raw's develop
//! ends. Everything after that (lens corrections, retouch, geometry,
//! the look) applies as to any working image; everything before it
//! (white balance, highlights, demosaic, the raw denoise) has nothing
//! to act on.
//!
//! A profile with lookup tables rather than a matrix (a printer's, a
//! camera's) is not read; the samples are taken as sRGB and the
//! picture says so in its [`Picture::space`]. A grey profile is a curve
//! alone, and it is read.
//!
//! A HEIF (an iPhone's HEIC) is a picture too where the system can
//! decode it, since HEVC is patent-encumbered and nothing of ours may
//! carry a decoder for it: on the Mac by the system's own decoder
//! (`imageio`), its properties coming in as the EXIF a JPEG's would
//! (`imageio_map`); on Linux and Windows by a libheif found at run time
//! (`libheif`), its EXIF read as a JPEG's is. Where there is none its
//! extensions are not listed and it is no picture at all
//! ([`heif_readable`]).

use std::borrow::Cow;
use std::path::Path;

use ::rawler::exif::Exif;
use ::rawler::formats::tiff::reader::TiffReader;
use ::rawler::formats::tiff::{GenericTiffReader, IFD};
use ::rawler::tags::TiffCommonTag;
use image::{DynamicImage, ExtendedColorType, ImageDecoder};
use rawcolor::{Cat, Chromaticity, Mat3, RgbSpace, Vec3};
use rayon::prelude::*;

use crate::color::{CAT, WORKING_SPACE, srgb_decode};
use crate::decode::{Probe, RawMetadata};
use crate::develop::orient;
use crate::error::{Error, Result};
use crate::image::WorkingImage;
use crate::raw::{Orientation, Shot};

mod heif_colr;
#[cfg(target_os = "macos")]
mod imageio;
#[cfg(any(target_os = "macos", test))]
mod imageio_map;
pub(crate) mod jxl;
#[cfg(not(target_os = "macos"))]
mod libheif;
#[cfg(not(target_os = "macos"))]
mod libheif_ffi;

/// A picture that is not a raw, in the working space and upright.
#[derive(Debug, Clone)]
pub struct Picture {
    /// Linear working space, the way up the file says to show it.
    pub image: WorkingImage,
    pub make: String,
    pub model: String,
    /// What the file says the picture was shot at.
    pub shot: Shot,
    /// The file's EXIF as rawler holds it, blank where the file has
    /// none, for an export to carry.
    pub metadata: RawMetadata,
    /// What the samples were taken to be in: the embedded profile's
    /// name, or sRGB and why.
    pub space: String,
    /// Bits a sample had in the file: 8, 16, or 32 for floats.
    pub bits: u8,
    /// The white of the space the samples were in: D65 for sRGB and
    /// for a file without a profile, the profile's own for one that
    /// has it (ProPhoto's is D50). The decode adapts it to the working
    /// white; a white balance offset on the picture is from it.
    pub white: Chromaticity,
}

impl Picture {
    /// The level above which the picture's samples count as clipped:
    /// the file's white, a little under, as a raw's is.
    pub fn clip_level(&self) -> f32 {
        crate::develop::CLIP_FRACTION
    }

    /// The picture's white as a temperature and tint
    /// ([`white_temp_tint`]).
    pub fn own_white(&self) -> rawcolor::TempTint {
        white_temp_tint(self.white)
    }
}

/// A picture's white as a temperature and tint: what its white
/// balance offset is from. D65 is about 6504 K and +0.0032; a white
/// the search cannot place is taken as D65.
pub fn white_temp_tint(white: Chromaticity) -> rawcolor::TempTint {
    rawcolor::cct::chromaticity_to_temp_tint(white)
        .or_else(|| rawcolor::cct::chromaticity_to_temp_tint(rawcolor::illuminant::D65))
        .unwrap_or(rawcolor::TempTint::new(6504.0, 0.0032))
}

/// The extensions that may be a picture's rather than a raw's. A
/// HEIF's ([`HEIF_EXTENSIONS`], a camera's `.hif` among them) are a
/// picture's only where the system decodes one ([`heif_readable`]),
/// and elsewhere such a file is not listed ([`is_picture_path`]). The
/// extension does not say what the file holds: a Canon or Sony `.HIF`
/// carries PQ or HLG, which would want a tone map the picture path has
/// not got, and a Fujifilm one may be plain sRGB. So the file's own
/// transfer decides, read from its head ([`heif_colr`]): a HEIF whose
/// primary image declares PQ or HLG is left out where a folder is
/// listed ([`is_hdr_file`]) and refused where one is decoded
/// ([`heif_gate`]), and any other, or one that declares nothing the
/// head shows, opens.
pub const EXTENSIONS: [&str; 9] = [
    "jpg", "jpeg", "png", "tif", "tiff", "jxl", "heic", "heif", "hif",
];

/// The extension of [`EXTENSIONS`] that is a JPEG XL's.
pub const JXL_EXTENSION: &str = "jxl";

/// Whether a path's extension is a JPEG XL's ([`JXL_EXTENSION`]).
pub fn is_jxl_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(JXL_EXTENSION))
}

/// The extensions of [`EXTENSIONS`] that are a HEIF's, the last there.
pub const HEIF_EXTENSIONS: [&str; 3] = ["heic", "heif", "hif"];

/// Whether a path's extension is a HEIF's ([`HEIF_EXTENSIONS`]),
/// whether or not one is read here.
pub fn is_heif_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| HEIF_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// Whether a HEIF is read here: always on the Mac, by the system's
/// decoder; elsewhere where a libheif with an HEVC decoder loads, which
/// is asked once a process, the first time, and said in the log then.
pub fn heif_readable() -> bool {
    #[cfg(target_os = "macos")]
    {
        true
    }
    #[cfg(not(target_os = "macos"))]
    {
        libheif::status().is_ok()
    }
}

/// How a picture file's samples are read that no raw's are, for the
/// keys of whatever is kept of a frame [`is_picture_path`]: raise it
/// when that changes, and the pictures, fills, and mask bases kept of
/// every picture file are made again, those of every raw found again as
/// they were, as with [`crate::decode::DNG_DECODE`]. Every picture file,
/// though only one with a grey profile reads otherwise: the profile is
/// in the file, not its name.
/// Raised too when a stage that ran on raws alone comes to run on
/// these, which moves the same files.
/// 1: a grey profile's curve read, 2026-12-28; and a Panasonic's or an
/// Olympus's lens read from its maker note, which an edit that corrects
/// by the lens now matches, 2026-12-29, unreleased between the two, so
/// one version. 2: the profiled denoise runs on a picture file,
/// 2026-12-29.
pub const PICTURE_DECODE: &str = "picture-decode-2";

/// What [`PICTURE_DECODE`] was called at each earlier version, 1 first:
/// the names of the fills kept under them, for their removal.
pub const EARLIER_PICTURE_DECODES: &[&str] = &["picture-decode-1"];

/// Whether a path's extension is one of a picture's, a HEIF's only
/// where one is read ([`heif_readable`]).
///
/// By the name alone: it never touches the disk, since it is asked of
/// every cell, by the window's thread and by SQL over bare names. A
/// HEIF in PQ or HLG is one by its name; the folder's listings leave
/// it out ([`is_hdr_file`]) and its decode refuses it
/// ([`heif_gate`]).
pub fn is_picture_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
        && (!is_heif_path(path) || heif_read_at(path))
}

/// [`heif_readable`], or, for a test, a HEIF under a folder it said
/// is read ([`read_heif_under`]): so a test of a listing or a window
/// on such files runs where no libheif loads, and changes nothing for
/// any other test.
fn heif_read_at(path: &Path) -> bool {
    #[cfg(any(test, feature = "testing"))]
    if HEIF_READ_UNDER
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|d| path.starts_with(d))
    {
        return true;
    }
    let _ = path;
    heif_readable()
}

/// The folders a test said hold HEIFs read here ([`read_heif_under`]).
#[cfg(any(test, feature = "testing"))]
static HEIF_READ_UNDER: std::sync::Mutex<Vec<std::path::PathBuf>> =
    std::sync::Mutex::new(Vec::new());

/// Take a HEIF under `dir` for one read here, whatever the system has:
/// a test's own folder, for the rest of the run.
#[cfg(any(test, feature = "testing"))]
pub fn read_heif_under(dir: &Path) {
    HEIF_READ_UNDER
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(dir.to_path_buf());
}

/// The HEIF heads opened for their transfer alone, on any thread, for
/// the tests that say a path reads none ([`heif_heads_read_under`]).
#[cfg(any(test, feature = "testing"))]
pub static HEIF_HEAD_READS: std::sync::Mutex<Vec<std::path::PathBuf>> =
    std::sync::Mutex::new(Vec::new());

/// How many HEIF heads under `dir` have been opened for their transfer
/// alone: a test's own folder, whatever other tests read meanwhile.
#[cfg(any(test, feature = "testing"))]
pub fn heif_heads_read_under(dir: &Path) -> usize {
    HEIF_HEAD_READS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|p| p.starts_with(dir))
        .count()
}

/// Whether the kind of file `path` names may hold PQ or HLG, which its
/// head has to say ([`is_hdr_file`]): a HEIF or a JPEG XL.
pub fn may_be_hdr(path: &Path) -> bool {
    is_heif_path(path) || is_jxl_path(path)
}

/// Whether the file at `path` is a HEIF read here, or a JPEG XL, whose
/// head declares PQ or HLG: a picture by its name
/// ([`is_picture_path`]) that no decode here takes ([`heif_gate`]). It opens the file and reads its
/// head, so it is asked by a pass that lists a folder off the window's
/// thread, of each file once, never of a name in hand. Any other file,
/// and one that cannot be read, is not.
pub fn is_hdr_file(path: &Path) -> bool {
    use std::io::Read;
    if is_jxl_path(path) {
        return jxl::is_hdr(path);
    }
    if !is_heif_path(path) || !heif_read_at(path) {
        return false;
    }
    #[cfg(any(test, feature = "testing"))]
    HEIF_HEAD_READS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(path.to_path_buf());
    let mut head = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(PROBE_HEAD as u64).read_to_end(&mut head))
        .is_ok()
        && heif_colr::is_hdr(&head)
}

/// Refuse a HEIF whose primary image declares PQ or HLG, from its head:
/// the one outcome a file the picture path does not read has, as
/// [`Error::Unsupported`].
fn heif_gate(head: &[u8]) -> Result<()> {
    if heif_colr::is_hdr(head) {
        log::warn!("a HEIF in PQ or HLG: no tone map here, so not read");
        return Err(Error::Unsupported(
            "a HEIF in PQ or HLG is not a picture read here".into(),
        ));
    }
    Ok(())
}

/// Whether a file's head is an ISO base media file of a HEIF brand:
/// an `ftyp` box first, naming one of HEIF's brands as its major brand
/// or among its compatible ones. The image crate takes no such file, so
/// this is what sends one to the system's decoder rather than to it.
fn is_heif(head: &[u8]) -> bool {
    const BRANDS: [&[u8; 4]; 9] = [
        b"mif1", b"msf1", b"mif2", b"heic", b"heix", b"heim", b"heis", b"hevc", b"hevx",
    ];
    let be32 = |at: usize| -> Option<u32> {
        Some(u32::from_be_bytes(head.get(at..at + 4)?.try_into().ok()?))
    };
    if head.get(4..8) != Some(b"ftyp".as_slice()) {
        return false;
    }
    // The box's size and where its body starts: a size of 1 puts a
    // 64-bit size after the type, and a size of 0 runs the box to the
    // end of the file.
    let (size, body) = match be32(0) {
        Some(0) => (head.len() as u64, 8),
        Some(1) => match head.get(8..16) {
            Some(b) => (u64::from_be_bytes(b.try_into().expect("eight bytes")), 16),
            None => return false,
        },
        Some(size) => (u64::from(size), 8),
        None => return false,
    };
    // The body is the major brand, the minor version, and then the
    // compatible brands. A box that says it runs past the bytes at
    // hand is not read: its brands cannot be told from the next box's.
    let Ok(end) = usize::try_from(size) else {
        return false;
    };
    if end < body + 8 || end > head.len() {
        return false;
    }
    let major = <&[u8; 4]>::try_from(&head[body..body + 4]).ok();
    let compatible = head[body + 8..end].as_chunks::<4>().0;
    major
        .into_iter()
        .chain(compatible)
        .any(|brand| BRANDS.contains(&brand))
}

/// The orientation a picture will be shown in, read exactly the way
/// [`decode_picture`] reads it and without decoding a pixel.
///
/// One reader answers, so nothing can disagree with the picture on
/// screen about which way up it is: `image`'s own `orientation()`
/// and this differ on a multi-directory TIFF, and a tag written into
/// an XMP from the wrong one would point at a picture nobody sees.
pub fn orientation_path(path: &Path) -> Result<Orientation> {
    Ok(stance_path(path)?.0)
}

/// A picture's orientation tag, and its size before that tag turns it.
type Stance = (Orientation, Option<(u32, u32)>);

/// A picture's orientation tag and its size before that tag turns it,
/// both read the way [`decode_picture`] reads them and without
/// decoding a pixel. A JPEG's or a PNG's are read from its head alone
/// ([`head_stance`]), as [`probe_path`] reads its EXIF; a TIFF's from
/// its directories, wherever in it they are
/// ([`crate::decode::tiff_pieces`]).
pub fn stance_path(path: &Path) -> Result<Stance> {
    if let Some(stance) = head_stance(path)? {
        return Ok(stance);
    }
    if let Some(pieces) = crate::decode::tiff_pieces(path)? {
        return stance_of(&pieces);
    }
    stance_of(&crate::decode::read_file(path)?)
}

/// [`stance_path`] of a picture held whole.
fn stance_of(bytes: &[u8]) -> Result<Stance> {
    use image::ImageDecoder;
    if jxl::is_jxl(bytes) {
        return jxl_stance(std::io::Cursor::new(bytes));
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|e| Error::Decode(e.to_string()))?;
    let format = reader.format();
    let is_tiff = format == Some(image::ImageFormat::Tiff);
    // Only the head is read, under the head's limits: no pixel is.
    reader.limits(head_limits());
    let mut decoder = reader.into_decoder().map_err(decode_error)?;
    let size = decoder.dimensions();
    // A JPEG's or PNG's chunk is a bare TIFF structure; a TIFF's
    // directories are the file's own.
    let chunk = if is_tiff {
        None
    } else {
        decoder.exif_metadata().ok().flatten()
    };
    let tiff: Option<&[u8]> = if is_tiff {
        Some(bytes)
    } else {
        chunk.as_deref()
    };
    let orientation = tiff
        .and_then(read_tags)
        .map(|t| t.orientation)
        .unwrap_or_default();
    Ok((
        orientation,
        (size.0 > 0 && size.1 > 0).then_some((size.0, size.1)),
    ))
}

/// [`stance_path`] of a JPEG XL, from its header: the size as shown, and
/// no orientation left to turn by, since the decoder turns by the
/// codestream's and the EXIF's says nothing.
fn jxl_stance(file: impl std::io::Read + std::io::Seek) -> Result<Stance> {
    let (w, h) = jxl::Decoder::new(file)?.dimensions();
    Ok((Orientation::Normal, (w > 0 && h > 0).then_some((w, h))))
}

/// The size a JPEG XL held in memory is shown at, from its header; none
/// when it is not one we open. What the fuzz target weighs a file by.
pub fn jxl_size(bytes: &[u8]) -> Option<(u32, u32)> {
    jxl::is_jxl(bytes)
        .then(|| jxl_stance(std::io::Cursor::new(bytes)).ok()?.1)
        .flatten()
}

/// A JPEG's or a PNG's [`stance_path`] from the segments or chunks
/// before its picture data, read [`PROBE_HEAD`] bytes first and on only
/// while the head goes past them ([`read_on`]): the size its frame header (a JPEG's start of
/// frame, a PNG's `IHDR`) says, which is what the decoder reports, and
/// the orientation in the EXIF the decoder finds there. None for any
/// other file, and for a head this cannot walk, which is then read
/// whole as before.
fn head_stance(path: &Path) -> Result<Option<Stance>> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut bytes = Vec::with_capacity(PROBE_HEAD);
    file.by_ref()
        .take(PROBE_HEAD as u64)
        .read_to_end(&mut bytes)?;
    // A HEIF's properties are the system decoder's to read, from the
    // file's metadata alone: no sample decoded, the file not read whole.
    #[cfg(target_os = "macos")]
    if is_heif(&bytes) {
        heif_gate(&bytes)?;
        drop(file);
        return Ok(Some(imageio_map::stance_of(&imageio::properties_path(
            path,
        )?)));
    }
    #[cfg(not(target_os = "macos"))]
    if is_heif(&bytes) && heif_readable() {
        heif_gate(&bytes)?;
        drop(file);
        return Ok(Some(libheif::header_path(path)?.stance()));
    }
    if jxl::is_jxl(&bytes) {
        return Ok(Some(jxl_stance(file)?));
    }
    let container = match Container::sniff(&bytes) {
        Some(c @ (Container::Jpeg | Container::Png)) => c,
        _ => return Ok(None),
    };
    loop {
        match frame_head(container, &bytes) {
            Head::Done { size, exif } => {
                let orientation = exif
                    .and_then(|r| read_tags(&bytes[r]))
                    .map(|t| t.orientation)
                    .unwrap_or_default();
                let size = size.filter(|&(w, h)| w > 0 && h > 0);
                return Ok(Some((orientation, size)));
            }
            Head::NeedMore(want) => {
                if !read_on(&mut file, &mut bytes, want)? {
                    return Ok(None);
                }
            }
            Head::Broken => return Ok(None),
        }
    }
}

/// What a walk over a picture's head to its picture data found.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Head {
    /// The head, whole: the frame's size, and where its EXIF is.
    Done {
        size: Option<(u32, u32)>,
        exif: Option<std::ops::Range<usize>>,
    },
    /// The buffer ends inside a segment; this many bytes would hold it.
    NeedMore(usize),
    /// Not a head this walks.
    Broken,
}

/// [`Head`] of a JPEG or a PNG in `buf`.
fn frame_head(container: Container, buf: &[u8]) -> Head {
    match container {
        Container::Jpeg => jpeg_head(buf),
        Container::Png => {
            // The `IHDR` is the first chunk, whole at a known place.
            if buf.len() < 24 {
                return Head::NeedMore(24);
            }
            if &buf[12..16] != b"IHDR" {
                return Head::Broken;
            }
            let be =
                |at: usize| u32::from_be_bytes([buf[at], buf[at + 1], buf[at + 2], buf[at + 3]]);
            let size = Some((be(16), be(20)));
            match png_exif(buf) {
                Scan::Found(range) => Head::Done {
                    size,
                    exif: Some(range),
                },
                Scan::None => Head::Done { size, exif: None },
                Scan::NeedMore(want) => Head::NeedMore(want),
            }
        }
        Container::Tiff => Head::Broken,
    }
}

/// A JPEG's segments from the SOI to the start of scan, as
/// [`jpeg_exif`] walks them: the first EXIF, and the size in the start
/// of frame.
fn jpeg_head(buf: &[u8]) -> Head {
    const EXIF: &[u8] = b"Exif\0\0";
    let mut pos = 2;
    let mut size = None;
    let mut exif = None;
    loop {
        while pos < buf.len() && buf[pos] == 0xFF {
            pos += 1;
        }
        if pos >= buf.len() {
            return Head::NeedMore(pos + 4);
        }
        let marker = buf[pos];
        pos += 1;
        match marker {
            0xDA | 0xD9 => return Head::Done { size, exif },
            0xD0..=0xD7 | 0x01 => continue,
            _ => {}
        }
        if pos + 2 > buf.len() {
            return Head::NeedMore(pos + 2);
        }
        let len = u16::from_be_bytes([buf[pos], buf[pos + 1]]) as usize;
        if len < 2 {
            return Head::Broken;
        }
        let payload = pos + 2..pos + len;
        if payload.end > buf.len() {
            return Head::NeedMore(payload.end);
        }
        let body = &buf[payload.clone()];
        match marker {
            0xE1 if exif.is_none() && body.starts_with(EXIF) => {
                exif = Some(payload.start + EXIF.len()..payload.end);
            }
            // A start of frame (not a Huffman or arithmetic table, nor
            // JPG): precision, height, width.
            0xC0..=0xCF if !matches!(marker, 0xC4 | 0xC8 | 0xCC) && size.is_none() => {
                if body.len() < 5 {
                    return Head::Broken;
                }
                let h = u32::from(u16::from_be_bytes([body[1], body[2]]));
                let w = u32::from(u16::from_be_bytes([body[3], body[4]]));
                size = Some((w, h));
            }
            _ => {}
        }
        pos = payload.end;
    }
}

/// A picture's camera, lens, exposure and date from its EXIF chunk,
/// read exactly the way [`decode_picture`] reads it and without
/// decoding a pixel; the raw's counterpart is
/// [`crate::decode::probe_path`]. A picture with no EXIF probes as
/// a file that says nothing: an empty make and model, the rest
/// `None`.
///
/// Only the head of the file is read: a JPEG's APP1 segment and a
/// PNG's `eXIf` chunk come before the picture data, so the read
/// starts at [`PROBE_HEAD`] bytes and grows only when the EXIF is
/// not yet whole within it. A file cut off after an intact EXIF
/// block still probes. A PNG that put its `eXIf` after the picture
/// data (the standard allows it; nothing writes it so) is not read
/// past the first `IDAT`, and probes as a file that says nothing. A
/// TIFF's directories can be anywhere in the file, and are read where
/// they are ([`crate::decode::tiff_pieces`]).
pub fn probe_path(path: &Path) -> Result<Probe> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut bytes = Vec::with_capacity(PROBE_HEAD);
    file.by_ref()
        .take(PROBE_HEAD as u64)
        .read_to_end(&mut bytes)?;
    let tiff: Option<Vec<u8>> = match Container::sniff(&bytes) {
        Some(Container::Tiff) => {
            if let Some(pieces) = crate::decode::tiff_pieces(path)? {
                return Ok(probe_of(&pieces));
            }
            crate::decode::read_rest(&mut file, &mut bytes)?;
            Some(bytes)
        }
        Some(container) => container.read_exif(&mut file, bytes)?,
        // Its boxes, wherever in the file they are.
        None if jxl::is_jxl(&bytes) => {
            let len = file.metadata()?.len();
            jxl::exif(&mut crate::decode::rating::Plain::new(file, len))
        }
        None => {
            #[cfg(target_os = "macos")]
            if is_heif(&bytes) {
                heif_gate(&bytes)?;
                drop(file);
                let tags = imageio_map::tags_of(&imageio::properties_path(path)?);
                return Ok(Probe::from_metadata(&tags.metadata));
            }
            #[cfg(not(target_os = "macos"))]
            if is_heif(&bytes) && heif_readable() {
                heif_gate(&bytes)?;
                drop(file);
                let tags = libheif::header_path(path)?.tags();
                return Ok(Probe::from_metadata(&tags.metadata));
            }
            return Err(Error::Decode(format!(
                "{} is not a JPEG, PNG, TIFF, or JPEG XL",
                path.display()
            )));
        }
    };
    Ok(tiff.as_deref().map(probe_of).unwrap_or_default())
}

/// What the EXIF in a TIFF structure says, nothing where it has none.
fn probe_of(tiff: &[u8]) -> Probe {
    read_tags(tiff)
        .map(|t| Probe::from_metadata(&t.metadata))
        .unwrap_or_default()
}

/// How much of a picture [`probe_path`] reads first.
pub const PROBE_HEAD: usize = 128 * 1024;

/// The most of a picture's head read for its EXIF and its size: a
/// camera's or an editor's head is under a MB, and one with a depth map
/// or a second picture in its XMP some tens.
const MOST_HEAD: usize = 256 << 20;

/// Read on in `file`, whose first bytes are in `bytes`, for a walk of
/// its head that wants `want` of them: false when the file holds no
/// more, or the head runs past [`MOST_HEAD`]. The walk begins again at
/// the head's start each time, so what is held is at least doubled: a
/// head of padding, or of many empty segments, that asks for a few more
/// bytes each time costs a few reads and its length a few times over,
/// not its square.
fn read_on(file: &mut impl std::io::Read, bytes: &mut Vec<u8>, want: usize) -> Result<bool> {
    use std::io::Read;
    let had = bytes.len();
    if want > MOST_HEAD {
        return Ok(false);
    }
    let to = want.max(had.saturating_mul(2)).min(MOST_HEAD);
    crate::decode::read_rest(
        &mut file.by_ref().take(to.saturating_sub(had) as u64),
        bytes,
    )?;
    Ok(bytes.len() > had)
}

/// The containers the probe walks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Container {
    Jpeg,
    Png,
    Tiff,
}

/// What a walk over a file's head found.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Scan {
    /// The EXIF's TIFF structure, at this range of the buffer.
    Found(std::ops::Range<usize>),
    /// The segments before the picture data hold no EXIF.
    None,
    /// The buffer ends inside a segment; this many bytes would hold
    /// it.
    NeedMore(usize),
}

impl Container {
    fn sniff(head: &[u8]) -> Option<Container> {
        if head.starts_with(&[0xFF, 0xD8]) {
            Some(Container::Jpeg)
        } else if head.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some(Container::Png)
        } else if head.starts_with(b"II*\0") || head.starts_with(b"MM\0*") {
            Some(Container::Tiff)
        } else {
            None
        }
    }

    fn exif(self, buf: &[u8]) -> Scan {
        match self {
            Container::Jpeg => jpeg_exif(buf),
            Container::Png => png_exif(buf),
            Container::Tiff => Scan::Found(0..buf.len()),
        }
    }

    /// The EXIF's TIFF structure from `file`, whose first bytes are
    /// already in `bytes`, reading on only while it is not yet whole.
    fn read_exif(
        self,
        file: &mut impl std::io::Read,
        mut bytes: Vec<u8>,
    ) -> Result<Option<Vec<u8>>> {
        loop {
            match self.exif(&bytes) {
                Scan::Found(range) => return Ok(Some(bytes[range].to_vec())),
                Scan::None => return Ok(None),
                Scan::NeedMore(want) => {
                    if !read_on(file, &mut bytes, want)? {
                        // The file ends inside a segment: whatever
                        // EXIF it had is not whole.
                        return Ok(None);
                    }
                }
            }
        }
    }
}

/// The TIFF structure in the `eXIf` chunk of the PNG `file` starts at,
/// read as [`probe_path`] reads it: `None` where no whole one comes
/// before the picture data.
pub(crate) fn png_exif_of(file: &mut impl std::io::Read) -> Result<Option<Vec<u8>>> {
    use std::io::Read;
    let mut bytes = Vec::with_capacity(PROBE_HEAD);
    file.by_ref()
        .take(PROBE_HEAD as u64)
        .read_to_end(&mut bytes)?;
    Container::Png.read_exif(file, bytes)
}

/// Every reader of a picture's head here, over the whole of `bytes`:
/// for [`crate::testing::heads`].
#[cfg(any(test, feature = "testing"))]
pub(crate) fn read_a_head(bytes: &[u8]) {
    let _ = stance_of(bytes);
    let _ = heif_gate(bytes);
    let _ = heif_colr::cut_short(bytes);
    if let Some(container) = Container::sniff(bytes) {
        let _ = frame_head(container, bytes);
        let (head, mut rest) = bytes.split_at(bytes.len() / 2);
        let _ = container.read_exif(&mut rest, head.to_vec());
    }
    let _ = read_tags(bytes);
}

/// Walk a JPEG's segments from the SOI to the start of scan: an
/// APP1 whose payload begins `Exif\0\0` carries the TIFF structure.
fn jpeg_exif(buf: &[u8]) -> Scan {
    const EXIF: &[u8] = b"Exif\0\0";
    let mut pos = 2;
    loop {
        // Padding between segments is allowed to be any run of FF.
        while pos < buf.len() && buf[pos] == 0xFF {
            pos += 1;
        }
        if pos >= buf.len() {
            return Scan::NeedMore(pos + 4);
        }
        let marker = buf[pos];
        pos += 1;
        match marker {
            // Start of scan: the picture data, and no more segments
            // before it. End of image likewise.
            0xDA | 0xD9 => return Scan::None,
            // Restart markers and TEM carry no length.
            0xD0..=0xD7 | 0x01 => continue,
            _ => {}
        }
        if pos + 2 > buf.len() {
            return Scan::NeedMore(pos + 2);
        }
        let len = u16::from_be_bytes([buf[pos], buf[pos + 1]]) as usize;
        if len < 2 {
            return Scan::None;
        }
        let payload = pos + 2..pos + len;
        if payload.end > buf.len() {
            return Scan::NeedMore(payload.end);
        }
        if marker == 0xE1 && buf[payload.clone()].starts_with(EXIF) {
            return Scan::Found(payload.start + EXIF.len()..payload.end);
        }
        pos = payload.end;
    }
}

/// Walk a PNG's chunks from the signature to the first `IDAT`: an
/// `eXIf` chunk's data is the TIFF structure.
fn png_exif(buf: &[u8]) -> Scan {
    let mut pos = 8;
    loop {
        if pos + 8 > buf.len() {
            return Scan::NeedMore(pos + 8);
        }
        let len = u32::from_be_bytes([buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3]]) as usize;
        let kind = &buf[pos + 4..pos + 8];
        let data = pos + 8..pos + 8 + len;
        match kind {
            b"IDAT" | b"IEND" => return Scan::None,
            b"eXIf" => {
                if data.end > buf.len() {
                    return Scan::NeedMore(data.end);
                }
                return Scan::Found(data);
            }
            _ => {}
        }
        // The chunk's data and its CRC.
        pos = data.end + 4;
    }
}

/// The most pixels a picture may have, whether a JPEG, a PNG, a TIFF,
/// or a JPEG XL: 500 MP. Above the largest file a camera writes (a multi-shot
/// medium format frame, 400 MP) and most stitched panoramas; a picture
/// past it is refused before a pixel of it is allocated, a JPEG or PNG
/// as well as a TIFF. The cap counts pixels, not bytes: at the cap an
/// 8-bit JPEG decodes to 1.5 GB, and the worst case, a 32-bit float
/// RGBA TIFF, to 8 GB, held twice while it is read (16 GB), and then
/// 6 GB as the working space's floats. The memory policy above this
/// crate never refuses a frame the user opens (§755); what a picture
/// under the cap may take of the machine's memory is
/// [`Asked`]'s to judge.
pub const MAX_PICTURE_PIXELS: u64 = 500_000_000;

/// Refused when a picture of `w` by `h` is past [`MAX_PICTURE_PIXELS`].
fn within_cap(w: u32, h: u32) -> Result<()> {
    if u64::from(w) * u64::from(h) > MAX_PICTURE_PIXELS {
        return Err(Error::Decode(format!(
            "a picture of {w} by {h} pixels is more than the {} megapixels one may have",
            MAX_PICTURE_PIXELS / 1_000_000
        )));
    }
    Ok(())
}

/// The share of the machine's memory reading a picture may take, the
/// picture counted: a half. The background's budget is a quarter, which
/// on a 16 GB machine is under what an ordinary JPEG XL of 150 MP is
/// counted at.
const SHARE: u64 = 2;

/// Who asked for a picture's pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opened {
    /// The user, for this file: a frame opened, exported, or named on
    /// the command line. Under [`BY_HAND_PAST_MEMORY`].
    ByHand,
    /// Our own reads: thumbnails, previews, a neighbor made ahead, a
    /// sort's or a mask's look at a file. Refused past the memory one
    /// may take, whatever the policy.
    Background,
}

/// What becomes of a picture past the memory one may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PastMemory {
    Refuse,
    /// Read all the same, the log told.
    Open,
}

/// The policy for a picture the user opens ([`Opened::ByHand`]) that is
/// counted past the memory one may take. This is the one place it is
/// set.
pub const BY_HAND_PAST_MEMORY: PastMemory = PastMemory::Refuse;

/// A read to be judged against the memory it may take.
struct Asked {
    kind: &'static str,
    size: (u32, u32),
    /// The most bytes the read is counted to hold at once.
    count: u64,
    opened: Opened,
}

impl Asked {
    /// Refused when the count is more than its [`SHARE`] of the
    /// machine's memory, before any of it is set aside, unless the
    /// policy lets it through.
    fn judged(&self) -> Result<()> {
        self.judged_under(crate::decode::physical_memory(), BY_HAND_PAST_MEMORY)
    }

    /// [`Self::judged`] on a machine of `ram` bytes, under the policy
    /// `by_hand`.
    fn judged_under(&self, ram: u64, by_hand: PastMemory) -> Result<()> {
        if self.count <= ram / SHARE {
            return Ok(());
        }
        let (w, h) = self.size;
        let refused = self.opened == Opened::Background || by_hand == PastMemory::Refuse;
        log::warn!(
            "a {} of {w} by {h} pixels counted at {} MiB, past half of the machine's {} MiB: {}",
            self.kind,
            self.count >> 20,
            ram >> 20,
            if refused {
                "not read"
            } else {
                "read all the same"
            }
        );
        if !refused {
            return Ok(());
        }
        // Short enough for a status line with what is put before it; the
        // log has what it needs.
        Err(Error::Decode(format!(
            "{w} by {h} pixels is too large for {:.1} GB of memory",
            ram as f64 / (1u64 << 30) as f64,
        )))
    }
}

/// The most bytes taking a decoded picture into the working space holds
/// at once, `color` its samples: a picture not in RGB beside its copy in
/// RGB, that copy beside the working space's three floats a pixel, and
/// for a `turned` one those floats twice.
fn working_bytes((w, h): (u32, u32), color: image::ColorType, turned: bool) -> u64 {
    let held = u64::from(color.bytes_per_pixel());
    let rgb = 3 * held / u64::from(color.channel_count().max(1));
    let copied = if color.channel_count() == 3 {
        0
    } else {
        held + rgb
    };
    let most = copied
        .max(rgb + FLOATS)
        .max(if turned { 2 * FLOATS } else { 0 });
    u64::from(w) * u64::from(h) * most
}

/// The working space's bytes a pixel.
const FLOATS: u64 = 12;

/// What a HEIF is read for, by which its reader has it judged.
#[derive(Debug, Clone, Copy)]
struct HeifRead {
    opened: Opened,
    /// The bytes of the file held in memory through the read.
    file: u64,
    /// Whether its samples go into the working space; else they are
    /// handed over as they are, for a small picture.
    floats: bool,
    /// Whether its floats are turned upright after, which holds them
    /// twice: where the system's decoder leaves them as stored.
    turned: bool,
}

impl HeifRead {
    /// What the system's decoder holds whatever the size, its threads'
    /// frames and tables: up to 40 MB measured with libheif.
    const DECODER: u64 = 64 << 20;

    /// A read of our own for the samples, the file not held.
    const SAMPLES: Self = Self {
        opened: Opened::Background,
        file: 0,
        floats: false,
        turned: false,
    };

    /// Refused when the image is past the memory one may take: `decoding`
    /// bytes a pixel until its samples are ours, and then `ours` for
    /// those, `linear` when they are floats.
    fn judged(self, (w, h): (u32, u32), decoding: u64, ours: u64, linear: bool) -> Result<()> {
        let a_pixel = self.a_pixel(decoding, ours, linear);
        Asked {
            kind: "HEIF",
            size: (w, h),
            count: (u64::from(w) * u64::from(h) * a_pixel)
                .saturating_add(Self::DECODER)
                .saturating_add(self.file),
            opened: self.opened,
        }
        .judged()
    }

    /// The bytes a pixel [`Self::judged`] counts.
    fn a_pixel(self, decoding: u64, ours: u64, linear: bool) -> u64 {
        // For a small picture they are copied to RGB at their depth and
        // to 8 bits at the most (`ToSrgb::rgb8`).
        let beside = if self.floats { FLOATS } else { ours + 3 };
        let twice = linear || (self.floats && self.turned);
        let made = if twice { 2 * FLOATS } else { 0 };
        decoding.max(ours + beside).max(made)
    }
}

/// The most a TIFF's compression can expand its strips, as a ratio of
/// the pixels' bytes to the strips': none for a compression whose bound
/// is not known here (CCITT fax, JPEG), which only the cap then meets.
/// PackBits writes at most 128 bytes for a 2-byte run; Deflate at most
/// 258 bytes for a 2-bit length and distance (1032); LZW at most 4096
/// bytes for a code of no fewer than 9 bits (3641).
fn tiff_expansion(compression: u16) -> Option<u64> {
    match compression {
        1 => Some(1),
        32773 => Some(64),
        8 | 32946 => Some(1032),
        5 => Some(3641),
        _ => None,
    }
}

/// The refusal of a `kind` of `len` bytes whose `w` by `h` pixels need
/// `need`, which the log says.
fn too_short(kind: &str, len: u64, w: u32, h: u32, need: u128) -> Error {
    log::warn!("a {kind} of {len} bytes, whose {w} by {h} pixels need at least {need}");
    Error::Decode(format!(
        "this {kind} is too short for its {w} by {h} pixels; it may be damaged or cut short"
    ))
}

/// Refused when the TIFF in `r` is too short a file for the frame its
/// first directory (the one decoded) claims: its pixels' bytes, at the
/// most its compression expands ([`tiff_expansion`]), are more than
/// the whole file. The decoder sets aside the whole frame twice before
/// it reads a strip, so a few hundred bytes of header claiming a large
/// frame would have it allocate gigabytes, and abort when the machine
/// has not got them. The strips' byte counts are not read: the decoder
/// ignores them for an uncompressed or a Deflate strip, and old
/// writers left them wrong in files that read. A directory this
/// cannot read is left to the decoder to refuse.
fn tiff_holds<R: std::io::Read + std::io::Seek>(r: &mut R) -> Result<()> {
    use std::io::SeekFrom;
    use tiff::tags::Tag;
    let len = r.seek(SeekFrom::End(0))?;
    r.seek(SeekFrom::Start(0))?;
    let Ok(mut d) = tiff::decoder::Decoder::new(&mut *r) else {
        return Ok(());
    };
    let Ok((w, h)) = d.dimensions() else {
        return Ok(());
    };
    within_cap(w, h)?;
    let samples = d
        .find_tag_unsigned::<u64>(Tag::SamplesPerPixel)
        .ok()
        .flatten()
        .unwrap_or(1);
    let bits = match d.find_tag_unsigned_vec::<u64>(Tag::BitsPerSample) {
        Ok(Some(b)) if !b.is_empty() => b.iter().fold(0u64, |a, &b| a.saturating_add(b)),
        _ => samples,
    };
    let compression = d
        .find_tag_unsigned::<u16>(Tag::Compression)
        .ok()
        .flatten()
        .unwrap_or(1);
    let Some(expansion) = tiff_expansion(compression) else {
        return Ok(());
    };
    let need = (u128::from(w) * u128::from(h) * u128::from(bits) / 8) / u128::from(expansion);
    if need > u128::from(len) {
        return Err(too_short("TIFF", len, w, h, need));
    }
    Ok(())
}

/// The most pixels a byte of a JPEG can hold: every 8 by 8 block of the
/// fullest component costs a bit at least (its DC difference), so 512.
/// A black baseline JPEG holds about 256 a byte.
const JPEG_PIXELS_A_BYTE: u64 = 512;

/// Refused when a JPEG of `len` bytes is too short to hold the `w` by
/// `h` pixels its frame claims ([`JPEG_PIXELS_A_BYTE`]). The size is
/// judged before the decode. One cut short still opens, grey from
/// there, down to that length.
pub(crate) fn jpeg_holds(w: u32, h: u32, len: u64) -> Result<()> {
    let need = (u64::from(w) * u64::from(h)).div_ceil(JPEG_PIXELS_A_BYTE);
    if need > len {
        return Err(too_short("JPEG", len, w, h, need.into()));
    }
    Ok(())
}

/// Refused when the PNG in `r` is too short a file for the frame its
/// header claims: its rows' bytes, at the most Deflate expands
/// ([`tiff_expansion`]), are more than the whole file. One whose header
/// this cannot read is left to the decoder to refuse.
fn png_holds<R: std::io::Read + std::io::Seek>(r: &mut R) -> Result<()> {
    use std::io::SeekFrom;
    const DEFLATE: u128 = 1032;
    let len = r.seek(SeekFrom::End(0))?;
    r.seek(SeekFrom::Start(0))?;
    // The signature, the first chunk's length and name, and its fields.
    let mut head = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(&mut *r, 26), &mut head)?;
    if head.len() < 26 || &head[12..16] != b"IHDR" {
        return Ok(());
    }
    let u32_at =
        |at: usize| u32::from_be_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
    let (w, h) = (u32_at(16), u32_at(20));
    within_cap(w, h)?;
    let samples = match head[25] {
        2 => 3,
        4 => 2,
        6 => 4,
        _ => 1,
    };
    let bits = u128::from(w) * u128::from(h) * samples * u128::from(head[24]);
    let need = bits / 8 / DEFLATE;
    if need > u128::from(len) {
        return Err(too_short("PNG", len, w, h, need));
    }
    Ok(())
}

/// What a decoder may allocate while it reads a picture's head, before
/// its size is known. Only a PNG's chunks before its pixels (a profile,
/// a text) count, and the image crate's own default is kept for them.
const HEAD_ALLOC: u64 = 512 << 20;

/// The limits a picture's head is read under.
fn head_limits() -> image::Limits {
    let mut limits = image::Limits::no_limits();
    limits.max_alloc = Some(HEAD_ALLOC);
    limits
}

/// The limits the pixels of a picture `total_bytes` decoded are read
/// under, once its size is known to be no more than
/// [`MAX_PICTURE_PIXELS`]: three times the frame and 64 MiB beside. A
/// TIFF decodes into a buffer of its own (a CMYK one up to 4/3 of the
/// frame) and checks each strip's bytes against what is left, and one
/// uncompressed strip may be the whole frame. The image crate's
/// default of 512 MiB refused any 16-bit RGB TIFF past 89 MP.
fn decode_limits(total_bytes: u64) -> image::Limits {
    let mut limits = image::Limits::no_limits();
    limits.max_alloc = Some(total_bytes.saturating_mul(3).saturating_add(64 << 20));
    limits
}

/// The decoder for a JPEG, PNG, TIFF, or JPEG XL `reader`, its limits set for
/// the picture it holds: any but a JPEG XL, which has limits of its own
/// ([`jxl`]), as [`held_decoder`]. Every reader of a picture's pixels
/// comes here, so a picture that opens in one place opens in all. The
/// read is one of our own ([`Opened::Background`]), refused when what
/// the decoder holds is past the memory one may take; a caller that
/// copies the picture has that judged too ([`PictureDecoder::beside`]).
pub fn picture_decoder<'a, R>(reader: image::ImageReader<R>) -> Result<PictureDecoder<'a>>
where
    R: std::io::BufRead + std::io::Seek + 'a,
{
    let decoder = picture_decoder_for(reader, Opened::Background)?;
    decoder.asked(decoder.decoding).judged()?;
    Ok(decoder)
}

/// [`picture_decoder`] for who asked, its memory not judged yet.
fn picture_decoder_for<'a, R>(
    mut reader: image::ImageReader<R>,
    opened: Opened,
) -> Result<PictureDecoder<'a>>
where
    R: std::io::BufRead + std::io::Seek + 'a,
{
    // The image crate knows no JPEG XL: told by the head, whatever the
    // name says.
    let format = reader.format();
    let mut inner = reader.into_inner();
    let mut head = Vec::new();
    std::io::Read::read_to_end(
        &mut std::io::Read::take(&mut inner, jxl::SIGNATURE as u64),
        &mut head,
    )?;
    inner.seek(std::io::SeekFrom::Start(0))?;
    if jxl::is_jxl(&head) {
        let mut decoder = jxl::Decoder::new(inner)?;
        decoder
            .set_limits(decode_limits(decoder.total_bytes()))
            .map_err(decode_error)?;
        let working = decoder.working();
        return Ok(PictureDecoder {
            kind: "JPEG XL",
            opened,
            decoding: decoder.total_bytes() + working,
            inner: Box::new(decoder),
            working,
        });
    }
    reader = image::ImageReader::new(inner);
    if let Some(format) = format {
        reader.set_format(format);
    }
    let (decoder, own) = held_decoder(reader)?;
    let kind = match format {
        Some(image::ImageFormat::Tiff) => "TIFF",
        Some(image::ImageFormat::Png) => "PNG",
        Some(image::ImageFormat::Jpeg) => "JPEG",
        _ => "picture",
    };
    Ok(PictureDecoder {
        kind,
        opened,
        decoding: decoder.total_bytes().saturating_add(own),
        inner: Box::new(decoder),
        working: 0,
    })
}

/// [`sized_decoder`], refused when the file cannot hold what its header
/// claims: a TIFF ([`tiff_holds`]), a PNG ([`png_holds`]), or a JPEG
/// ([`jpeg_holds`]). With it, the bytes it holds of its own beside the
/// picture where those go by the picture or the file: a TIFF's samples
/// as stored, and a JPEG's file and, of a progressive one, its
/// coefficients. A PNG's rows are few.
fn held_decoder<'a, R>(reader: image::ImageReader<R>) -> Result<(impl ImageDecoder + 'a, u64)>
where
    R: std::io::BufRead + std::io::Seek + 'a,
{
    use image::ImageFormat;
    use std::io::SeekFrom;
    let Some(format) = reader.format() else {
        return Ok((sized_decoder(reader)?, 0));
    };
    let mut inner = reader.into_inner();
    let len = inner.seek(SeekFrom::End(0))?;
    inner.seek(SeekFrom::Start(0))?;
    let mut coefficients = 0;
    match format {
        ImageFormat::Tiff => tiff_holds(&mut inner)?,
        ImageFormat::Png => png_holds(&mut inner)?,
        ImageFormat::Jpeg => coefficients = jpeg_coefficients(&mut inner)?,
        _ => {}
    }
    inner.seek(SeekFrom::Start(0))?;
    let decoder = sized_decoder(image::ImageReader::with_format(inner, format))?;
    if format == ImageFormat::Jpeg {
        let (w, h) = decoder.dimensions();
        jpeg_holds(w, h, len)?;
    }
    let picture = decoder.total_bytes();
    let own = match (format, decoder.original_color_type()) {
        (ImageFormat::Tiff, ExtendedColorType::Cmyk8 | ExtendedColorType::Cmyk16) => {
            picture / 3 * 4
        }
        (ImageFormat::Tiff, _) => picture,
        (ImageFormat::Jpeg, _) => len.saturating_add(coefficients),
        _ => 0,
    };
    Ok((decoder, own))
}

/// The bytes a progressive JPEG's coefficients take while it is decoded,
/// two a sample of each component at its own size in whole blocks; 0 for
/// a baseline one, decoded a row of blocks at a time, and for a head
/// with no frame, which the decoder refuses. The markers are found as
/// the decoder finds them, bytes between segments passed over, and every
/// one but the scan's taken to have a length.
fn jpeg_coefficients<R: std::io::BufRead + std::io::Seek>(r: &mut R) -> Result<u64> {
    fn byte(r: &mut impl std::io::BufRead) -> std::io::Result<Option<u8>> {
        let b = r.fill_buf()?.first().copied();
        r.consume(b.is_some().into());
        Ok(b)
    }
    r.seek(std::io::SeekFrom::Start(2))?;
    let mut last = 0;
    loop {
        let Some(mut m) = byte(r)? else { return Ok(0) };
        if last == 0xFF {
            // Fill bytes; a marker follows an 0xFF, not a 0.
            while m == 0xFF || m == 0 {
                last = m;
                let Some(next) = byte(r)? else { return Ok(0) };
                m = next;
            }
        }
        if last == 0xFF {
            // As much as a frame of four components, the most there are.
            const FRAME: u64 = 8 + 3 * 4;
            match m {
                0xC2 => {
                    let mut frame = Vec::new();
                    std::io::Read::read_to_end(
                        &mut std::io::Read::take(&mut *r, FRAME),
                        &mut frame,
                    )?;
                    return Ok(frame_coefficients(&frame));
                }
                0xDA | 0xD9 | 0xC0 | 0xC1 | 0xC3 => return Ok(0),
                _ => {
                    let (Some(hi), Some(lo)) = (byte(r)?, byte(r)?) else {
                        return Ok(0);
                    };
                    let len = i64::from(u16::from_be_bytes([hi, lo]));
                    if len < 2 {
                        return Ok(0);
                    }
                    r.seek_relative(len - 2)?;
                }
            }
        }
        last = m;
    }
}

/// [`jpeg_coefficients`] of a progressive frame's segment, from its
/// length on.
fn frame_coefficients(frame: &[u8]) -> u64 {
    let &[_, _, _, h1, h2, w1, w2, n, ref parts @ ..] = frame else {
        return 0;
    };
    let side = |a, b| u64::from(u16::from_be_bytes([a, b]));
    let (w, h) = (side(w1, w2), side(h1, h2));
    let parts: Vec<_> = parts
        .as_chunks::<3>()
        .0
        .iter()
        .take(n.into())
        .map(|c| (u64::from(c[1] >> 4), u64::from(c[1] & 15)))
        .collect();
    let most = |f: fn(&(u64, u64)) -> u64| parts.iter().map(f).max().unwrap_or(1);
    let (hmax, vmax) = (most(|c| c.0).max(1), most(|c| c.1).max(1));
    let units = w.div_ceil(8 * hmax) * h.div_ceil(8 * vmax);
    parts.iter().map(|c| units * c.0 * c.1 * 64 * 2).sum()
}

/// A picture file's decoder ([`picture_decoder`]), its header read.
pub struct PictureDecoder<'a> {
    inner: Box<dyn ImageDecoder + 'a>,
    kind: &'static str,
    opened: Opened,
    decoding: u64,
    working: u64,
}

impl PictureDecoder<'_> {
    /// The bytes the decode may hold beside the picture, where that is by
    /// the pixel: a JPEG XL's; 0 for the rest, whose buffers are small.
    pub fn working(&self) -> u64 {
        self.working
    }

    /// The bytes the decode holds at its most: the picture and what the
    /// decoder has beside it until it is done.
    pub fn decoding(&self) -> u64 {
        self.decoding
    }

    /// Refused when the picture and `copies` bytes its reader makes of it
    /// are past the memory one may take.
    pub fn beside(&self, copies: u64) -> Result<()> {
        self.asked(self.total_bytes().saturating_add(copies))
            .judged()
    }

    /// [`Self::beside`] a copy in 8-bit RGB.
    pub fn beside_rgb8(&self) -> Result<()> {
        let (w, h) = self.dimensions();
        self.beside(u64::from(w) * u64::from(h) * 3)
    }

    /// [`Self::beside`] what [`ToSrgb::rgb8`] makes of the picture: its
    /// 8-bit RGB and, for samples not sRGB's, a copy in RGB at their own
    /// depth, but for RGB floats, which are read where they are.
    pub fn beside_srgb8(&self, to_srgb: &ToSrgb) -> Result<()> {
        use image::ColorType::{Rgb32F, Rgba32F};
        let (w, h) = self.dimensions();
        let color = self.color_type();
        let copy = match color {
            Rgb32F => 0,
            Rgba32F => 12,
            _ if to_srgb.is_srgb() => 0,
            _ => 3 * u64::from(color.bytes_per_pixel() / color.channel_count().max(1)),
        };
        self.beside(u64::from(w) * u64::from(h) * (copy + 3))
    }

    fn asked(&self, count: u64) -> Asked {
        Asked {
            kind: self.kind,
            size: self.dimensions(),
            count,
            opened: self.opened,
        }
    }
}

impl ImageDecoder for PictureDecoder<'_> {
    fn dimensions(&self) -> (u32, u32) {
        self.inner.dimensions()
    }

    fn color_type(&self) -> image::ColorType {
        self.inner.color_type()
    }

    fn original_color_type(&self) -> image::ExtendedColorType {
        self.inner.original_color_type()
    }

    fn icc_profile(&mut self) -> image::ImageResult<Option<Vec<u8>>> {
        self.inner.icc_profile()
    }

    fn exif_metadata(&mut self) -> image::ImageResult<Option<Vec<u8>>> {
        self.inner.exif_metadata()
    }

    fn xmp_metadata(&mut self) -> image::ImageResult<Option<Vec<u8>>> {
        self.inner.xmp_metadata()
    }

    fn iptc_metadata(&mut self) -> image::ImageResult<Option<Vec<u8>>> {
        self.inner.iptc_metadata()
    }

    fn orientation(&mut self) -> image::ImageResult<image::metadata::Orientation> {
        self.inner.orientation()
    }

    fn total_bytes(&self) -> u64 {
        self.inner.total_bytes()
    }

    fn read_image(self, buf: &mut [u8]) -> image::ImageResult<()> {
        self.inner.read_image_boxed(buf)
    }

    fn read_image_boxed(self: Box<Self>, buf: &mut [u8]) -> image::ImageResult<()> {
        self.inner.read_image_boxed(buf)
    }

    fn set_limits(&mut self, limits: image::Limits) -> image::ImageResult<()> {
        self.inner.set_limits(limits)
    }
}

/// The decoder for `reader`, its head read under [`HEAD_ALLOC`],
/// refused past [`MAX_PICTURE_PIXELS`], and its pixels read under
/// [`decode_limits`].
fn sized_decoder<'a, R>(mut reader: image::ImageReader<R>) -> Result<impl ImageDecoder + 'a>
where
    R: std::io::BufRead + std::io::Seek + 'a,
{
    reader.limits(head_limits());
    let mut decoder = reader.into_decoder().map_err(decode_error)?;
    let (w, h) = decoder.dimensions();
    within_cap(w, h)?;
    decoder
        .set_limits(decode_limits(decoder.total_bytes()))
        .map_err(decode_error)?;
    Ok(decoder)
}

/// Read a JPEG, PNG, TIFF, or JPEG XL (or, where one is read, a HEIF)
/// into the working space, as a read of our own
/// ([`Opened::Background`]).
pub fn decode_picture_path(path: &Path) -> Result<Picture> {
    decode_picture_path_for(path, Opened::Background)
}

/// [`decode_picture_path`] for who asked.
pub fn decode_picture_path_for(path: &Path, opened: Opened) -> Result<Picture> {
    decode_picture_from(std::fs::read(path)?.into(), opened)
}

/// Read a JPEG, PNG, TIFF, or JPEG XL (or, where one is read, a HEIF)
/// held in memory into the working space, as a read of our own.
pub fn decode_picture(bytes: &[u8]) -> Result<Picture> {
    decode_picture_from(bytes.into(), Opened::Background)
}

/// [`decode_picture`], the file let go once its samples are out of it
/// where it is ours to let go.
fn decode_picture_from(file: std::borrow::Cow<'_, [u8]>, opened: Opened) -> Result<Picture> {
    let bytes = &file[..];
    #[cfg(target_os = "macos")]
    if is_heif(bytes) {
        heif_gate(bytes)?;
        let read = HeifRead {
            opened,
            file: bytes.len() as u64,
            floats: true,
            turned: false,
        };
        let heif = imageio::decode(bytes, read).inspect_err(|e| log::warn!("a HEIF: {e}"))?;
        let tags = imageio_map::tags_of(&heif.properties);
        let mut picture = picture_of(heif.samples, heif.icc.as_deref(), Some(tags))?;
        if let Some(from) = heif.converted_from {
            picture.space = format!("linear sRGB, converted by the system from {from}");
        }
        return Ok(picture);
    }
    #[cfg(not(target_os = "macos"))]
    if is_heif(bytes) && heif_readable() {
        heif_gate(bytes)?;
        let read = HeifRead {
            opened,
            file: bytes.len() as u64,
            floats: true,
            turned: false,
        };
        let heif = libheif::decode(bytes, read).inspect_err(|e| log::warn!("a HEIF: {e}"))?;
        // libheif has turned the samples upright already.
        let tags = heif.header.tags();
        let mut picture = picture_of(heif.samples, heif.icc.as_deref(), Some(tags))?;
        if let Some(from) = heif.converted_from {
            picture.space = format!("linear sRGB, converted from {from}");
        }
        return Ok(picture);
    }
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| Error::Decode(e.to_string()))?;
    let format = reader.format();
    let mut decoder = picture_decoder_for(reader, opened)?;
    let icc = match decoder.icc_profile() {
        Ok(Some(icc)) => Some(icc),
        // The image crate reads a TIFF's tag into no more than the
        // picture's own bytes allow, so a small picture's large profile
        // is not read there: it is read from the file's first directory.
        Ok(None) | Err(_) if format == Some(image::ImageFormat::Tiff) => tiff_icc(bytes),
        Ok(None) => None,
        Err(e) => {
            log::warn!("the embedded profile could not be read: {e}");
            None
        }
    };
    // The EXIF: a JPEG's or PNG's chunk is a bare TIFF structure; a
    // TIFF's directories are the file's own.
    let mut tags = match format {
        Some(image::ImageFormat::Tiff) => read_tags(bytes),
        _ => (decoder.exif_metadata().ok().flatten()).and_then(|e| read_tags(&e)),
    };
    if let Some(tags) = tags.as_mut().filter(|_| jxl::is_jxl(bytes)) {
        // Its decoder has turned it upright, as [`stance_path`] says.
        tags.orientation = Orientation::Normal;
    }
    let turned = tags
        .as_ref()
        .is_some_and(|t| t.orientation != Orientation::Normal);
    let len = bytes.len() as u64;
    let after = match file {
        std::borrow::Cow::Borrowed(_) => len,
        std::borrow::Cow::Owned(_) => 0,
    };
    let working = working_bytes(decoder.dimensions(), decoder.color_type(), turned);
    let count = (len.saturating_add(decoder.decoding)).max(after.saturating_add(working));
    decoder.asked(count).judged()?;
    let decoded = DynamicImage::from_decoder(decoder).map_err(decode_error)?;
    drop(file);
    picture_of(decoded, icc.as_deref(), tags)
}

/// A file named a HEIF's ([`is_heif_path`]) as its samples are stored,
/// before its orientation turns them, with its embedded profile and
/// that orientation: what [`decode_picture`] takes into the working
/// space, for a small picture of the file that has to agree with its
/// develop (a thumbnail, the loupe's, a burst's look), made with
/// [`ToSrgb`]. With `long_edge`, a smaller picture of the image: on the
/// Mac the system's own thumbnail no longer than that on its long side,
/// made from the image in the same space and not turned, so it is taken
/// and turned as the whole image is; through libheif the thumbnail the
/// file carries, where it has one of the image's shape at least that
/// long, else the image. libheif turns what it decodes upright, so
/// there the orientation is [`Orientation::Normal`]. On the Mac the
/// file is read once, whole; through libheif only what the decode
/// needs. A file named so that is not a HEIF within is read whole as
/// [`decode_picture`] reads it, through [`picture_decoder`]; a HEIF
/// where none is read is refused.
pub fn heif_samples_path(
    path: &Path,
    long_edge: Option<u32>,
) -> Result<(DynamicImage, Option<Vec<u8>>, Orientation)> {
    #[cfg(target_os = "macos")]
    let bytes = {
        let bytes = std::fs::read(path)?;
        if is_heif(&bytes) {
            heif_gate(&bytes)?;
            let heif = imageio::decode_at(
                &bytes,
                long_edge,
                HeifRead {
                    file: bytes.len() as u64,
                    ..HeifRead::SAMPLES
                },
            )
            .inspect_err(|e| log::warn!("{}: {e}", path.display()))?;
            let (orientation, _) = imageio_map::stance_of(&heif.properties);
            return Ok((heif.samples, heif.icc, orientation));
        }
        bytes
    };
    #[cfg(not(target_os = "macos"))]
    let bytes = {
        use std::io::Read;
        let mut head = Vec::new();
        std::fs::File::open(path)?
            .take(PROBE_HEAD as u64)
            .read_to_end(&mut head)?;
        if is_heif(&head) {
            if !heif_readable() {
                return Err(Error::Unsupported(format!(
                    "{}: no HEIF decoder here",
                    path.display()
                )));
            }
            heif_gate(&head)?;
            let heif = libheif::decode_path_at(path, long_edge)
                .inspect_err(|e| log::warn!("{}: {e}", path.display()))?;
            return Ok((heif.samples, heif.icc, Orientation::Normal));
        }
        std::fs::read(path)?
    };
    let orientation = stance_of(&bytes)?.0;
    let mut decoder = picture_decoder(
        image::ImageReader::new(std::io::Cursor::new(&bytes)).with_guessed_format()?,
    )?;
    let icc = decoder.icc_profile().ok().flatten();
    let held = decoder.decoding.saturating_add(bytes.len() as u64);
    decoder.asked(held).judged()?;
    let decoded = DynamicImage::from_decoder(decoder).map_err(decode_error)?;
    Ok((decoded, icc, orientation))
}

/// The picture of decoded samples, as the file stores them, with their
/// embedded profile and the tags the file's EXIF gave.
fn picture_of(decoded: DynamicImage, icc: Option<&[u8]>, tags: Option<Tags>) -> Result<Picture> {
    let (metadata, orientation, make, model) = match tags {
        Some(t) => (t.metadata, t.orientation, t.make, t.model),
        None => (
            blank_metadata(),
            Orientation::Normal,
            String::new(),
            String::new(),
        ),
    };
    let shot = crate::decode::rawler_backend::shot_of(&metadata);

    let (transform, space) = transform_of(icc)?;
    let (image, bits) = to_working(decoded, &transform)?;
    let image = orient(image, orientation);
    Ok(Picture {
        image,
        make,
        model,
        shot,
        metadata,
        space,
        bits,
        white: transform.white,
    })
}

/// A TIFF's embedded profile read from its first directory, no larger
/// than an export's may be; none when it has none or it cannot be read.
fn tiff_icc(bytes: &[u8]) -> Option<Vec<u8>> {
    use ::rawler::formats::tiff::reader::TiffReader;
    use ::rawler::formats::tiff::{GenericTiffReader, Value};
    const MOST: usize = 16 << 20;
    crate::decode::tiff_budget::judge_bytes(bytes)
        .map_err(|e| log::warn!("the TIFF's profile: {e}"))
        .ok()?;
    let reader = GenericTiffReader::new_with_buffer(bytes, 0, 0, None)
        .map_err(|e| log::warn!("the TIFF's profile could not be read: {e}"))
        .ok()?;
    match &reader
        .root_ifd()
        .get_entry(::rawler::tags::ExifTag::IccProfile)?
        .value
    {
        Value::Undefined(v) | Value::Byte(v) if v.len() <= MOST => Some(v.clone()),
        other => {
            log::warn!(
                "the TIFF's profile is not one to read: {}",
                other.value_type_name()
            );
            None
        }
    }
}

/// The transform the samples of a file with this embedded profile go
/// through, and what that says of their space: the profile's own for
/// a matrix/TRC one, a grey one's curve over sRGB's primaries and white,
/// under which equal channels are neutral, and sRGB for none or any other.
fn transform_of(icc: Option<&[u8]>) -> Result<(Transform, String)> {
    let Some(icc) = icc else {
        return Ok((Transform::srgb()?, "sRGB (no profile)".into()));
    };
    let name = |description: Option<&str>| {
        description
            .map_or("embedded profile", |said| {
                jxl::space_said(said).unwrap_or(said)
            })
            .to_string()
    };
    if let Some(profile) = MatrixTrc::parse(icc) {
        let name = name(profile.description.as_deref());
        return Ok((Transform::from_profile(&profile)?, name));
    }
    if let Some(profile) = GreyTrc::parse(icc) {
        let name = name(profile.description.as_deref());
        let transform = Transform {
            trc: profile.curves(),
            ..Transform::srgb()?
        };
        return Ok((transform, name));
    }
    Ok((
        Transform::srgb()?,
        "sRGB (the embedded profile is not a matrix one)".into(),
    ))
}

/// A picture file's samples taken to sRGB's, encoded: what
/// [`decode_picture`] makes of them in the working space, brought on to
/// sRGB a pixel at a time, for a small picture of the file that has to
/// agree with its develop (a thumbnail, the culling loupe's) without
/// the working image whole. Out of sRGB's gamut a channel is clamped,
/// as a raw's thumbnail's is.
#[derive(Debug, Clone)]
pub struct ToSrgb {
    trc: [Trc; 3],
    /// Rows, the file's linear RGB to sRGB's.
    matrix: [[f32; 3]; 3],
    srgb: bool,
}

impl ToSrgb {
    /// For a file that embeds `icc` (`ImageDecoder::icc_profile`), or
    /// none. The profile is read as [`decode_picture`] reads it.
    pub fn of_profile(icc: Option<&[u8]>) -> Result<Self> {
        let (t, _) = transform_of(icc)?;
        let to_srgb = rows(
            &WORKING_SPACE
                .to_space_matrix(&RgbSpace::SRGB, CAT)
                .ok_or(Error::NoCalibration)?,
        );
        let m = t.matrix;
        let matrix = std::array::from_fn(|i| {
            std::array::from_fn(|j| (0..3).map(|k| to_srgb[i][k] * m[k][j]).sum())
        });
        let srgb = icc.is_none() || samples_are_srgb(&t.trc, &matrix);
        Ok(Self {
            trc: t.trc,
            matrix,
            srgb,
        })
    }

    /// Whether the file's encoded samples are sRGB's as they stand, to
    /// within half an 8-bit level: no profile, one [`decode_picture`]
    /// does not read, or one of sRGB's. A caller keeps such samples as
    /// they are and pays nothing for the profile.
    pub fn is_srgb(&self) -> bool {
        self.srgb
    }

    /// Encoded samples, 0 to 1, to sRGB's.
    pub fn encoded(&self, rgb: [f32; 3]) -> [f32; 3] {
        self.linear([0, 1, 2].map(|i| self.trc[i].linear(rgb[i])))
    }

    /// Linear samples to sRGB's, encoded: a float file's, which
    /// [`decode_picture`] takes as linear whatever its curve.
    pub fn linear(&self, rgb: [f32; 3]) -> [f32; 3] {
        let m = self.matrix;
        [0, 1, 2].map(|i| {
            let v = m[i][0] * rgb[0] + m[i][1] * rgb[1] + m[i][2] * rgb[2];
            crate::color::srgb_encode(v.clamp(0.0, 1.0))
        })
    }

    /// A decoded picture whole as 8-bit sRGB: `to_rgb8` itself when the
    /// samples are sRGB's already, else each through a table of its
    /// depth's curve, the matrix, and a table of sRGB's.
    pub fn rgb8(&self, decoded: &DynamicImage) -> image::RgbImage {
        let float = is_float(decoded);
        if self.srgb && !float {
            return decoded.to_rgb8();
        }
        let (w, h) = (decoded.width(), decoded.height());
        // Linear to encoded in 16-bit steps: a twentieth of a level at
        // black, where sRGB's curve is steepest. Made once a process.
        static ENCODE: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
        let encode = ENCODE.get_or_init(|| {
            (0..=u16::MAX)
                .map(|i| (crate::color::srgb_encode(i as f32 / 65535.0) * 255.0).round() as u8)
                .collect()
        });
        let m = self.matrix;
        let out = |lin: [f32; 3]| -> [u8; 3] {
            [0, 1, 2].map(|i| {
                let v = m[i][0] * lin[0] + m[i][1] * lin[1] + m[i][2] * lin[2];
                encode[(v.clamp(0.0, 1.0) * 65535.0).round() as usize]
            })
        };
        let mut rgb = vec![0u8; w as usize * h as usize * 3];
        if float {
            let px = float_rgb(decoded);
            rgb.par_chunks_mut(3)
                .zip(px.as_raw().par_chunks(3))
                .for_each(|(o, p)| o.copy_from_slice(&out([p[0], p[1], p[2]])));
        } else if is_sixteen(decoded) {
            let px = decoded.to_rgb16();
            let luts: [Vec<f32>; 3] = std::array::from_fn(|i| self.trc[i].lut(16));
            rgb.par_chunks_mut(3)
                .zip(px.as_raw().par_chunks(3))
                .for_each(|(o, p)| {
                    o.copy_from_slice(&out([0, 1, 2].map(|i| luts[i][p[i] as usize])));
                });
        } else {
            let px = decoded.to_rgb8();
            let luts: [Vec<f32>; 3] = std::array::from_fn(|i| self.trc[i].lut(8));
            rgb.par_chunks_mut(3)
                .zip(px.as_raw().par_chunks(3))
                .for_each(|(o, p)| {
                    o.copy_from_slice(&out([0, 1, 2].map(|i| luts[i][p[i] as usize])));
                });
        }
        image::RgbImage::from_raw(w, h, rgb).expect("three samples a pixel")
    }
}

/// Whether a decoded picture's samples are floats, which
/// [`decode_picture`] takes as linear.
pub fn is_float(decoded: &DynamicImage) -> bool {
    matches!(
        decoded,
        DynamicImage::ImageRgb32F(_) | DynamicImage::ImageRgba32F(_)
    )
}

/// A decoded picture's samples as RGB floats: borrowed when they are
/// already, since a copy of a large float file is hundreds of megabytes,
/// and converted otherwise.
pub fn float_rgb(decoded: &DynamicImage) -> Cow<'_, image::Rgb32FImage> {
    match decoded.as_rgb32f() {
        Some(rgb) => Cow::Borrowed(rgb),
        None => Cow::Owned(decoded.to_rgb32f()),
    }
}

/// Whether a decoded picture's samples are 16 bits, which
/// [`decode_picture`] reads at that depth.
pub fn is_sixteen(decoded: &DynamicImage) -> bool {
    matches!(
        decoded,
        DynamicImage::ImageLuma16(_)
            | DynamicImage::ImageLumaA16(_)
            | DynamicImage::ImageRgb16(_)
            | DynamicImage::ImageRgba16(_)
    )
}

/// How far, in 8-bit levels, a curve may land from sRGB's for the
/// samples to be sRGB's as they stand.
const CURVE_LEVELS: f32 = 0.5;

/// How far, in 8-bit levels, the matrix may take a corner of the cube
/// from itself for the samples to be sRGB's as they stand. Looser than
/// the curves': the common sRGB profiles' colorants, D50 adapted and
/// rounded to the profile's fixed point, come back from the working
/// space's own D65 a little off at the steep foot of sRGB's curve (the
/// HP profile Lightroom, Photoshop, and Capture One embed by 0.55 of a
/// level), and a wider space is hundreds of levels off.
const CORNER_LEVELS: f32 = 2.0;

/// Whether samples through these curves and this matrix to sRGB come
/// back where they were ([`CURVE_LEVELS`], [`CORNER_LEVELS`]).
fn samples_are_srgb(trc: &[Trc; 3], m: &[[f32; 3]; 3]) -> bool {
    curve_levels(trc) < CURVE_LEVELS && corner_levels(m) < CORNER_LEVELS
}

/// The furthest the curves land from sRGB's, in 8-bit levels, over
/// every 8-bit level.
fn curve_levels(trc: &[Trc; 3]) -> f32 {
    use crate::color::srgb_encode;
    trc.iter()
        .flat_map(|c| {
            (0..=255).map(move |i| {
                let x = i as f32 / 255.0;
                (srgb_encode(c.linear(x)) - x).abs() * 255.0
            })
        })
        .fold(0.0, f32::max)
}

/// The furthest the matrix takes a corner of the cube from itself, in
/// 8-bit levels of sRGB's curve: there one channel's leak into another
/// meets the curve's steep foot. Unclamped: a wider space's primary
/// lands outside sRGB's cube, and a clamp would put it back on the
/// corner it came from.
fn corner_levels(m: &[[f32; 3]; 3]) -> f32 {
    use crate::color::srgb_encode;
    (0..8usize)
        .flat_map(|k| {
            let c = [k & 1, (k >> 1) & 1, (k >> 2) & 1].map(|b| b as f32);
            (0..3).map(move |i| {
                let v = m[i][0] * c[0] + m[i][1] * c[1] + m[i][2] * c[2];
                (srgb_encode(v) - c[i]).abs() * 255.0
            })
        })
        .fold(0.0, f32::max)
}

fn decode_error(e: image::ImageError) -> Error {
    Error::Decode(e.to_string())
}

/// What the EXIF tells the picture.
struct Tags {
    metadata: RawMetadata,
    orientation: Orientation,
    make: String,
    model: String,
}

/// The EXIF from a TIFF structure, as rawler reads a raw's, and the
/// lens a Panasonic's or an Olympus's names only in its maker note, as
/// a raw's is found (`with_maker_note_lens_name`).
fn read_tags(tiff: &[u8]) -> Option<Tags> {
    crate::decode::tiff_budget::judge_bytes(tiff)
        .map_err(|e| log::warn!("the picture's EXIF: {e}"))
        .ok()?;
    let reader = GenericTiffReader::new_with_buffer(tiff, 0, 0, None).ok()?;
    let root: &IFD = reader.root_ifd();
    let exif = Exif::new(root).ok()?;
    let text = |tag: TiffCommonTag| {
        root.get_entry(tag)
            .and_then(|e| e.value.as_string().cloned())
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    };
    let make = text(TiffCommonTag::Make);
    let model = text(TiffCommonTag::Model);
    let orientation = exif
        .orientation
        .and_then(Orientation::from_exif)
        .unwrap_or_default();
    let mut metadata = RawMetadata {
        exif,
        model: model.clone(),
        make: make.clone(),
        lens: None,
        unique_image_id: None,
        rating: None,
    };
    crate::decode::rawler_backend::with_maker_note_lens_name(&mut metadata, tiff);
    Some(Tags {
        metadata,
        orientation,
        make,
        model,
    })
}

fn blank_metadata() -> RawMetadata {
    RawMetadata {
        exif: Exif::default(),
        model: String::new(),
        make: String::new(),
        lens: None,
        unique_image_id: None,
        rating: None,
    }
}

/// Encoded samples to the working space: a curve per channel, then a
/// matrix.
struct Transform {
    trc: [Trc; 3],
    /// Rows, the file's linear RGB to the working space's.
    matrix: [[f32; 3]; 3],
    /// The white of the space the samples were in.
    white: Chromaticity,
}

impl Transform {
    fn srgb() -> Result<Self> {
        Ok(Self {
            trc: [Trc::Srgb, Trc::Srgb, Trc::Srgb],
            matrix: rows(&space_matrix(&RgbSpace::SRGB)?),
            white: RgbSpace::SRGB.white,
        })
    }

    /// The profile's curves and its colorants, which the profile
    /// gives relative to D50 (the connection space), adapted to the
    /// working space's white.
    fn from_profile(p: &MatrixTrc) -> Result<Self> {
        let to_xyz = Mat3::from_cols(Vec3(p.red), Vec3(p.green), Vec3(p.blue));
        let d50 = Chromaticity::from_xyz(Vec3(PCS_WHITE)).ok_or(Error::NoCalibration)?;
        let adapt = rawcolor::cat::adaptation_matrix(d50, WORKING_SPACE.white, Cat::Bradford)
            .ok_or(Error::NoCalibration)?;
        let from_xyz = WORKING_SPACE
            .from_xyz_matrix()
            .ok_or(Error::NoCalibration)?;
        Ok(Self {
            trc: p.trc.clone(),
            matrix: rows(&(from_xyz * adapt * to_xyz)),
            white: p.white_point(),
        })
    }
}

/// The ICC connection space's white, D50 as the specification fixes it.
const PCS_WHITE: [f64; 3] = [0.9642, 1.0, 0.8249];

fn space_matrix(from: &RgbSpace) -> Result<Mat3> {
    from.to_space_matrix(&WORKING_SPACE, CAT)
        .ok_or(Error::NoCalibration)
}

fn rows(m: &Mat3) -> [[f32; 3]; 3] {
    m.rows.map(|r| r.map(|v| v as f32))
}

/// A channel's transfer curve, encoded to linear.
#[derive(Debug, Clone, PartialEq)]
enum Trc {
    Srgb,
    Identity,
    Gamma(f32),
    /// Evenly spaced over 0..1, linear between.
    Table(Vec<f32>),
    /// ICC's parametric curve: `(a x + b)^g + e` above `d`, `c x + f`
    /// below.
    Para {
        g: f32,
        a: f32,
        b: f32,
        c: f32,
        d: f32,
        e: f32,
        f: f32,
    },
}

impl Trc {
    fn linear(&self, x: f32) -> f32 {
        match self {
            Trc::Srgb => srgb_decode(x),
            Trc::Identity => x,
            Trc::Gamma(g) => x.max(0.0).powf(*g),
            Trc::Table(t) => {
                let n = t.len();
                if n < 2 {
                    return x;
                }
                let p = x.clamp(0.0, 1.0) * (n - 1) as f32;
                let i = (p.floor() as usize).min(n - 2);
                let f = p - i as f32;
                t[i] + (t[i + 1] - t[i]) * f
            }
            Trc::Para {
                g,
                a,
                b,
                c,
                d,
                e,
                f,
            } => {
                if x >= *d {
                    (a * x + b).max(0.0).powf(*g) + e
                } else {
                    c * x + f
                }
            }
        }
    }

    /// The curve tabulated for `bits`-bit samples.
    fn lut(&self, bits: u32) -> Vec<f32> {
        let n = 1usize << bits;
        (0..n)
            .map(|i| self.linear(i as f32 / (n - 1) as f32))
            .collect()
    }
}

/// The decoded samples through the transform, and their depth.
fn to_working(decoded: DynamicImage, t: &Transform) -> Result<(WorkingImage, u8)> {
    let (w, h) = (decoded.width() as usize, decoded.height() as usize);
    if w == 0 || h == 0 {
        return Err(Error::Unsupported("an empty picture".into()));
    }
    let m = t.matrix;
    let matrixed = |rgb: [f32; 3]| -> [f32; 3] {
        [0, 1, 2].map(|i| m[i][0] * rgb[0] + m[i][1] * rgb[1] + m[i][2] * rgb[2])
    };
    // Each depth taken by value: a buffer already of three channels is
    // read where it is, not copied first. The floats are set aside once
    // a copy's source is gone.
    let mut out;
    let bits = if is_float(&decoded) {
        // Floats are linear already; the curve is a name only.
        let px = decoded.into_rgb32f();
        out = WorkingImage::new(w, h);
        out.data
            .par_chunks_mut(3)
            .zip(px.as_raw().par_chunks(3))
            .for_each(|(o, p)| {
                let rgb = [p[0], p[1], p[2]].map(crate::image::admit);
                o.copy_from_slice(&matrixed(rgb).map(crate::image::admit));
            });
        32
    } else if is_sixteen(&decoded) {
        let px = decoded.into_rgb16();
        out = WorkingImage::new(w, h);
        let luts: [Vec<f32>; 3] = [t.trc[0].lut(16), t.trc[1].lut(16), t.trc[2].lut(16)];
        out.data
            .par_chunks_mut(3)
            .zip(px.as_raw().par_chunks(3))
            .for_each(|(o, p)| {
                let lin = [
                    luts[0][p[0] as usize],
                    luts[1][p[1] as usize],
                    luts[2][p[2] as usize],
                ];
                o.copy_from_slice(&matrixed(lin));
            });
        16
    } else {
        let px = decoded.into_rgb8();
        out = WorkingImage::new(w, h);
        let luts: [Vec<f32>; 3] = [t.trc[0].lut(8), t.trc[1].lut(8), t.trc[2].lut(8)];
        out.data
            .par_chunks_mut(3)
            .zip(px.as_raw().par_chunks(3))
            .for_each(|(o, p)| {
                let lin = [
                    luts[0][p[0] as usize],
                    luts[1][p[1] as usize],
                    luts[2][p[2] as usize],
                ];
                o.copy_from_slice(&matrixed(lin));
            });
        8
    };
    Ok((out, bits))
}

/// What a matrix/TRC ICC profile says: the colorants relative to D50
/// and a curve per channel, with its description when it has one.
#[derive(Debug, Clone, PartialEq)]
pub struct MatrixTrc {
    pub red: [f64; 3],
    pub green: [f64; 3],
    pub blue: [f64; 3],
    trc: [Trc; 3],
    pub description: Option<String>,
    /// The media white, XYZ: what the profile's chromatic adaptation
    /// (`chad`) took to D50, or its `wtpt` without one; none when it
    /// has neither.
    pub white: Option<[f64; 3]>,
}

impl MatrixTrc {
    /// The profile's matrix and curves; none for a profile that is
    /// not RGB to XYZ by matrix, or that cannot be read.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 132 || &bytes[16..20] != b"RGB " || &bytes[20..24] != b"XYZ " {
            return None;
        }
        let tags = profile_tags(bytes)?;
        let xyz = |sig: &[u8; 4]| -> Option<[f64; 3]> {
            let d = tags.get(sig)?;
            if d.len() < 20 || &d[0..4] != b"XYZ " {
                return None;
            }
            Some([8, 12, 16].map(|at| s15f16(&d[at..at + 4])))
        };
        let curve = |sig: &[u8; 4]| -> Option<Trc> { parse_curve(tags.get(sig)?) };
        Some(Self {
            red: xyz(b"rXYZ")?,
            green: xyz(b"gXYZ")?,
            blue: xyz(b"bXYZ")?,
            trc: [curve(b"rTRC")?, curve(b"gTRC")?, curve(b"bTRC")?],
            description: tags.get(b"desc").and_then(|d| parse_description(d)),
            white: media_white(tags.get(b"chad").copied(), xyz(b"wtpt")),
        })
    }

    /// The white of the profile's space as a chromaticity: its media
    /// white, or the connection space's D50 when it names none. A white
    /// no light could be (a channel at nothing or below, a sum that
    /// names no chromaticity) is D50 too, said in the log, so a profile
    /// with a broken `wtpt` opens as it did before the white was read.
    pub fn white_point(&self) -> Chromaticity {
        let d50 = || Chromaticity::from_xyz(Vec3(PCS_WHITE)).unwrap_or(rawcolor::illuminant::D50);
        let Some(w) = self.white else {
            return d50();
        };
        let usable = w.iter().all(|v| v.is_finite() && *v > 0.0);
        match Chromaticity::from_xyz(Vec3(w)).filter(|_| usable) {
            Some(c) => c,
            None => {
                log::warn!(
                    "{}: its profile's white {w:?} is no light; taken as D50",
                    self.description.as_deref().unwrap_or("embedded profile")
                );
                d50()
            }
        }
    }
}

/// What a grey ICC profile says: one curve, to the light of a neutral,
/// with its description when it has one.
struct GreyTrc {
    trc: Trc,
    description: Option<String>,
}

impl GreyTrc {
    /// The profile's curve; none for a profile that is not grey to XYZ,
    /// or that cannot be read, or whose curve gives no light for some
    /// 16-bit value (a negative gamma's black). One to Lab has a curve
    /// to lightness, not to light, and is not read.
    fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 132 || &bytes[16..20] != b"GRAY" || &bytes[20..24] != b"XYZ " {
            return None;
        }
        let tags = profile_tags(bytes)?;
        let trc = parse_curve(tags.get(b"kTRC")?)?;
        if !trc.lut(16).iter().all(|v| v.is_finite()) {
            return None;
        }
        Some(Self {
            trc,
            description: tags.get(b"desc").and_then(|d| parse_description(d)),
        })
    }

    /// The curve for each of three equal channels.
    fn curves(self) -> [Trc; 3] {
        [self.trc.clone(), self.trc.clone(), self.trc]
    }
}

/// A profile's tags by their signatures; none when its table runs past
/// its end.
fn profile_tags(bytes: &[u8]) -> Option<std::collections::HashMap<[u8; 4], &[u8]>> {
    let u32_at = |at: usize| -> Option<u32> {
        bytes
            .get(at..at + 4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    };
    let count = u32_at(128)? as usize;
    let mut tags = std::collections::HashMap::new();
    for i in 0..count {
        let at = 132 + i * 12;
        let sig = bytes.get(at..at + 4)?;
        let offset = u32_at(at + 4)? as usize;
        let size = u32_at(at + 8)? as usize;
        let data = bytes.get(offset..offset.checked_add(size)?)?;
        tags.insert([sig[0], sig[1], sig[2], sig[3]], data);
    }
    Some(tags)
}

/// A profile's media white. A version 4 profile's `wtpt` is D50 by
/// rule, the colorants adapted to it, and its `chad` the adaptation
/// that did it, so the white is `chad` undone on D50 (Display P3's
/// comes back D65); a version 2 profile's `wtpt` is the white itself.
fn media_white(chad: Option<&[u8]>, wtpt: Option<[f64; 3]>) -> Option<[f64; 3]> {
    let adapted = chad.and_then(|d| {
        if d.len() < 44 || &d[0..4] != b"sf32" {
            return None;
        }
        let v: [f64; 9] = std::array::from_fn(|i| s15f16(&d[8 + 4 * i..12 + 4 * i]));
        let m = Mat3::new([[v[0], v[1], v[2]], [v[3], v[4], v[5]], [v[6], v[7], v[8]]]);
        Some((m.inverse()? * Vec3(PCS_WHITE)).0)
    });
    adapted.or(wtpt)
}

fn s15f16(b: &[u8]) -> f64 {
    i32::from_be_bytes([b[0], b[1], b[2], b[3]]) as f64 / 65536.0
}

fn parse_curve(d: &[u8]) -> Option<Trc> {
    let u32_at = |at: usize| -> Option<u32> {
        d.get(at..at + 4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    };
    match d.get(0..4)? {
        b"curv" => {
            let n = u32_at(8)? as usize;
            match n {
                0 => Some(Trc::Identity),
                1 => {
                    let g = d.get(12..14)?;
                    Some(Trc::Gamma(u16::from_be_bytes([g[0], g[1]]) as f32 / 256.0))
                }
                _ => {
                    let table = d.get(12..12 + 2 * n)?;
                    Some(Trc::Table(
                        table
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|b| u16::from_be_bytes(*b) as f32 / 65535.0)
                            .collect(),
                    ))
                }
            }
        }
        b"para" => {
            let kind = d.get(8..10).map(|b| u16::from_be_bytes([b[0], b[1]]))?;
            let wanted = match kind {
                0 => 1,
                1 => 3,
                2 => 4,
                3 => 5,
                4 => 7,
                _ => return None,
            };
            let p: Vec<f32> = (0..wanted)
                .map(|i| d.get(12 + i * 4..16 + i * 4).map(|b| s15f16(b) as f32))
                .collect::<Option<_>>()?;
            let at = |i: usize| p.get(i).copied().unwrap_or(0.0);
            // The forms without a break are the general one with the
            // break at zero and nothing below it.
            Some(match kind {
                0 => Trc::Gamma(at(0)),
                1 => Trc::Para {
                    g: at(0),
                    a: at(1),
                    b: at(2),
                    c: 0.0,
                    d: -at(2) / at(1),
                    e: 0.0,
                    f: 0.0,
                },
                2 => Trc::Para {
                    g: at(0),
                    a: at(1),
                    b: at(2),
                    c: 0.0,
                    d: -at(2) / at(1),
                    e: at(3),
                    f: at(3),
                },
                3 => Trc::Para {
                    g: at(0),
                    a: at(1),
                    b: at(2),
                    c: at(3),
                    d: at(4),
                    e: 0.0,
                    f: 0.0,
                },
                _ => Trc::Para {
                    g: at(0),
                    a: at(1),
                    b: at(2),
                    c: at(3),
                    d: at(4),
                    e: at(5),
                    f: at(6),
                },
            })
        }
        _ => None,
    }
}

/// A profile's name from its `desc` tag: version 2's ASCII, or
/// version 4's first unicode record.
fn parse_description(d: &[u8]) -> Option<String> {
    let u32_at = |at: usize| -> Option<u32> {
        d.get(at..at + 4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    };
    let s = match d.get(0..4)? {
        b"desc" => {
            let n = u32_at(8)? as usize;
            String::from_utf8_lossy(d.get(12..12 + n)?).into_owned()
        }
        b"mluc" => {
            // The first record: language, country, then its length
            // and offset from the tag's start.
            let len = u32_at(20)? as usize;
            let offset = u32_at(24)? as usize;
            let units: Vec<u16> = d
                .get(offset..offset + len)?
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_be_bytes(*b))
                .collect();
            String::from_utf16_lossy(&units)
        }
        _ => return None,
    };
    let s = s.trim_end_matches('\0').trim().to_string();
    (!s.is_empty()).then_some(s)
}

#[cfg(test)]
mod tests;
