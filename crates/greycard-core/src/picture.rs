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
mod tests {
    use super::*;
    use ::rawler::formats::tiff::{DirectoryWriter, Rational, TiffWriter};
    use ::rawler::tags::ExifTag;
    use image::ImageEncoder;
    use std::io::Cursor;

    /// A picture of RGB floats is lent as it is, not copied; another
    /// kind is converted as the image crate does it.
    #[test]
    fn rgb_floats_are_borrowed_and_the_rest_converted() {
        let rgb = image::Rgb32FImage::from_fn(3, 2, |x, y| image::Rgb([x as f32, y as f32, 0.5]));
        let decoded = DynamicImage::ImageRgb32F(rgb.clone());
        let lent = float_rgb(&decoded);
        assert!(matches!(lent, Cow::Borrowed(_)));
        assert_eq!(*lent, rgb);
        let rgba =
            image::Rgba32FImage::from_fn(3, 2, |x, y| image::Rgba([x as f32, y as f32, 0.5, 0.25]));
        let decoded = DynamicImage::ImageRgba32F(rgba);
        let made = float_rgb(&decoded);
        assert!(matches!(made, Cow::Owned(_)));
        assert_eq!(*made, decoded.to_rgb32f());
    }

    /// A float picture's NaN comes in as zero and its infinity as the
    /// half float's largest, each channel on its own, before the matrix
    /// mixes it into the others; a channel under zero is carried.
    #[test]
    fn a_float_pictures_samples_come_in_finite() {
        let px = [f32::NAN, 0.2, 0.3, f32::INFINITY, 0.2, 0.3, -0.1, 0.2, 0.3];
        let decoded =
            DynamicImage::ImageRgb32F(image::Rgb32FImage::from_raw(3, 1, px.to_vec()).unwrap());
        let t = Transform::srgb().unwrap();
        let (image, bits) = to_working(decoded, &t).unwrap();
        assert_eq!(bits, 32);
        assert!(image.data.iter().all(|v| v.is_finite()), "{:?}", image.data);
        let m = t.matrix;
        let want = |rgb: [f32; 3]| {
            [0, 1, 2].map(|i| {
                crate::image::admit(m[i][0] * rgb[0] + m[i][1] * rgb[1] + m[i][2] * rgb[2])
            })
        };
        let limit = crate::image::SAMPLE_LIMIT;
        assert_eq!(image.pixel(0, 0), want([0.0, 0.2, 0.3]));
        assert_eq!(image.pixel(1, 0), want([limit, 0.2, 0.3]));
        assert_eq!(image.pixel(2, 0), want([-0.1, 0.2, 0.3]));
    }

    /// A matrix/TRC profile built by hand: the colorants given, a
    /// parametric sRGB curve, and a version 2 description.
    pub(super) fn profile(red: [f64; 3], green: [f64; 3], blue: [f64; 3], name: &str) -> Vec<u8> {
        profile_with(red, green, blue, name, Vec::new())
    }

    /// An ICC `XYZ ` tag's data.
    fn xyz_tag(v: [f64; 3]) -> Vec<u8> {
        let mut d = b"XYZ \0\0\0\0".to_vec();
        for c in v {
            d.extend(((c * 65536.0).round() as i32).to_be_bytes());
        }
        d
    }

    /// [`profile`] with more tags.
    fn profile_with(
        red: [f64; 3],
        green: [f64; 3],
        blue: [f64; 3],
        name: &str,
        extra: Vec<([u8; 4], Vec<u8>)>,
    ) -> Vec<u8> {
        let mut tags: Vec<([u8; 4], Vec<u8>)> = extra;
        let xyz = xyz_tag;
        tags.push((*b"rXYZ", xyz(red)));
        tags.push((*b"gXYZ", xyz(green)));
        tags.push((*b"bXYZ", xyz(blue)));
        let mut para = b"para\0\0\0\0\0\x03\0\0".to_vec();
        for p in [2.4f64, 1.0 / 1.055, 0.055 / 1.055, 1.0 / 12.92, 0.04045] {
            para.extend(((p * 65536.0).round() as i32).to_be_bytes());
        }
        for sig in [b"rTRC", b"gTRC", b"bTRC"] {
            if !tags.iter().any(|(s, _)| s == sig) {
                tags.push((*sig, para.clone()));
            }
        }
        let mut desc = b"desc\0\0\0\0".to_vec();
        desc.extend((name.len() as u32 + 1).to_be_bytes());
        desc.extend(name.as_bytes());
        desc.push(0);
        tags.push((*b"desc", desc));

        let mut out = vec![0u8; 128];
        out[16..20].copy_from_slice(b"RGB ");
        out[20..24].copy_from_slice(b"XYZ ");
        out.extend((tags.len() as u32).to_be_bytes());
        let mut offset = 132 + tags.len() * 12;
        let mut table: Vec<u8> = Vec::new();
        let mut data: Vec<u8> = Vec::new();
        for (sig, d) in &tags {
            table.extend(sig);
            table.extend((offset as u32).to_be_bytes());
            table.extend((d.len() as u32).to_be_bytes());
            data.extend(d);
            offset += d.len();
        }
        out.extend(table);
        out.extend(data);
        let size = (out.len() as u32).to_be_bytes();
        out[0..4].copy_from_slice(&size);
        out
    }

    /// sRGB's colorants as its ICC profile carries them, D50 adapted.
    const SRGB_RED: [f64; 3] = [0.4360, 0.2225, 0.0139];
    const SRGB_GREEN: [f64; 3] = [0.3851, 0.7169, 0.0971];
    const SRGB_BLUE: [f64; 3] = [0.1431, 0.0606, 0.7141];

    /// A curve of `n` evenly spaced entries, sRGB's, as the HP profile's
    /// 1024 are.
    fn srgb_table(n: usize) -> Vec<u8> {
        let mut d = b"curv\0\0\0\0".to_vec();
        d.extend((n as u32).to_be_bytes());
        for i in 0..n {
            let v = srgb_decode(i as f32 / (n - 1) as f32) as f64;
            d.extend(((v * 65535.0).round() as u16).to_be_bytes());
        }
        d
    }

    /// The three curves the same.
    fn curves(curve: &[u8]) -> Vec<([u8; 4], Vec<u8>)> {
        [*b"rTRC", *b"gTRC", *b"bTRC"]
            .map(|s| (s, curve.to_vec()))
            .to_vec()
    }

    /// A profile's colorants in the s15Fixed16 steps it holds them in.
    fn fixed(v: [i32; 3]) -> [f64; 3] {
        v.map(|x| x as f64 / 65536.0)
    }

    /// The sRGB profiles files are tagged with count as sRGB, so their
    /// thumbnails and views take the cheap way; the curve within half a
    /// level and the matrix's corners within [`CORNER_LEVELS`]. The HP
    /// "sRGB IEC61966-2.1" profile (Lightroom's, Photoshop's, Capture
    /// One's) with its 1024-entry table, and lcms's built-in one
    /// (`cmsCreate_sRGBProfile`, colord's too) with its parametric
    /// curve, both built here with their own colorants. A wider space
    /// is hundreds of levels out at a corner, whatever its curve.
    #[test]
    fn the_common_srgb_profiles_are_srgb_and_wider_ones_are_not() {
        let levels = |icc: &[u8]| {
            let to = ToSrgb::of_profile(Some(icc)).unwrap();
            let p = MatrixTrc::parse(icc).unwrap();
            (
                to.is_srgb(),
                curve_levels(&p.trc),
                corner_levels(&to.matrix),
            )
        };
        let hp = profile_with(
            [0.4360657, 0.2224884, 0.0139160],
            [0.3851471, 0.7168732, 0.0970764],
            [0.1430664, 0.0606079, 0.7140961],
            "sRGB IEC61966-2.1",
            curves(&srgb_table(1024)),
        );
        // lcms's parametric sRGB curve, its own fixed-point steps.
        let mut para = b"para\0\0\0\0\0\x03\0\0".to_vec();
        for p in [0x26666i32, 0xf2a7, 0x0d59, 0x13d0, 0x0a5b] {
            para.extend(p.to_be_bytes());
        }
        let lcms = profile_with(
            fixed([28576, 14581, 912]),
            fixed([25239, 46983, 6361]),
            fixed([9375, 3972, 46787]),
            "sRGB built-in",
            curves(&para),
        );
        let here = profile(SRGB_RED, SRGB_GREEN, SRGB_BLUE, "sRGB built here");
        for (name, icc) in [("HP", &hp), ("lcms", &lcms), ("built here", &here)] {
            let (srgb, curve, corner) = levels(icc);
            eprintln!("{name}: the curve {curve:.3} levels off, a corner {corner:.3}");
            assert!(
                srgb,
                "{name}: the curve {curve} levels off, a corner {corner}"
            );
        }
        assert!(ToSrgb::of_profile(None).unwrap().is_srgb());

        let mut adobe_gamma = b"curv\0\0\0\0\0\0\0\x01".to_vec();
        adobe_gamma.extend(563u16.to_be_bytes());
        let mut pro_gamma = b"curv\0\0\0\0\0\0\0\x01".to_vec();
        pro_gamma.extend(461u16.to_be_bytes());
        let wide = [
            // sRGB's curve: the matrix alone says no.
            (
                "Display P3",
                profile(
                    [0.5151, 0.2412, -0.0011],
                    [0.2920, 0.6922, 0.0419],
                    [0.1571, 0.0666, 0.7841],
                    "Display P3",
                ),
            ),
            (
                "Rec.2020",
                profile(
                    [0.6734, 0.2790, -0.0019],
                    [0.1656, 0.6753, 0.0300],
                    [0.1251, 0.0457, 0.7973],
                    "Rec.2020",
                ),
            ),
            (
                "Adobe RGB",
                profile_with(
                    [0.6097, 0.3111, 0.0195],
                    [0.2053, 0.6257, 0.0609],
                    [0.1492, 0.0632, 0.7446],
                    "Adobe RGB",
                    curves(&adobe_gamma),
                ),
            ),
            (
                "ProPhoto",
                profile_with(
                    [0.7977, 0.2880, 0.0],
                    [0.1352, 0.7119, 0.0],
                    [0.0313, 0.0001, 0.8249],
                    "ProPhoto",
                    curves(&pro_gamma),
                ),
            ),
        ];
        for (name, icc) in wide {
            let (srgb, _, corner) = levels(&icc);
            eprintln!("{name}: a corner {corner:.3} levels off");
            assert!(!srgb && corner > 10.0 * CORNER_LEVELS, "{name}: {corner}");
        }
    }

    /// A picture's samples taken to sRGB a pixel at a time agree with
    /// the decode into the working space taken on to sRGB: in ProPhoto
    /// (its own colorants and a gamma of 1.8), at 8 bits and 16, and as
    /// floats.
    ///
    /// A small TIFF carrying a large profile (sampled curves of 4096
    /// steps, 24 KB) reopens through it: the image crate leaves such a
    /// tag unread, and the file's own directory is read for it.
    #[test]
    fn a_small_tiff_reopens_through_its_large_profile() {
        let mut curve = b"curv\0\0\0\0".to_vec();
        curve.extend(4096u32.to_be_bytes());
        for i in 0..4096u32 {
            let v = (i as f64 / 4095.0).powf(2.2);
            curve.extend(((v * 65535.0).round() as u16).to_be_bytes());
        }
        let curves = [b"rTRC", b"gTRC", b"bTRC"].map(|s| (*s, curve.clone()));
        let icc = profile_with(
            [0.4361, 0.2225, 0.0139],
            [0.3851, 0.7169, 0.0971],
            [0.1431, 0.0606, 0.7141],
            "Large here",
            curves.to_vec(),
        );
        assert!(icc.len() > 24_000, "{}", icc.len());
        let mut tiff = Cursor::new(Vec::new());
        crate::exif::write_rgb16_tiff(
            &mut tiff,
            32,
            32,
            &[30000u16; 32 * 32 * 3],
            Some(&icc),
            None,
        )
        .unwrap();
        let bytes = tiff.into_inner();
        let pic = decode_picture(&bytes).unwrap();
        assert_eq!(pic.space, "Large here");
    }

    #[test]
    fn samples_to_srgb_agree_with_the_decode() {
        use crate::color::srgb_encode;
        let mut gamma = b"curv\0\0\0\0\0\0\0\x01".to_vec();
        gamma.extend(((1.8f32 * 256.0).round() as u16).to_be_bytes());
        let curves = [b"rTRC", b"gTRC", b"bTRC"].map(|s| (*s, gamma.clone()));
        let prophoto = profile_with(
            [0.7977, 0.2880, 0.0],
            [0.1352, 0.7119, 0.0],
            [0.0313, 0.0001, 0.8249],
            "ProPhoto built here",
            curves.to_vec(),
        );
        let to = ToSrgb::of_profile(Some(&prophoto)).unwrap();
        assert!(!to.is_srgb());
        let to_srgb = rows(&WORKING_SPACE.to_space_matrix(&RgbSpace::SRGB, CAT).unwrap());
        let developed = |p: [f32; 3]| -> [f32; 3] {
            to_srgb.map(|r| srgb_encode((r[0] * p[0] + r[1] * p[1] + r[2] * p[2]).clamp(0.0, 1.0)))
        };
        let samples: [[u16; 3]; 4] = [
            [20000, 45000, 9000],
            [50000, 12000, 15000],
            [30000, 30000, 30000],
            [65535, 65535, 65535],
        ];
        let mut tiff = Cursor::new(Vec::new());
        // Rows enough that the `image` crate reads the profile: its
        // TIFF decoder refuses a tag whose values outweigh the picture's
        // bytes.
        let height = 1024;
        crate::exif::write_rgb16_tiff(
            &mut tiff,
            4,
            height,
            &samples.as_flattened().repeat(height as usize),
            Some(&prophoto),
            None,
        )
        .unwrap();
        let bytes = tiff.into_inner();
        let pic = decode_picture(&bytes).unwrap();
        assert_eq!(pic.space, "ProPhoto built here");
        let decoded = image::load_from_memory(&bytes).unwrap();
        let whole = to.rgb8(&decoded);
        for (x, s) in samples.iter().enumerate() {
            let want = developed(pic.image.pixel(x, 0));
            let got = to.encoded(s.map(|v| v as f32 / 65535.0));
            for i in 0..3 {
                assert!((got[i] - want[i]).abs() < 1e-3, "{got:?} vs {want:?}");
                let level = whole.get_pixel(x as u32, 0)[i] as f32;
                assert!(
                    (level - want[i] * 255.0).abs() <= 0.6,
                    "{x}: {level} vs {want:?}"
                );
            }
        }
        // At 8 bits, through the 8-bit table.
        let eight = DynamicImage::ImageRgb8(decoded.to_rgb8());
        let whole = to.rgb8(&eight);
        for x in 0..4 {
            let p = eight.as_rgb8().unwrap().get_pixel(x, 0).0;
            let want = to.encoded(p.map(|v| v as f32 / 255.0));
            for i in 0..3 {
                let level = whole.get_pixel(x, 0)[i] as f32;
                assert!(
                    (level - want[i] * 255.0).abs() <= 0.6,
                    "{level} vs {want:?}"
                );
            }
        }
        // Floats are linear, whatever the curve says.
        let lin = [0.1f32, 0.5, 0.02];
        let floats =
            DynamicImage::ImageRgb32F(image::Rgb32FImage::from_raw(1, 1, lin.to_vec()).unwrap());
        let got = to.rgb8(&floats).get_pixel(0, 0).0;
        let want = to.linear(lin);
        for i in 0..3 {
            assert!((got[i] as f32 - want[i] * 255.0).abs() <= 0.6);
        }
    }

    /// A grey profile of this curve, to `pcs`.
    pub(super) fn grey_profile(curve: &[u8], pcs: &[u8; 4], name: &str) -> Vec<u8> {
        let mut icc = profile_with(
            SRGB_RED,
            SRGB_GREEN,
            SRGB_BLUE,
            name,
            vec![(*b"kTRC", curve.to_vec())],
        );
        icc[16..20].copy_from_slice(b"GRAY");
        icc[20..24].copy_from_slice(pcs);
        icc
    }

    /// Gamma 2.2 as a profile's one entry holds it, in 256ths.
    const GAMMA_22: &[u8] = b"curv\0\0\0\0\0\0\0\x01\x02\x33";

    /// A grey file is read by its profile's curve, at 8 and 16 bits, as
    /// a neutral of that light, and its thumbnail agrees.
    #[test]
    fn a_grey_profiles_curve_is_read() {
        let icc = grey_profile(GAMMA_22, b"XYZ ", "Grey here");
        let to = ToSrgb::of_profile(Some(&icc)).unwrap();
        assert!(!to.is_srgb());
        let sixteen: Vec<u16> = (0..64 * 64).map(|i| (i % 64) as u16 * 1040).collect();
        let eight: Vec<u8> = sixteen.iter().map(|v| (v >> 8) as u8).collect();
        let tags = crate::exif::Tags::Nothing;
        let mut files = [Cursor::new(Vec::new()), Cursor::new(Vec::new())];
        crate::exif::write_grey16_tiff_tagged(&mut files[0], 64, 64, &sixteen, Some(&icc), tags)
            .unwrap();
        crate::exif::write_grey8_tiff_tagged(&mut files[1], 64, 64, &eight, Some(&icc), tags)
            .unwrap();
        for (file, bits) in files.into_iter().zip([16u8, 8]) {
            let bytes = file.into_inner();
            let pic = decode_picture(&bytes).unwrap();
            assert_eq!((pic.space.as_str(), pic.bits), ("Grey here", bits));
            // No light of its own to balance from: sRGB's white, as before.
            assert_eq!(pic.white, RgbSpace::SRGB.white);
            let thumb = to.rgb8(&image::load_from_memory(&bytes).unwrap());
            for x in 0..64 {
                let v = match bits {
                    16 => f32::from(sixteen[x]) / 65535.0,
                    _ => f32::from(eight[x]) / 255.0,
                };
                let want = v.powf(563.0 / 256.0);
                let got = pic.image.pixel(x, 5);
                assert!(
                    got.iter().all(|g| (g - want).abs() < 1e-5),
                    "{bits} bits, {v}: {got:?} for {want}"
                );
                let level = f32::from(thumb.get_pixel(x as u32, 5)[1]);
                let want = 255.0 * crate::color::srgb_encode(want);
                assert!((level - want).abs() <= 0.6, "{level} for {want}");
            }
        }
        // Under sRGB's own curve the samples stay as they are.
        let srgb = grey_profile(&srgb_table(1024), b"XYZ ", "sGray here");
        assert!(ToSrgb::of_profile(Some(&srgb)).unwrap().is_srgb());
        // A curve to lightness is not one to light, a table cut short is
        // none, and gamma -1 has no light for black: taken as sRGB, as
        // any profile not read is.
        let lab = grey_profile(GAMMA_22, b"Lab ", "Lab here");
        let negative = b"para\0\0\0\0\0\0\0\0\xff\xff\0\0";
        let negative = grey_profile(negative, b"XYZ ", "Negative here");
        // And one whose light runs out between two 8-bit values alone:
        // (x - 1/512)^-1 above 1/1024.
        let between = [
            &b"para\0\0\0\0\0\x03\0\0\xff\xff\0\0\0\x01\0\0"[..],
            b"\xff\xff\xff\x80\0\0\0\0\0\0\0\x40",
        ]
        .concat();
        let between = grey_profile(&between, b"XYZ ", "Between here");
        for icc in [&lab[..], &icc[..200], &negative, &between] {
            assert!(GreyTrc::parse(icc).is_none());
            assert!(transform_of(Some(icc)).unwrap().1.starts_with("sRGB ("));
        }
    }

    #[test]
    fn a_profile_is_read_and_srgbs_lands_on_the_working_matrix() {
        let p = MatrixTrc::parse(&profile(SRGB_RED, SRGB_GREEN, SRGB_BLUE, "sRGB built here"))
            .expect("a matrix profile");
        assert_eq!(p.description.as_deref(), Some("sRGB built here"));
        assert!((p.red[1] - 0.2225).abs() < 1e-4);
        let t = Transform::from_profile(&p).unwrap();
        let s = Transform::srgb().unwrap();
        for i in 0..3 {
            for j in 0..3 {
                assert!(
                    (t.matrix[i][j] - s.matrix[i][j]).abs() < 2e-3,
                    "{i}{j}: {} vs {}",
                    t.matrix[i][j],
                    s.matrix[i][j]
                );
            }
        }
        // The parametric curve is sRGB's.
        for x in [0.0f32, 0.02, 0.2, 0.5, 1.0] {
            assert!((t.trc[0].linear(x) - srgb_decode(x)).abs() < 1e-4, "{x}");
        }
        // Not a matrix profile: refused, not misread.
        let mut lut = profile(SRGB_RED, SRGB_GREEN, SRGB_BLUE, "x");
        lut[20..24].copy_from_slice(b"Lab ");
        assert!(MatrixTrc::parse(&lut).is_none());
        assert!(MatrixTrc::parse(b"short").is_none());
    }

    /// The picture's white: D65 for sRGB and a file without a profile,
    /// a version 2 profile's `wtpt`, a version 4 profile's `chad`
    /// undone, and D50 for a profile that names none.
    #[test]
    fn a_profiles_white_is_read() {
        let near = |c: Chromaticity, want: Chromaticity| {
            (c.x - want.x).abs() < 2e-4 && (c.y - want.y).abs() < 2e-4
        };
        assert!(near(
            Transform::srgb().unwrap().white,
            rawcolor::illuminant::D65
        ));
        let white_of = |extra| {
            let p = MatrixTrc::parse(&profile_with(SRGB_RED, SRGB_GREEN, SRGB_BLUE, "w", extra))
                .unwrap();
            Transform::from_profile(&p).unwrap().white
        };
        // ProPhoto's white, a version 2 profile's own.
        let d50 = [0.9642, 1.0, 0.8249];
        assert!(near(
            white_of(vec![(*b"wtpt", xyz_tag(d50))]),
            rawcolor::illuminant::D50
        ));
        let d65 = [0.9505, 1.0, 1.089];
        assert!(near(
            white_of(vec![(*b"wtpt", xyz_tag(d65))]),
            rawcolor::illuminant::D65
        ));
        // Version 4: `wtpt` is D50 and `chad` (Bradford, D65 to D50)
        // says the white was D65.
        let chad = rawcolor::cat::adaptation_matrix(
            rawcolor::illuminant::D65,
            rawcolor::illuminant::D50,
            Cat::Bradford,
        )
        .unwrap();
        let mut sf32 = b"sf32\0\0\0\0".to_vec();
        for v in chad.rows.iter().flatten() {
            sf32.extend(((v * 65536.0).round() as i32).to_be_bytes());
        }
        assert!(near(
            white_of(vec![(*b"wtpt", xyz_tag(d50)), (*b"chad", sf32)]),
            rawcolor::illuminant::D65
        ));
        assert!(near(white_of(Vec::new()), rawcolor::illuminant::D50));
        // A white of nothing, as a broken profile writes one: D50, and the
        // picture still opens.
        for broken in [[0.0, 0.0, 0.0], [0.9642, 0.0, 0.8249], [-1.0, 1.0, 1.0]] {
            assert!(near(
                white_of(vec![(*b"wtpt", xyz_tag(broken))]),
                rawcolor::illuminant::D50
            ));
        }
    }

    #[test]
    fn a_version_four_description_is_read() {
        let mut d = b"mluc\0\0\0\0".to_vec();
        d.extend(1u32.to_be_bytes());
        d.extend(12u32.to_be_bytes());
        d.extend(b"enUS");
        let name: Vec<u8> = "P3 wide"
            .encode_utf16()
            .flat_map(|u| u.to_be_bytes())
            .collect();
        d.extend((name.len() as u32).to_be_bytes());
        d.extend(28u32.to_be_bytes());
        d.extend(name);
        assert_eq!(parse_description(&d).as_deref(), Some("P3 wide"));
    }

    #[test]
    fn curves_of_every_kind() {
        assert_eq!(parse_curve(b"curv\0\0\0\0\0\0\0\0"), Some(Trc::Identity));
        let g = parse_curve(b"curv\0\0\0\0\0\0\0\x01\x02\x33").unwrap();
        assert!(matches!(g, Trc::Gamma(v) if (v - 2.2).abs() < 0.01));
        let mut table = b"curv\0\0\0\0\0\0\0\x03".to_vec();
        table.extend([0u8, 0, 0x40, 0, 0xff, 0xff]);
        let t = parse_curve(&table).unwrap();
        assert!((t.linear(0.5) - 0.25).abs() < 1e-3);
        assert!((t.linear(0.25) - 0.125).abs() < 1e-3);
        assert!((Trc::Gamma(2.0).linear(0.5) - 0.25).abs() < 1e-6);
    }

    /// A PNG with an EXIF chunk saying it is on its side, in a wide
    /// space, opens upright in the working space with its tags kept.
    #[test]
    fn a_png_opens_upright_in_the_working_space_with_its_tags() {
        // Three by two, a red pixel at the top left, in Display P3.
        let mut px = image::RgbImage::new(3, 2);
        px.put_pixel(0, 0, image::Rgb([255, 0, 0]));
        px.put_pixel(2, 1, image::Rgb([128, 128, 128]));
        let p3 = profile(
            [0.5151, 0.2412, -0.0011],
            [0.2920, 0.6922, 0.0419],
            [0.1571, 0.0666, 0.7841],
            "Display P3",
        );
        let mut exif = Cursor::new(Vec::new());
        {
            let mut tiff = TiffWriter::new(&mut exif).unwrap();
            let mut root = DirectoryWriter::new();
            let mut sub = DirectoryWriter::new();
            root.add_tag(ExifTag::Make, "Canon");
            root.add_tag(ExifTag::Model, "EOS R6m2");
            // Rotate90: the file's top is the picture's right.
            root.add_tag(ExifTag::Orientation, 6u16);
            sub.add_tag(ExifTag::LensModel, "RF50mm F1.8 STM");
            sub.add_tag(ExifTag::ISOSpeedRatings, 400u16);
            sub.add_tag(ExifTag::ExposureTime, Rational::new(1, 250));
            let off = sub.build(&mut tiff).unwrap();
            root.add_tag(TiffCommonTag::ExifIFDPointer, off);
            tiff.build(root).unwrap();
        }
        let mut png = Cursor::new(Vec::new());
        let mut enc = image::codecs::png::PngEncoder::new(&mut png);
        enc.set_icc_profile(p3.clone()).unwrap();
        enc.set_exif_metadata(exif.into_inner()).unwrap();
        enc.write_image(px.as_raw(), 3, 2, image::ExtendedColorType::Rgb8)
            .unwrap();
        let pic = decode_picture(&png.into_inner()).unwrap();
        assert_eq!((pic.image.width, pic.image.height), (2, 3));
        assert_eq!(pic.make, "Canon");
        assert_eq!(pic.model, "EOS R6m2");
        assert_eq!(pic.shot.lens_model.as_deref(), Some("RF50mm F1.8 STM"));
        assert_eq!(pic.shot.iso, Some(400));
        assert_eq!(pic.shot.exposure_time, Some(1.0 / 250.0));
        assert_eq!(pic.space, "Display P3");
        assert_eq!(pic.bits, 8);
        // Turned a quarter clockwise, the top left is the top right.
        let red = pic.image.pixel(1, 0);
        assert!(
            red[0] > 0.5 && red[1].abs() < 0.05 && red[2].abs() < 0.05,
            "{red:?}"
        );
        // A P3 red is redder than an sRGB red in Rec.2020: less green.
        let srgb_red = {
            let m = Transform::srgb().unwrap().matrix;
            [m[0][0], m[1][0], m[2][0]]
        };
        assert!(red[1] < srgb_red[1], "{red:?} vs {srgb_red:?}");
        // The grey is neutral and linear: 128 is 21.4% in sRGB's curve.
        let grey = pic.image.pixel(0, 2);
        assert!(
            (grey[0] - 0.2140).abs() < 0.01 && (grey[0] - grey[1]).abs() < 0.01,
            "{grey:?}"
        );
        // Without a profile, sRGB is assumed and said.
        let mut plain = Cursor::new(Vec::new());
        image::codecs::png::PngEncoder::new(&mut plain)
            .write_image(px.as_raw(), 3, 2, image::ExtendedColorType::Rgb8)
            .unwrap();
        let pic = decode_picture(&plain.into_inner()).unwrap();
        assert_eq!(pic.space, "sRGB (no profile)");
        assert_eq!((pic.image.width, pic.image.height), (3, 2));
        assert!(pic.make.is_empty());
        let red = pic.image.pixel(0, 0);
        assert!((red[0] - srgb_red[0]).abs() < 1e-3);
    }

    #[test]
    fn a_sixteen_bit_tiff_keeps_its_depth() {
        let data: Vec<u16> = vec![65535, 32768, 0, 65535, 32768, 0];
        let mut tiff = Cursor::new(Vec::new());
        image::codecs::tiff::TiffEncoder::new(&mut tiff)
            .write_image(
                &bytemuck_bytes(&data),
                2,
                1,
                image::ExtendedColorType::Rgb16,
            )
            .unwrap();
        let pic = decode_picture(&tiff.into_inner()).unwrap();
        assert_eq!(pic.bits, 16);
        assert_eq!((pic.image.width, pic.image.height), (2, 1));
        let px = pic.image.pixel(0, 0);
        // A yellow: sRGB's red and green at full, decoded and matrixed.
        let m = Transform::srgb().unwrap().matrix;
        let want = [0, 1, 2].map(|i| m[i][0] + m[i][1] * srgb_decode(32768.0 / 65535.0));
        for i in 0..3 {
            assert!((px[i] - want[i]).abs() < 1e-3, "{px:?} vs {want:?}");
        }
    }

    /// A picture's TIFF whose directories would have rawler hold many
    /// times the file is not read for its tags; the same TIFF without
    /// the damaged directory is.
    #[test]
    fn a_tiff_whose_directories_ask_too_much_is_not_read_for_its_tags() {
        use crate::decode::tiff_budget::tests::with_garbage_ifd;
        let plain = tiff_head(4, 4, 1, 8);
        assert!(read_tags(&plain).is_some());
        assert!(read_tags(&with_garbage_ifd(plain, 200, 256 << 10)).is_none());
    }

    /// A JPEG of a few pixels whose EXIF is `exif`.
    fn jpeg_of(exif: Vec<u8>) -> Vec<u8> {
        let mut jpeg = Vec::new();
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 95);
        enc.set_exif_metadata(exif).unwrap();
        enc.write_image(&[128; 5 * 3 * 3], 5, 3, image::ExtendedColorType::Rgb8)
            .unwrap();
        jpeg
    }

    /// EXIF blocks whose maker note names a lens, a Panasonic's and an
    /// Olympus's of either name, each with the name.
    fn exifs_with_a_noted_lens() -> Vec<(&'static str, Vec<u8>, &'static str)> {
        use crate::decode::style::tests::orf_lensed;
        let leica = "LEICA DG SUMMILUX 15/F1.7";
        let olympus = "OLYMPUS M.17mm F2.8";
        let orf = |make| orf_lensed(make, olympus.as_bytes());
        vec![
            (
                "panasonic",
                crate::testing::panasonic_lens_head(leica),
                leica,
            ),
            ("olympus", orf("OLYMPUS CORPORATION"), olympus),
            ("om-system", orf("OM Digital Solutions"), olympus),
        ]
    }

    /// A JPEG whose lens is named only in its maker note has it as its
    /// own, opened and probed for the library both.
    #[test]
    fn a_jpegs_lens_is_read_from_its_maker_note() {
        let path = scratch("lens.jpg");
        for (maker, exif, lens) in exifs_with_a_noted_lens() {
            let jpeg = jpeg_of(exif);
            let picture = decode_picture(&jpeg).unwrap();
            assert_eq!(picture.shot.lens_model.as_deref(), Some(lens), "{maker}");
            assert_eq!(picture.metadata.exif.lens_model.as_deref(), Some(lens));
            assert_eq!(picture.shot.lens_make, None, "{maker}: not guessed");
            std::fs::write(&path, &jpeg).unwrap();
            let probe = probe_path(&path).unwrap();
            assert_eq!(probe.lens_model.as_deref(), Some(lens), "{maker}");
        }
        crate::testing::remove_dir_retry(path.parent().unwrap());
    }

    /// A JPEG that names its lens in the EXIF keeps that name, and one
    /// whose maker note is of another maker, names nothing, or is not
    /// there has none.
    #[test]
    fn a_jpeg_with_no_lens_in_its_maker_note_is_as_it_was() {
        let lens = |exif: Vec<u8>| decode_picture(&jpeg_of(exif)).unwrap().shot.lens_model;
        assert_eq!(lens(exif_payload()).as_deref(), Some("RF50mm F1.8 STM"));
        assert_eq!(lens(crate::testing::panasonic_lens_head("None")), None);
        assert_eq!(lens(crate::testing::panasonic_lens_head("")), None);
        let canon = crate::decode::style::tests::orf_lensed("Canon", b"OLYMPUS M.17mm F2.8");
        assert_eq!(lens(canon), None);
        assert_eq!(lens(tiff_head(4, 4, 1, 8)), None);
    }

    /// An EXIF cut short anywhere, or with any byte of it damaged, is
    /// read without a panic; its other tags stand, and a lens it still
    /// names is a name.
    #[test]
    fn a_damaged_maker_note_costs_a_picture_its_lens_alone() {
        let named = |bytes: &[u8]| {
            let tags = read_tags(bytes)?;
            if let Some(name) = &tags.metadata.exif.lens_model {
                assert!(name.bytes().all(|b| b == b' ' || b.is_ascii_graphic()));
            }
            Some((tags.make, tags.metadata.exif.lens_model))
        };
        for (maker, exif, lens) in exifs_with_a_noted_lens() {
            let (make, whole) = named(&exif).unwrap();
            assert_eq!(whole.as_deref(), Some(lens), "{maker}");
            for n in 0..exif.len() {
                named(&exif[..n]);
                for to in [0x00, 0x01, 0x7f, 0xff] {
                    let mut hurt = exif.clone();
                    hurt[n] = to;
                    named(&hurt);
                }
            }
            // The lens's own bytes, last in the block, made no text.
            let mut hurt = exif.clone();
            let at = hurt.len() - lens.len() - 1;
            hurt[at] = 0x07;
            assert_eq!(named(&hurt), Some((make, None)), "{maker}");
        }
    }

    /// The `picture_head` fuzz target's seeds, a JPEG and its bare EXIF
    /// of each maker whose note names a lens, written to the folder
    /// `GREYCARD_PICTURE_SEEDS` names (fuzz/README.md).
    #[test]
    #[ignore]
    fn write_picture_head_seeds() {
        let dir = std::path::PathBuf::from(
            std::env::var_os("GREYCARD_PICTURE_SEEDS").expect("GREYCARD_PICTURE_SEEDS is a folder"),
        );
        std::fs::create_dir_all(&dir).unwrap();
        for (maker, exif, _) in exifs_with_a_noted_lens() {
            std::fs::write(dir.join(format!("seed-{maker}-exif")), &exif).unwrap();
            std::fs::write(dir.join(format!("seed-{maker}-jpeg")), jpeg_of(exif)).unwrap();
        }
    }

    /// The head of an uncompressed TIFF of `w` by `h` pixels, `spp`
    /// samples of `bits` each in one strip, its pixel data cut off:
    /// what a decoder makes of the size without holding the pixels.
    fn tiff_head(w: u32, h: u32, spp: u16, bits: u16) -> Vec<u8> {
        let strip = u64::from(w) * u64::from(h) * u64::from(spp) * u64::from(bits) / 8;
        tiff_head_with(w, h, spp, bits, 1, u32::try_from(strip).unwrap())
    }

    /// [`tiff_head`] compressed by `compression`, its strip `strip`
    /// bytes long.
    fn tiff_head_with(
        w: u32,
        h: u32,
        spp: u16,
        bits: u16,
        compression: u32,
        strip: u32,
    ) -> Vec<u8> {
        let bits_at = 8 + 2 + 9 * 12 + 4;
        let data_at = bits_at + if spp > 1 { 2 * u32::from(spp) } else { 0 };
        let bits_value = if spp == 1 { u32::from(bits) } else { bits_at };
        let photometric = if spp == 1 { 1 } else { 2 };
        let entries: [(u16, u16, u32); 9] = [
            (256, 4, w),
            (257, 4, h),
            (258, 3, bits_value),
            (259, 3, compression),
            (262, 3, photometric),
            (273, 4, data_at),
            (277, 3, u32::from(spp)),
            (278, 4, h),
            (279, 4, strip),
        ];
        let mut b = b"II".to_vec();
        b.extend(42u16.to_le_bytes());
        b.extend(8u32.to_le_bytes());
        b.extend((entries.len() as u16).to_le_bytes());
        for (tag, kind, value) in entries {
            b.extend(tag.to_le_bytes());
            b.extend(kind.to_le_bytes());
            let count: u32 = if tag == 258 { u32::from(spp) } else { 1 };
            b.extend(count.to_le_bytes());
            if kind == 3 && count == 1 {
                b.extend((value as u16).to_le_bytes());
                b.extend([0, 0]);
            } else {
                b.extend(value.to_le_bytes());
            }
        }
        b.extend(0u32.to_le_bytes());
        if spp > 1 {
            for _ in 0..spp {
                b.extend(bits.to_le_bytes());
            }
        }
        assert_eq!(b.len() as u32, data_at);
        b
    }

    /// A 16-bit TIFF of 134 MP, 806 MB decoded, is past the image
    /// crate's default 512 MiB and was refused for it. The limits are
    /// what is tested, so the decoder is had past the check of the file
    /// against its header ([`tiff_holds`], which refuses this cut one):
    /// the read goes as far as the data and fails there, short of the
    /// memory. The buffers it reserves on the way are zeroed
    /// allocations no page of which is touched.
    #[test]
    fn a_tiff_past_512_mib_is_not_refused_for_its_size() {
        let head = tiff_head(12735, 10552, 3, 16);
        let reader =
            image::ImageReader::with_format(Cursor::new(&head[..]), image::ImageFormat::Tiff);
        let err = match DynamicImage::from_decoder(sized_decoder(reader).unwrap()) {
            Ok(_) => panic!("a TIFF with no pixel data decoded"),
            Err(e) => e.to_string(),
        };
        assert!(err.contains("failed to fill whole buffer"), "{err}");
    }

    /// A TIFF of `w` by `h` RGB 16-bit pixels in strips of `rows` rows,
    /// compressed by `compression`, every strip `strip`'s bytes, its
    /// byte counts `count` or else each strip's true length.
    fn tiff_strips(
        w: u32,
        h: u32,
        compression: u32,
        rows: u32,
        strip: &[u8],
        count: Option<u32>,
    ) -> Vec<u8> {
        let n = h.div_ceil(rows);
        let bits_at = 8 + 2 + 9 * 12 + 4;
        let offsets_at = bits_at + 6;
        let counts_at = offsets_at + 4 * n;
        let data_at = if n > 1 { counts_at + 4 * n } else { offsets_at };
        let len = u32::try_from(strip.len()).unwrap();
        let count = count.unwrap_or(len);
        let (offsets, counts) = if n == 1 {
            (data_at, count)
        } else {
            (offsets_at, counts_at)
        };
        let entries: [(u16, u16, u32, u32); 9] = [
            (256, 4, 1, w),
            (257, 4, 1, h),
            (258, 3, 3, bits_at),
            (259, 3, 1, compression),
            (262, 3, 1, 2),
            (273, 4, n, offsets),
            (277, 3, 1, 3),
            (278, 4, 1, rows),
            (279, 4, n, counts),
        ];
        let mut b = b"II".to_vec();
        b.extend(42u16.to_le_bytes());
        b.extend(8u32.to_le_bytes());
        b.extend((entries.len() as u16).to_le_bytes());
        for (tag, kind, count, value) in entries {
            b.extend(tag.to_le_bytes());
            b.extend(kind.to_le_bytes());
            b.extend(count.to_le_bytes());
            if kind == 3 && count == 1 {
                b.extend((value as u16).to_le_bytes());
                b.extend([0, 0]);
            } else {
                b.extend(value.to_le_bytes());
            }
        }
        b.extend(0u32.to_le_bytes());
        for _ in 0..3 {
            b.extend(16u16.to_le_bytes());
        }
        if n > 1 {
            for i in 0..n {
                b.extend((data_at + i * len).to_le_bytes());
            }
            for _ in 0..n {
                b.extend(count.to_le_bytes());
            }
        }
        assert_eq!(b.len() as u32, data_at);
        for _ in 0..n {
            b.extend_from_slice(strip);
        }
        b
    }

    /// `bytes` zeros as a zlib stream, as a Deflate TIFF's strip holds
    /// them.
    fn deflated_zeros(bytes: usize) -> Vec<u8> {
        use std::io::Write;
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        z.write_all(&vec![0; bytes]).unwrap();
        z.finish().unwrap()
    }

    /// The policy, at each of its settings: past half of the machine's
    /// memory a read of our own is always refused, and a picture opened
    /// by hand as the policy says; at half, both are read. The refusal
    /// says the picture's size and what the machine has, in a status
    /// line's length.
    #[test]
    fn a_picture_past_its_memory_follows_the_policy_by_hand_alone() {
        use Opened::{Background, ByHand};
        use PastMemory::{Open, Refuse};
        const GB: u64 = 1 << 30;
        let judged = |opened, by_hand, count| {
            let asked = Asked {
                kind: "TIFF",
                size: (24000, 17000),
                count,
                opened,
            };
            asked
                .judged_under(8 * GB, by_hand)
                .map_err(|e| e.to_string())
        };
        for opened in [ByHand, Background] {
            for by_hand in [Refuse, Open] {
                assert_eq!(judged(opened, by_hand, 4 * GB), Ok(()));
                let past = judged(opened, by_hand, 4 * GB + 1);
                if (opened, by_hand) == (ByHand, Open) {
                    assert_eq!(past, Ok(()));
                } else {
                    let said = "decode failed: 24000 by 17000 pixels is too large for \
                                8.0 GB of memory";
                    assert_eq!(past, Err(said.to_string()));
                    assert!("failed: ".len() + said.len() <= 100);
                }
            }
        }
        assert_eq!(BY_HAND_PAST_MEMORY, Refuse);
    }

    /// A progressive JPEG's coefficients are counted by its components'
    /// own sizes in whole blocks; a baseline one has none.
    #[test]
    fn a_jpegs_coefficients_are_counted_when_it_is_progressive() {
        let frame = |marker: u8, parts: &[u8]| {
            let mut f = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 4, 1, 2, 0xFF, 0xFF, marker];
            f.extend([
                0,
                8 + 3 * parts.len() as u8,
                8,
                0,
                17,
                0,
                33,
                parts.len() as u8,
            ]);
            for (i, &p) in parts.iter().enumerate() {
                f.extend([i as u8, p, 0]);
            }
            jpeg_coefficients(&mut std::io::Cursor::new(f)).unwrap()
        };
        // 33 by 17: 5 by 3 blocks, or 3 by 2 units of 2 by 2.
        assert_eq!(frame(0xC2, &[0x11; 3]), 15 * 3 * 128);
        assert_eq!(frame(0xC2, &[0x22, 0x11, 0x11]), 6 * 6 * 128);
        assert_eq!(frame(0xC2, &[0x11]), 15 * 128);
        // Four, as a CMYK one has, its last at full size.
        assert_eq!(frame(0xC2, &[0x11; 4]), 15 * 4 * 128);
        assert_eq!(frame(0xC2, &[0x22, 0x11, 0x11, 0x22]), 6 * 10 * 128);
        assert_eq!(frame(0xC0, &[0x11; 3]), 0);
        assert_eq!(frame(0xC2, &[]), 0);
    }

    /// A progressive JPEG's frame is found where the decoder finds it:
    /// past bytes between segments, past a segment whose marker says
    /// nothing, and past a long run of fill bytes, read through and not
    /// sought one by one.
    #[test]
    fn a_jpegs_coefficients_are_found_past_what_the_decoder_skips() {
        /// A file that counts its seeks.
        struct Sought(std::io::Cursor<Vec<u8>>, usize);
        impl std::io::Read for Sought {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                self.0.read(buf)
            }
        }
        impl std::io::Seek for Sought {
            fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
                self.1 += 1;
                self.0.seek(to)
            }
        }
        // 16 by 16, three components of full size, each block's one bit
        // saying no change.
        let mut whole = vec![0xFF, 0xD8, 0xFF, 0xDB, 0, 67, 0];
        whole.extend([1; 64]);
        whole.extend([0xFF, 0xC2, 0, 17, 8, 0, 16, 0, 16, 3]);
        whole.extend([1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0]);
        whole.extend([0xFF, 0xC4, 0, 20, 0, 1]);
        whole.extend([0; 16]);
        whole.extend([0xFF, 0xDA, 0, 12, 3, 1, 0, 2, 0, 3, 0, 0, 0, 0]);
        whole.extend([0, 0, 0xFF, 0xD9]);
        let plain = jpeg_coefficients(&mut std::io::Cursor::new(&whole)).unwrap();
        assert_eq!(plain, 4 * 3 * 128);
        for between in [
            vec![1, 2, 3, 4, 5],
            vec![0xFF, 0x00, 0x07],
            vec![0xFF, 0xD0, 0, 4, 9, 9],
            vec![0xFF, 0x02, 0, 4, 9, 9],
            vec![0xFF; 1 << 20],
        ] {
            // After the first segment: the format is told by the head.
            let mut bytes = whole[..71].to_vec();
            bytes.extend(&between);
            bytes.extend(&whole[71..]);
            let said = &between[..between.len().min(6)];
            assert!(image::load_from_memory(&bytes).is_ok(), "{said:?}");
            let mut file = std::io::BufReader::new(Sought(std::io::Cursor::new(bytes), 0));
            assert_eq!(jpeg_coefficients(&mut file).unwrap(), plain, "{said:?}");
            assert!(
                file.get_ref().1 < 20,
                "{said:?}: {} seeks",
                file.get_ref().1
            );
        }
    }

    /// A HEIF's floats are counted twice when we turn them, and a small
    /// picture's samples, which are not floats, are not.
    #[test]
    fn a_heif_we_turn_is_counted_with_its_floats_twice() {
        let read = |floats, turned| HeifRead {
            floats,
            turned,
            ..HeifRead::SAMPLES
        };
        // Four samples of 8 bits and of 16, as the Mac's are drawn.
        for (ours, upright) in [(4, 16), (8, 20)] {
            assert_eq!(read(true, false).a_pixel(2 * ours, ours, false), upright);
            assert_eq!(read(true, true).a_pixel(2 * ours, ours, false), 24);
            assert_eq!(
                read(false, true).a_pixel(2 * ours, ours, false),
                2 * ours + 3
            );
        }
    }

    /// A TIFF too short a file for the frame its header claims, at the
    /// most its compression expands, is refused before the decoder sets
    /// a buffer aside for it.
    #[test]
    fn a_tiff_too_short_for_its_frame_is_refused() {
        let cut = tiff_head(12735, 10552, 3, 16);
        let err = decode_picture(&cut).err().unwrap().to_string();
        assert!(
            err.contains("too short for its 12735 by 10552 pixels"),
            "{err}"
        );
        let mut deflate = tiff_head_with(12735, 10552, 3, 16, 8, 100);
        deflate.extend([0; 100]);
        let err = decode_picture(&deflate).err().unwrap().to_string();
        assert!(err.contains("too short for"), "{err}");
    }

    /// Each compression's bound holds at the byte: a file as long as
    /// the frame's bytes over its expansion passes, one a byte shorter
    /// is refused. A compression with no bound here passes short.
    #[test]
    fn a_tiffs_length_is_judged_at_its_compressions_bound() {
        let frame = 1000 * 1000 * 6;
        for (compression, expansion) in [(1, 1), (32773, 64), (8, 1032), (5, 3641)] {
            let need = frame / expansion;
            let mut file = tiff_head_with(1000, 1000, 3, 16, compression, 0);
            file.resize(need, 0);
            assert!(tiff_holds(&mut Cursor::new(&file)).is_ok(), "{compression}");
            file.pop();
            assert!(
                tiff_holds(&mut Cursor::new(&file)).is_err(),
                "{compression}"
            );
        }
        let jpeg = tiff_head_with(1000, 1000, 3, 16, 7, 0);
        assert!(tiff_holds(&mut Cursor::new(&jpeg)).is_ok());
    }

    /// The decoder reads an uncompressed strip without its byte count,
    /// so a file whose counts are zero or short (as old writers left
    /// them) but whose pixels are all there opens.
    #[test]
    fn an_uncompressed_tiff_with_wrong_byte_counts_opens() {
        let px: Vec<u16> = vec![
            65535, 0, 0, 0, 65535, 0, 0, 0, 65535, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ];
        let data: Vec<u8> = px.iter().flat_map(|s| s.to_le_bytes()).collect();
        for count in [0, 5] {
            let file = tiff_strips(3, 2, 1, 2, &data, Some(count));
            let pic = decode_picture(&file).unwrap();
            assert_eq!((pic.image.width, pic.image.height), (3, 2));
            assert!(pic.image.pixel(0, 0)[0] > 0.5, "{count}");
        }
    }

    /// A Deflate TIFF compressed near the format's bound opens, and is
    /// within a few percent of it, so the bound is not set below what a
    /// real compressor writes.
    #[test]
    fn a_deflate_tiff_near_its_bound_opens() {
        let frame = 1000 * 1000 * 6;
        let file = tiff_strips(1000, 1000, 8, 1000, &deflated_zeros(frame), None);
        assert!(file.len() * 1000 < frame, "{} bytes", file.len());
        let pic = decode_picture(&file).unwrap();
        assert_eq!((pic.image.width, pic.image.height), (1000, 1000));
    }

    /// Issue 320's size, 806 MB decoded, in a Deflate TIFF of zeros
    /// under 1 MB: through the guard, the limits, and the whole read.
    /// Ignored for the memory, two 806 MB buffers written through,
    /// more than a CI runner should be asked for.
    #[test]
    #[ignore = "decodes 806 MB twice over"]
    fn issue_320s_size_decodes_whole() {
        let rows = 8;
        let strip = deflated_zeros(12735 * 6 * rows as usize);
        let file = tiff_strips(12735, 10552, 8, rows, &strip, None);
        assert!(file.len() < 1 << 20, "{} bytes", file.len());
        let started = std::time::Instant::now();
        let reader =
            image::ImageReader::with_format(Cursor::new(&file[..]), image::ImageFormat::Tiff);
        let decoded = DynamicImage::from_decoder(picture_decoder(reader).unwrap()).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (12735, 10552));
        eprintln!("decoded in {:.1} s", started.elapsed().as_secs_f64());
    }

    /// A header claiming 4.2 gigapixels is refused by its size before
    /// a pixel is allocated, and says so; its head is still read.
    #[test]
    fn an_absurd_size_is_refused_with_its_reason() {
        let head = tiff_head(65000, 65000, 1, 8);
        let err = match decode_picture(&head) {
            Ok(_) => panic!("4.2 gigapixels decoded"),
            Err(e) => e.to_string(),
        };
        assert!(
            err.contains("65000 by 65000") && err.contains("500 megapixels"),
            "{err}"
        );
        assert_eq!(stance_of(&head).unwrap().1, Some((65000, 65000)));
    }

    /// A small grey JPEG or PNG, its header made to claim `w` by `h`.
    fn claiming(format: image::ImageFormat, w: u16, h: u16) -> Vec<u8> {
        let mut bytes = Vec::new();
        DynamicImage::new_luma8(8, 8)
            .write_to(&mut Cursor::new(&mut bytes), format)
            .unwrap();
        match format {
            image::ImageFormat::Jpeg => {
                let frame = bytes.windows(2).position(|b| b == [0xFF, 0xC0]).unwrap();
                bytes[frame + 5..frame + 7].copy_from_slice(&h.to_be_bytes());
                bytes[frame + 7..frame + 9].copy_from_slice(&w.to_be_bytes());
            }
            _ => {
                bytes[16..20].copy_from_slice(&u32::from(w).to_be_bytes());
                bytes[20..24].copy_from_slice(&u32::from(h).to_be_bytes());
                let crc = crc32(&bytes[12..29]);
                bytes[29..33].copy_from_slice(&crc.to_be_bytes());
            }
        }
        bytes
    }

    /// PNG's checksum of a chunk.
    fn crc32(bytes: &[u8]) -> u32 {
        !bytes.iter().fold(!0u32, |crc, &b| {
            (0..8).fold(crc ^ u32::from(b), |c, _| {
                (c >> 1) ^ (0xEDB8_8320 & 0u32.wrapping_sub(c & 1))
            })
        })
    }

    /// A JPEG or a PNG too short for the size it claims is refused
    /// before its frame is set aside, with the reason; its head is
    /// still read.
    #[test]
    fn a_picture_too_short_for_its_frame_is_refused() {
        for format in [image::ImageFormat::Jpeg, image::ImageFormat::Png] {
            let bytes = claiming(format, 20_000, 20_000);
            let err = decode_picture(&bytes).err().map(|e| e.to_string());
            assert!(
                err.as_deref().is_some_and(|e| e.contains("too short")),
                "{format:?}: {err:?}"
            );
            assert_eq!(stance_of(&bytes).unwrap().1, Some((20_000, 20_000)));
        }
    }

    /// The pictures that hold the most pixels a byte, one flat black
    /// each, open: they stay inside [`JPEG_PIXELS_A_BYTE`] and
    /// Deflate's bound.
    #[test]
    fn a_flat_picture_near_the_bound_opens() {
        for format in [image::ImageFormat::Jpeg, image::ImageFormat::Png] {
            let mut bytes = Vec::new();
            DynamicImage::new_luma8(6000, 4000)
                .write_to(&mut Cursor::new(&mut bytes), format)
                .unwrap();
            eprintln!("{format:?}: {} pixels a byte", 24_000_000 / bytes.len());
            decode_picture(&bytes).unwrap();
        }
    }

    /// A JPEG cut short still opens, grey from there on.
    #[test]
    fn a_jpeg_cut_short_still_opens() {
        let mut bytes = Vec::new();
        DynamicImage::new_luma8(2000, 2000)
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Jpeg)
            .unwrap();
        bytes.truncate(bytes.len() * 3 / 4);
        decode_picture(&bytes).unwrap();
    }

    fn bytemuck_bytes(v: &[u16]) -> Vec<u8> {
        v.iter().flat_map(|s| s.to_ne_bytes()).collect()
    }

    #[test]
    fn extensions() {
        assert!(is_picture_path(Path::new("a/b.JPG")));
        assert!(is_picture_path(Path::new("x.tiff")));
        assert!(!is_picture_path(Path::new("x.cr3")));
        assert!(!is_picture_path(Path::new("x")));
        // A HEIF is a picture only where the system's decoder reads it
        // (always on the Mac, where a libheif loads elsewhere), a
        // camera's `.HIF` as one, by name; its transfer is read from
        // the file, where there is one.
        let heif = heif_readable();
        assert!(heif || !cfg!(target_os = "macos"));
        assert_eq!(is_picture_path(Path::new("IMG_0001.HEIC")), heif);
        assert_eq!(is_picture_path(Path::new("x.heif")), heif);
        assert_eq!(is_picture_path(Path::new("x.HIF")), heif);
        assert_eq!(EXTENSIONS[6..], HEIF_EXTENSIONS);
        assert!(is_picture_path(Path::new("x.JXL")));
        assert!(is_heif_path(Path::new("a.HeIc")));
        assert!(!is_heif_path(Path::new("a.jpg")));
        assert!(is_heif_path(Path::new("a.HIF")));
    }

    /// Whether a path is a picture's is told by its name alone: the
    /// same for a HEIF on disk that declares PQ (and that no decode
    /// takes) as for one not there, and no head is read for either.
    #[test]
    fn a_picture_path_is_told_by_its_name_alone() {
        let hdr = scratch("DSCF0001.HIF");
        let dir = hdr.parent().unwrap().to_path_buf();
        read_heif_under(&dir);
        let pq = heif_colr::tests::head(Some((9, heif_colr::PQ, 9)));
        std::fs::write(&hdr, pq).unwrap();
        let none = dir.join("DSCF0002.HIF");
        let answers = (is_picture_path(&hdr), is_picture_path(&none));
        let frames = (
            crate::decode::is_frame_path(&hdr),
            crate::decode::is_frame_path(&none),
        );
        let read = heif_heads_read_under(&dir);
        crate::testing::remove_dir_retry(&dir);
        assert_eq!(answers, (true, true));
        assert_eq!(frames, (true, true));
        assert_eq!(read, 0, "no head read");
    }

    /// A HEIF head that declares PQ or HLG is refused before any
    /// decode, as a file, and is left out of a listing; one that declares sRGB or
    /// nothing, or whose `colr` is cut, is not refused.
    #[test]
    fn a_hdr_heif_is_refused_from_its_head() {
        use heif_colr::tests::head;
        for transfer in [heif_colr::PQ, heif_colr::HLG] {
            let bytes = head(Some((9, transfer, 9)));
            assert!(is_heif(&bytes));
            assert!(matches!(heif_gate(&bytes), Err(Error::Unsupported(_))));
            for name in ["hdr.hif", "hdr.heic"] {
                let path = scratch(name);
                std::fs::write(&path, &bytes).unwrap();
                // A picture by its name; its listing reads the head.
                assert_eq!(is_picture_path(&path), heif_readable(), "{name}");
                assert_eq!(is_hdr_file(&path), heif_readable(), "{name}");
                if heif_readable() {
                    let said = |e: Error| e.to_string();
                    let wants = "PQ or HLG";
                    assert!(said(decode_picture(&bytes).unwrap_err()).contains(wants));
                    assert!(said(decode_picture_path(&path).unwrap_err()).contains(wants));
                    assert!(said(stance_path(&path).unwrap_err()).contains(wants));
                    assert!(said(probe_path(&path).unwrap_err()).contains(wants));
                    let whole = heif_samples_path(&path, None).unwrap_err();
                    assert!(said(whole).contains(wants));
                    let small = heif_samples_path(&path, Some(8)).unwrap_err();
                    assert!(said(small).contains(wants));
                }
                crate::testing::remove_dir_retry(path.parent().unwrap());
            }
        }
        assert!(heif_gate(&head(Some((1, 13, 5)))).is_ok());
        assert!(heif_gate(&head(None)).is_ok());
        // The primary's `colr` says more than the file holds: not known.
        let mut cut = head(Some((9, heif_colr::PQ, 9)));
        let at = cut.windows(4).rposition(|w| w == b"colr").unwrap() - 4;
        cut[at..at + 4].copy_from_slice(&1000u32.to_be_bytes());
        assert!(heif_gate(&cut).is_ok());
        // A path with no file is a picture by its name, and not HDR.
        assert_eq!(is_picture_path(Path::new("none/x.hif")), heif_readable());
        assert!(!is_hdr_file(Path::new("none/x.hif")));
    }

    /// A file with a HEIF's head and nothing a decoder can read is
    /// refused as a picture that will not open, on every platform: by
    /// the system's decoder on the Mac, by libheif or, where there is
    /// none, the image crate elsewhere.
    #[test]
    fn a_broken_heif_is_refused_not_a_panic() {
        let mut bytes = 24u32.to_be_bytes().to_vec();
        bytes.extend(b"ftypheic\0\0\0\0mif1heic");
        bytes.extend([0xA5; 64]);
        assert!(decode_picture(&bytes).is_err());
        let path = scratch("broken.heic");
        std::fs::write(&path, &bytes).unwrap();
        assert!(decode_picture_path(&path).is_err());
        assert!(probe_path(&path).is_err());
        assert!(stance_path(&path).is_err());
        assert!(heif_samples_path(&path, None).is_err());
        assert!(heif_samples_path(&path, Some(64)).is_err());
        crate::testing::remove_dir_retry(path.parent().unwrap());
    }

    /// An EXIF payload with a camera in it, as an export writes one.
    fn exif_payload() -> Vec<u8> {
        use ::rawler::formats::tiff::Rational;
        let metadata = RawMetadata {
            exif: Exif {
                fnumber: Some(Rational::new(28, 10)),
                iso_speed_ratings: Some(800),
                date_time_original: Some("2026:09:01 10:20:30".into()),
                lens_model: Some("RF50mm F1.8 STM".into()),
                ..Exif::default()
            },
            model: "EOS R6m2".into(),
            make: "Canon".into(),
            lens: None,
            unique_image_id: None,
            rating: None,
        };
        crate::exif::payload(&crate::exif::Provenance {
            metadata: &metadata,
            software: "probe test",
            width: 4,
            height: 3,
            srgb: true,
            written: None,
            source_name: None,
            output: None,
            edit: None,
            rights: &crate::exif::NO_RIGHTS,
            focal_length_35mm: None,
        })
        .unwrap()
    }

    /// A TIFF as Photoshop saves one: its pixels, a block of layers,
    /// and its directory after them.
    fn layered_tiff(orientation: u16) -> Vec<u8> {
        use tiff::encoder::{TiffEncoder, colortype::RGB8};
        use tiff::tags::Tag;
        let mut file = Cursor::new(Vec::new());
        let mut tiff = TiffEncoder::new(&mut file).unwrap();
        let mut image = tiff.new_image::<RGB8>(640, 480).unwrap();
        let directory = image.encoder();
        directory.write_tag(Tag::Make, "Canon").unwrap();
        directory.write_tag(Tag::Orientation, orientation).unwrap();
        directory
            .write_tag(Tag::Unknown(0x935c), &vec![0x5a; 1 << 20][..])
            .unwrap();
        image.write_data(&vec![0x5a; 640 * 480 * 3]).unwrap();
        file.into_inner()
    }

    /// A TIFF's probe and stance are the whole file's, every way up,
    /// with neither its pixels nor its layers read.
    #[test]
    fn a_tiff_is_probed_from_its_directories() {
        let path = scratch("layers.tif");
        for orientation in 1..=8 {
            let bytes = layered_tiff(orientation);
            std::fs::write(&path, &bytes).unwrap();
            // A beat is a stretch of a whole file's read.
            let beats = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let count = beats.clone();
            let (probe, stance) = crate::decode::beating_reads(
                std::sync::Arc::new(move || {
                    count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }),
                || (probe_path(&path).unwrap(), stance_path(&path).unwrap()),
            );
            assert_eq!(beats.load(std::sync::atomic::Ordering::Relaxed), 0);
            assert_eq!(probe, probe_of(&bytes));
            assert_eq!(probe.make, "Canon");
            assert_eq!(stance, stance_of(&bytes).unwrap());
            assert_eq!(
                stance,
                (
                    Orientation::from_exif(orientation).unwrap(),
                    Some((640, 480))
                )
            );
        }
        crate::testing::remove_dir_retry(path.parent().unwrap());
    }

    /// A TIFF cut short says what its bytes held whole say.
    #[test]
    fn a_cut_tiff_is_probed_as_its_whole_bytes_are() {
        let path = scratch("cut.tif");
        let bytes = layered_tiff(6);
        for cut in [0, 1, 20, 100, 200, 1 << 20] {
            let bytes = &bytes[..bytes.len() - cut];
            std::fs::write(&path, bytes).unwrap();
            assert_eq!(probe_path(&path).unwrap(), probe_of(bytes), "{cut}");
            assert_eq!(
                stance_path(&path).map_err(|e| e.to_string()),
                stance_of(bytes).map_err(|e| e.to_string()),
                "{cut}"
            );
        }
        crate::testing::remove_dir_retry(path.parent().unwrap());
    }

    pub(super) fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "greycard-probe-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    /// A JPEG's and a PNG's stance read from the head alone is the one
    /// the whole file gives: past the first read, with a long tail, and
    /// cut off after the head.
    #[test]
    fn the_stance_from_the_head_is_the_whole_file_s() {
        use image::codecs::{jpeg::JpegEncoder, png::PngEncoder};
        use image::{ExtendedColorType, ImageEncoder};
        let (w, h) = (5u32, 3u32);
        let px: Vec<u8> = (0..w * h * 3).map(|i| (i * 7) as u8).collect();
        let mut jpeg = Vec::new();
        {
            let mut enc = JpegEncoder::new_with_quality(&mut jpeg, 95);
            enc.set_exif_metadata(exif_payload()).unwrap();
            enc.write_image(&px, w, h, ExtendedColorType::Rgb8).unwrap();
        }
        let mut png = Vec::new();
        {
            let mut enc = PngEncoder::new(&mut png);
            enc.set_exif_metadata(exif_payload()).unwrap();
            enc.write_image(&px, w, h, ExtendedColorType::Rgb8).unwrap();
        }
        // A comment run past the first read in front of the JPEG's
        // segments, and a long tail behind either.
        let mut padded = vec![0xFF, 0xD8];
        for _ in 0..3 {
            let len = 60_000u16;
            padded.extend_from_slice(&[0xFF, 0xFE]);
            padded.extend_from_slice(&len.to_be_bytes());
            padded.extend(std::iter::repeat_n(b' ', len as usize - 2));
        }
        padded.extend_from_slice(&jpeg[2..]);
        let tail = |b: &[u8]| {
            let mut t = b.to_vec();
            t.extend(std::iter::repeat_n(0u8, 3 * PROBE_HEAD));
            t
        };
        let path = scratch("stance.jpg");
        for (name, bytes) in [
            ("a.jpg", jpeg.clone()),
            ("far.jpg", padded.clone()),
            ("tail.jpg", tail(&jpeg)),
            ("a.png", png.clone()),
            ("tail.png", tail(&png)),
        ] {
            let at = path.with_file_name(name);
            std::fs::write(&at, &bytes).unwrap();
            let whole = stance_of(&bytes).unwrap();
            assert_eq!(whole.1, Some((w, h)), "{name}");
            assert_eq!(head_stance(&at).unwrap(), Some(whole), "{name}");
            assert_eq!(stance_path(&at).unwrap(), whole, "{name}");
        }
        // Cut off after the head: the head still says it.
        let Head::Done { .. } = jpeg_head(&jpeg) else {
            panic!("a whole head");
        };
        let sos = jpeg.windows(2).position(|m| m == [0xFF, 0xDA]).unwrap();
        let cut = path.with_file_name("cut.jpg");
        std::fs::write(&cut, &jpeg[..sos + 2]).unwrap();
        assert_eq!(stance_path(&cut).unwrap(), stance_of(&jpeg).unwrap());
        // A TIFF is not walked.
        std::fs::write(&cut, b"II*\0........").unwrap();
        assert_eq!(head_stance(&cut).unwrap(), None);
        crate::testing::remove_dir_retry(path.parent().unwrap());
    }

    /// The probe reads a picture's head and no more: a JPEG's EXIF
    /// before its scan, whole even when the file is cut off after it
    /// or the EXIF sits past the first read.
    #[test]
    fn the_probe_reads_the_head_and_survives_a_cut_file() {
        use image::codecs::{jpeg::JpegEncoder, png::PngEncoder};
        use image::{ExtendedColorType, ImageEncoder};
        let px: Vec<u8> = (0..4 * 3 * 3).map(|i| (i * 7) as u8).collect();
        let mut jpeg = Vec::new();
        {
            let mut enc = JpegEncoder::new_with_quality(&mut jpeg, 95);
            enc.set_exif_metadata(exif_payload()).unwrap();
            enc.write_image(&px, 4, 3, ExtendedColorType::Rgb8).unwrap();
        }
        let path = scratch("a.jpg");
        std::fs::write(&path, &jpeg).unwrap();
        let p = probe_path(&path).unwrap();
        assert_eq!((p.make.as_str(), p.model.as_str()), ("Canon", "EOS R6m2"));
        assert_eq!(p.iso, Some(800));
        assert_eq!(p.lens_model.as_deref(), Some("RF50mm F1.8 STM"));
        assert_eq!(p.taken.as_deref(), Some("2026:09:01 10:20:30"));
        // The walk found it where the decoder does.
        let Scan::Found(range) = jpeg_exif(&jpeg) else {
            panic!("no EXIF in the walk");
        };
        assert!(jpeg[range.clone()].starts_with(b"II") || jpeg[range.clone()].starts_with(b"MM"));

        // Cut off right after the EXIF segment: still probes.
        let cut = path.with_file_name("cut.jpg");
        std::fs::write(&cut, &jpeg[..range.end + 3]).unwrap();
        assert_eq!(probe_path(&cut).unwrap().make, "Canon");
        // Cut off inside the EXIF segment: says nothing, and is not
        // an error.
        std::fs::write(&cut, &jpeg[..range.start + 10]).unwrap();
        assert_eq!(probe_path(&cut).unwrap(), Probe::default());

        // A comment segment past the first read's size in front of
        // the EXIF: the read grows to it. Segments are at most 64 KB
        // each, so several of them.
        let mut padded = vec![0xFF, 0xD8];
        for _ in 0..3 {
            let len = 60_000u16;
            padded.extend_from_slice(&[0xFF, 0xFE]);
            padded.extend_from_slice(&len.to_be_bytes());
            padded.extend(std::iter::repeat_n(b' ', len as usize - 2));
        }
        padded.extend_from_slice(&jpeg[2..]);
        assert!(padded.len() > PROBE_HEAD);
        let far = path.with_file_name("far.jpg");
        std::fs::write(&far, &padded).unwrap();
        assert_eq!(probe_path(&far).unwrap().model, "EOS R6m2");
        assert!(matches!(
            jpeg_exif(&padded[..PROBE_HEAD]),
            Scan::NeedMore(_)
        ));

        // A PNG's chunk, before its picture data, and one without.
        let mut png = Vec::new();
        {
            let mut enc = PngEncoder::new(&mut png);
            enc.set_exif_metadata(exif_payload()).unwrap();
            enc.write_image(&px, 4, 3, ExtendedColorType::Rgb8).unwrap();
        }
        let png_path = path.with_file_name("a.png");
        std::fs::write(&png_path, &png).unwrap();
        assert_eq!(probe_path(&png_path).unwrap().make, "Canon");
        let mut bare = Vec::new();
        PngEncoder::new(&mut bare)
            .write_image(&px, 4, 3, ExtendedColorType::Rgb8)
            .unwrap();
        std::fs::write(&png_path, &bare).unwrap();
        assert_eq!(probe_path(&png_path).unwrap(), Probe::default());
        assert_eq!(png_exif(&bare), Scan::None);

        // Not a picture at all.
        std::fs::write(&cut, b"nothing like a picture").unwrap();
        assert!(probe_path(&cut).is_err());
        crate::testing::remove_dir_retry(path.parent().unwrap());
    }

    /// A picture's head that is all fill bytes (an erased card's 0xFF),
    /// or all empty chunks, is read on in steps worth a read each, not
    /// a few bytes a time with the walk begun again at each: a file of
    /// some MB of it would hold a worker for hours.
    #[test]
    fn a_head_of_nothing_but_padding_is_read_in_few_steps() {
        /// A reader that counts what it is asked.
        struct Counted<'a>(Cursor<&'a [u8]>, usize);
        impl std::io::Read for Counted<'_> {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                self.1 += 1;
                self.0.read(buf)
            }
        }
        const LONG: usize = PROBE_HEAD + (16 << 10);
        let mut jpeg = vec![0xFF; LONG];
        jpeg[1] = 0xD8;
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        while png.len() < LONG {
            png.extend_from_slice(b"\0\0\0\0teSt\0\0\0\0");
        }
        for (container, file) in [(Container::Jpeg, jpeg), (Container::Png, png)] {
            let (head, rest) = file.split_at(PROBE_HEAD);
            let mut rest = Counted(Cursor::new(rest), 0);
            let exif = container.read_exif(&mut rest, head.to_vec()).unwrap();
            assert!(exif.is_none());
            assert!(rest.1 <= 64, "{} reads for 16 KB", rest.1);
        }
    }

    /// The same head of padding, some MB of it, with a picture's own
    /// segments after: the size and the EXIF past it are still found,
    /// by the stance's walk and by the probe's.
    #[test]
    fn a_picture_after_a_long_head_of_padding_still_says_what_it_is() {
        use image::codecs::jpeg::JpegEncoder;
        use image::{ExtendedColorType, ImageEncoder};
        let px = [128u8; 4 * 3 * 3];
        let mut jpeg = Vec::new();
        let mut enc = JpegEncoder::new_with_quality(&mut jpeg, 95);
        enc.set_exif_metadata(exif_payload()).unwrap();
        enc.write_image(&px, 4, 3, ExtendedColorType::Rgb8).unwrap();
        let mut padded = vec![0xFF, 0xD8];
        padded.resize(4 << 20, 0xFF);
        padded.extend_from_slice(&jpeg[2..]);
        let path = scratch("padded.jpg");
        std::fs::write(&path, &padded).unwrap();
        let (_, size) = head_stance(&path).unwrap().expect("a whole head");
        assert_eq!(size, Some((4, 3)));
        assert_eq!(probe_path(&path).unwrap().make, "Canon");
        // Padding to the file's end: nothing said, and no error.
        std::fs::write(&path, &padded[..4 << 20]).unwrap();
        assert_eq!(head_stance(&path).unwrap(), None);
        assert_eq!(probe_path(&path).unwrap(), Probe::default());
        crate::testing::remove_dir_retry(path.parent().unwrap());
    }
}
