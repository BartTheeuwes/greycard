//! Decoder backends: bytes in, [`RawFrame`] out.
//!
//! The engine never calls a backend's own develop path. A backend's job ends
//! at sensor samples and metadata; everything after that is an engine op with
//! a reference implementation and tests. Keeping the boundary here means a
//! second backend (LibRaw, a vendor SDK, a hand-written DNG reader) is a new
//! module, not a rewrite.

use std::path::Path;

use crate::error::Result;
use crate::raw::{Orientation, RawFrame};

mod buffers;
mod canon_whites;
mod focus;
mod pef;
pub(crate) mod rating;
pub mod rawler_backend;
mod sequence;
mod sony;
mod sparse;
pub mod style;
pub(crate) mod tiff_budget;
mod transparency;
pub mod xmp_crop;

pub(crate) use buffers::{Filled, physical_memory};
pub use buffers::{
    aside, expire as expire_pooled, foreground, reads_aside, release_pooled, reserve,
    set_physical_memory,
};
#[cfg(feature = "testing")]
pub use buffers::{hold_all_but, hold_budget, idle_pooled, pool_idle_buffer, take_in_line};
pub use canon_whites::{canon_whites_of_cr2, canon_whites_of_ctmd};
pub use rating::CameraRating;
pub use sequence::{Bracket, Sequence};

/// One line for the log on the buffers a file's length the readers
/// hold ([`buffers`]): out, pooled, the peak, those the decoder kept,
/// and the waits at the gate since the last line.
pub fn file_buffers_said() -> String {
    buffers::said()
}
pub use rawler_backend::{
    CameraWhite, IndexRead, MosaicRead, Probe, RawMetadata, RawlerDecoder, inside_decoder,
};
pub use style::{
    Adaptive, AdaptiveKind, AdaptiveValue, CameraStyle, DngStart, ExternalJpegStyle,
    FujifilmRawRef, IfdFacts, Maker, MapFacts, dng_facts_stream, exposure_lift_path,
    exposure_lift_stream, focal_length_35mm_path as focal_length_35mm, read_fujifilm_external_jpeg,
    read_fujifilm_external_jpeg_with_ref, read_fujifilm_raw_ref, style_debug_path,
    style_debug_stream,
};
#[cfg(any(test, feature = "testing"))]
pub use style::{LIFT_HEAD_READS, lift_heads_read_under};

pub trait Decoder {
    /// Decode a whole file held in memory.
    fn decode_bytes(&self, bytes: &[u8]) -> Result<RawFrame>;

    /// Decode a file on disk. The default reads it and calls
    /// [`Decoder::decode_bytes`]; backends with a faster path override it.
    fn decode_path(&self, path: &Path) -> Result<RawFrame> {
        let bytes = std::fs::read(path)?;
        self.decode_bytes(&bytes)
    }
}

/// The camera's own JPEG rendering of a file, if it has one, and the
/// orientation to show it in, read without a memory map; see
/// `rawler_backend::preview_path`.
pub fn preview_path(path: impl AsRef<Path>) -> Result<Option<(image::RgbImage, Orientation)>> {
    rawler_backend::preview_path(path.as_ref())
}

/// A standalone JPEG file decoded to RGB alongside its EXIF orientation,
/// for matching against an external camera JPEG beside a raw. When
/// `long_edge` is set and the JPEG exceeds it, downscales in `u8` before
/// returning so full-resolution 40–100 MP exports avoid huge `f32`
/// buffers downstream. Refused, as every picture's decode is
/// ([`crate::picture::picture_decoder`]), where it would hold more than
/// one may take of the machine's memory; a panic in the decoder is this
/// file's error.
pub fn jpeg_preview_path(
    path: impl AsRef<Path>,
    long_edge: Option<u32>,
) -> Result<(image::RgbImage, Orientation)> {
    let path = path.as_ref();
    rawler_backend::guarded(
        || rawler_backend::half_copy_at(path),
        || jpeg_preview(path, long_edge),
    )
}

fn jpeg_preview(path: &Path, long_edge: Option<u32>) -> Result<(image::RgbImage, Orientation)> {
    use image::ImageDecoder;
    let orientation = style::jpeg_orientation_path(path);
    let decoder = crate::picture::picture_decoder(image::ImageReader::with_format(
        std::io::BufReader::new(std::fs::File::open(path)?),
        image::ImageFormat::Jpeg,
    ))?;
    let (w, h) = decoder.dimensions();
    let shrunk = long_edge.filter(|&max| w.max(h) > max);
    match shrunk {
        // The resize's first pass keeps the full width at the new
        // height, in four floats a pixel.
        Some(max) => {
            let rows = (u64::from(h) * u64::from(max)).div_ceil(u64::from(w.max(h)));
            decoder.beside(u64::from(w) * rows * 16)?;
        }
        None => decoder.beside_rgb8()?,
    }
    let mut img = image::DynamicImage::from_decoder(decoder)
        .map_err(|e| crate::error::Error::Decode(e.to_string()))?;
    if let Some(max) = shrunk {
        img = img.resize(max, max, image::imageops::FilterType::Triangle);
    }
    Ok((img.into_rgb8(), orientation))
}

/// [`preview_path`] for a picture made `long_edge` or smaller: a file
/// with several previews gives the smallest that size or past it; see
/// `rawler_backend::preview_path_at_least`.
pub fn preview_path_at_least(
    path: impl AsRef<Path>,
    long_edge: u32,
) -> Result<Option<(image::RgbImage, Orientation)>> {
    rawler_backend::preview_path_at_least(path.as_ref(), long_edge)
}

/// Decode with the default backend.
pub fn decode_path(path: impl AsRef<Path>) -> Result<RawFrame> {
    RawlerDecoder.decode_path(path.as_ref())
}

/// [`decode_path`] with the file's read waiting its turn at the gate:
/// for a pass over a folder's files (the thumbnails' quick develop of a
/// raw with no preview).
pub fn decode_path_in_turn(path: impl AsRef<Path>) -> Result<RawFrame> {
    RawlerDecoder.decode_path_in_turn(path.as_ref())
}

/// The frame and the metadata rawler read beside it, for an output that
/// carries EXIF (see [`crate::exif`] and [`crate::dng`]).
pub fn decode_path_with_metadata(path: impl AsRef<Path>) -> Result<(RawFrame, RawMetadata)> {
    RawlerDecoder.decode_path_with_metadata(path.as_ref())
}

/// The camera as the index names it ([`crate::raw::camera_name`] over
/// the decoder's cleaned make and model) for a model as the file's EXIF
/// spells it, the way Lightroom names a camera: "Canon EOS R6m2" is
/// "Canon EOS R6 Mark II". Case is ignored. None for a model the
/// decoder does not know; see `rawler_backend::cleaned_camera`.
pub fn cleaned_camera(exif_model: &str) -> Option<String> {
    rawler_backend::cleaned_camera(exif_model)
}

/// Every EXIF spelling of a model the decoder knows for a camera as the
/// index names it: the other way of [`cleaned_camera`]. Empty for a
/// camera it does not know.
pub fn exif_models(camera: &str) -> Vec<String> {
    rawler_backend::exif_models(camera)
}

/// Camera, lens, ISO, exposure and date from a raw's metadata,
/// without decoding the samples; see `rawler_backend::probe_path`.
/// A picture's is [`crate::picture::probe_path`].
pub fn probe_path(path: impl AsRef<Path>) -> Result<Probe> {
    rawler_backend::probe_path(path.as_ref())
}

/// A raw's as-shot white and calibrations without its samples, in its
/// turn at the gate; see `rawler_backend::white_path`.
pub fn white_path(path: impl AsRef<Path>) -> Result<CameraWhite> {
    rawler_backend::white_path(path.as_ref())
}

/// [`probe_path`] from the file's head and tail alone, where its format
/// allows; the same answer, a fraction of the bytes read. See
/// `rawler_backend::probe_ends_path`.
pub fn probe_ends_path(path: impl AsRef<Path>) -> Result<Probe> {
    rawler_backend::probe_ends_path(path.as_ref())
}

/// One read of a whole file while a beat is set ([`beating_reads`]).
const BEAT_READ: usize = 256 << 10;

thread_local! {
    /// The beat [`beating_reads`] set on this thread.
    static READ_BEAT: std::cell::RefCell<Option<std::sync::Arc<dyn Fn()>>> =
        const { std::cell::RefCell::new(None) };
}

/// Run `f` with every whole-file read the decoder makes on this thread
/// read a quarter megabyte at a time, `beat` called after each: a raw's
/// fallback when its pieces will not do, a TIFF's the same, a
/// picture's EXIF grown past its head. A job over a slow share is told
/// by it from one that stopped answering. Set for `f` alone, and put
/// back as it was after, a panic too. Only this thread's reads beat: a
/// read `f` hands to another thread does not.
pub fn beating_reads<R>(beat: std::sync::Arc<dyn Fn()>, f: impl FnOnce() -> R) -> R {
    struct Back(Option<std::sync::Arc<dyn Fn()>>);
    impl Drop for Back {
        fn drop(&mut self) {
            let was = self.0.take();
            READ_BEAT.with(|b| *b.borrow_mut() = was);
        }
    }
    let _back = Back(READ_BEAT.with(|b| b.borrow_mut().replace(beat)));
    f()
}

/// The beat [`beating_reads`] set on this thread, if any.
pub(crate) fn read_beat() -> Option<std::sync::Arc<dyn Fn()>> {
    READ_BEAT.with(|b| b.borrow().clone())
}

/// The rest of `r` onto `buf`: a quarter megabyte a read with a beat
/// after each under [`beating_reads`], else in one `read_to_end` as
/// before.
pub(crate) fn read_rest(r: &mut dyn std::io::Read, buf: &mut Vec<u8>) -> std::io::Result<()> {
    match read_beat() {
        Some(beat) => read_onto(r, buf, &*beat),
        None => r.read_to_end(buf).map(|_| ()),
    }
}

/// The whole file at `path`, as [`read_rest`] reads.
/// [`read_file`] once the gate lets a file of its size in
/// ([`buffers`]), and its place there, to be kept while the bytes are.
pub(crate) fn read_file_counted(path: &Path) -> std::io::Result<(Vec<u8>, buffers::Permit)> {
    let size = std::fs::metadata(path)?.len();
    let permit = buffers::global().permit(size);
    rawler_backend::note_whole_read(path);
    Ok((read_file(path)?, permit))
}

pub(crate) fn read_file(path: &Path) -> std::io::Result<Vec<u8>> {
    #[cfg(any(test, feature = "testing"))]
    if let Some(step) = paced(path) {
        let file = std::fs::File::open(path)?;
        let hint = file.metadata().map_or(0, |m| m.len() as usize);
        let mut paced = Paced { file, step };
        return match read_beat() {
            Some(beat) => read_beating(&mut paced, hint, &*beat),
            None => {
                let mut buf = crate::fs::with_room(hint)?;
                std::io::Read::read_to_end(&mut paced, &mut buf)?;
                Ok(buf)
            }
        };
    }
    match read_beat() {
        Some(beat) => {
            let mut file = std::fs::File::open(path)?;
            let hint = file.metadata().map_or(0, |m| m.len() as usize);
            read_beating(&mut file, hint, &*beat)
        }
        None => std::fs::read(path),
    }
}

/// The TIFF at `path` in a buffer of its length, zeros but for its
/// directories and their values ([`sparse::fetch_tiff`]): what its EXIF
/// and its size are read from, some KB of a file that may be a GB of
/// pixels and layers. None for a file that is no classic TIFF, or whose
/// walk left out something a reader may want: it is read whole. The
/// buffer is not pooled: a decode may follow, and would hold it too.
pub(crate) fn tiff_pieces(path: &Path) -> std::io::Result<Option<buffers::Filled>> {
    let file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let mut sparse = sparse::Sparse::unpooled(file, len)?;
    let known =
        matches!(sparse.piece(0, 4), Ok(b"II*\0" | b"MM\0*")) && sparse::fetch_tiff(&mut sparse)?;
    // The walk goes on past a directory that will not read: a share gone
    // is not a TIFF that says nothing.
    if let Some(e) = sparse.take_failed() {
        return Err(e);
    }
    Ok(known.then(|| sparse.into_parts().0))
}

/// A test's slow disk: the whole reads of files under a folder, by
/// [`read_file`], each a quarter megabyte at most and each waiting
/// its step first.
#[cfg(any(test, feature = "testing"))]
static PACED: std::sync::Mutex<Vec<(std::path::PathBuf, std::time::Duration)>> =
    std::sync::Mutex::new(Vec::new());

/// The step of a test's pace over a folder above `path`, if any.
#[cfg(any(test, feature = "testing"))]
fn paced(path: &Path) -> Option<std::time::Duration> {
    let paced = PACED.lock().unwrap_or_else(|e| e.into_inner());
    paced
        .iter()
        .find(|(d, _)| path.starts_with(d))
        .map(|(_, step)| *step)
}

/// Every whole read of a file under `dir` (and under its canonical
/// form) made slow, `step` before each quarter megabyte, until the
/// result is dropped: a disk that is slow but answering, for a test.
#[cfg(any(test, feature = "testing"))]
pub fn pace_whole_reads(dir: &Path, step: std::time::Duration) -> PacedReads {
    let mut dirs = vec![dir.to_path_buf()];
    if let Ok(c) = std::fs::canonicalize(dir)
        && c != dir
    {
        dirs.push(c);
    }
    let mut paced = PACED.lock().unwrap_or_else(|e| e.into_inner());
    paced.extend(dirs.iter().map(|d| (d.clone(), step)));
    PacedReads(dirs)
}

/// A pace on the whole reads under a folder, taken off when dropped.
#[cfg(any(test, feature = "testing"))]
pub struct PacedReads(Vec<std::path::PathBuf>);

#[cfg(any(test, feature = "testing"))]
impl Drop for PacedReads {
    fn drop(&mut self) {
        PACED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|(d, _)| !self.0.contains(d));
    }
}

/// A file read as [`pace_whole_reads`] has it.
#[cfg(any(test, feature = "testing"))]
struct Paced {
    file: std::fs::File,
    step: std::time::Duration,
}

#[cfg(any(test, feature = "testing"))]
impl std::io::Read for Paced {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        std::thread::sleep(self.step);
        let n = buf.len().min(BEAT_READ);
        std::io::Read::read(&mut self.file, &mut buf[..n])
    }
}

/// All of `r`, a quarter megabyte a read, `beat` after each; `hint` is
/// how many bytes to make room for, an error where there is none.
pub fn read_beating(
    r: &mut dyn std::io::Read,
    hint: usize,
    beat: &dyn Fn(),
) -> std::io::Result<Vec<u8>> {
    // Room for the last read's quarter megabyte too, so the last
    // resize does not move it all.
    let mut buf = crate::fs::with_room(hint.saturating_add(BEAT_READ))?;
    read_onto(r, &mut buf, beat)?;
    Ok(buf)
}

/// [`read_beating`] onto the end of `buf`.
fn read_onto(r: &mut dyn std::io::Read, buf: &mut Vec<u8>, beat: &dyn Fn()) -> std::io::Result<()> {
    loop {
        let at = buf.len();
        buf.try_reserve(BEAT_READ)?;
        buf.resize(at + BEAT_READ, 0);
        match r.read(&mut buf[at..]) {
            Ok(0) => {
                buf.truncate(at);
                return Ok(());
            }
            Ok(k) => {
                buf.truncate(at + k);
                beat();
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => buf.truncate(at),
            Err(e) => {
                buf.truncate(at);
                return Err(e);
            }
        }
    }
}

/// [`probe_path`] from the pieces of the file its metadata is in, the
/// same answer for a few hundred KB of a raw, and the bytes read; see
/// `rawler_backend::probe_pieces_counted`.
pub fn probe_pieces_counted(path: impl AsRef<Path>) -> Result<(Probe, u64)> {
    rawler_backend::probe_pieces_counted(path.as_ref())
}

/// What the library's index reads of a raw, its probe, its kind of
/// mosaic, and its maker's style, from the pieces of the file they are
/// in; see `rawler_backend::index_read_path`.
pub fn index_read_path(path: impl AsRef<Path>) -> Result<rawler_backend::IndexRead> {
    rawler_backend::index_read_path(path.as_ref())
}

/// The rating a raw's camera wrote into it, as bytes ([`CameraRating`]),
/// for a reader that has not the index's read of it: from the pieces a
/// metadata read on this thread kept ([`crate::kept`]), and otherwise
/// from the file, its head and the few pieces the rating is in. The
/// packet a JPEG, a TIFF, a PNG, or a JPEG XL picture embeds is read the same way,
/// for the words another program wrote into it and the mark of an export
/// of ours ([`embeds_packet`]). Nothing for
/// any other file, or one that will not open.
pub fn camera_rating_path(path: impl AsRef<Path>) -> CameraRating {
    camera_rating_read(path).unwrap_or_default()
}

/// [`camera_rating_path`], telling a raw that says nothing from one that
/// could not be read at all (gone, a share away, no permission): the
/// error, for a caller that must not take the one for the other.
pub fn camera_rating_read(path: impl AsRef<Path>) -> std::io::Result<CameraRating> {
    let path = path.as_ref();
    if !embeds_packet(path) {
        return Ok(CameraRating::default());
    }
    if let Some(pieces) = crate::kept::kept_raw(path) {
        return Ok(camera_rating_bytes(&pieces));
    }
    crate::kept::note_read(path);
    let file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    if !is_raw_path(path) {
        // A picture: its pieces read as asked, each held no longer than
        // the next, rather than a buffer the file's size behind the
        // memory gate.
        let mut plain = rating::Plain::new(std::io::BufReader::with_capacity(16 * 1024, file), len);
        let found = rating::read(&mut plain);
        return match plain.failed() {
            Some(e) => Err(e),
            None => Ok(found),
        };
    }
    let mut sparse = sparse::Sparse::new(file, len)?;
    sparse.fetch(0, sparse::HEAD)?;
    Ok(rating::read(&mut sparse))
}

/// Whether the file at `path` may embed an XMP packet where
/// [`camera_rating_read`] looks: a raw, a JPEG, a TIFF, a PNG, or a
/// JPEG XL picture. A HEIF's item is not read.
pub fn embeds_packet(path: &Path) -> bool {
    is_raw_path(path)
        || path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
            ["jpg", "jpeg", "tif", "tiff", "png", "jxl"].contains(&e.to_ascii_lowercase().as_str())
        })
}

/// Whether the packet the file at `path` embeds may hold words another
/// program wrote (a title, keywords): a JPEG, a TIFF, a JPEG XL, or a DNG, the files
/// Lightroom saves its metadata into. A camera's own raw keeps a packet
/// for its stars alone, so a reader after words reads none of them.
pub fn may_hold_words(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        ["jpg", "jpeg", "tif", "tiff", "jxl", "dng"].contains(&e.to_ascii_lowercase().as_str())
    })
}

/// [`camera_rating_path`] of a file held in memory, whole or as the
/// pieces a metadata read brought in with zeros between them.
pub fn camera_rating_bytes(bytes: &[u8]) -> CameraRating {
    rating::read(&mut &bytes[..])
}

/// The tag a merge of ours carries, read from the file's first IFD
/// with no decode; `None` for any other file. For a caller that must
/// tell a merge from a camera's frame before it reads further.
pub fn merge_tag_path(path: impl AsRef<Path>) -> Result<Option<crate::merge::Tag>> {
    style::merge_tag_stream(std::io::BufReader::new(std::fs::File::open(path.as_ref())?))
}

/// Whether the file at `path` carries its own render
/// (`RawFrame::own_render`), read from its IFDs with no decode: a
/// phone's DNG. False for any other file, which is not opened, and for
/// one that will not read (said in the log).
pub fn own_render_path(path: impl AsRef<Path>) -> bool {
    dng_start_path(path).own_render
}

/// What the file at `path` says toward a new edit's start
/// ([`DngStart`]): whether it carries its own render, its maker's
/// `BaselineExposure`, and the body it names, read from its IFD 0 with
/// no decode. Nothing for any other file, which is not opened, and for
/// one that will not read (said in the log).
pub fn dng_start_path(path: impl AsRef<Path>) -> DngStart {
    let path = path.as_ref();
    if !may_be_dng(path) {
        return DngStart::default();
    }
    let read = || -> Result<DngStart> {
        style::dng_start_stream(std::io::BufReader::new(std::fs::File::open(path)?))
    };
    read().unwrap_or_else(|e| {
        log::debug!("{}: its start not read: {e}", path.display());
        DngStart::default()
    })
}

/// The camera's frame of a raw: the rectangle of the sensor, in
/// samples, that the photographer framed in camera (an aspect ratio
/// chosen on the body), when the file keeps more of the sensor than
/// that. `None` when the file does not say or the frame is all of it.
/// Read from the maker note with no decode; Olympus and OM System are
/// the makers read.
///
/// As the decode takes it: not where the decoder says it develops
/// another size than the note's valid area ([`Stance::size`]), so what
/// this says and what a develop frames agree. A file whose size the
/// decoder will not say cheaply keeps the note's word; its decode, if
/// it decodes, has the last one.
pub fn camera_frame_path(path: impl AsRef<Path>) -> Result<Option<crate::raw::CameraFrame>> {
    let path = path.as_ref();
    let Some(frame) = rawler_backend::guarded(
        || rawler_backend::half_copy_at(path),
        || style::frame_stream(std::io::BufReader::new(std::fs::File::open(path)?)),
    )?
    else {
        return Ok(None);
    };
    let size = stance_path_unmapped(path).ok().and_then(|s| s.size);
    Ok(frame.develops_at(size).then_some(frame))
}

/// What the camera says of the raw at `path`'s place in a sequence it
/// shot ([`Sequence`]): an Olympus or OM System focus bracket's shot.
/// `None` for any other file. Read from the maker note with no decode.
pub fn sequence_path(path: impl AsRef<Path>) -> Result<Option<Sequence>> {
    let path = path.as_ref();
    if !may_have_sequence(path) {
        return Ok(None);
    }
    rawler_backend::guarded(
        || rawler_backend::half_copy_at(path),
        || sequence::sequence_stream(std::io::BufReader::new(std::fs::File::open(path)?)),
    )
}

/// Whether the raw at `path` was shot with the camera set to bracket its
/// exposures, by its maker note: a Canon CR3's BracketMode, which it
/// writes whatever EXIF's `ExposureMode` says (1, manual, for a bracket
/// shot in manual). `None` for any other file, and a note that does not
/// say. Read from the file's head with no decode.
pub fn exposure_bracket_path(path: impl AsRef<Path>) -> Result<Option<bool>> {
    let path = path.as_ref();
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("cr3"))
    {
        return Ok(None);
    }
    rawler_backend::guarded(
        || rawler_backend::half_copy_at(path),
        || {
            let file = std::fs::File::open(path)?;
            Ok(style::canon_brackets(std::io::BufReader::new(file)))
        },
    )
}

/// The extensions of the raws [`sequence_path`] can find a shot in:
/// Olympus's and OM System's. Another maker read later adds its own.
const SEQUENCE_EXTENSIONS: [&str; 2] = ["orf", "ori"];

/// The extensions of the raws [`camera_frame_path`] can find a frame in:
/// Olympus's and OM System's, and a DNG with a transparency mask (a
/// merged panorama's). Another maker read later adds its own.
const FRAMED_EXTENSIONS: [&str; 3] = ["orf", "ori", "dng"];

/// Whether the file at `path` may decode with a saturation level above
/// its white ([`crate::raw::Levels::saturation`]), by its name alone: a
/// Canon CR3, the one format the table covers. What the keys of the
/// pictures kept of a frame take [`HEADROOM`] in by, since they are made
/// without a decode.
pub fn may_have_headroom(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("cr3"))
}

/// The saturation table's version, for the keys of whatever is kept of
/// a frame [`may_have_headroom`]: raise it when the table or how the
/// develop reads the headroom changes. The pictures, fills, and mask
/// bases kept of every CR3 are then made again (the keys know a file
/// by its name, not its body, so the R6 II's and the R5 II's and every
/// other Canon's alike); those of every other file are found again as
/// they were. The index learns of it through `keys_made_under`, which
/// takes this in: settling then clears the develop key of every row of
/// the library, of every make, not only the CR3s', and each is made
/// again from its sidecar when its folder is next read (an offline
/// root's rows, when it is back).
/// 1: the R6 II, R5 II, R5, R6, and R7 by ISO band, trusted to 0.98
/// of their range (never shipped), 2026-11-17.
/// 2: Canon's R6 II and R5 II, at the ISOs, shutters, and full frame
/// measured blown in every channel and with no capture mode that could
/// move the clip, trusted to 0.955 of their range, 2026-11-17.
/// 3: and the 850D (Rebel T8i, Kiss X10i) first curtain at ISO 200,
/// 2026-11-19.
pub const HEADROOM: &str = "headroom-3";

/// Whether the file at `path` is a DNG, by its name alone: what the
/// keys of the pictures kept of a frame take [`DNG_DECODE`] in by,
/// since they are made without a decode. A GoPro `.GPR` is a DNG under
/// another name, read by the same decoder.
pub fn may_be_dng(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("dng") || e.eq_ignore_ascii_case("gpr"))
}

/// How a DNG's samples are read that no other file's are (its
/// `LinearizationTable`, and the opcodes' repairs on a monochrome
/// plane), for the keys of whatever is kept of a frame [`may_be_dng`]:
/// raise it when that changes, and the pictures, fills, and mask bases
/// kept of every DNG are made again, those of every other file found
/// again as they were. The index learns of it through
/// `keys_made_under`, as of [`HEADROOM`].
/// 1 (`linearization-1`): the table applied at decode, before the
/// levels, 2026-11-19.
/// 2: a monochrome plane's `FixBadPixelsConstant` and
/// `FixBadPixelsList` repaired, before the masks' tap, 2026-11-24.
/// 3: `OpcodeList3`'s gain maps applied after the demosaic, so a
/// file's lens profile vignetting stands down, 2026-12-17; and with the
/// edit's Vignetting Off, both lists' gain maps left out, 2026-12-19,
/// unreleased between the two, so one version.
/// 4: a file's own hue map and look table applied with its own render,
/// before the masks' tap, 2026-12-31.
pub const DNG_DECODE: &str = "dng-decode-4";

/// What [`DNG_DECODE`] was called at each earlier version, 1 first:
/// the names of the fills kept under them, for their removal.
pub const EARLIER_DNG_DECODES: &[&str] = &["linearization-1", "dng-decode-2", "dng-decode-3"];

/// Whether the file at `path` is a Sony ARW, by its name alone: what
/// the keys of the pictures kept of a frame take [`SONY_DECODE`] in by,
/// since they are made without a decode. Every ARW, though only the M
/// and S sizes read otherwise: the size is in the file, not its name.
pub fn may_be_arw(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("arw"))
}

/// How a Sony ARW's samples are read that no other file's are, for the
/// keys of whatever is kept of a frame [`may_be_arw`]: raise it when
/// that changes, and the pictures, fills, and mask bases kept of every
/// ARW are made again, those of every other file found again as they
/// were, as with [`DNG_DECODE`].
/// 1: the camera's gains read from SR2 and taken as the analog balance
/// of an M or S size raw, which rawler hands out balanced, 2026-12-19.
pub const SONY_DECODE: &str = "sony-decode-1";

/// What [`SONY_DECODE`] was called at each earlier version, 1 first:
/// the names of the fills kept under them, for their removal.
pub const EARLIER_SONY_DECODES: &[&str] = &[];

/// Whether the file at `path` is of a kind [`camera_frame_path`] can
/// find a frame in, by its name alone: what spares every other file a
/// read of its head.
pub fn may_have_camera_frame(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| FRAMED_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// Whether the file at `path` is of a kind whose decode can find the
/// camera's own white balance presets ([`crate::raw::CameraWhites`]), by
/// its name alone: what a preset waits for the decode of.
pub fn may_have_camera_whites(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("cr3") || e.eq_ignore_ascii_case("cr2"))
}

/// Whether the file at `path` is of a kind [`sequence_path`] can find a
/// shot in, by its name alone: what spares every other file a read of
/// its head.
pub fn may_have_sequence(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| SEQUENCE_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// Where the camera focused, read from the file's head with no decode,
/// as fractions of the picture its decode cuts to before the file's
/// orientation turns it, with that orientation; `None` when the file
/// does not say, focused by hand, or is of a maker not read, and for
/// anything at `path` that is not a regular file (a FIFO would block
/// the open). Reads the few small pieces of the head it needs and
/// nothing else: a CR3's box headers up to its maker note, a TIFF
/// raw's IFDs and maker note, a RAF's or an RW2's embedded JPEG's EXIF.
/// Canon, Nikon, Sony, Fujifilm, Panasonic, and Olympus and OM System
/// are the makers read.
pub fn focus_point_path(
    path: impl AsRef<Path>,
) -> Result<Option<(crate::raw::FocusPoint, Orientation)>> {
    use std::io::Read;
    let path = path.as_ref();
    let meta = std::fs::metadata(path)?;
    if !meta.is_file() {
        return Ok(None);
    }
    rawler_backend::guarded(
        || rawler_backend::half_copy_at(path),
        || {
            // The head in one read: a CR3's moov (30 to 60 KiB on the
            // bodies seen), and the maker note of every other raw
            // read, lie in it.
            // Only a walk that runs past it reads the file again, a
            // piece at a time.
            let mut file = std::fs::File::open(path)?;
            let mut head = Vec::with_capacity(FOCUS_HEAD as usize);
            (&mut file).take(FOCUS_HEAD).read_to_end(&mut head)?;
            match focus::focus_in_head(head, meta.len()) {
                Some(read) => read,
                None => focus::focus_head(file),
            }
        },
    )
}

/// How much of a file's head [`focus_point_path`] reads at once.
const FOCUS_HEAD: u64 = 128 << 10;

/// [`camera_frame_path`]'s read of a file held in memory, guarded, with
/// no check against the decoder's size: what the fuzz target reads.
/// None where nothing will read.
pub fn camera_frame_bytes(bytes: &[u8]) -> Option<crate::raw::CameraFrame> {
    rawler_backend::guarded(|| None, || style::frame_stream(std::io::Cursor::new(bytes)))
        .ok()
        .flatten()
}

/// [`focus_point_path`] on a file's bytes in memory, unguarded.
pub fn focus_point_bytes(bytes: &[u8]) -> Result<Option<(crate::raw::FocusPoint, Orientation)>> {
    focus::focus_head(std::io::Cursor::new(bytes))
}

/// The lens a Panasonic's or an Olympus's maker note names, read from
/// a raw's bytes in memory, unguarded: what a decode puts into the
/// metadata as `LensModel` where the EXIF and rawler name none.
pub fn maker_note_lens_bytes(bytes: &[u8]) -> Result<Option<String>> {
    style::maker_note_lens_stream(std::io::Cursor::new(bytes))
}

/// The extensions of the raws [`focus_point_path`] can find a point
/// in.
const FOCUS_EXTENSIONS: [&str; 8] = ["cr3", "cr2", "nef", "arw", "raf", "rw2", "orf", "ori"];

/// Whether the file at `path` is of a kind [`focus_point_path`] can
/// find a point in, by its name alone.
pub fn may_have_focus_point(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| FOCUS_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// A raw's kind of mosaic alone, without a sample decoded and without a
/// memory map; `Ok(None)` for a raw that is not a mosaic.
pub fn mosaic_path(path: impl AsRef<Path>) -> Result<Option<crate::raw::Mosaic>> {
    rawler_backend::mosaic_path(path.as_ref())
}

/// The extensions taken for a raw the decoder opens. `ori` is an ORF
/// under another name: the single frame an Olympus or OM System body
/// saves beside a High Res Shot's `.ORF`, which never takes its stem's
/// short names or JPEG ([`always_yields`]). `pef` is Pentax's own
/// raw, `3fr` Hasselblad's, `srw` Samsung's, `gpr` GoPro's (a DNG whose
/// samples are VC-5 coded, [`may_be_dng`]), `crw` the CIFF raw of
/// early Canon bodies. Hasselblad's `fff`, which Phocus writes, is not
/// taken: rawler's 3FR decoder reads it, but picks compressed or not by
/// the body's table rather than by the file, and none has been seen.
/// The order is the one a camera JPEG picks its raw by among raws of
/// one stem (`greycard_library::pairs::raw_rank`).
pub const RAW_EXTENSIONS: [&str; 14] = [
    "cr3", "cr2", "dng", "nef", "arw", "raf", "orf", "rw2", "pef", "3fr", "srw", "gpr", "crw",
    "ori",
];

/// Whether a file's name begins with a dot, as a hidden file's does:
/// macOS's `._NAME` resource forks beside the raws on a share or a
/// card, and `.DS_Store`. A folder's listing passes over them, on any
/// platform, since such files travel with the folder; a file named by
/// hand still opens.
pub fn is_hidden(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|n| n.as_encoded_bytes().starts_with(b"."))
}

/// The extensions of the folders that are another program's picture
/// library: a macOS package, which the Finder shows as one file, full of
/// that program's own pictures (its previews, thumbnails, and smart
/// previews as DNGs, beside the originals it manages). A walk below a
/// root does not go into one: a Lightroom import that added a disk's top
/// folders as roots took an Apple Photos library's derivatives for
/// hundreds of thousands of frames. Apple Photos' library and the one it
/// migrated from, iPhoto's, and Aperture's; Lightroom's previews, smart
/// previews, and helper (`.lrdata`) and its catalog's data
/// (`.lrcat-data`); iMovie's and Final Cut Pro's libraries, with their
/// stills and thumbnails. Not an app or a bundle, which a photographer
/// may name a folder of pictures, nor a Capture One catalog, which may
/// hold originals managed there that are wanted here.
pub const PACKAGE_EXTENSIONS: [&str; 8] = [
    "photoslibrary",
    "migratedphotolibrary",
    "photolibrary",
    "aplibrary",
    "lrdata",
    "lrcat-data",
    "imovielibrary",
    "fcpbundle",
];

/// Whether a folder's name says it is another program's package
/// ([`PACKAGE_EXTENSIONS`]), by its extension in any case and on any
/// platform: such folders reach Linux and Windows on a share or a disk
/// from a Mac. The name alone is asked, so a file of that name says yes
/// too; callers ask it of folders.
pub fn is_package(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| PACKAGE_EXTENSIONS.iter().any(|p| e.eq_ignore_ascii_case(p)))
}

/// Whether a walk below a root passes over this folder, and all under
/// it: one hidden ([`is_hidden`]) or another program's package
/// ([`is_package`]). Every walk that finds frames or folders asks this
/// of the folders it finds, never of the root it was given, so a root
/// that is itself a package is walked.
pub fn is_passed_over(folder: &Path) -> bool {
    is_hidden(folder) || is_package(folder)
}

/// Whether a path relative to a root lies in a package, or is one: a
/// folder or file the walks of that root never reach.
pub fn is_in_package(relative: &Path) -> bool {
    relative.components().any(|c| match c {
        std::path::Component::Normal(name) => is_package(Path::new(name)),
        _ => false,
    })
}

/// Whether a path's extension is one of a raw's.
pub fn is_raw_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| RAW_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// Whether a path's extension is one of a frame's, as the library lists
/// a folder: a raw ([`is_raw_path`]) or a picture
/// ([`crate::picture::is_picture_path`]).
pub fn is_frame_path(path: &Path) -> bool {
    is_raw_path(path) || crate::picture::is_picture_path(path)
}

/// What a raw is to the short-named files of its stem, the other
/// tools' `NAME.xmp` and `NAME.pp3`: whose they are when more than one
/// raw has the stem ([`short_names`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortNames {
    /// No other raw has its stem: they are its own.
    Alone,
    /// It is there, and the others of its stem are its lesser siblings
    /// (an `.ORF`'s `.ORI`): they are its own all the same.
    Owns,
    /// They are never its: it is an `.ORI` ([`always_yields`]), or an
    /// `.ORF` gone from beside its `.ORI`. It takes nothing from them.
    Yields,
    /// Another raw of its stem that is neither (a `.DNG` beside a
    /// `.RAF`): which of the two they are for, the names do not say.
    Shared,
}

/// Whether `other` is `raw`'s lesser sibling: the single frame an
/// Olympus or OM System body saves as `NAME.ORI` beside the High Res
/// Shot it made, `NAME.ORF`. Extensions only, so no answer about whose
/// a short name is: that is [`short_names`]'s, over a real listing.
fn is_lesser_sibling(raw: &Path, other: &Path) -> bool {
    let ext = |p: &Path| {
        p.extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
    };
    ext(raw).as_deref() == Some("orf") && ext(other).as_deref() == Some("ori")
}

/// Whether `raw` yields its stem's short names (`NAME.xmp`,
/// `NAME.pp3`, a Lightroom take, the camera's `NAME.JPG`) whatever is
/// beside it: an `.ORI`, the single frame of a High Res Shot. Its own
/// are its long names alone (`NAME.ORI.xmp`, `NAME.ORI.gcd`). Whether
/// its `.ORF` is there or not never changes this, so nothing it reads
/// or writes moves with the listing. The half of [`short_names`] that
/// needs no listing.
pub fn always_yields(raw: &Path) -> bool {
    raw.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ori"))
}

/// [`ShortNames`] for `raw` among the names in its folder (`names`,
/// file names or paths: what is there, `raw`'s own among them when it
/// is), the stems compared without case as the pairs compare them. The
/// one rule for every reader of a stem's short names: an `.ORI` never
/// owns them; another raw owns them alone, or beside its lesser
/// siblings when it is there itself.
pub fn short_names<P: AsRef<Path>>(raw: &Path, names: impl IntoIterator<Item = P>) -> ShortNames {
    if always_yields(raw) {
        return ShortNames::Yields;
    }
    let (Some(stem), Some(name)) = (raw.file_stem(), raw.file_name()) else {
        return ShortNames::Alone;
    };
    let stem = stem.to_string_lossy().to_lowercase();
    let (mut there, mut lesser, mut rival) = (false, false, false);
    for other in names {
        let other = other.as_ref();
        if other.file_name() == Some(name) {
            there = true;
            continue;
        }
        let same_stem = other
            .file_stem()
            .is_some_and(|s| s.to_string_lossy().to_lowercase() == stem);
        if !same_stem || !is_raw_path(other) {
            continue;
        }
        // An `.ORI` is no rival: it never owns them.
        if is_lesser_sibling(raw, other) {
            lesser = true;
        } else if !always_yields(other) {
            rival = true;
        }
    }
    match (rival, lesser, there) {
        (true, _, _) => ShortNames::Shared,
        (false, false, _) => ShortNames::Alone,
        (false, true, true) => ShortNames::Owns,
        (false, true, false) => ShortNames::Yields,
    }
}

/// Whether `raw` owns its stem's short names among `names` (what is in
/// its folder): [`ShortNames::Alone`] or [`ShortNames::Owns`].
pub fn owns_short_names<P: AsRef<Path>>(raw: &Path, names: impl IntoIterator<Item = P>) -> bool {
    matches!(
        short_names(raw, names),
        ShortNames::Alone | ShortNames::Owns
    )
}

/// [`short_names`] over `raw`'s folder as it is now; [`ShortNames::Alone`]
/// for a folder that will not read.
pub fn short_names_on_disk(raw: &Path) -> ShortNames {
    let names = raw
        .parent()
        .zip(raw.file_name())
        .and_then(|(dir, name)| crate::kept::same_stem_in(dir, name).ok());
    let Some(names) = names else {
        return ShortNames::Alone;
    };
    short_names(raw, names.into_iter().map(std::path::PathBuf::from))
}

/// How a file's frame stands, without decoding a pixel of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stance {
    /// The orientation tag the file carries. What a frame's quarter
    /// turns are measured from: a turn is stored as quarters on top
    /// of this, so the same edit reads the same however a later build
    /// reads the tag.
    pub orientation: Orientation,
    /// The size a develop comes out at *before* the tag turns it;
    /// `None` when the file will not say this cheaply.
    pub size: Option<(u32, u32)>,
    /// The kind of mosaic, read from the same description as the size
    /// (rawler's metadata alone does not carry the pattern); `None`
    /// for a picture, a raw that is not a mosaic, or one that will not
    /// say. What the editor's demosaic menu and a sync's demosaic
    /// check go by before the pixels are read.
    pub mosaic: Option<crate::raw::Mosaic>,
}

impl Stance {
    /// The size the picture is shown at: the frame's own, turned by
    /// the tag and by `turn` quarter turns clockwise on top of it.
    pub fn shown_size(&self, turn: u8) -> Option<(u32, u32)> {
        let o = self.orientation.turned(i32::from(turn % 4));
        self.size.map(|(w, h)| {
            if matches!(
                o,
                Orientation::Transpose
                    | Orientation::Rotate90
                    | Orientation::Transverse
                    | Orientation::Rotate270
            ) {
                (h, w)
            } else {
                (w, h)
            }
        })
    }
}

/// How a file's frame stands, raw or picture: its orientation tag and
/// the size a develop of it comes out at, with no pixel decoded.
///
/// One reader a file, so nothing can disagree with the picture on
/// screen about which way up it is or what shape it is.
pub fn stance_path(path: impl AsRef<Path>) -> Result<Stance> {
    let path = path.as_ref();
    let (orientation, size, mosaic) = if crate::picture::is_picture_path(path) {
        // The picture module's own reader, which is the one that
        // decides which way up the picture is drawn.
        let (orientation, size) = crate::picture::stance_path(path)?;
        (orientation, size, None)
    } else {
        rawler_backend::stance_path(path)?
    };
    Ok(Stance {
        orientation,
        size,
        mosaic,
    })
}

/// A raw's [`probe_path`] and its [`stance_path`] in one read of the
/// file, from the pieces its metadata is in where its format's are
/// known (as the index reads them), else from its ends (a CR3's) or
/// whole, and how many bytes that read; never through a memory map, so a volume that goes
/// away under it is an error and not a SIGBUS. An error when the
/// metadata will not read; a size
/// or mosaic the image will not give is `None` in the stance. A raw's
/// alone: a picture's two readers are its own. See
/// `rawler_backend::probe_and_stance_counted`.
pub fn probe_and_stance_counted(path: impl AsRef<Path>) -> Result<(Probe, Stance, u64)> {
    let (probe, (orientation, size, mosaic), read) =
        rawler_backend::probe_and_stance_counted(path.as_ref())?;
    Ok((
        probe,
        Stance {
            orientation,
            size,
            mosaic,
        },
        read,
    ))
}

/// [`probe_and_stance_counted`], and the file's first bytes as the
/// content hash reads them (64 KB, or all of a shorter file) with the
/// file's length, when the read had them in hand; none when they would
/// cost a read of their own. For a pass that reads each file's stance
/// and then hashes it, as the catalog import does.
pub fn probe_and_stance_head(
    path: impl AsRef<Path>,
) -> Result<(Probe, Stance, u64, Option<rawler_backend::Head>)> {
    let (probe, (orientation, size, mosaic), read, head) =
        rawler_backend::probe_and_stance_head(path.as_ref())?;
    Ok((
        probe,
        Stance {
            orientation,
            size,
            mosaic,
        },
        read,
        head,
    ))
}

/// [`probe_and_stance_counted`] as it read before it read the pieces
/// the metadata is in: a CR3's ends, else the whole file. For a test
/// that the answers are the same.
#[cfg(any(test, feature = "testing"))]
pub fn probe_and_stance_without_pieces(path: impl AsRef<Path>) -> Result<(Probe, Stance, u64)> {
    let (probe, (orientation, size, mosaic), read) =
        rawler_backend::probe_and_stance_without_pieces(path.as_ref())?;
    Ok((
        probe,
        Stance {
            orientation,
            size,
            mosaic,
        },
        read,
    ))
}

/// [`stance_path`] never through a memory map: a raw's from its ends
/// where its format allows, else read whole ([`probe_and_stance_counted`]),
/// a picture's from its own reader. For a pass over many files, the
/// thumbnails' develop and the lightbox's among them, whose volume can go
/// away under a mapping.
pub fn stance_path_unmapped(path: impl AsRef<Path>) -> Result<Stance> {
    let path = path.as_ref();
    if is_raw_path(path) && !crate::picture::is_picture_path(path) {
        return Ok(probe_and_stance_counted(path)?.1);
    }
    stance_path(path)
}

/// A DNG's raw image's width, height, and samples a pixel from its
/// tags alone; see `rawler_backend::dng_shape_path`.
pub fn dng_shape_path(path: impl AsRef<Path>) -> Result<rawler_backend::DngShape> {
    rawler_backend::dng_shape_path(path.as_ref())
}

/// [`dng_shape_path`] of a DNG's bytes, a panic not caught (the fuzz
/// target's).
pub fn dng_shape_from(
    file: impl std::io::Read + std::io::Seek,
) -> Result<rawler_backend::DngShape> {
    rawler_backend::dng_shape_from(file)
}

/// Whether a raw's bytes look half-copied, and in what words; see
/// `rawler_backend::half_copied_bytes`. For the fuzz target.
pub fn half_copied_from(bytes: &[u8]) -> Option<&'static str> {
    rawler_backend::half_copied_bytes(bytes)
}

/// A DNG's preview found in its pieces from `file`, `len` bytes long,
/// and the bytes read; `None` for a file read whole instead. A panic
/// not caught (the fuzz target's); see
/// `rawler_backend::dng_preview_in_pieces_from`.
pub fn dng_preview_in_pieces_from(
    file: impl std::io::Read + std::io::Seek,
    len: u64,
    want: rawler_backend::PreviewSize,
) -> std::io::Result<(Option<rawler_backend::Preview>, u64)> {
    rawler_backend::dng_preview_in_pieces_from(file, len, want)
}

/// The preview a raw's whole bytes give, as the preview read takes it
/// from a file read whole: the one the pieces must match. A panic not
/// caught (the fuzz target's).
pub fn preview_whole_from(
    bytes: &[u8],
    want: rawler_backend::PreviewSize,
) -> Result<Option<(image::RgbImage, Orientation)>> {
    rawler_backend::preview_whole_from(bytes, want)
}

/// [`stance_path_unmapped`] without ever reading a raw whole: from its
/// pieces and its ends alone, an error where those do not say. See
/// `rawler_backend::stance_without_whole_read`.
pub fn stance_without_whole_read(path: impl AsRef<Path>) -> Result<Stance> {
    let path = path.as_ref();
    if is_raw_path(path) && !crate::picture::is_picture_path(path) {
        let (orientation, size, mosaic) = rawler_backend::stance_without_whole_read(path)?;
        return Ok(Stance {
            orientation,
            size,
            mosaic,
        });
    }
    stance_path(path)
}

/// Count from now, on every thread, the raws under `dir` read whole for
/// the frame the user waits on, ahead of the gate: for a test that a read
/// made for every file of a folder
/// ([`probe_and_stance_counted`], [`probe_ends_path`], what the index
/// and the thumbnails read) waits its turn.
pub fn watch_direct_reads_under(dir: &Path) {
    rawler_backend::watch_direct_reads_under(dir)
}

/// How many raws under `dir` were read ahead of the gate since
/// [`watch_direct_reads_under`].
pub fn direct_reads_under(dir: &Path) -> u64 {
    rawler_backend::direct_reads_under(dir)
}

/// How many raws under `dir` were read whole, in turn or not, since
/// [`watch_direct_reads_under`].
pub fn whole_reads_under(dir: &Path) -> u64 {
    rawler_backend::whole_reads_under(dir)
}

/// The orientation tag a file carries, raw or picture, without
/// decoding a pixel of it. A raw's is its probe's, read from the pieces
/// of the file its metadata is in ([`probe_pieces_counted`]) and never
/// mapped: the tag the stance reads, from the same metadata, at a
/// fraction of the bytes, the whole file read only where the pieces do
/// not give it. A picture's, or a file named as neither, is the
/// stance's.
pub fn orientation_path(path: impl AsRef<Path>) -> Result<Orientation> {
    let path = path.as_ref();
    if is_raw_path(path) && !crate::picture::is_picture_path(path) {
        return Ok(probe_pieces_counted(path)?.0.orientation);
    }
    Ok(stance_path(path)?.orientation)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    /// Room for a hint that cannot be had is an error, before a read.
    #[test]
    fn a_hint_there_is_no_room_for_is_an_error() {
        for hint in [usize::MAX, usize::MAX / 2] {
            let read = super::read_beating(&mut &b"abc"[..], hint, &|| panic!("no read"));
            let kind = read.err().map(|e| e.kind());
            assert_eq!(kind, Some(std::io::ErrorKind::OutOfMemory));
        }
        let read = super::read_beating(&mut &b"abc"[..], 0, &|| {}).unwrap();
        assert_eq!(read, b"abc");
    }

    /// A JPEG beside a raw is read as every picture is: one too short a
    /// file for the size its frame claims is refused before its pixels
    /// are set aside, and a panic in the decoder is that file's error.
    #[test]
    fn a_jpeg_beside_a_raw_is_judged_and_guarded() {
        let dir = std::env::temp_dir().join(format!("greycard-ext-jpeg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.jpg");
        image::RgbImage::from_pixel(400, 200, image::Rgb([90, 120, 150]))
            .save(&path)
            .unwrap();
        let (rgb, _) = super::jpeg_preview_path(&path, Some(100)).unwrap();
        assert_eq!(rgb.dimensions(), (100, 50));
        let (rgb, _) = super::jpeg_preview_path(&path, None).unwrap();
        assert_eq!(rgb.dimensions(), (400, 200));

        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        super::rawler_backend::tests::RAWLER_PANICS.set(true);
        let panicked = super::jpeg_preview_path(&path, Some(100));
        super::rawler_backend::tests::RAWLER_PANICS.set(false);
        std::panic::set_hook(hook);
        let why = panicked.expect_err("a panic is an error").to_string();
        assert!(why.contains("gave up"), "{why}");

        let mut bytes = std::fs::read(&path).unwrap();
        let sof = bytes.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
        bytes[sof + 5..sof + 9].copy_from_slice(&[0x1f, 0x40, 0x1f, 0x40]);
        std::fs::write(&path, &bytes).unwrap();
        let why = super::jpeg_preview_path(&path, Some(100))
            .expect_err("8000 by 8000 pixels in a file of a few KB")
            .to_string();
        assert!(why.contains("8000 by 8000"), "{why}");
        crate::testing::remove_dir_retry(&dir);
    }

    /// A stem's short names are a lone raw's, an ORF's over its ORI,
    /// and nobody's between two raws that are not siblings; an ORI's
    /// never, whatever is beside it. Pictures and sidecars claim
    /// nothing.
    #[test]
    fn a_stems_short_names_go_to_the_raw_alone_or_the_greater_sibling() {
        use super::{ShortNames, short_names};
        let of =
            |raw: &str, names: &[&str]| short_names(Path::new(raw), names.iter().map(Path::new));
        let both = ["P1.ORF", "P1.ORI", "P1.JPG", "P1.xmp", "P1.ORF.gcd"];
        assert_eq!(of("P1.ORF", &both), ShortNames::Owns);
        assert_eq!(of("P1.ORI", &both), ShortNames::Yields);
        assert_eq!(of("p1.ori", &["P1.orf"]), ShortNames::Yields, "case aside");
        assert_eq!(
            of("P1.ORI", &["P1.ORI", "P1.JPG", "P1.pp3"]),
            ShortNames::Yields
        );
        assert_eq!(of("P1.ORI", &[] as &[&str]), ShortNames::Yields);
        assert!(super::always_yields(Path::new("x.Ori")));
        assert!(!super::always_yields(Path::new("x.ORF")));
        assert_eq!(of("P1.ORF", &["P1.ORF", "P2.ORI"]), ShortNames::Alone);
        assert_eq!(of("A.RAF", &["A.RAF", "A.DNG"]), ShortNames::Shared);
        assert_eq!(of("A.DNG", &["A.RAF", "A.DNG"]), ShortNames::Shared);
        // An ORF gone from beside its ORI: they are neither's.
        let gone = ["P1.ORI", "P1.xmp", "P1.ORF.gcd"];
        assert_eq!(of("P1.ORF", &gone), ShortNames::Yields);
        assert_eq!(of("P1.ORI", &gone), ShortNames::Yields);
        assert!(!super::owns_short_names(
            Path::new("P1.ORF"),
            gone.iter().map(Path::new)
        ));
        // A lone raw gone keeps its claim, as it always had.
        assert_eq!(of("Q.CR3", &["Q.xmp"]), ShortNames::Alone);
        // A third raw makes the ORF's nobody's; the ORI still yields.
        let three = ["P1.ORF", "P1.ORI", "P1.DNG"];
        assert_eq!(of("P1.ORF", &three), ShortNames::Shared);
        assert_eq!(of("P1.ORI", &three), ShortNames::Yields);
        assert_eq!(of("P1.DNG", &three), ShortNames::Shared);
        // A DNG beside an ORI and no ORF owns them, as on master: the
        // ORI is no rival.
        let dng = ["P1.DNG", "P1.ORI", "P1.xmp"];
        assert_eq!(of("P1.DNG", &dng), ShortNames::Alone);
        assert_eq!(of("P1.ORI", &dng), ShortNames::Yields);
    }

    /// Another program's package is known by its folder's extension, in
    /// any case; a name that only holds one, or ends in another, is not.
    #[test]
    fn a_package_is_known_by_its_extension_in_any_case() {
        for name in [
            "Photos Library.photoslibrary",
            "Photos Library.PhotosLibrary",
            "Lightroom Catalog Previews.lrdata",
            "Lightroom Catalog Smart Previews.LRDATA",
            "Catalog.lrcat-data",
            "Aperture Library.aplibrary",
            "Aperture Library.migratedphotolibrary",
            "iPhoto Library.photolibrary",
            "Movies.imovielibrary",
        ] {
            assert!(super::is_package(&Path::new("/share").join(name)), "{name}");
            assert!(super::is_passed_over(&Path::new("/share").join(name)));
        }
        for name in [
            "photoslibrary",
            "Shoot.lrcat",
            "day",
            "Trip.app",
            "Prints.bundle",
            "Pictures.cocatalog",
        ] {
            assert!(
                !super::is_package(&Path::new("/share").join(name)),
                "{name}"
            );
        }
        assert!(super::is_passed_over(Path::new("/share/.greycard")));
        assert!(super::is_in_package(Path::new(
            "Old/Photos Library.photoslibrary/resources/derivatives"
        )));
        assert!(!super::is_in_package(Path::new("Old/2024/day")));
    }

    /// A dot at the head of a file's name hides it; a dot inside a
    /// name, or a hidden folder above it, does not. Hidden or not, the
    /// extension still says which decoder opens it.
    #[test]
    fn a_hidden_file_is_one_whose_name_begins_with_a_dot() {
        for name in ["._IMG.CR3", ".IMG.CR3", "._IMG.xmp", ".DS_Store"] {
            assert!(
                super::is_hidden(&Path::new("/share/day").join(name)),
                "{name}"
            );
        }
        for p in [
            "/share/day/IMG.CR3",
            "/share/day/a._b.cr3",
            "/share/.day/IMG.CR3",
            "/share/day/IMG.CR3.gcd",
        ] {
            assert!(!super::is_hidden(Path::new(p)), "{p}");
        }
        assert!(super::is_raw_path(Path::new("/share/day/._IMG.CR3")));
        assert!(crate::picture::is_picture_path(Path::new(
            "/share/day/.x.jpg"
        )));
    }

    /// Pentax's `.PEF` is a raw in any case, and an ordinary one: it
    /// owns its stem's short names alone and shares them beside a DNG
    /// of its stem, as a RAF does. Neither its focus point nor its
    /// camera frame is read, so its name spares it those reads.
    #[test]
    fn a_pef_is_a_raw_of_its_own() {
        use super::{ShortNames, short_names};
        for name in ["K1.PEF", "k1.pef", "K1.Pef"] {
            let p = Path::new("/shoot").join(name);
            assert!(super::is_raw_path(&p), "{name}");
            assert!(!super::always_yields(&p), "{name}");
            assert!(!super::may_have_focus_point(&p), "{name}");
            assert!(!super::may_have_camera_frame(&p), "{name}");
        }
        let of = |raw: &str, names: &[&str]| short_names(Path::new(raw), names);
        assert_eq!(
            of("K1.PEF", &["K1.PEF", "K1.JPG", "K1.xmp"]),
            ShortNames::Alone
        );
        assert_eq!(of("K1.PEF", &["K1.PEF", "K1.DNG"]), ShortNames::Shared);
        assert!(!super::is_raw_path(Path::new("/shoot/K1.PEF.xmp")));
    }

    /// Hasselblad's `.3FR` is a raw in any case and an ordinary one, as
    /// a PEF is; a camera JPEG of its stem picks it before a DNG made
    /// from it.
    #[test]
    fn a_3fr_is_a_raw_of_its_own() {
        use super::{ShortNames, short_names};
        for name in ["B0001.3FR", "b0001.3fr", "B0001.3Fr"] {
            let p = Path::new("/shoot").join(name);
            assert!(super::is_raw_path(&p), "{name}");
            assert!(!super::always_yields(&p), "{name}");
            assert!(!super::may_have_focus_point(&p), "{name}");
            assert!(!super::may_have_camera_frame(&p), "{name}");
            assert!(!super::may_have_headroom(&p), "{name}");
            assert!(!super::may_be_dng(&p), "{name}");
        }
        let of = |raw: &str, names: &[&str]| short_names(Path::new(raw), names);
        assert_eq!(
            of("B1.3FR", &["B1.3FR", "B1.JPG", "B1.xmp"]),
            ShortNames::Alone
        );
        assert_eq!(of("B1.3FR", &["B1.3FR", "B1.DNG"]), ShortNames::Shared);
        assert!(!super::is_raw_path(Path::new("/shoot/B1.3FR.xmp")));
        // Hasselblad's other extension is not taken: see the list.
        assert!(!super::is_raw_path(Path::new("/shoot/B1.FFF")));
    }

    /// GoPro's `.GPR` is a raw in any case, and a DNG by its name: its
    /// pictures' keys follow the DNG decode as a `.DNG`'s do.
    #[test]
    fn a_gpr_is_a_raw_and_a_dng() {
        for name in ["GOPR0001.GPR", "gopr0001.gpr", "GOPR0001.Gpr"] {
            let p = Path::new("/shoot").join(name);
            assert!(super::is_raw_path(&p), "{name}");
            assert!(super::may_be_dng(&p), "{name}");
            assert!(!super::always_yields(&p), "{name}");
            assert!(!super::may_have_focus_point(&p), "{name}");
            assert!(!super::may_have_camera_frame(&p), "{name}");
            assert!(!super::may_have_headroom(&p), "{name}");
        }
        assert!(!super::is_raw_path(Path::new("/shoot/GOPR0001.GPR.xmp")));
    }

    /// Sony's `.ARW` is an ARW in any case to the keys, and no other
    /// raw is.
    #[test]
    fn only_an_arw_may_be_an_arw() {
        for name in ["DSC00001.ARW", "dsc00001.arw", "DSC00001.Arw"] {
            let p = Path::new("/shoot").join(name);
            assert!(super::is_raw_path(&p), "{name}");
            assert!(super::may_be_arw(&p), "{name}");
            assert!(!super::may_be_dng(&p), "{name}");
            assert!(!super::may_have_headroom(&p), "{name}");
        }
        for name in [
            "a.DNG",
            "a.CR3",
            "a.NEF",
            "a.RAF",
            "a.SR2",
            "a.ARW.xmp",
            "a.jpg",
            "ARW",
        ] {
            assert!(!super::may_be_arw(Path::new(name)), "{name}");
        }
    }

    /// Canon's `.CRW` is a raw in any case and an ordinary one; a
    /// camera JPEG of its stem picks it before a DNG made from it, and
    /// the `.THM` the camera saves beside it is no raw.
    #[test]
    fn a_crw_is_a_raw_of_its_own() {
        use super::{ShortNames, short_names};
        for name in ["CRW_0099.CRW", "crw_0099.crw", "CRW_0099.Crw"] {
            let p = Path::new("/shoot").join(name);
            assert!(super::is_raw_path(&p), "{name}");
            assert!(!super::always_yields(&p), "{name}");
            assert!(!super::may_have_focus_point(&p), "{name}");
            assert!(!super::may_have_camera_frame(&p), "{name}");
            assert!(!super::may_have_headroom(&p), "{name}");
            assert!(!super::may_be_dng(&p), "{name}");
        }
        let of = |raw: &str, names: &[&str]| short_names(Path::new(raw), names);
        assert_eq!(
            of("C1.CRW", &["C1.CRW", "C1.THM", "C1.xmp"]),
            ShortNames::Alone
        );
        assert_eq!(of("C1.CRW", &["C1.CRW", "C1.DNG"]), ShortNames::Shared);
        assert!(!super::is_raw_path(Path::new("/shoot/C1.CRW.xmp")));
        assert!(!super::is_raw_path(Path::new("/shoot/C1.THM")));
    }

    /// With `GREYCARD_SAMPLES` a folder of raws: every Canon CRW in it
    /// or under it decodes to a sane frame, its preview read or its
    /// lack told without an error, and the index reads its camera. The
    /// public EOS D60 sample at raw.pixls.us is one. Ignored, since it
    /// wants the samples.
    #[test]
    #[ignore = "reads the folder named by GREYCARD_SAMPLES"]
    fn the_samples_crws_decode() {
        let Some(dir) = std::env::var_os("GREYCARD_SAMPLES") else {
            eprintln!("set GREYCARD_SAMPLES to a folder of raws");
            return;
        };
        let mut crws = Vec::new();
        let mut folders = vec![std::path::PathBuf::from(dir)];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).unwrap().flatten() {
                let path = entry.path();
                if super::is_hidden(&path) {
                    continue;
                }
                if path.is_dir() {
                    folders.push(path);
                } else if path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("crw"))
                {
                    crws.push(path);
                }
            }
        }
        crws.sort();
        if crws.is_empty() {
            eprintln!("no CRW under GREYCARD_SAMPLES; nothing decoded");
            return;
        }
        for path in &crws {
            let name = path.display();
            assert!(super::is_raw_path(path), "{name}");
            let frame = super::decode_path(path).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(frame.make, "Canon", "{name}");
            let crop = frame.crop.expect("a CRW's active area");
            assert!(crop.width > crop.height && crop.height > 1000, "{name}");
            let white = frame.levels.white.at(0, 0, 0);
            let black = frame.levels.black.at(0, 0, 0);
            assert!(
                black > 0.0 && black < white / 8.0,
                "{name}: {black} {white}"
            );
            let gains = frame.as_shot_coefficients.expect("as-shot white");
            assert!(gains.iter().all(|g| g.is_finite() && *g > 0.0), "{gains:?}");
            assert!(!frame.calibrations.is_empty(), "{name}");
            let preview = super::preview_path(path).unwrap_or_else(|e| panic!("{name}: {e}"));
            let (probe, ..) = super::index_read_path(path).unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(
                (probe.make.as_str(), probe.model.as_str()),
                ("Canon", frame.model.as_str())
            );
            println!(
                "{name}: {} {}, {}x{} cut to {}x{}, black {black}, white {white}, {:?}, \
                 preview {:?}, taken {:?}",
                frame.make,
                frame.model,
                frame.width,
                frame.height,
                crop.width,
                crop.height,
                frame.orientation,
                preview.map(|(p, o)| (p.width(), p.height(), o)),
                probe.taken,
            );
        }
    }

    /// A merge of ours is told by its tag with no decode; a camera's
    /// frame and a file that is no TIFF have none.
    #[test]
    fn a_merge_is_told_by_its_tag() {
        use crate::merge::testing::{write_dng, write_merged};
        let dir = std::env::temp_dir().join(format!("greycard-merge-tag-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let frame = dir.join("IMG_0.dng");
        write_dng(&frame, vec![1000; 64 * 48], 64, 48, (1, 100), "Bracket");
        let merged = dir.join("IMG_0-HDR.dng");
        write_merged(&frame, &merged);
        let text = dir.join("notes.txt");
        std::fs::write(&text, "not a raw").unwrap();
        let tag = super::merge_tag_path(&merged)
            .unwrap()
            .expect("a merge's tag");
        assert_eq!((tag.kind.as_str(), tag.headroom_stops), ("hdr", 1.0));
        assert_eq!(super::merge_tag_path(&frame).unwrap(), None);
        assert_eq!(super::merge_tag_path(&text).unwrap(), None);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A focus point read refuses what is not a regular file without
    /// opening it: a FIFO named as a raw would block the open for ever.
    #[cfg(unix)]
    #[test]
    fn a_focus_read_opens_no_fifo_or_folder() {
        let dir = std::env::temp_dir().join(format!("greycard-focus-fifo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fifo = dir.join("IMG_0001.CR3");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        if made.is_ok_and(|s| s.success()) {
            assert_eq!(super::focus_point_path(&fifo).unwrap(), None);
        }
        let folder = dir.join("IMG_0002.CR3");
        std::fs::create_dir_all(&folder).unwrap();
        assert_eq!(super::focus_point_path(&folder).unwrap(), None);
        assert!(super::focus_point_path(dir.join("IMG_0003.CR3")).is_err());
        crate::testing::remove_dir_retry(&dir);
    }

    /// With `GREYCARD_SAMPLES` a directory of raws: each file's preview,
    /// its size, orientation and the time to read it, printed.
    #[test]
    #[ignore]
    fn previews_of_the_samples() {
        let Some(dir) = std::env::var_os("GREYCARD_SAMPLES") else {
            return;
        };
        let mut entries: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().collect();
        entries.sort_by_key(|e| e.path());
        for e in entries {
            let path = e.path();
            if !super::is_raw_path(&path) {
                continue;
            }
            // The largest, then the smallest at a grid cell's ask
            // (128 px, five times over) and a view's.
            for edge in [None, Some(640), Some(2048)] {
                let t = std::time::Instant::now();
                let read = match edge {
                    None => super::preview_path(&path),
                    Some(edge) => super::preview_path_at_least(&path, edge),
                };
                match read {
                    Ok(Some((img, o))) => println!(
                        "{} at {edge:?}: {}x{} {:?} in {:.0} ms",
                        path.file_name().unwrap().to_string_lossy(),
                        img.width(),
                        img.height(),
                        o,
                        t.elapsed().as_secs_f64() * 1000.0
                    ),
                    Ok(None) => println!("{}: no preview", path.display()),
                    Err(e) => println!("{}: {e}", path.display()),
                }
            }
        }
    }
}
