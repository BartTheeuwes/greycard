//! The `rawler` backend.
//!
//! Only rawler's decoding is used. Its develop functions (which apply one
//! matrix regardless of illuminant and fold white balance into it) are not.

use std::path::Path;

use ::rawler::decoders::RawDecodeParams;
use ::rawler::rawimage::RawPhotometricInterpretation;
use ::rawler::rawsource::RawSource;
use ::rawler::{CFA, Orientation as RawlerOrientation, RawImage, RawImageData};

/// The EXIF and lens metadata rawler reads alongside the samples. Carried
/// as rawler's own type so it can be written straight back into a DNG; the
/// engine does not interpret it.
pub use ::rawler::decoders::RawMetadata;

use super::Decoder;
use super::buffers::{Filled, Permit, Taken};
use crate::error::{Error, Result};
use crate::raw::{
    BlackDeltas, Calibration, CameraTags, CfaColor, CfaPattern, DngTags, LevelPattern, Levels,
    Mosaic, Orientation, RawFrame, Rect, Samples, SensorLayout, Shot,
};

/// rawler's decoder of `source`, once its directories are judged to
/// ask for no more memory than a real file's do
/// ([`super::tiff_budget`]): rawler reads every value a directory
/// points at, and a damaged one asks for tens of GB.
fn decoder_of(source: &RawSource) -> ::rawler::Result<Box<dyn ::rawler::decoders::Decoder>> {
    super::tiff_budget::judge_bytes(source.buf()).map_err(::rawler::RawlerError::decoder_failed)?;
    ::rawler::get_decoder(source)
}

/// The most pixels a raw is let claim: 2^30, a gigapixel. The largest a
/// camera or a merge writes is about half of it.
const MAX_RAW_PIXELS: u64 = 1 << 30;

/// rawler's `raw_image`, once the size the file claims is believed
/// ([`raw_size_believed`]): rawler sets the whole image aside by its
/// tags before it looks at a sample, dummy read or not, and a failed
/// allocation ends the process where [`guarded`] cannot catch it. Every
/// `raw_image` of ours comes through here.
fn raw_image_of(
    decoder: &dyn ::rawler::decoders::Decoder,
    source: &RawSource,
    params: &RawDecodeParams,
    dummy: bool,
) -> ::rawler::Result<RawImage> {
    raw_size_believed(decoder, source, params, dummy)
        .map_err(::rawler::RawlerError::decoder_failed)?;
    decoder.raw_image(source, params, dummy)
}

/// Whether the size a raw's directory claims for its samples is one to
/// set memory aside for, or why not: read from the directory and by the
/// tags the decoder itself takes it from. One with no size is the
/// decoder's to refuse, a CR3's is read from its boxes
/// ([`cr3_size_believed`]), and a raw whose size is in neither (a CR2,
/// a CRW, an MRW, an IIQ) is let through.
fn raw_size_believed(
    decoder: &dyn ::rawler::decoders::Decoder,
    source: &RawSource,
    params: &RawDecodeParams,
    dummy: bool,
) -> std::result::Result<(), String> {
    use ::rawler::decoders::{FormatHint, WellKnownIFD};
    let hint = decoder.format_hint();
    if hint == FormatHint::CR3 {
        return cr3_size_believed(source);
    }
    let Ok(Some(raw)) = decoder.ifd(source, params, WellKnownIFD::Raw) else {
        return Ok(());
    };
    if hint == FormatHint::DNG {
        dng_raw_believed(&raw, source.buf().len() as u64)?;
        // The masks are read with the samples and not without them.
        return if dummy {
            Ok(())
        } else {
            dng_masks_believed(source)
        };
    }
    match claimed_size(hint, &raw) {
        Some((w, h)) => within_raw_cap(w, h),
        None => Ok(()),
    }
}

/// Whether the images a CR3's boxes describe are each within
/// [`MAX_RAW_PIXELS`], or why not. The boxes are read again, a few KB
/// of the `moov` box, since rawler's decoder does not hand out the size.
fn cr3_size_believed(source: &RawSource) -> std::result::Result<(), String> {
    match ::rawler::formats::bmff::Bmff::new_buf(source.buf()) {
        Ok(bmff) => traks_believed(&bmff.filebox.moov.traks),
        Err(_) => Ok(()),
    }
}

/// [`cr3_size_believed`] of the boxes: each trak's `CMP1`, which rawler
/// takes the raw image's size from.
fn traks_believed(
    traks: &[::rawler::formats::bmff::trak::TrakBox],
) -> std::result::Result<(), String> {
    traks
        .iter()
        .filter_map(|t| t.mdia.minf.stbl.stsd.craw.as_ref()?.cmp1.as_ref())
        .try_for_each(|c| within_raw_cap(c.f_width.into(), c.f_height.into()))
}

/// The width and height the directory of a raw other than a DNG claims,
/// by the tags its format's decoder takes them from.
fn claimed_size(
    hint: ::rawler::decoders::FormatHint,
    raw: &::rawler::formats::tiff::IFD,
) -> Option<(u64, u64)> {
    use ::rawler::decoders::{FormatHint, raf::FujiIFD};
    use ::rawler::tags::TiffCommonTag;
    match hint {
        FormatHint::RW2 => {
            first_of(raw, TiffCommonTag::PanaWidth).zip(first_of(raw, TiffCommonTag::PanaLength))
        }
        FormatHint::RAF => first_of(raw, FujiIFD::RawImageFullWidth)
            .zip(first_of(raw, FujiIFD::RawImageFullHeight)),
        FormatHint::KDC => {
            first_of(raw, TiffCommonTag::KdcWidth).zip(first_of(raw, TiffCommonTag::KdcLength))
        }
        _ => {
            first_of(raw, TiffCommonTag::ImageWidth).zip(first_of(raw, TiffCommonTag::ImageLength))
        }
    }
}

/// The most samples a DNG's raw image is let claim, three a pixel for
/// half [`MAX_RAW_PIXELS`]: a linear one of 536 megapixels, past the
/// 512 Lightroom merges up to.
const MAX_RAW_SAMPLES: u64 = MAX_RAW_PIXELS / 2 * 3;

/// Whether the raw image of a DNG `len` bytes long is one rawler may
/// set memory aside for, or why not: no more than [`MAX_RAW_PIXELS`]
/// and [`MAX_RAW_SAMPLES`] as its buffer holds them, and no more than
/// the file can hold, at the most its compression expands: none for an
/// uncompressed one, 1032 to 1 for Deflate, and 512 pixels a byte for a
/// JPEG, whose compression 7 may be lossy too. JPEG XL and VC-5 have no
/// such bound here; rawler holds the second to one of its own.
fn dng_raw_believed(
    raw: &::rawler::formats::tiff::IFD,
    len: u64,
) -> std::result::Result<(), String> {
    use ::rawler::tags::TiffCommonTag;
    let first = |tag| first_of(raw, tag);
    let Some((held_w, held_h)) = buffer_size(raw) else {
        return Ok(());
    };
    within_raw_cap(held_w, held_h)?;
    let spp = first(TiffCommonTag::SamplesPerPixel).unwrap_or(1);
    if (held_w * held_h).saturating_mul(spp) > MAX_RAW_SAMPLES {
        return Err(format!(
            "{spp} samples a pixel for {held_w} by {held_h} pixels: too many to hold"
        ));
    }
    let pixels = first(TiffCommonTag::ImageWidth).unwrap_or(0)
        * first(TiffCommonTag::ImageLength).unwrap_or(0);
    let bytes = (pixels * spp).saturating_mul(first(TiffCommonTag::BitsPerSample).unwrap_or(1)) / 8;
    let need = match first(TiffCommonTag::Compression).unwrap_or(1) {
        1 => bytes,
        8 => bytes / 1032,
        7 | 0x884c => pixels / 512,
        _ => 0,
    };
    if need > len.saturating_add(PAST_END_SLACK) {
        log::warn!("a DNG of {len} bytes, whose raw image needs at least {need}");
        return Err(RAF_HALF_COPIED.into());
    }
    Ok(())
}

/// Whether the masks rawler reads with a DNG's samples (transparency,
/// `NewSubFileType` 4, and semantic, 65540) are together no more than
/// [`MAX_RAW_PIXELS`], or why not. rawler takes one sample a pixel of
/// each. The directories are read again as rawler read them, since it
/// hands out no mask's; they are judged by then ([`decoder_of`]).
fn dng_masks_believed(source: &RawSource) -> std::result::Result<(), String> {
    use ::rawler::formats::tiff::reader::{GenericTiffReader, TiffReader};
    use ::rawler::tags::TiffCommonTag;
    let tiff =
        GenericTiffReader::new(&mut source.reader(), 0, 0, None, &[]).map_err(|e| e.to_string())?;
    let pixels = tiff
        .find_ifds_with_tag(TiffCommonTag::Compression)
        .into_iter()
        .filter(|ifd| {
            matches!(
                first_of(ifd, TiffCommonTag::NewSubFileType),
                Some(4 | 0x10004)
            )
        })
        .filter_map(buffer_size)
        .fold(0u64, |sum, (w, h)| sum.saturating_add(w.saturating_mul(h)));
    if pixels > MAX_RAW_PIXELS {
        return Err(format!(
            "its masks are too large: over {} megapixels",
            MAX_RAW_PIXELS / 1_000_000
        ));
    }
    Ok(())
}

/// The width and height of the buffer rawler decodes an image into, its
/// tiles counted whole; `None` when the tags do not say, which rawler
/// refuses before it sets any aside.
fn buffer_size(ifd: &::rawler::formats::tiff::IFD) -> Option<(u64, u64)> {
    use ::rawler::tags::TiffCommonTag;
    let first = |tag| first_of(ifd, tag);
    let (w, h) = (
        first(TiffCommonTag::ImageWidth)?,
        first(TiffCommonTag::ImageLength)?,
    );
    if ifd.has_entry(TiffCommonTag::StripOffsets) {
        return Some((w, h));
    }
    let whole = |side: u64, tile: u64| (tile > 0).then(|| side.div_ceil(tile).saturating_mul(tile));
    Some((
        whole(w, first(TiffCommonTag::TileWidth)?)?,
        whole(h, first(TiffCommonTag::TileLength)?)?,
    ))
}

/// A tag's first value, as rawler's decoders take it.
fn first_of(ifd: &::rawler::formats::tiff::IFD, tag: impl ::rawler::tags::TiffTag) -> Option<u64> {
    ifd.get_entry(tag)
        .filter(|e| e.value.count() > 0)
        .map(|e| e.force_usize(0) as u64)
}

/// Why a raw of `w` by `h` pixels is past [`MAX_RAW_PIXELS`], when it is.
fn within_raw_cap(w: u64, h: u64) -> std::result::Result<(), String> {
    if w.saturating_mul(h) > MAX_RAW_PIXELS {
        return Err(format!(
            "a picture of {w} by {h} pixels is more than the {} megapixels one may have",
            MAX_RAW_PIXELS / 1_000_000
        ));
    }
    Ok(())
}

/// rawler's `Unsupported` prints all four of its fields whether or not
/// they have anything in them, so a file that is no camera's raw comes
/// out as `Error: No decoder found, model '', make: '', mode: ''`.
/// Say what happened instead, and name the camera only when there is
/// one to name.
fn decoder_error(e: ::rawler::RawlerError) -> Error {
    if is_nikon_high_efficiency(&e) {
        return Error::Unsupported(NIKON_HE.into());
    }
    let ::rawler::RawlerError::Unsupported {
        what,
        model,
        make,
        mode,
        ..
    } = &e
    else {
        return Error::Decode(e.to_string());
    };
    let camera = camera_of(make, model);
    let camera = camera.trim();
    if camera.is_empty() {
        return Error::Unsupported(
            "no decoder recognized this file: it is not a raw this build reads".into(),
        );
    }
    let mode = if mode.is_empty() {
        String::new()
    } else {
        format!(" in {mode} mode")
    };
    Error::Unsupported(format!("{camera}{mode}: {what}"))
}

/// A camera as an error names it: the make and the model, or the model
/// alone where it already begins with the make ("Hasselblad X2D II
/// 100C", not "Hasselblad Hasselblad X2D II 100C").
fn camera_of(make: &str, model: &str) -> String {
    let (make, model) = (make.trim(), model.trim());
    let says_make = !make.is_empty()
        && model
            .get(..make.len())
            .is_some_and(|m| m.eq_ignore_ascii_case(make));
    if says_make {
        model.to_string()
    } else {
        format!("{make} {model}")
    }
}

/// What rawler says of a body its table of cameras lacks, told by the
/// make and model alone.
const UNKNOWN_CAMERA: &str = "Unknown camera";

/// The decoder's cameras, each model as the file's EXIF spells it
/// beside the name the index gives it, read once from rawler's table
/// of cameras (its aliases among them).
fn camera_names() -> &'static [(String, String)] {
    static NAMES: std::sync::OnceLock<Vec<(String, String)>> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| {
        let mut names: Vec<(String, String)> = ::rawler::global_loader()
            .get_cameras()
            .values()
            .map(|c| {
                (
                    c.model.trim().to_string(),
                    crate::raw::camera_name(&c.clean_make, &c.clean_model),
                )
            })
            .filter(|(m, n)| !m.is_empty() && !n.is_empty())
            .collect();
        names.sort();
        names.dedup();
        names
    })
}

/// A body's names in the decoder's table of cameras: the make as the
/// EXIF spells it and cleaned, and each model the same way, its own
/// first and then the names it is sold under elsewhere.
pub(crate) struct Names {
    pub(crate) make: String,
    pub(crate) clean_make: String,
    pub(crate) models: Vec<(String, String)>,
}

/// Every body in the decoder's table. rawler's `Camera` keeps no
/// aliases (its loader makes each alias a camera of its own), so we
/// read them from the table it is built from, which it publishes.
pub(crate) fn bodies() -> &'static [Names] {
    static BODIES: std::sync::OnceLock<Vec<Names>> = std::sync::OnceLock::new();
    BODIES.get_or_init(|| {
        let table = match ::rawler::decoders::CAMERAS_TOML.parse::<toml::Table>() {
            Ok(t) => t,
            Err(e) => {
                log::warn!("the decoder's table of cameras: {e}");
                return Vec::new();
            }
        };
        let text = |t: &toml::Table, k: &str| {
            t.get(k)
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .unwrap_or_default()
        };
        let cameras = table.get("cameras").and_then(|c| c.as_array());
        cameras
            .into_iter()
            .flatten()
            .filter_map(|c| c.as_table())
            .map(|c| {
                let aliases = c.get("model_aliases").and_then(|a| a.as_array());
                let mut models = vec![(text(c, "model"), text(c, "clean_model"))];
                models.extend(aliases.into_iter().flatten().filter_map(|a| {
                    let a = a.as_array()?;
                    let name = |i: usize| a.get(i)?.as_str().map(|s| s.trim().to_string());
                    Some((name(0)?, name(1)?))
                }));
                Names {
                    make: text(c, "make"),
                    clean_make: text(c, "clean_make"),
                    models,
                }
            })
            .collect()
    })
}

/// A lens's names in the decoder's table: its maker, its model, the two
/// as one, and the name a file's EXIF has for it where the table is
/// keyed by one (empty where it is keyed by an id).
pub(crate) struct LensNames {
    pub(crate) make: String,
    pub(crate) model: String,
    pub(crate) name: String,
    pub(crate) exif: String,
}

/// Every lens in the decoder's table, a lens once for each mount and id
/// it is listed under.
pub(crate) fn lens_names() -> impl Iterator<Item = LensNames> {
    ::rawler::lens::get_lenses().iter().map(|l| LensNames {
        make: l.lens_make.clone(),
        model: l.lens_model.clone(),
        name: l.lens_name.clone(),
        exif: l.identifiers.name.clone().unwrap_or_default(),
    })
}

/// The other names of the body `make` `model`, each spelled either
/// way (as the EXIF has it or cleaned): the names the decoder's table
/// gives the same camera, its own among them when `model` is one of
/// the others, each both as the EXIF spells it and cleaned. Both, so
/// a body named by its EXIF make ("NIKON CORPORATION") fits the same
/// profiles as one named by its clean make: the EXIF model carries the
/// make ("NIKON D800E") where the clean one does not.
///
/// The body's own name in the spelling not given is there too, where
/// the two are different names and not one spaced or cased another way
/// ([`crate::raw::folded_name`]): Adobe names a DC-G9 II's profiles by
/// its EXIF, "Panasonic DC-G9M2". The cleaned one comes with its make,
/// since the EXIF's can be a company's whole name.
///
/// Empty for a body with one name, or one the table does not know.
pub fn other_names(make: &str, model: &str) -> Vec<String> {
    use crate::raw::folded_name;
    let same = |a: &str, b: &str| !b.is_empty() && a.trim().eq_ignore_ascii_case(b);
    let own = |(m, c): &(String, String)| same(model, m) || same(model, c);
    let given = [folded_name(&format!("{make} {model}")), folded_name(model)];
    let mut out = Vec::new();
    for body in bodies() {
        if !(same(make, &body.make) || same(make, &body.clean_make)) || !body.models.iter().any(own)
        {
            continue;
        }
        for names in &body.models {
            let (exif, clean) = names;
            if !own(names) {
                out.extend([exif.clone(), clean.clone()]);
                continue;
            }
            // A name is new when no spelling of the given one, with
            // the make or without, folds to it.
            let new = |n: &str| !given.contains(&folded_name(n));
            if new(exif) && new(&format!("{make} {exif}")) {
                out.push(exif.clone());
            }
            let cleaned = format!("{} {clean}", body.clean_make);
            if !clean.is_empty() && new(&cleaned) {
                out.push(cleaned);
            }
        }
    }
    out.retain(|n| !n.is_empty());
    out.sort();
    out.dedup();
    out
}

/// The camera as the index names it for a model as its EXIF spells it;
/// none for a model the decoder does not know. A model two makers share
/// (none in the table as we read it) takes the first by name.
pub fn cleaned_camera(exif_model: &str) -> Option<String> {
    let model = exif_model.trim();
    camera_names()
        .iter()
        .find(|(m, _)| m.eq_ignore_ascii_case(model))
        .map(|(_, n)| n.clone())
}

/// Every EXIF spelling the decoder knows for a camera as the index
/// names it.
pub fn exif_models(camera: &str) -> Vec<String> {
    let camera = camera.trim();
    let mut out: Vec<String> = camera_names()
        .iter()
        .filter(|(_, n)| n.eq_ignore_ascii_case(camera))
        .map(|(m, _)| m.clone())
        .collect();
    out.dedup();
    out
}

/// What a Nikon High Efficiency raw says in a build without the
/// decoder for it.
const NIKON_HE: &str = "Nikon High Efficiency raw (HE or HE*), not supported in this build";

/// rawler refuses HE and HE* with `NEF compression
/// Some(HighEfficency) is not supported`, or `HighEfficencyStar`, when
/// it has no JPEG XS decoder built in. The text is the only thing that
/// tells this refusal from any other decode failure. The match stops
/// at `HighEffic` so that rawler correcting its spelling keeps it.
fn is_nikon_high_efficiency(e: &::rawler::RawlerError) -> bool {
    matches!(e, ::rawler::RawlerError::DecoderFailed { message, .. }
        if message.starts_with("NEF compression") && message.contains("HighEffic"))
}

/// Every call into rawler goes through here. rawler panics on some
/// damaged files where it should return an error — a CR3 whose tail
/// is zeros, as a copy in progress leaves it, overflows a size in its
/// CTMD reader (dnglab/dnglab#849), and a NEF, RAF or RW2 in the same
/// state runs its bit pump off the end — and a panic on a caller's
/// thread takes the editor with it when the caller is the UI. So the
/// panic is caught here and becomes the file's decode error, the one
/// every caller already handles. `half_copy` says whether the file
/// looks half-copied, and in what words (see [`half_copied`]), to say
/// what went wrong when that is knowable.
pub(crate) fn guarded<T>(
    half_copy: impl FnOnce() -> Option<&'static str>,
    f: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let was = GUARDED.replace(true);
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        #[cfg(test)]
        if tests::RAWLER_PANICS.get() {
            panic!("a test's stand-in for a panic in rawler");
        }
        f()
    }));
    GUARDED.set(was);
    caught.unwrap_or_else(|payload| {
        let message = payload
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "no message".into());
        Err(Error::Decode(match half_copy() {
            Some(why) => format!("{why} (the decoder gave up: {message})"),
            None => format!("the decoder gave up on this file: {message}"),
        }))
    })
}

thread_local! {
    static GUARDED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether this thread is inside a call into rawler, where a panic
/// is caught and becomes an error. For a panic hook: such a panic is
/// a damaged file, not a crash, and the hook can say so.
pub fn inside_decoder() -> bool {
    GUARDED.get()
}

/// How much of a file's end is read to tell a copy in progress.
const TAIL: usize = 64 * 1024;

/// A whole [`TAIL`] of zeros at the end. No raw ends that way: its
/// last bytes are compressed samples, a preview or a maker's records.
/// A CR3 comes closest, with a 77 KiB run of zeros in its CTMD that
/// stops some 24 KiB before the end, which is why this is the whole
/// tail and not a run in it, and not a share of zeros (a CR3's last
/// 64 KiB are 70 to 85% zeros). A copier that sets the length first
/// (Windows' CopyFile, `rsync --preallocate`, some card importers)
/// leaves exactly that until it is done. Zeros only: a preallocated
/// file reads back as zeros whatever wrote it, and nothing leaves a
/// tail of any other one byte.
fn ends_in_zeros(tail: &[u8]) -> bool {
    tail.len() >= TAIL && tail.iter().all(|&b| b == 0)
}

/// What a file that [`ends_in_zeros`] is told with, whether the decoder
/// gave up on it or read it to the end, and an uncompressed RAF whose
/// last cropped row decodes to zeros (see [`judge_rows`]).
const HALF_COPIED: &str = "the file ends in zeros where a finished one has data: \
     it looks half-copied, or still being copied";

/// What a RAF whose header points past its end is told with, and a
/// TIFF-based raw whose directories place its raw data past its end.
const RAF_HALF_COPIED: &str = "the file's header names data past its end: \
     it looks half-copied, or still being copied";

/// A RAF's first bytes.
pub(crate) const RAF_MAGIC: &[u8] = b"FUJIFILMCCD-RAW ";

/// How much of a RAF's head holds its header: the magic, then at
/// 0x54 six big-endian u32s, the offset and length of the preview
/// JPEG, of the metadata, and of the CFA data.
const RAF_HEAD: usize = 0x6C;

/// The big-endian u32 at `at` in `bytes`, widened.
pub(crate) fn be_u32_at(bytes: &[u8], at: usize) -> u64 {
    u64::from(u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()))
}

/// What a RAF's header says of its sections: where the last of them
/// ends, and where the CFA data ends and how long it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RafSections {
    end: u64,
    cfa_end: u64,
    cfa_len: u64,
}

/// A RAF's sections, from its header; `None` when `head` is not a
/// RAF's or is too short to hold the header.
fn raf_sections(head: &[u8]) -> Option<RafSections> {
    if head.len() < RAF_HEAD || !head.starts_with(RAF_MAGIC) {
        return None;
    }
    let section_end = |at: usize| be_u32_at(head, at) + be_u32_at(head, at + 4);
    let cfa_len = be_u32_at(head, 0x68);
    Some(RafSections {
        end: [0x54, 0x5C, 0x64].map(section_end).into_iter().max()?,
        cfa_end: section_end(0x64),
        cfa_len,
    })
}

/// Whether a file of `len` bytes that starts with `head` and ends with
/// `tail` looks half-copied, and the words to say so in, for when the
/// decoder has panicked on it. A RAF is judged by its header and its
/// sensor data: one whose sections run past its end is half-copied,
/// and so is one whose CFA data ends in [`TAIL`] bytes of zeros, as a
/// copier that sets the length first leaves it; one that holds its
/// sections and whose data does not end so is whole whatever follows
/// them (some bodies' files carry a tail of zeros past the CFA data).
/// `data_tail` reads the [`TAIL`] bytes that end at an offset. Every
/// other file, and a RAF whose header cannot be read, is judged by
/// [`ends_in_zeros`].
///
/// The CFA test stays keyed on zeros here, though up front it no
/// longer refuses an uncompressed RAF (see [`refuse_a_half_copy`]):
/// a whole uncompressed X-Trans 5 HR file ends in zeros too, but the
/// decoder reads it without panicking, so a panic on a RAF whose data
/// ends in zeros is far likelier a preallocated copy than a whole
/// file, and the header alone cannot tell that copy from a finished
/// one.
fn half_copied(
    head: &[u8],
    len: u64,
    tail: &[u8],
    data_tail: impl FnOnce(u64) -> Option<Vec<u8>>,
) -> Option<&'static str> {
    match raf_sections(head) {
        Some(raf) if raf.end > len => Some(RAF_HALF_COPIED),
        Some(raf) => (raf.cfa_len >= TAIL as u64
            && data_tail(raf.cfa_end).is_some_and(|t| ends_in_zeros(&t)))
        .then_some(HALF_COPIED),
        None => ends_in_zeros(tail).then_some(HALF_COPIED),
    }
}

/// What the up-front check leaves to the decode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UpFront {
    /// Nothing: the bytes say the file is whole.
    Whole,
    /// An uncompressed RAF whose CFA data ends in zeros, which a whole
    /// one may: [`judge_rows`] decides once it is decoded.
    JudgeRows,
}

/// What rawler's dummy read says of a RAF's CFA data: its size, the
/// bits a sample rawler reports (16 for every RAF, from its camera
/// table), and whether its photosites are staggered (a SuperCCD body,
/// whose data rawler once rotated and now hands out as stored).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RafShape {
    width: usize,
    height: usize,
    bps: usize,
    rotated: bool,
}

/// A RAF's [`RafShape`] from the dummy read, which reads no sample;
/// `None` when the read fails. A body rawler has no table entry for, or
/// marks unsupported, is that error instead: its shape cannot be had
/// however whole the file is.
fn raf_shape(source: &RawSource) -> Result<Option<RafShape>> {
    let Ok(decoder) = decoder_of(source) else {
        return Ok(None);
    };
    decoder.check_supported().map_err(decoder_error)?;
    let Ok(image) = raw_image_of(decoder.as_ref(), source, &RawDecodeParams::default(), true)
    else {
        return Ok(None);
    };
    Ok(Some(RafShape {
        width: image.width,
        height: image.height,
        bps: image.bps,
        rotated: matches!(
            &image.photometric,
            RawPhotometricInterpretation::Cfa(c) if c.layout != ::rawler::cfa::CFALayout::Rectangular
        ),
    }))
}

/// Refuse a file that looks half-copied, before its samples are
/// decoded. rawler reads a file whose last [`TAIL`] bytes are zeros
/// without complaint when its format lets it: an ARW, and a CR3 once
/// dnglab/dnglab#851 is released, decode the zeros past the copied
/// part as samples, and the picture comes out blank below it. The
/// bytes are already in memory (rawler maps the whole file, or was
/// handed it), so this costs no read.
///
/// A RAF is judged by its header and its CFA data, as [`half_copied`]
/// does, with one exception. An uncompressed X-Trans 5 HR file (X-H2,
/// X-T5) stores rows below the active area that the camera writes as
/// zeros, seven of them on the X-H2, 110 KiB, so every whole one ends
/// its CFA data in more than [`TAIL`] bytes of zeros, as a
/// preallocated copy does. So when the CFA data ends in zeros, `shape`
/// (rawler's dummy read, asked for only then) tells the kind: a RAF
/// stored uncompressed and not rotated is left to [`judge_rows`]
/// after the decode. A compressed one keeps the byte rule: rawler
/// decodes its strips on a pool's threads, where a strip of zeros
/// panics outside this thread's guard, and its strips run top to
/// bottom side by side, so a copy cut short zeros the right of the
/// frame, not its last rows. A rotated one keeps it too, since its
/// rows hold zero corners of their own. A RAF is compressed when its
/// CFA data is shorter than `width * height * bps / 8`, rawler's own
/// test. rawler reports 16 bits for every RAF, so only data stored at
/// two bytes a pixel counts as uncompressed here, and a packed 12- or
/// 14-bit file keeps the byte rule, which is the conservative side.
/// `shape`'s error, a body rawler does not support, is given as it is:
/// zeros say nothing of a copy when we cannot tell the kind of RAF.
fn refuse_a_half_copy(
    bytes: &[u8],
    shape: impl FnOnce() -> Result<Option<RafShape>>,
) -> Result<UpFront> {
    let refuse = |why: &str| Err(Error::Decode(why.into()));
    match raf_sections(bytes) {
        Some(raf) if raf.end > bytes.len() as u64 => refuse(RAF_HALF_COPIED),
        Some(raf) => match half_copied_bytes(bytes) {
            None => Ok(UpFront::Whole),
            Some(why) => match shape()? {
                Some(s) if !s.rotated && raf.cfa_len >= (s.width * s.height * s.bps / 8) as u64 => {
                    Ok(UpFront::JudgeRows)
                }
                _ => refuse(why),
            },
        },
        None => match half_copied_bytes(bytes) {
            Some(why) => refuse(why),
            None => Ok(UpFront::Whole),
        },
    }
}

/// How much of a TIFF-based raw's main raw data's end is read to tell
/// it was copied whole: a little, since compressed data ends in data,
/// and a window all zeros only hands the call back to the file's tail.
const RAW_TAIL: usize = 4 * 1024;

/// How far a TIFF-based raw's main raw data may run past the file's
/// end before the file is taken for cut short. rawler reads an ARW's,
/// a PEF's, a CR2's, and others' to the end of the file whatever their
/// byte counts say, so a whole file may claim a little more than it
/// holds.
const PAST_END_SLACK: u64 = 64 * 1024;

/// What a TIFF-based raw's main raw data (see
/// [`super::tiff_budget::raw_data`]) says of a copy, for a file that
/// is no RAF: it runs more than [`PAST_END_SLACK`] past the file's
/// end, so the file was cut short; or its last [`RAW_TAIL`] bytes
/// hold data, so the raw data was copied whole, whatever zeros of the
/// images named after it follow. A Nikon Z6III on firmware 2.01
/// writes a small image of zeros after its raw data, ending the file
/// in more than [`TAIL`] bytes of zeros. `None` when the raw data
/// cannot be found, is shorter than [`RAW_TAIL`], ends in zeros
/// itself, or runs past the end by no more than the slack, and when
/// [`TAIL`] bytes or more follow every image named: the file's own
/// tail then decides, as before. So no
/// file is refused that was not before but one whose data runs well
/// past its end, and data that ends in zeros (a black bottom edge
/// stored uncompressed may) is refused only when the file does too,
/// as it was.
///
/// Two copies cut short that the file's tail used to tell are now
/// let through, with more than [`TAIL`] bytes after the raw data: one
/// cut inside the raw data's last [`RAW_TAIL`] bytes, and one cut
/// after the raw data's end, inside an image named after it (a
/// preview, or the Z6III's zeros) or within [`TAIL`] bytes of the
/// end of the last. The file's tail alone cannot tell either from a
/// Z6III's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RawTail {
    PastEnd,
    Whole,
}

fn raw_tail(len: u64, mut piece: impl FnMut(u64, u64) -> Option<Vec<u8>>) -> Option<RawTail> {
    let raw = super::tiff_budget::raw_data(len, &mut piece)?;
    if raw.end > len {
        return (raw.end - len > PAST_END_SLACK).then_some(RawTail::PastEnd);
    }
    // Zeros past every image the directories name are no image's:
    // the file's tail judges them.
    if raw.bytes < RAW_TAIL as u64 || len.saturating_sub(raw.images_end) >= TAIL as u64 {
        return None;
    }
    let tail = piece(raw.end.checked_sub(RAW_TAIL as u64)?, RAW_TAIL as u64)?;
    tail.iter().any(|&b| b != 0).then_some(RawTail::Whole)
}

/// [`half_copied`] for a file of `len` bytes read through `piece`
/// (the `n` bytes at an offset, or `None`), a TIFF-based raw judged
/// first by its [`raw_tail`].
fn half_copied_in(
    len: u64,
    mut piece: impl FnMut(u64, u64) -> Option<Vec<u8>>,
) -> Option<&'static str> {
    let head = piece(0, len.min(RAF_HEAD as u64))?;
    if raf_sections(&head).is_none() {
        match raw_tail(len, &mut piece) {
            Some(RawTail::PastEnd) => return Some(RAF_HALF_COPIED),
            Some(RawTail::Whole) => return None,
            None => {}
        }
    }
    let tail = piece(len.saturating_sub(TAIL as u64), len.min(TAIL as u64))?;
    half_copied(&head, len, &tail, |end| {
        piece(end.checked_sub(TAIL as u64)?, TAIL as u64)
    })
}

/// The decode's half of [`refuse_a_half_copy`]: refuse a frame left
/// to it whose [`last_row_unwritten`], when every black level is well
/// above zero. Under such a black (some thousand on a 14-bit body,
/// near 256 on a 12-bit one) no sensor reads 0, so zeros are data
/// never written; with a black of 0 a dark frame could read so, and
/// the frame is let through.
fn judge_rows(frame: &RawFrame, up_front: UpFront) -> Result<()> {
    let black_above_zero = frame.levels.black.values.iter().all(|&b| b > 0.0);
    if up_front == UpFront::JudgeRows && black_above_zero && last_row_unwritten(frame) {
        return Err(Error::Decode(HALF_COPIED.into()));
    }
    Ok(())
}

/// Whether the last row inside the frame's crop (the whole frame's
/// last row without one) reads nothing but zeros, across the crop's
/// columns. The samples are the frame's, before the black level is
/// taken off: a RAF's as the file stores them (only a DNG's are mapped
/// through a `LinearizationTable` first). Rows below the crop are not looked at, since a camera
/// may write those as zeros (see [`refuse_a_half_copy`]).
fn last_row_unwritten(frame: &RawFrame) -> bool {
    // `RawFrame::validate` holds the crop inside the frame; the
    // checked subtraction and `get` only keep a bad one from panicking.
    let crop = frame.effective_crop();
    let Some(row) = (crop.y + crop.height).checked_sub(1) else {
        return false;
    };
    let (start, cpp) = (row * frame.width, frame.channels);
    let span = (start + crop.x) * cpp..(start + crop.x + crop.width) * cpp;
    match &frame.samples {
        Samples::U16(v) => v.get(span).is_some_and(|r| r.iter().all(|&s| s == 0)),
        // rawler decodes a RAF to integers; a float frame is held to
        // the same rule should one ever come.
        Samples::F32(v) => v.get(span).is_some_and(|r| r.iter().all(|&s| s == 0.0)),
    }
}

/// [`half_copied_in`] for a file whose bytes are all at hand.
pub(crate) fn half_copied_bytes(bytes: &[u8]) -> Option<&'static str> {
    half_copied_in(bytes.len() as u64, |at, n| {
        super::tiff_budget::slice(bytes, at, n)
    })
}

/// [`half_copied_in`] for the file at `path`, reading its head, its
/// last [`TAIL`] bytes, its directories and the last [`TAIL`] bytes of
/// its raw data, and for a RAF the last [`TAIL`] bytes of its CFA
/// data; `None` when it cannot be read.
pub(crate) fn half_copy_at(path: &Path) -> Option<&'static str> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    half_copied_in(len, |at, n| {
        if at.checked_add(n)? > len {
            return None;
        }
        file.seek(SeekFrom::Start(at)).ok()?;
        let mut bytes = crate::fs::zeroed(usize::try_from(n).ok()?).ok()?;
        file.read_exact(&mut bytes).ok()?;
        Some(bytes)
    })
}

#[derive(Debug, Default, Clone, Copy)]
pub struct RawlerDecoder;

impl Decoder for RawlerDecoder {
    fn decode_bytes(&self, bytes: &[u8]) -> Result<RawFrame> {
        guarded(
            || half_copied_bytes(bytes),
            || Ok(decode_source(&RawSource::new_from_slice(bytes))?.0),
        )
    }

    fn decode_path(&self, path: &Path) -> Result<RawFrame> {
        guarded(
            || half_copy_at(path),
            || Ok(decode_source(&*read_now(path)?)?.0),
        )
    }
}

impl RawlerDecoder {
    /// Decode a file and also return the metadata rawler reads from it, for
    /// passing on to an output that carries EXIF (see [`crate::dng`]).
    pub fn decode_path_with_metadata(&self, path: &Path) -> Result<(RawFrame, RawMetadata)> {
        guarded(|| half_copy_at(path), || decode_source(&*read_now(path)?))
    }

    /// [`Decoder::decode_path`] with the file's read waiting its turn at
    /// the gate (`decode::buffers`): for a pass over every file of a
    /// folder.
    pub fn decode_path_in_turn(&self, path: &Path) -> Result<RawFrame> {
        guarded(
            || half_copy_at(path),
            || Ok(decode_source(&read_whole(path)?.0)?.0),
        )
    }
}

/// The camera's own rendering of a file, when the file carries one: the
/// largest preview JPEG, else the thumbnail, decoded to 8-bit sRGB, in
/// the orientation the camera stored it with, and the orientation to
/// show it in.
///
/// Never through a memory map: the thumbnails and the local previews
/// walk every file of a folder, a share's among them, and a mapped file
/// whose volume goes away faults as a SIGBUS no Rust code catches. A
/// CR3's preview is read as its probe is, from its ends, with the
/// preview's own bytes, which its `moov` box locates; a RAF's is the
/// head through its embedded JPEG, which its header locates; a DNG's
/// its directories and the strips or tiles of the previews it tries
/// ([`dng_preview_in_pieces`]); every other format is read whole into
/// memory. See [`preview_counted`].
pub fn preview_path(path: &Path) -> Result<Option<(image::RgbImage, Orientation)>> {
    preview_counted(path, PreviewSize::Largest).map(|(preview, _)| preview)
}

/// [`preview_path`] for a picture to be made `long_edge` on its long
/// edge or smaller: of a file with several previews, the smallest that
/// size or past it, else the largest ([`PreviewSize::AtLeast`]). A DNG
/// and a PEF have several to pick from; every other format's is
/// `preview_path`'s.
pub fn preview_path_at_least(
    path: &Path,
    long_edge: u32,
) -> Result<Option<(image::RgbImage, Orientation)>> {
    preview_counted(path, PreviewSize::AtLeast(long_edge)).map(|(preview, _)| preview)
}

/// What [`preview_path`] answers.
pub type Preview = Option<(image::RgbImage, Orientation)>;

/// [`preview_path`] and how many bytes of the file it read.
///
/// From the ends only the camera's preview itself is taken: a JPEG the
/// gap left short does not decode, and rawler then falls to the
/// thumbnail, which from the whole file it would not have. So any
/// error, panic, or answer short of the preview from the ends reads the
/// whole file, which gives `preview_path`'s answer as it always did.
fn preview_counted(path: &Path, want: PreviewSize) -> Result<(Preview, u64)> {
    let mut tried = 0;
    // A DNG's is found in its pieces and decoded there whole, the
    // thumbnail too ([`dng_preview_in_pieces`]).
    if is_dng(path) {
        let pieces = std::fs::File::open(path).and_then(|file| {
            let len = file.metadata()?.len();
            dng_preview_in_pieces(file, len, path, want)
        });
        match pieces {
            Ok((Some(found), read)) => return Ok((found, read)),
            Ok((None, read)) => {
                log::debug!(
                    "{}: its preview not told by its pieces; read whole",
                    path.display()
                );
                tried = read;
            }
            // Refused on its directories: the whole file would be too.
            Err(e) if let Some(why) = super::tiff_budget::refused(&e) => {
                return Err(Error::Decode(why));
            }
            Err(e) => log::debug!("{}: its preview's pieces: {e}; read whole", path.display()),
        }
    }
    match read_preview_ends(path) {
        Ok(Some((buf, read))) => {
            let source = buf.source().with_path(path);
            match guarded(|| None, || preview_source(&source, false, want)) {
                Ok(Some(found)) => return Ok((Some(found), read)),
                Ok(None) => log::debug!("{}: no preview from its ends; read whole", path.display()),
                Err(e) => log::debug!(
                    "{}: its preview from its ends: {e}; read whole",
                    path.display()
                ),
            }
            tried = read;
        }
        Ok(None) => {}
        Err(e) => log::debug!("{}: its preview's ends: {e}; read whole", path.display()),
    }
    guarded(
        || half_copy_at(path),
        || {
            let (source, whole) = read_whole(path)?;
            preview_source(&source, true, want).map(|preview| (preview, tried + whole))
        },
    )
}

/// The preview from one source: the camera's preview `want` picks,
/// else, when `thumbnail` says, the thumbnail.
fn preview_source(source: &RawSource, thumbnail: bool, want: PreviewSize) -> Result<Preview> {
    let decoder = decoder_of(source).map_err(decoder_error)?;
    let params = RawDecodeParams::default();
    let thumb = || {
        if !thumbnail_believed(decoder.as_ref(), source) {
            return None;
        }
        decoder
            .thumbnail_image(source, &params)
            .ok()
            .flatten()
            .map(|i| i.to_rgb8())
    };
    // A DNG's previews are ours to pick (`dng_preview`), among the
    // ones rawler's `preview_image` looks at, so a DNG none of whose
    // previews holds up has the thumbnail and not rawler's first.
    let image = if decoder.format_hint() == ::rawler::decoders::FormatHint::DNG {
        dng_preview(decoder.as_ref(), source, want).or_else(|| thumbnail.then(thumb).flatten())
    } else if decoder.format_hint() == ::rawler::decoders::FormatHint::PEF {
        // rawler's is the maker note's; the full one is ours to find.
        let theirs = decoder
            .preview_image(source, &params)
            .ok()
            .flatten()
            .map(|i| i.to_rgb8());
        pef_preview(source.buf(), theirs, want).or_else(|| thumbnail.then(thumb).flatten())
    } else {
        let theirs = if preview_believed(decoder.as_ref(), source) {
            decoder.preview_image(source, &params)
        } else {
            Ok(None)
        };
        match theirs {
            Ok(Some(i)) => Some(i.to_rgb8()),
            _ if thumbnail => thumb(),
            _ => None,
        }
    };
    let Some(image) = image else {
        return Ok(None);
    };
    Ok(Some((image, preview_orientation(decoder.as_ref(), source))))
}

/// The orientation a preview is shown in, as the file's metadata says.
fn preview_orientation(
    decoder: &dyn ::rawler::decoders::Decoder,
    source: &RawSource,
) -> Orientation {
    decoder
        .raw_metadata(source, &RawDecodeParams::default())
        .ok()
        .and_then(|m| m.exif.orientation)
        .and_then(Orientation::from_exif)
        .unwrap_or_default()
}

/// Which of a file's previews a caller wants, where the file has
/// several (a DNG may: a Leica writes a thumbnail first, then the
/// full size, then two between).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewSize {
    /// The largest: a picture looked at whole, or measured.
    Largest,
    /// The smallest whose long edge is this or more, else the largest:
    /// a picture made smaller, which a larger preview only costs.
    AtLeast(u32),
}

/// A JPEG's bytes decoded, when they begin as a JPEG does and its
/// header says the size its tags do: the header is read before a pixel
/// is, so a JPEG of another size costs nothing to pass over, nor one
/// too short for its size ([`crate::picture::jpeg_holds`]). A body
/// damaged past a sound header is no error here: the decoder fills
/// what it cannot read with grey.
fn jpeg_of_size(
    bytes: &[u8],
    size: (u32, u32),
) -> std::result::Result<image::DynamicImage, String> {
    use image::ImageDecoder;
    if !bytes.starts_with(&[0xFF, 0xD8]) {
        return Err("not a JPEG".into());
    }
    let header = image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(bytes))
        .map_err(|e| format!("its JPEG: {e}"))?
        .dimensions();
    if header != size {
        return Err(format!("a JPEG of {header:?}"));
    }
    crate::picture::jpeg_holds(size.0, size.1, bytes.len() as u64).map_err(|e| e.to_string())?;
    image::load_from_memory_with_format(bytes, image::ImageFormat::Jpeg)
        .map_err(|e| format!("its JPEG: {e}"))
}

/// A PEF's preview as `want` picks it among the JPEGs its own TIFF
/// directories hold (`pef::tiff_jpegs`: the full-size one in the
/// third) and `theirs`, rawler's (the maker note's, 720x480 on a K-1),
/// by size as a DNG's are ([`preview_order`]). Ours are only those that
/// fit the raw's sensor and lie as it does (`pef::tiff_jpegs`). One
/// whose header disagrees with its tags or will not read gives way to
/// the next, each tried once; one whose header is sound but whose body
/// is damaged decodes, grey where it is damaged, and is shown, as a
/// DNG's is. `None` when none is left, and [`preview_source`] takes the
/// thumbnail then.
fn pef_preview(
    bytes: &[u8],
    theirs: Option<image::RgbImage>,
    want: PreviewSize,
) -> Option<image::RgbImage> {
    let mut ours = super::pef::tiff_jpegs(bytes, MAX_PREVIEW_PIXELS);
    let mut sizes: Vec<(u32, u32)> = ours.iter().map(|j| (j.width, j.height)).collect();
    sizes.extend(theirs.as_ref().map(|t| t.dimensions()));
    for size in preview_order(sizes, want) {
        if theirs.as_ref().is_some_and(|t| t.dimensions() == size) {
            log::debug!(
                "PEF preview {}x{} (the maker note's) for {want:?}",
                size.0,
                size.1
            );
            return theirs;
        }
        let Some(at) = ours.iter().position(|j| (j.width, j.height) == size) else {
            continue;
        };
        let jpeg = ours.swap_remove(at);
        let bytes = &bytes[jpeg.at as usize..(jpeg.at + jpeg.len) as usize];
        match jpeg_of_size(bytes, size) {
            Ok(decoded) => {
                log::debug!("PEF preview {}x{} for {want:?}", size.0, size.1);
                return Some(decoded.into_rgb8());
            }
            Err(why) => log::debug!("PEF preview {}x{} passed over: {why}", size.0, size.1),
        }
    }
    None
}

/// The most pixels a DNG preview's tags are believed for: past a
/// 200 MP sensor's, so a tag past it is a damaged one.
const MAX_PREVIEW_PIXELS: u64 = 256 << 20;

/// The most DNG previews tried: a camera writes up to four.
const MAX_PREVIEWS: usize = 16;

/// A DNG preview a `SubIFDs` entry describes, by its tags.
struct DngPreview<'a> {
    ifd: &'a ::rawler::formats::tiff::IFD,
    width: u32,
    height: u32,
}

/// The order a DNG's previews are tried in for `want`: the largest
/// first, or the smallest at `AtLeast`'s edge or past it first, then
/// the rest from the largest down. A sort, so the file's order (the
/// thumbnail first, or any other) does not matter.
fn preview_order(mut sizes: Vec<(u32, u32)>, want: PreviewSize) -> Vec<(u32, u32)> {
    let area = |&(w, h): &(u32, u32)| u64::from(w) * u64::from(h);
    sizes.sort_by_key(|s| std::cmp::Reverse(area(s)));
    if let PreviewSize::AtLeast(edge) = want {
        let (mut big, small): (Vec<_>, Vec<_>) =
            sizes.into_iter().partition(|&(w, h)| w.max(h) >= edge);
        big.reverse();
        big.extend(small);
        sizes = big;
    }
    sizes
}

/// A DNG's preview as `want` picks it among the previews its root's
/// `SubIFDs` list, decoded to 8-bit RGB: rawler's `preview_image` takes
/// the first, which is a thumbnail in a file that lists that first.
/// Each candidate's tags and bytes are checked before it is decoded,
/// and one that fails ([`dng_preview_of`]) gives way to the next;
/// `None` when none decodes, and [`preview_source`] takes the root's
/// thumbnail then.
fn dng_preview(
    decoder: &dyn ::rawler::decoders::Decoder,
    source: &RawSource,
    want: PreviewSize,
) -> Option<image::RgbImage> {
    let root = dng_ifd(decoder, source, ::rawler::decoders::WellKnownIFD::Root)?;
    let previews = dng_previews_of(&root);
    dng_attempts(&previews, want)
        .into_iter()
        .find_map(|i| dng_preview_tried(&previews[i], source, want))
}

/// One of a DNG's previews decoded, or `None`, said in the log.
fn dng_preview_tried(
    preview: &DngPreview,
    source: &RawSource,
    want: PreviewSize,
) -> Option<image::RgbImage> {
    match dng_preview_of(preview, source) {
        Ok(rgb) => {
            log::debug!(
                "DNG preview {}x{} for {want:?}",
                preview.width,
                preview.height
            );
            Some(rgb)
        }
        Err(why) => {
            log::debug!(
                "DNG preview {}x{} passed over: {why}",
                preview.width,
                preview.height
            );
            None
        }
    }
}

/// Which of `previews` [`dng_preview`] tries for `want`, by their
/// place in it, in the order it tries them ([`preview_order`]): of two
/// the same size, the one met first.
fn dng_attempts(previews: &[DngPreview], want: PreviewSize) -> Vec<usize> {
    let sizes: Vec<(u32, u32)> = previews.iter().map(|p| (p.width, p.height)).collect();
    let mut left: Vec<usize> = (0..previews.len()).collect();
    let mut tried = Vec::new();
    for size in preview_order(sizes.clone(), want) {
        let Some(at) = left.iter().position(|&i| sizes[i] == size) else {
            break;
        };
        tried.push(left.swap_remove(at));
    }
    tried
}

/// The previews a DNG's root lists in its `SubIFDs`, by their tags:
/// one a strip, the first [`MAX_PREVIEWS`] of them, each of a size to
/// believe.
fn dng_previews_of(root: &::rawler::formats::tiff::IFD) -> Vec<DngPreview<'_>> {
    use ::rawler::tags::TiffCommonTag;
    let u32_of = |ifd: &::rawler::formats::tiff::IFD, tag| {
        ifd.get_entry(tag)
            .and_then(|e| e.value.get_u32(0).ok().flatten())
    };
    // One candidate a strip, and no more than a camera writes: a
    // hostile file's thousand entries at one strip would otherwise be
    // a thousand decodes of it.
    let mut seen = std::collections::HashSet::new();
    root.get_sub_ifd_all(TiffCommonTag::SubIFDs)
        .into_iter()
        .flatten()
        .filter(|ifd| u32_of(ifd, TiffCommonTag::NewSubFileType) == Some(1))
        .filter_map(|ifd| {
            let (width, height) = (
                u32_of(ifd, TiffCommonTag::ImageWidth)?,
                u32_of(ifd, TiffCommonTag::ImageLength)?,
            );
            let pixels = u64::from(width) * u64::from(height);
            (pixels > 0 && pixels <= MAX_PREVIEW_PIXELS).then_some(DngPreview {
                ifd,
                width,
                height,
            })
        })
        .filter(|p| seen.insert(u32_of(p.ifd, TiffCommonTag::StripOffsets)))
        .take(MAX_PREVIEWS)
        .collect()
}

/// One DNG preview decoded, or why not: 8 bits a sample, one or three
/// samples a pixel, its strips inside the file and not empty, and a
/// JPEG's bytes a JPEG of the size its tags say, decoded then; an
/// uncompressed one rawler decodes (as its `preview_image` would), its
/// panic caught as an error.
///
/// Passed over, where rawler would decode one listed first: a JPEG XL
/// preview, a tiled one, one of 9 to 16 bits, and one under the
/// alternate subfile type (0x10001). No camera or converter seen
/// writes one of those as its only preview: they come beside an 8-bit
/// JPEG, which is then taken, and a file with nothing else falls to
/// its thumbnail. A preview missed costs a smaller picture; one
/// misread would cost a wrong one.
fn dng_preview_of(
    preview: &DngPreview,
    source: &RawSource,
) -> std::result::Result<image::RgbImage, String> {
    let DngStrips {
        spp,
        compression,
        offsets,
        counts,
    } = dng_strips(preview, source.buf().len() as u64)?;
    let (w, h) = (preview.width, preview.height);
    if matches!(compression, 6 | 7) {
        let bytes = &source.buf()[offsets[0] as usize..(offsets[0] + counts[0]) as usize];
        // Decoded with the `image` crate rawler's own JPEG strip
        // decoder calls (one version of it in the build), so the
        // pixels are those its `preview_image` gives, without its
        // copy into 16-bit samples and back: a 60 MP preview peaks
        // near a third of the memory. RGB for three samples, grey
        // for one, as rawler takes them.
        let decoded = jpeg_of_size(bytes, (w, h))?;
        return match (decoded, spp) {
            (image::DynamicImage::ImageRgb8(rgb), 3) => Ok(rgb),
            (grey @ image::DynamicImage::ImageLuma8(_), 1) => Ok(grey.to_rgb8()),
            (other, _) => Err(format!("a JPEG of {:?} for {spp} samples", other.color())),
        };
    }
    let samples = match guarded(
        || None,
        || ::rawler::decoders::plain_image_from_ifd(preview.ifd, source).map_err(decoder_error),
    ) {
        Ok(RawImageData::Integer(v)) => v,
        Ok(RawImageData::Float(_)) => return Err("float samples".into()),
        Err(e) => return Err(e.to_string()),
    };
    let pixels = w as usize * h as usize;
    if samples.len() != pixels * spp as usize {
        return Err(format!("{} samples for {w}x{h}", samples.len()));
    }
    let rgb: Vec<u8> = if spp == 3 {
        samples.iter().map(|&s| s as u8).collect()
    } else {
        samples.iter().flat_map(|&s| [s as u8; 3]).collect()
    };
    image::RgbImage::from_raw(w, h, rgb).ok_or_else(|| "no picture".into())
}

/// A DNG preview's strips by its tags, checked as [`dng_preview_of`]
/// takes them; the checks need none of its bytes.
struct DngStrips {
    spp: u64,
    /// 1, or a JPEG's 6 or 7 with one strip.
    compression: u64,
    offsets: Vec<u64>,
    counts: Vec<u64>,
}

/// A TIFF tag's values as numbers, those up to the first that is none.
fn tag_values(ifd: &::rawler::formats::tiff::IFD, tag: ::rawler::tags::TiffCommonTag) -> Vec<u64> {
    ifd.get_entry(tag).map_or(Vec::new(), |e| {
        let v = &e.value;
        (0..v.count())
            .map_while(|i| v.get_u32(i).ok().flatten().map(u64::from))
            .collect()
    })
}

/// [`DngStrips`] of `preview` in a file `len` bytes long, or why it is
/// passed over.
fn dng_strips(preview: &DngPreview, len: u64) -> std::result::Result<DngStrips, String> {
    use ::rawler::tags::TiffCommonTag;
    let values = |tag| tag_values(preview.ifd, tag);
    let spp = values(TiffCommonTag::SamplesPerPixel)
        .first()
        .copied()
        .unwrap_or(1);
    let bits = values(TiffCommonTag::BitsPerSample);
    if !matches!(spp, 1 | 3) || bits.is_empty() || bits.iter().any(|&b| b != 8) {
        return Err(format!("{spp} samples of {bits:?} bits"));
    }
    let compression = values(TiffCommonTag::Compression)
        .first()
        .copied()
        .unwrap_or(1);
    let (offsets, counts) = (
        values(TiffCommonTag::StripOffsets),
        values(TiffCommonTag::StripByteCounts),
    );
    if offsets.is_empty() || offsets.len() != counts.len() {
        return Err(format!(
            "{} strips with {} lengths",
            offsets.len(),
            counts.len()
        ));
    }
    for (&at, &n) in offsets.iter().zip(&counts) {
        if n == 0 || at.checked_add(n).is_none_or(|end| end > len) {
            return Err(format!("a strip of {n} bytes at {at} in a file of {len}"));
        }
    }
    let (w, h) = (preview.width, preview.height);
    match compression {
        // Uncompressed: the strips hold the pixels and no more.
        1 if counts.iter().sum::<u64>() < u64::from(w) * u64::from(h) * spp => {
            Err("strips shorter than the pixels".into())
        }
        // JPEG, the old form's code too: one strip, its header the size.
        1 | 6 | 7 if compression == 1 || offsets.len() == 1 => Ok(DngStrips {
            spp,
            compression,
            offsets,
            counts,
        }),
        c => Err(format!("compression {c} in {} strips", offsets.len())),
    }
}

/// The file's bytes a decode of `preview`'s `strips` reads, as
/// `(offset, length)`: a JPEG's one strip, or each strip of samples.
fn dng_strip_pieces(preview: &DngPreview, strips: &DngStrips) -> Vec<(u64, u64)> {
    use ::rawler::tags::TiffCommonTag;
    let base = u64::from(preview.ifd.base);
    if strips.compression != 1 {
        return vec![(base + strips.offsets[0], strips.counts[0])];
    }
    sample_strip_pieces(
        base,
        &strips.offsets,
        &strips.counts,
        (u64::from(preview.width), u64::from(preview.height)),
        strips.spp * 8,
        tag_values(preview.ifd, TiffCommonTag::RowsPerStrip)
            .first()
            .copied(),
    )
}

/// Strips of uncompressed samples as rawler's `strip_data_with_size`
/// reads them: each from its offset, its count long, or its rows' bytes
/// where its count says fewer.
fn sample_strip_pieces(
    base: u64,
    offsets: &[u64],
    counts: &[u64],
    (width, height): (u64, u64),
    bits_a_pixel: u64,
    rows_per_strip: Option<u64>,
) -> Vec<(u64, u64)> {
    let row = width.saturating_mul(bits_a_pixel).div_ceil(8);
    let per = rows_per_strip.unwrap_or(height).min(height).max(1);
    offsets
        .iter()
        .zip(counts)
        .enumerate()
        .map(|(i, (&at, &n))| {
            let rows = per.min(height.saturating_sub((i as u64).saturating_mul(per)));
            (base.saturating_add(at), n.max(rows.saturating_mul(row)))
        })
        .collect()
}

/// The most strips or tiles of a DNG thumbnail read in pieces: past it,
/// the file is read whole.
const MAX_THUMBNAIL_PIECES: usize = 4096;

/// The most pixels a picture rawler's `dynamic_image_from_ifd` decodes
/// for us (a DNG's root thumbnail, a NEF's root) is believed for: a
/// full-size picture's, where a thumbnail is a few hundred pixels on
/// its edge.
/// Its buffer, at most 3 samples of 4 bytes a pixel, stays under
/// 200 MB.
const MAX_THUMBNAIL_PIXELS: u64 = 16 << 20;

/// Whether rawler's `dynamic_image_from_ifd` may be handed `ifd` of a
/// file `len` bytes long, or why not. rawler sizes its buffer by the
/// tags (`plain_image_from_ifd` through `decode_strips` or
/// `decode_tiles`) before it looks at a byte of the samples, so a
/// damaged width asks for tens of GB, an abort and no error (the
/// weekly fuzz run's, 2026-12-20). Passed over, all of which it fails
/// on anyway after the allocation: a size or sample count missing,
/// samples a pixel neither 1 nor 3, uncompressed samples more than the
/// file holds; and beside those, past [`MAX_THUMBNAIL_PIXELS`] (tiles
/// counted whole, as rawler's buffer holds them).
fn ifd_image_believed(
    ifd: &::rawler::formats::tiff::IFD,
    len: u64,
) -> std::result::Result<(), String> {
    use ::rawler::tags::TiffCommonTag;
    let first = |tag| tag_values(ifd, tag).first().copied();
    let (Some(w), Some(h), Some(spp), Some(bits)) = (
        first(TiffCommonTag::ImageWidth),
        first(TiffCommonTag::ImageLength),
        first(TiffCommonTag::SamplesPerPixel),
        first(TiffCommonTag::BitsPerSample),
    ) else {
        return Err("no size, samples, or bits".into());
    };
    if !matches!(spp, 1 | 3) {
        return Err(format!("{spp} samples a pixel"));
    }
    let tiles = !ifd.has_entry(TiffCommonTag::StripOffsets);
    let (w, h) = if tiles {
        let (Some(tw), Some(th)) = (
            first(TiffCommonTag::TileWidth),
            first(TiffCommonTag::TileLength),
        ) else {
            return Err("tiles of no size".into());
        };
        if tw == 0 || th == 0 {
            return Err("tiles of no size".into());
        }
        (
            w.div_ceil(tw).saturating_mul(tw),
            h.div_ceil(th).saturating_mul(th),
        )
    } else {
        (w, h)
    };
    let pixels = w.saturating_mul(h);
    if pixels == 0 || pixels > MAX_THUMBNAIL_PIXELS {
        return Err(format!("{w}x{h} pixels"));
    }
    let compression = first(TiffCommonTag::Compression).unwrap_or(1);
    let bytes = pixels
        .saturating_mul(spp)
        .saturating_mul(bits.max(1))
        .div_ceil(8);
    if compression == 1 && bytes > len {
        return Err(format!("{bytes} bytes of samples in a file of {len}"));
    }
    Ok(())
}

/// Whether rawler's `thumbnail_image` may be called on `source`: a
/// DNG's is its root decoded when the root is a thumbnail, by
/// [`ifd_image_believed`]; another format's is let through.
///
/// Not judged: a Sinar STI's, its eighth directory decoded alike:
/// rawler's to bound (owed upstream).
fn thumbnail_believed(decoder: &dyn ::rawler::decoders::Decoder, source: &RawSource) -> bool {
    let Some(root) = dng_ifd(decoder, source, ::rawler::decoders::WellKnownIFD::Root) else {
        return true;
    };
    if !is_thumbnail(&root) {
        return true;
    }
    match ifd_image_believed(&root, source.buf().len() as u64) {
        Ok(()) => true,
        Err(why) => {
            log::debug!("DNG thumbnail passed over: {why}");
            false
        }
    }
}

/// Whether rawler's `preview_image` may be called on `source`, of
/// another format than a DNG or a PEF: a NEF's with no JPEG preview
/// decodes its root's samples, by [`ifd_image_believed`]; a NEF's JPEG,
/// read by its length within the file, and another format's preview
/// are let through.
fn preview_believed(decoder: &dyn ::rawler::decoders::Decoder, source: &RawSource) -> bool {
    if decoder.format_hint() != ::rawler::decoders::FormatHint::NEF {
        return true;
    }
    let Some(ifd) = decoder
        .ifd(
            source,
            &RawDecodeParams::default(),
            ::rawler::decoders::WellKnownIFD::Preview,
        )
        .ok()
        .flatten()
    else {
        return true;
    };
    // rawler's pick of a JPEG: a reduced picture with a JPEG's length.
    if is_thumbnail(&ifd) && ifd.has_entry(::rawler::tags::ExifTag::JPEGInterchangeFormatLength) {
        return true;
    }
    match ifd_image_believed(&ifd, source.buf().len() as u64) {
        Ok(()) => true,
        Err(why) => {
            log::debug!("NEF preview passed over: {why}");
            false
        }
    }
}

/// Whether a directory is a reduced picture (`NewSubFileType` 1), as
/// rawler asks of a DNG's root and a NEF's JPEG.
fn is_thumbnail(root: &::rawler::formats::tiff::IFD) -> bool {
    root.get_entry(::rawler::tags::TiffCommonTag::NewSubFileType)
        .map(|e| e.force_u16(0))
        == Some(1)
}

/// The file's bytes rawler's `thumbnail_image` reads of a DNG whose
/// root is `root`: the root's strips or tiles when the root is a
/// thumbnail rawler is let decode ([`ifd_image_believed`] in a file
/// `len` bytes long), else none. `None` for more than
/// [`MAX_THUMBNAIL_PIECES`].
fn dng_thumbnail_pieces(root: &::rawler::formats::tiff::IFD, len: u64) -> Option<Vec<(u64, u64)>> {
    use ::rawler::tags::TiffCommonTag;
    if !is_thumbnail(root) || ifd_image_believed(root, len).is_err() {
        return Some(Vec::new());
    }
    let values = |tag| tag_values(root, tag);
    let first = |tag| values(tag).first().copied();
    let strips = root.get_entry(TiffCommonTag::StripOffsets).is_some();
    let (offsets, counts) = if strips {
        (
            values(TiffCommonTag::StripOffsets),
            values(TiffCommonTag::StripByteCounts),
        )
    } else {
        (
            values(TiffCommonTag::TileOffsets),
            values(TiffCommonTag::TileByteCounts),
        )
    };
    if offsets.len() > MAX_THUMBNAIL_PIECES {
        return None;
    }
    let base = u64::from(root.base);
    if strips && first(TiffCommonTag::Compression).unwrap_or(1) == 1 {
        let (w, h) = (
            first(TiffCommonTag::ImageWidth).unwrap_or(0),
            first(TiffCommonTag::ImageLength).unwrap_or(0),
        );
        // Rawler sizes a strip by the tag's bits, but no decompressor
        // of its takes samples past 32 bits: such a thumbnail fails
        // whatever its bytes, so 32 bits a sample read is enough.
        let bits = first(TiffCommonTag::BitsPerSample).unwrap_or(32).min(32);
        let spp = first(TiffCommonTag::SamplesPerPixel).unwrap_or(1);
        return Some(sample_strip_pieces(
            base,
            &offsets,
            &counts,
            (w, h),
            spp.saturating_mul(bits),
            first(TiffCommonTag::RowsPerStrip),
        ));
    }
    Some(
        offsets
            .iter()
            .zip(&counts)
            .map(|(&at, &n)| (base.saturating_add(at), n))
            .collect(),
    )
}

/// What a DNG's directories say is to be read for its preview.
struct DngPlan {
    /// The previews' sizes as [`dng_previews_of`] lists them. The file
    /// is read once, but a preview's strips may fill blocks the
    /// directories were parsed from as zeros (a value the walk left
    /// out); a later parse that lists other previews is not the plan's,
    /// and the file is read whole.
    sizes: Vec<(u32, u32)>,
    /// Of those, the ones [`dng_preview`] tries, by their place in the
    /// list and in its order, each with the pieces its decode reads:
    /// none for one passed over on its tags alone ([`dng_strips`]).
    tries: Vec<(usize, Vec<(u64, u64)>)>,
    /// The pieces of the root's thumbnail ([`dng_thumbnail_pieces`]).
    thumbnail: Vec<(u64, u64)>,
}

/// [`DngPlan`] from the directories `source` holds; `None` for a file
/// rawler takes for no DNG, or a thumbnail of too many pieces.
fn dng_plan(source: &RawSource, want: PreviewSize) -> Option<DngPlan> {
    let decoder = decoder_of(source).ok()?;
    let root = dng_ifd(
        decoder.as_ref(),
        source,
        ::rawler::decoders::WellKnownIFD::Root,
    )?;
    let previews = dng_previews_of(&root);
    let len = source.buf().len() as u64;
    let tries = dng_attempts(&previews, want)
        .into_iter()
        .map(|i| {
            let preview = &previews[i];
            let pieces = dng_strips(preview, len)
                .map_or_else(|_| Vec::new(), |s| dng_strip_pieces(preview, &s));
            (i, pieces)
        })
        .collect();
    Some(DngPlan {
        sizes: previews.iter().map(|p| (p.width, p.height)).collect(),
        tries,
        thumbnail: dng_thumbnail_pieces(&root, len)?,
    })
}

/// [`dng_preview_in_pieces`] of a reader with no path, for the fuzz
/// target.
pub fn dng_preview_in_pieces_from(
    file: impl std::io::Read + std::io::Seek,
    len: u64,
    want: PreviewSize,
) -> std::io::Result<(Option<Preview>, u64)> {
    dng_preview_in_pieces(file, len, Path::new("fuzz.dng"), want)
}

/// [`preview_source`] of whole bytes, as a file read whole gives it:
/// what [`dng_preview_in_pieces_from`] must match.
pub fn preview_whole_from(bytes: &[u8], want: PreviewSize) -> Result<Preview> {
    preview_source(&RawSource::new_from_slice(bytes), true, want)
}

/// What one look at a DNG's pieces found.
enum DngStep {
    /// The picture, and the orientation to show it in.
    Found(image::RgbImage, Orientation),
    /// Not this one: the next.
    Passed,
    /// The directories parse otherwise than they did for the plan, the
    /// strips read since having filled some of them: read whole.
    Changed,
}

/// The preview of `plan`'s at `at` in its list, or the thumbnail for
/// `None`, decoded from `source` as [`preview_source`] decodes it.
fn dng_step(source: &RawSource, want: PreviewSize, plan: &DngPlan, at: Option<usize>) -> DngStep {
    let Ok(decoder) = decoder_of(source) else {
        return DngStep::Changed;
    };
    let Some(root) = dng_ifd(
        decoder.as_ref(),
        source,
        ::rawler::decoders::WellKnownIFD::Root,
    ) else {
        return DngStep::Changed;
    };
    let previews = dng_previews_of(&root);
    if !previews
        .iter()
        .map(|p| (p.width, p.height))
        .eq(plan.sizes.iter().copied())
    {
        return DngStep::Changed;
    }
    let image = match at {
        Some(i) => dng_preview_tried(&previews[i], source, want),
        None if !thumbnail_believed(decoder.as_ref(), source) => None,
        None => decoder
            .thumbnail_image(source, &RawDecodeParams::default())
            .ok()
            .flatten()
            .map(|i| i.to_rgb8()),
    };
    match image {
        Some(rgb) => DngStep::Found(rgb, preview_orientation(decoder.as_ref(), source)),
        None => DngStep::Passed,
    }
}

/// A DNG's preview, [`preview_source`]'s answer from the whole file,
/// read in pieces: its directories as the index reads them
/// ([`super::sparse::fetch_tiff`]), then each preview [`dng_preview`]
/// would try, in its order, its strips alone read before it is
/// decoded, until one decodes; else the root's thumbnail, its strips or
/// tiles alone read. A scanner's DNG of 375 MB with a 256-pixel
/// thumbnail costs some hundred KB so.
///
/// `None` with the bytes read where the pieces cannot tell: a head no
/// TIFF's, a walk that left out something rawler reads
/// ([`super::sparse::Walked::complete`]), a file rawler takes for no
/// DNG, a panic, or directories that parse otherwise once strips are
/// read ([`DngPlan::sizes`]); the file is read whole then.
fn dng_preview_in_pieces<R: std::io::Read + std::io::Seek>(
    file: R,
    len: u64,
    path: &Path,
    want: PreviewSize,
) -> std::io::Result<(Option<Preview>, u64)> {
    let mut sparse = super::sparse::Sparse::new(file, len)?;
    let complete = super::sparse::fetch_tiff(&mut sparse)?;
    // Judged on the pieces it reads, as the whole file would be, so the
    // pieces never answer where the whole file is refused.
    super::tiff_budget::judge_sparse(&mut sparse)?;
    if let Some(e) = sparse.take_failed() {
        return Err(e);
    }
    if !complete {
        return Ok((None, sparse.read_so_far()));
    }
    let plan = sparse.with_source(path, |source| {
        guarded(|| None, || Ok(dng_plan(source, want)))
            .ok()
            .flatten()
    });
    let Some(plan) = plan else {
        return Ok((None, sparse.read_so_far()));
    };
    let steps = plan
        .tries
        .iter()
        .map(|(i, pieces)| (Some(*i), pieces))
        .chain(std::iter::once((None, &plan.thumbnail)));
    for (at, pieces) in steps {
        // Passed over on its tags, which the whole file's read says too.
        if at.is_some() && pieces.is_empty() {
            continue;
        }
        sparse.fetch_all(pieces)?;
        let step = sparse.with_source(path, |source| {
            guarded(|| None, || Ok(dng_step(source, want, &plan, at)))
        });
        match step {
            Ok(DngStep::Found(rgb, orientation)) => {
                return Ok((Some(Some((rgb, orientation))), sparse.read_so_far()));
            }
            Ok(DngStep::Passed) => {}
            Ok(DngStep::Changed) | Err(_) => return Ok((None, sparse.read_so_far())),
        }
    }
    // Neither a preview nor a thumbnail, as the whole file would say.
    Ok((Some(None), sparse.read_so_far()))
}

/// The bytes of the file at `path` its preview is read from, in a
/// buffer of its length, the gap zeroed, and how many were read; `None`
/// for a format read whole. A CR3's are its ends as [`cr3_ends`] reads
/// them and the preview's sample, a RAF's its head through its JPEG,
/// a 3FR's its directories ([`super::sparse::fetch_metadata`]) and the
/// JPEG in IFD0's strip: 3 MB of a 100-megapixel body's 213 MB.
fn read_preview_ends(path: &Path) -> std::io::Result<Option<(Filled, u64)>> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    match ext.as_deref() {
        Some("cr3") => {
            let Some(head) = cr3_head(&mut file, len)? else {
                return Ok(None);
            };
            let Some((mut buf, read)) = read_ends_of(&mut file, len, head, CR3_TAIL)? else {
                return Ok(None);
            };
            let Some((at, size)) = cr3_preview_at(buf.as_slice()) else {
                return Ok(None);
            };
            if at.checked_add(size).is_none_or(|end| end > len) {
                return Ok(None);
            }
            // The part of the sample not read already: the preview
            // sits past the head, and ahead of the tail but in a small
            // file.
            let (from, to) = (at.max(head), (at + size).min(len - CR3_TAIL));
            if from < to {
                use std::io::{Read, Seek, SeekFrom};
                file.seek(SeekFrom::Start(from))?;
                file.read_exact(buf.write(from as usize..to as usize))?;
            }
            Ok(Some((buf.into_filled(), read + to.saturating_sub(from))))
        }
        Some("raf") => {
            let Some(end) = raf_jpeg_end(&mut file, len)? else {
                return Ok(None);
            };
            Ok(read_ends_of(&mut file, len, end, 0)?.map(|(buf, read)| (buf.into_filled(), read)))
        }
        Some("3fr") => {
            let mut sparse = super::sparse::Sparse::new(file, len)?;
            if !super::sparse::fetch_metadata(&mut sparse)? {
                return Ok(None);
            }
            let Some((at, size)) = super::sparse::ifd0_strip(&mut sparse)? else {
                return Ok(None);
            };
            sparse.fetch(at, size)?;
            Ok(Some(sparse.into_parts()))
        }
        _ => Ok(None),
    }
}

/// Where a CR3's preview sample lies, as rawler's `preview_image` finds
/// it: the trak its `CCTP` names for the big preview, else the first,
/// and that trak's first sample, from the `moov` box in `buf`. `None`
/// when the boxes will not parse or say; a panic in rawler's parse is
/// the same `None`, caught as [`guarded`] catches one, so the panic hook
/// takes it for a damaged file and not a crash.
fn cr3_preview_at(buf: &[u8]) -> Option<(u64, u64)> {
    guarded(|| None, || Ok(cr3_preview_parse(buf)))
        .ok()
        .flatten()
}

/// [`cr3_preview_at`] unguarded.
fn cr3_preview_parse(buf: &[u8]) -> Option<(u64, u64)> {
    /// rawler's `Cr3ImageType::PreviewBig`.
    const PREVIEW_BIG: u64 = 2;
    let bmff = ::rawler::formats::bmff::Bmff::new_buf(buf).ok()?;
    let moov = &bmff.filebox.moov;
    let trak = moov
        .cr3desc
        .as_ref()
        .and_then(|d| {
            d.cctp
                .ccdts
                .iter()
                .find(|c| c.image_type == PREVIEW_BIG)
                .map(|c| (c.trak_index as usize).saturating_sub(1))
        })
        .unwrap_or(0);
    let stbl = &moov.traks.get(trak)?.mdia.minf.stbl;
    if stbl.stsz.sample_count == 0 {
        return None;
    }
    let (at, size) = stbl.get_sample_offset(1)?;
    Some((at as u64, size as u64))
}

/// Where a RAF's embedded JPEG ends, by the offset and the length its
/// header gives, as rawler reads them for the preview: what is read of
/// a RAF for it. Past [`raf_head`], so the probe's metadata is in it.
/// `None` for a file not laid out so.
fn raf_jpeg_end(
    file: &mut (impl std::io::Read + std::io::Seek),
    len: u64,
) -> std::io::Result<Option<u64>> {
    use std::io::SeekFrom;
    // The JPEG's offset and then its length, big-endian, at 84.
    const JPEG_AT: usize = 84;
    let Some(head) = raf_head(file, len)? else {
        return Ok(None);
    };
    let mut header = [0u8; JPEG_AT + 8];
    file.seek(SeekFrom::Start(0))?;
    file.read_exact(&mut header)?;
    let end = be_u32_at(&header, JPEG_AT) + be_u32_at(&header, JPEG_AT + 4);
    Ok(Some(end).filter(|&end| end >= head && end <= len))
}

/// Samples and metadata from one source; the frame takes what it keeps
/// of the metadata (the shot).
fn decode_source(source: &RawSource) -> Result<(RawFrame, RawMetadata)> {
    // Every file is judged by its bytes before rawler reads it, as it
    // always was; only a RAF whose CFA data ends in zeros has rawler
    // look at it first, through a dummy read of its own.
    let up_front = refuse_a_half_copy(source.buf(), || raf_shape(source))?;
    let decoder = decoder_of(source).map_err(decoder_error)?;
    let params = RawDecodeParams::default();
    let mut image =
        raw_image_of(decoder.as_ref(), source, &params, false).map_err(decoder_error)?;
    with_camera_balance(decoder.format_hint(), &mut image, source.buf());
    let metadata = metadata_of(decoder.as_ref(), source, &params).map_err(decoder_error)?;
    let active_area = image.active_area.map(|r| Rect {
        x: r.p.x,
        y: r.p.y,
        width: r.d.w,
        height: r.d.h,
    });
    let mut dng = dng_tags(decoder.as_ref(), source);
    if image.linearization_table.is_some()
        && image.cpp == 1
        && let RawImageData::Integer(stored) = &image.data
    {
        list_stored_constants(&mut dng.mosaic, stored, image.width);
    }
    let mut frame = frame_from_rawler(image)?;
    judge_rows(&frame, up_front)?;
    frame.dng = dng;
    if !frame.dng.mosaic.is_empty() || !frame.dng.post.is_empty() || frame.dng.gain_table.is_some()
    {
        frame.dng.opcode_area = active_area;
    }
    let forward = forward_matrices(decoder.as_ref(), source);
    with_forward_matrices(&mut frame.calibrations, &forward);
    frame.as_shot_coefficients = as_shot_white(
        decoder.as_ref(),
        source,
        frame.as_shot_coefficients,
        &frame.calibrations,
    );
    if let Some(stops) = frame.dng.baseline_exposure {
        log::info!("BaselineExposure {stops:.2} EV carried");
    }
    if let Some(map) = &frame.dng.gain_table {
        log::info!(
            "ProfileGainTableMap {} by {} by {}, ProfileToneCurve {}: the file's own render {}",
            map.points_v,
            map.points_h,
            map.points_n,
            if frame.dng.tone_curve.is_some() {
                "read"
            } else {
                "none (the default curve)"
            },
            if frame.own_render() {
                "offered"
            } else {
                "not offered"
            }
        );
    }
    if let Some(tables) = &frame.dng.tables {
        log::info!(
            "the DNG's own profile: {} hue map(s), {} look table",
            tables.maps.len(),
            if tables.look.is_some() { "a" } else { "no" }
        );
    }
    if !forward.is_empty() || frame.dng.opcode_area.is_some() {
        log::info!(
            "DNG tags: forward matrices for illuminant(s) {:?}, {} gain map(s), {} sample map(s), {} bad-pixel list(s), {} warp(s)",
            forward.iter().map(|(i, _)| *i).collect::<Vec<_>>(),
            crate::opcodes::gain_maps_of(&frame.dng.mosaic).count()
                + frame
                    .dng
                    .post
                    .iter()
                    .filter(|op| matches!(op, crate::opcodes::PostOp::GainMap(_)))
                    .count(),
            frame
                .dng
                .mosaic
                .iter()
                .filter(|op| matches!(op, crate::opcodes::MosaicOp::Remap(_)))
                .count(),
            frame
                .dng
                .mosaic
                .iter()
                .filter(|op| matches!(op, crate::opcodes::MosaicOp::BadPixels(..)))
                .count(),
            frame.dng.warps().count()
        );
    }
    // Where rawler gives no orientation, or Normal, the EXIF tag has the
    // camera's word, as it had before rawler read one for every format.
    if frame.orientation == Orientation::Normal
        && let Some(o) = metadata.exif.orientation.and_then(Orientation::from_exif)
    {
        frame.orientation = o;
    }
    frame.shot = Shot {
        camera: frame.shot.camera.take(),
        ..shot_of(&metadata)
    };
    // A DNG with no crop develops whole, and its mask's frame is of
    // that whole; any other raw's frame is kept only for its crop.
    let dng = decoder.format_hint() == ::rawler::decoders::FormatHint::DNG;
    let cut = match frame.crop {
        None if dng => Some(Rect {
            x: 0,
            y: 0,
            width: frame.width,
            height: frame.height,
        }),
        crop => crop,
    };
    frame.shot.camera_frame = camera_frame_of(source, cut);
    frame.shot.merged = merged_of(source);
    let area = frame
        .crop
        .map_or((frame.width, frame.height), |c| (c.width, c.height));
    frame.shot.focus_point = focus_point_of(source, area);
    frame.shot.exposure_lift = exposure_lift_of(source);
    frame.shot.pixels_per_site = pixels_per_site_of(source, area);
    if let Some(stops) = frame.shot.exposure_lift.filter(|s| *s != 0.0) {
        log::info!("exposed {stops:.1} stops under its rendering by its dynamic range");
    }
    if takes_camera_whites(&frame, decoder.format_hint()) {
        frame.shot.camera_whites = super::canon_whites::canon_whites(source.buf());
        log::debug!("the camera's own presets: {:?}", frame.shot.camera_whites);
    }
    // After the shot: the table reads its ISO and exposure, and the
    // maker note's capture modes.
    if decoder.format_hint() == ::rawler::decoders::FormatHint::CR3 {
        let modes = super::style::canon_modes(std::io::Cursor::new(source.buf()));
        frame.levels.saturation = canon_saturation(&frame, modes.as_ref());
    }
    log::info!(
        "decoded {} {}: {}x{} {}, black {}, white {}",
        frame.make,
        frame.model,
        frame.width,
        frame.height,
        layout_text(&frame.layout),
        level_text(&frame.levels.black),
        level_text(&frame.levels.white)
    );
    log::debug!(
        "as shot {:?}, {} calibration(s) for illuminant(s) {:?}, crop {:?}, orientation {:?}",
        frame.as_shot_coefficients,
        frame.calibrations.len(),
        frame
            .calibrations
            .iter()
            .map(|c| c.illuminant)
            .collect::<Vec<_>>(),
        frame.crop,
        frame.orientation
    );
    // Both fail the develop, which names the cause; this is the
    // detail behind it.
    if frame.as_shot_coefficients.is_none() {
        log::debug!(
            "{} {}: no white balance in the file",
            frame.make,
            frame.model
        );
    }
    if frame.calibrations.is_empty() {
        log::debug!(
            "{} {}: no color matrix in the file",
            frame.make,
            frame.model
        );
    }
    Ok((frame, metadata))
}

/// Whether the camera's own white balance presets are gains on this
/// frame's samples: a Canon mosaic's the camera has not balanced. A
/// reduced-size CR2 is samples the camera has already worked on, and we
/// have none to check its gains on. A CR2's multiple exposure is a
/// mosaic already balanced, which rawler gives as-shot gains of one,
/// while its table still holds the presets' gains.
fn takes_camera_whites(frame: &RawFrame, hint: ::rawler::decoders::FormatHint) -> bool {
    use ::rawler::decoders::FormatHint;
    matches!(hint, FormatHint::CR3 | FormatHint::CR2)
        && matches!(frame.layout, SensorLayout::Cfa(_))
        && frame.as_shot_coefficients != Some([1.0; 3])
}

/// One of a DNG's IFDs, `None` for every other format. rawler hands
/// out the root and others for every format it reads; what we read
/// from them are a DNG's tags, so another raw's are never looked at.
fn dng_ifd(
    decoder: &dyn ::rawler::decoders::Decoder,
    source: &RawSource,
    which: ::rawler::decoders::WellKnownIFD,
) -> Option<std::sync::Arc<::rawler::formats::tiff::IFD>> {
    if decoder.format_hint() != ::rawler::decoders::FormatHint::DNG {
        return None;
    }
    decoder
        .ifd(source, &RawDecodeParams::default(), which)
        .ok()
        .flatten()
}

/// The tags of a DNG's that rawler reads and leaves unparsed, from its
/// IFDs ([`dng_ifd`]); another raw's are the default. A tag that is
/// missing or will not read is left at its default: the file still
/// develops, as it did before the tag was read.
fn dng_tags(decoder: &dyn ::rawler::decoders::Decoder, source: &RawSource) -> DngTags {
    use ::rawler::decoders::WellKnownIFD;
    use ::rawler::tags::DngTag;
    // `BaselineExposure` and `DNGPrivateData` live on IFD 0, which in a
    // phone's DNG is the preview's and not the raw's. rawler reads the
    // first onto its image and leaves it out of its virtual root.
    let root = dng_ifd(decoder, source, WellKnownIFD::Root);
    let baseline_exposure = root
        .as_ref()
        .and_then(|ifd| ifd.get_entry(DngTag::BaselineExposure))
        .and_then(|e| e.value.get_f32(0).ok().flatten())
        // Past sixteen stops either way is a damaged tag, not a picture.
        .filter(|v| v.is_finite() && v.abs() <= 16.0);
    // The opcode lists live on the raw image's IFD.
    let raw = dng_ifd(decoder, source, WellKnownIFD::VirtualDngRawTags);
    let list = |tag: DngTag| -> Option<Vec<u8>> {
        let e = raw.as_ref()?.get_entry(tag)?;
        match &e.value {
            ::rawler::formats::tiff::Value::Undefined(b)
            | ::rawler::formats::tiff::Value::Byte(b) => Some(b.clone()),
            _ => None,
        }
    };
    let (one, two, three) = (
        list(DngTag::OpcodeList1),
        list(DngTag::OpcodeList2),
        list(DngTag::OpcodeList3),
    );
    let read = crate::opcodes::corrections(one.as_deref(), two.as_deref(), three.as_deref());
    // `NoiseProfile`: pairs of doubles, a pair a plane or one for all;
    // the first pair is taken for every channel. A pair that is not a
    // variance (negative, or not a number) is no profile.
    let noise_profile = raw
        .as_ref()
        .and_then(|ifd| ifd.get_entry(DngTag::NoiseProfile))
        .and_then(|e| {
            let at = |i: usize| match &e.value {
                ::rawler::formats::tiff::Value::Double(v) => v.get(i).copied(),
                v => v.get_f32(i).ok().flatten().map(f64::from),
            };
            let (s, o) = (at(0)?, at(1)?);
            (s.is_finite() && o.is_finite() && s >= 0.0 && o >= 0.0).then_some(
                crate::develop::noise::NoiseModel {
                    a: [s as f32; 3],
                    b: [o as f32; 3],
                },
            )
        });
    let merged = root
        .as_ref()
        .and_then(|ifd| ifd.get_entry(DngTag::DNGPrivateData))
        .and_then(|e| match &e.value {
            ::rawler::formats::tiff::Value::Byte(b)
            | ::rawler::formats::tiff::Value::Undefined(b) => crate::merge::Tag::parse(b),
            _ => None,
        });
    // Whose `BaselineExposure` it is: ours when we wrote the file.
    let ours = baseline_exposure.is_some()
        && root
            .as_ref()
            .and_then(|ifd| {
                ifd.get_entry(::rawler::tags::TiffCommonTag::Software)
                    .and_then(|e| e.value.as_string().cloned())
            })
            .is_some_and(|s| crate::raw::is_ours(&s));
    // The gain table map: the own profile's `ProfileGainTableMap2` on
    // IFD 0, else the raw image's `ProfileGainTableMap`, in the file's
    // byte order (rawler's `effective_gain_table_map`, for the profile
    // a file is shot with). One that will not read is left, said.
    let gain_table = |ifd: Option<&::rawler::formats::tiff::IFD>, tag: DngTag, second: bool| {
        let ifd = ifd?;
        let e = ifd.get_entry(tag)?;
        let bytes = match &e.value {
            ::rawler::formats::tiff::Value::Undefined(b)
            | ::rawler::formats::tiff::Value::Byte(b) => b,
            _ => return None,
        };
        let big = matches!(ifd.endian, ::rawler::bits::Endian::Big);
        match crate::gain_table::GainTableMap::parse(bytes, big, second) {
            Ok(map) => Some(std::sync::Arc::new(map)),
            Err(e) => {
                log::warn!("{tag:?} left: {e}");
                None
            }
        }
    };
    // The raw image's own IFD, not rawler's virtual one, which leaves the
    // map out and has no byte order of the file's.
    let raw_ifd = dng_ifd(decoder, source, WellKnownIFD::Raw);
    let gain_table = gain_table(root.as_deref(), DngTag::ProfileGainTableMap2, true)
        .or_else(|| gain_table(raw_ifd.as_deref(), DngTag::ProfileGainTableMap, false));
    // `ProfileToneCurve`: pairs of floats, the own profile's on IFD 0.
    let tone_curve = root
        .as_ref()
        .and_then(|ifd| ifd.get_entry(DngTag::ProfileToneCurve))
        .and_then(|e| {
            let n = e.count() as usize;
            (n >= 4 && n.is_multiple_of(2) && n / 2 <= crate::tone_curve::MAX_POINTS)
                .then(|| {
                    (0..n / 2)
                        .map(|i| {
                            Some([
                                e.value.get_f32(2 * i).ok().flatten()?,
                                e.value.get_f32(2 * i + 1).ok().flatten()?,
                            ])
                        })
                        .collect::<Option<Vec<[f32; 2]>>>()
                })
                .flatten()
        })
        .and_then(|points| {
            let curve = crate::tone_curve::ToneCurve::new(&points);
            if curve.is_none() {
                log::warn!(
                    "ProfileToneCurve of {} points left: not a curve",
                    points.len()
                );
            }
            curve
        })
        .map(std::sync::Arc::new);
    let tables = root
        .as_deref()
        .and_then(profile_tables)
        .map(std::sync::Arc::new);
    DngTags {
        baseline_exposure,
        ours,
        mosaic: read.mosaic,
        post: read.post,
        opcode_area: None,
        noise_profile,
        merged,
        gain_table,
        tone_curve,
        tables,
    }
}

/// The hue maps and the look table of the file's own profile, on
/// `root`, IFD 0. rawler has read each tag's values, and leaves out a
/// tag whose bytes run past the file; the counts are checked here,
/// against each other ([`crate::dcp::embedded_table`]). A look table
/// that fails is left out alone. Two hue maps are one pair, blended by
/// the light, so where either fails both are left out. Each is said in
/// the log. `None` when nothing is left.
fn profile_tables(root: &::rawler::formats::tiff::IFD) -> Option<crate::dcp::DngTables> {
    use ::rawler::formats::tiff::Value;
    use ::rawler::tags::DngTag;
    let table = |data: DngTag, dims: DngTag, encoding: DngTag| {
        let data = root.get_entry(data)?;
        let read = || {
            let Value::Float(values) = &data.value else {
                return Err(crate::Error::Profile("its data is not floats".into()));
            };
            let dims = root.get_entry(dims).map_or(Vec::new(), |e| {
                // One past three is enough to say there are too many.
                (0..e.count().min(4) as usize)
                    .filter_map(|i| e.value.get_u32(i).ok().flatten())
                    .collect()
            });
            let encoding = root
                .get_entry(encoding)
                .and_then(|e| e.value.get_u32(0).ok().flatten());
            crate::dcp::embedded_table(&dims, values, encoding)
        };
        Some(read())
    };
    let maps = [
        (
            DngTag::CalibrationIlluminant1,
            DngTag::ProfileHueSatMapData1,
        ),
        (
            DngTag::CalibrationIlluminant2,
            DngTag::ProfileHueSatMapData2,
        ),
    ]
    .into_iter()
    .filter_map(|(illuminant, data)| {
        let map = table(
            data,
            DngTag::ProfileHueSatMapDims,
            DngTag::ProfileHueSatMapEncoding,
        )?;
        Some(map.map(|map| (calibration_illuminant(root, illuminant), map)))
    })
    .collect::<Result<Vec<_>>>()
    .unwrap_or_else(|e| {
        log::warn!("the DNG's ProfileHueSatMap left: {e}");
        Vec::new()
    });
    let look = table(
        DngTag::ProfileLookTableData,
        DngTag::ProfileLookTableDims,
        DngTag::ProfileLookTableEncoding,
    )
    .and_then(|look| {
        look.inspect_err(|e| log::warn!("the DNG's ProfileLookTable left: {e}"))
            .ok()
    })
    .map(std::sync::Arc::new);
    (!maps.is_empty() || look.is_some()).then_some(crate::dcp::DngTables { maps, look })
}

/// The code of the calibration illuminant in `tag`, as rawler reads one:
/// D65 when it is missing or unknown.
fn calibration_illuminant(root: &::rawler::formats::tiff::IFD, tag: ::rawler::tags::DngTag) -> u16 {
    use ::rawler::imgop::xyz::Illuminant;
    root.get_entry_recursive(tag)
        .and_then(|e| e.value.get_u16(0).ok().flatten())
        .and_then(|c| Illuminant::try_from(c).ok())
        .map_or(Illuminant::D65 as u16, |i| i as u16)
}

/// A DNG's `ForwardMatrix1` and `ForwardMatrix2`, each with the
/// illuminant code of the `CalibrationIlluminant` beside it: rawler reads
/// the color matrices onto its image and leaves these as tags. The tags
/// are found as rawler finds the color matrices (IFD 0 first, then its
/// sub-IFDs) and an illuminant is read as it reads one (D65 when
/// missing or unknown), so a forward matrix lands on the calibration
/// its color matrix did. None for another format, for a matrix that
/// is not three by three, or for a file whose writer
/// [`reads_forward_matrices`] passes over.
fn forward_matrices(
    decoder: &dyn ::rawler::decoders::Decoder,
    source: &RawSource,
) -> Vec<(u16, Vec<f32>)> {
    use ::rawler::decoders::WellKnownIFD;
    use ::rawler::tags::{DngTag, TiffCommonTag};
    let Some(root) = dng_ifd(decoder, source, WellKnownIFD::Root) else {
        return Vec::new();
    };
    let software = root
        .get_entry(TiffCommonTag::Software)
        .and_then(|e| e.value.as_string().cloned())
        .unwrap_or_default();
    let has_forward = [DngTag::ForwardMatrix1, DngTag::ForwardMatrix2]
        .into_iter()
        .any(|tag| root.get_entry_recursive(tag).is_some());
    if has_forward && !reads_forward_matrices(&software) {
        log::info!(
            "DNG forward matrices of {:?} left; its color matrices are used",
            software.trim()
        );
        return Vec::new();
    }
    [
        (DngTag::CalibrationIlluminant1, DngTag::ForwardMatrix1),
        (DngTag::CalibrationIlluminant2, DngTag::ForwardMatrix2),
    ]
    .into_iter()
    .filter_map(|(illuminant, matrix)| {
        let m = root.get_entry_recursive(matrix)?;
        if m.value.count() != 9 {
            return None;
        }
        let m: Vec<f32> = (0..9)
            .map(|i| m.value.get_f32(i).ok().flatten())
            .collect::<Option<_>>()?;
        if m.iter().any(|v| !v.is_finite()) {
            return None;
        }
        Some((calibration_illuminant(&root, illuminant), m))
    })
    .collect()
}

/// Whether we read the forward matrices of a DNG whose `Software` tag
/// is `software`. Not CHDK's: on a PowerShot's file they contradict its
/// own color matrices, putting a ColorChecker's colors at 0.4 (under
/// illuminant A) to 0.6 (D65) of the chroma the color matrices give, a
/// mean ΔE of 28 and 19, where a Pixel's agree to within 5; the picture
/// through them is faded, and through the color matrices it is the
/// scene's. No threshold on that distance tells the two apart, as an
/// Adobe profile's pair, meant for the tables after it, sits 14 to 15
/// apart; so we name the writer, and its file develops through the
/// color matrices, as every DNG did before we read forward matrices.
fn reads_forward_matrices(software: &str) -> bool {
    !software.trim_start().starts_with("CHDK")
}

/// The as-shot gains of a DNG that gives its white as `AsShotWhiteXY`
/// and no `AsShotNeutral`, through the engine's own profile of
/// `calibrations`, interpolated at that white as the specification asks.
/// rawler's gains for such a file come from one illuminant's matrix
/// alone, so the engine's two would read them back as another white,
/// some hundred kelvin off. `None` for every other file, or when the
/// profile will not make the white.
fn white_xy_gains(
    decoder: &dyn ::rawler::decoders::Decoder,
    source: &RawSource,
    calibrations: &[Calibration],
) -> Option<[f64; 3]> {
    use ::rawler::decoders::WellKnownIFD;
    use ::rawler::tags::DngTag;
    // The white is a root tag rawler's virtual DNG root does not copy.
    let root = dng_ifd(decoder, source, WellKnownIFD::Root)?;
    if root.get_entry(DngTag::AsShotNeutral).is_some() {
        return None;
    }
    let xy = root.get_entry(DngTag::AsShotWhiteXY)?;
    let x = xy.value.get_f32(0).ok().flatten()?;
    let y = xy.value.get_f32(1).ok().flatten()?;
    let profile = crate::color::profile_from_calibrations(calibrations).ok()?;
    crate::color::coefficients_of_white(&profile, f64::from(x), f64::from(y))
        .ok()
        .filter(|g| g.iter().all(|v| v.is_finite() && *v > 0.0))
}

/// The as-shot gains of a file whose image gives `recorded`: the white
/// a DNG names by its chromaticity ([`white_xy_gains`]), a Panasonic's
/// taken from its red alone ([`white_of_red_alone`]), else `recorded`.
/// The decode and the white read alone both ask here, so they agree.
fn as_shot_white(
    decoder: &dyn ::rawler::decoders::Decoder,
    source: &RawSource,
    recorded: Option<[f64; 3]>,
    calibrations: &[Calibration],
) -> Option<[f64; 3]> {
    white_xy_gains(decoder, source, calibrations)
        .or_else(|| white_of_red_alone(decoder.format_hint(), recorded?, calibrations))
        .or(recorded)
}

/// The as-shot gains of a Panasonic raw shot in the camera's black and
/// white mode, which records blue exactly equal to green, and red as a
/// color frame does: taken as they are, the picture is green. The white
/// is the one on the locus, with no tint, that gives the recorded red
/// ([`crate::color::gains_of_red`]). An RW2 or RWL, so a Leica that
/// Panasonic made is one too; a DNG is not, whoever wrote it. `None`
/// for any other file, one whose blue is its own, one whose red no
/// daylight or lamp gives, and one whose three are equal, a white set
/// so by hand to read the sensor's own levels off the histogram (a red
/// of one is a warm lamp's on some bodies): those stand as recorded.
fn white_of_red_alone(
    hint: ::rawler::decoders::FormatHint,
    recorded: [f64; 3],
    calibrations: &[Calibration],
) -> Option<[f64; 3]> {
    let [red, green, blue] = recorded;
    if hint != ::rawler::decoders::FormatHint::RW2 || blue != green || red == green {
        return None;
    }
    let profile = crate::color::profile_from_calibrations(calibrations).ok()?;
    let gains = crate::color::gains_of_red(&profile, red)?;
    log::info!(
        "as-shot blue is recorded equal to green: taken as {:.3}, from red's {red:.3} alone",
        gains[2]
    );
    Some(gains)
}

/// Put each forward matrix on the calibration of its illuminant; one
/// whose illuminant no calibration has is dropped, as a forward matrix
/// means nothing without the color matrix it pairs with.
fn with_forward_matrices(calibrations: &mut [Calibration], forward: &[(u16, Vec<f32>)]) {
    for (illuminant, matrix) in forward {
        if let Some(c) = calibrations
            .iter_mut()
            .find(|c| c.illuminant == *illuminant)
        {
            c.forward_matrix = Some(matrix.clone());
        }
    }
}

/// The sensor's layout, said briefly.
fn layout_text(layout: &SensorLayout) -> String {
    match layout {
        SensorLayout::Cfa(p) => format!("CFA {p}"),
        SensorLayout::Linear => "linear".into(),
        SensorLayout::Monochrome => "monochrome".into(),
    }
}

/// A level pattern as one number when it is one, else its values.
fn level_text(p: &LevelPattern) -> String {
    match p.values.first() {
        Some(&v) if p.values.iter().all(|&x| x == v) => format!("{v}"),
        _ => format!("{:?}", p.values),
    }
}

/// The camera's frame of a raw (`style::frame_stream`), kept when its
/// area is the crop the develop cuts to, which the fractions it gives
/// are of; a file the reader cannot read has none.
fn camera_frame_of(source: &RawSource, crop: Option<Rect>) -> Option<crate::raw::CameraFrame> {
    match super::style::frame_stream(std::io::Cursor::new(source.buf())) {
        Ok(Some(c)) if Some(c.area) == crop => Some(c),
        Ok(Some(c)) => {
            log::debug!("the camera's frame {c:?} is of another area than the crop {crop:?}");
            None
        }
        Ok(None) => None,
        Err(e) => {
            log::debug!("the camera's frame: {e}");
            None
        }
    }
}

/// Whether another program merged the raw from several frames, as its
/// DNG says (`style::merged_stream`); a file the reader cannot read was
/// not.
fn merged_of(source: &RawSource) -> bool {
    match super::style::merged_stream(std::io::Cursor::new(source.buf())) {
        Ok(merged) => {
            if merged {
                log::info!("a merge another program made: no lens profile picked by itself");
            }
            merged
        }
        Err(e) => {
            log::debug!("whether it is a merge: {e}");
            false
        }
    }
}

/// The pixels a photosite of a frame the camera merged into more
/// pixels than its sensor has (`style::merged_sensor_stream`), its
/// valid `area` over the sensor's; none for every other frame, and for
/// a file the reader cannot read.
fn pixels_per_site_of(source: &RawSource, area: (usize, usize)) -> Option<f32> {
    match super::style::merged_sensor_stream(std::io::Cursor::new(source.buf())) {
        Ok(Some(sites)) => {
            let scale = crate::raw::merged_pixels_per_site(area, sites);
            match scale {
                Some(s) => log::info!(
                    "a merge of {}x{} pixels from {}x{} photosites: {s:.4} pixels a photosite",
                    area.0,
                    area.1,
                    sites.0,
                    sites.1
                ),
                None => log::debug!(
                    "a stacked frame of {}x{} pixels from {}x{} photosites, taken at its pixels",
                    area.0,
                    area.1,
                    sites.0,
                    sites.1
                ),
            }
            scale
        }
        Ok(None) => None,
        Err(e) => {
            log::debug!("the merge's photosites: {e}");
            None
        }
    }
}

/// The camera's focus point of a raw (`focus::focus_stream`) on the
/// area its develop is cut to; a file the reader cannot read has none.
fn focus_point_of(source: &RawSource, area: (usize, usize)) -> Option<crate::raw::FocusPoint> {
    match super::focus::focus_stream(std::io::Cursor::new(source.buf()), area) {
        Ok(Some(p)) => {
            log::debug!("the camera's focus point {:?}", p.area);
            Some(p)
        }
        Ok(None) => None,
        Err(e) => {
            log::debug!("the camera's focus point: {e}");
            None
        }
    }
}

/// The exposure compensation the file records, in stops; none for a
/// ratio over zero or one no camera offers.
fn bias_of(exif: &::rawler::exif::Exif) -> Option<f64> {
    exif.exposure_bias
        .as_ref()
        .filter(|r| r.d != 0)
        .map(|r| f64::from(r.n) / f64::from(r.d))
        .filter(|v| v.abs() <= 10.0)
}

/// What the frame was shot at, from the metadata: the EXIF tags, and
/// rawler's own lens table for a lens name when the tag is empty.
pub(crate) fn shot_of(metadata: &RawMetadata) -> Shot {
    let rational = |r: &::rawler::formats::tiff::Rational| {
        (r.d != 0)
            .then_some(r.n as f32 / r.d as f32)
            .filter(|v| v.is_finite() && *v > 0.0)
    };
    fn text(s: &Option<String>) -> Option<String> {
        s.as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    }
    let exif = &metadata.exif;
    Shot {
        // The metadata's names are the tidied ones; the decode has the
        // file's ([`frame_from_rawler`]).
        camera: None,
        lens_make: text(&exif.lens_make)
            .or_else(|| metadata.lens.as_ref().map(|l| l.lens_make.clone())),
        lens_model: text(&exif.lens_model)
            .or_else(|| metadata.lens.as_ref().map(|l| l.lens_name.clone())),
        decoder_lens_model: metadata
            .lens
            .as_ref()
            .map(|l| l.lens_model.trim())
            .filter(|name| !name.is_empty() && Some(*name) != exif.lens_model.as_deref())
            .map(str::to_string),
        focal_length: exif.focal_length.as_ref().and_then(rational),
        f_number: exif.fnumber.as_ref().and_then(rational),
        focus_distance: exif.subject_distance.as_ref().and_then(rational),
        iso: iso_of(exif),
        exposure_time: exif.exposure_time.as_ref().and_then(rational),
        merged: false,
        camera_frame: None,
        focus_point: None,
        exposure_lift: None,
        pixels_per_site: None,
        camera_whites: Default::default(),
    }
}

/// [`Probe::own_render`] and [`Probe::makers_baseline`] of `source`: a
/// DNG's, read from its IFDs; nothing for any other file, or one whose
/// IFDs will not read (said in the log).
fn dng_start_of(source: &RawSource) -> super::style::DngStart {
    let buf = source.buf();
    if !(buf.starts_with(b"II") || buf.starts_with(b"MM")) {
        return Default::default();
    }
    super::style::dng_start_stream(std::io::Cursor::new(buf)).unwrap_or_else(|e| {
        log::debug!("the file's own render and baseline: {e}");
        Default::default()
    })
}

/// [`Shot::exposure_lift`] of `source`: a RAF's, read from its head;
/// nothing for any other file, or for one whose maker note will not
/// read (said in the log).
fn exposure_lift_of(source: &RawSource) -> Option<f32> {
    if !source.buf().starts_with(RAF_MAGIC) {
        return None;
    }
    match super::style::exposure_lift_stream(std::io::Cursor::new(source.buf())) {
        Ok(lift) => lift,
        Err(e) => {
            log::debug!("the dynamic range's lift: {e}");
            None
        }
    }
}

/// The decoder's metadata for `source`, with a Sony ARW's EXIF lens name
/// restored ([`with_sony_exif_lens_model`]), the lens a Pentax DNG names only
/// in its maker note ([`with_maker_note_lens`]), and a Panasonic's or an
/// Olympus's ([`with_maker_note_lens_name`]).
fn metadata_of(
    decoder: &dyn ::rawler::decoders::Decoder,
    source: &RawSource,
    params: &RawDecodeParams,
) -> ::rawler::Result<RawMetadata> {
    let mut metadata = decoder.raw_metadata(source, params)?;
    with_sony_exif_lens_model(decoder, source, params, &mut metadata);
    with_maker_note_lens(decoder, source, &mut metadata);
    with_maker_note_lens_name(&mut metadata, source.buf());
    with_maker_note_zone(&mut metadata, source.buf());
    Ok(metadata)
}

/// The lens a Sony ARW names in its EXIF `LensModel`, restored after
/// rawler resolves its maker-note lens ID. Rawler replaces the tag with
/// its own database's spelling, which may omit the mount and model code
/// that lensfun uses (Sony's "E 18-300mm F3.5-6.3 B061" becomes
/// "18-300mm F3.5-6.3 Di III-A VC VXD"). The resolved description stays
/// in `metadata.lens`; the camera's standard tag stays the name greycard
/// shows and exports, and the one a lens profile is looked for by when
/// rawler's ([`Shot::decoder_lens_model`]) finds none. An ARW without the tag, or with one of no letter or
/// digit (the "----" of a lens the body does not know), keeps rawler's
/// resolved name.
fn with_sony_exif_lens_model(
    decoder: &dyn ::rawler::decoders::Decoder,
    source: &RawSource,
    params: &RawDecodeParams,
    metadata: &mut RawMetadata,
) {
    use ::rawler::decoders::{FormatHint, WellKnownIFD};
    use ::rawler::tags::ExifTag;

    if decoder.format_hint() != FormatHint::ARW {
        return;
    }

    let Ok(Some(ifd)) = decoder.ifd(source, params, WellKnownIFD::Exif) else {
        return;
    };

    let Some(model) = ifd
        .get_entry(ExifTag::LensModel)
        .and_then(|entry| entry.value.as_string())
        .map(|model| model.trim().to_string())
        .filter(|model| model.chars().any(char::is_alphanumeric))
    else {
        return;
    };

    metadata.exif.lens_model = Some(model);
}

/// The lens of a Panasonic, Olympus, or OM System raw that names it
/// only in its maker note ([`super::style::maker_note_lens_stream`]),
/// put into the metadata as `LensModel`: rawler reads a Panasonic's
/// lens only from the ids in an RW2's Camera IFD, which the bodies
/// before it do not write, and an Olympus's only from its own table of
/// ids, so a lens the table lacks goes unnamed. Put there, such a frame
/// is what one with the tag is: matched in the lens database with the
/// Lens section at its default, and named in its exports' EXIF. A
/// file whose EXIF names a lens, or whose lens rawler found by its id,
/// keeps that word: the standard tag is what every other reader of the
/// file sees, and an id looked up is surer than a name. The maker is
/// left unsaid, since the name alone does not tell it (an Olympus lens
/// on a Panasonic body is named "OLYMPUS M.17mm F2.8", a Sigma's
/// "24-70mm F2.8 DG DN | Art 019").
pub(crate) fn with_maker_note_lens_name(metadata: &mut RawMetadata, buf: &[u8]) {
    use super::style::Maker;
    let named = |s: &Option<String>| s.as_deref().is_some_and(|s| !s.trim().is_empty());
    if metadata.lens.is_some()
        || named(&metadata.exif.lens_model)
        || !matches!(
            Maker::from_make(&metadata.make),
            Maker::Panasonic | Maker::Olympus | Maker::OmDigital
        )
    {
        return;
    }
    match super::style::maker_note_lens_stream(std::io::Cursor::new(buf)) {
        Ok(Some(name)) => {
            log::debug!("lens {name} from the maker note");
            metadata.exif.lens_model = Some(name);
        }
        Ok(None) => {}
        Err(e) => log::debug!("the maker note's lens: {e}"),
    }
}

/// The capture's zone of a Nikon that keeps it only in its maker
/// note's World Time ([`super::style::nikon_zone_stream`]), put into
/// the metadata as `OffsetTimeOriginal` and, where the file has none,
/// `OffsetTimeDigitized`, in EXIF's `+HH:MM`: the tags a file that
/// states its zone carries, so such a frame is everywhere what one
/// with the tags is, its exports' EXIF among them. A file whose own
/// `OffsetTimeOriginal` or `TimeZoneOffset` says a zone keeps its
/// word, and a note that says none, or is damaged, adds nothing.
/// `OffsetTime` is the modify date's, not the capture's, and is left.
fn with_maker_note_zone(metadata: &mut RawMetadata, buf: &[u8]) {
    let said = |s: &Option<String>| s.as_deref().is_some_and(|s| !s.trim().is_empty());
    let exif = &mut metadata.exif;
    if said(&exif.offset_time_original)
        || exif.timezone_offset.is_some()
        || super::style::Maker::from_make(&metadata.make) != super::style::Maker::Nikon
    {
        return;
    }
    let zone = match super::style::nikon_zone_stream(std::io::Cursor::new(buf)) {
        Ok(Some(zone)) => zone,
        Ok(None) => return,
        Err(e) => {
            log::debug!("the maker note's time zone: {e}");
            return;
        }
    };
    let text = crate::exif::zone_text(zone);
    log::debug!("capture time zone {text} from the Nikon maker note");
    if !said(&exif.offset_time_digitized) {
        exif.offset_time_digitized = Some(text.clone());
    }
    exif.offset_time_original = Some(text);
}

/// The lens of a Pentax DNG put into its metadata as rawler puts a
/// PEF's: the camera writes no `LensModel`, only the maker note's
/// `LensRec` in `DNGPrivateData`, which rawler's PEF decoder reads and
/// its DNG decoder does not. We read the tag and look it up in rawler's
/// own lens table, as its PEF decoder does, until rawler's DNG decoder
/// does the same (a change offered upstream; this goes when it lands).
/// A DNG whose EXIF names a lens, or any other file, is left as it is.
fn with_maker_note_lens(
    decoder: &dyn ::rawler::decoders::Decoder,
    source: &RawSource,
    metadata: &mut RawMetadata,
) {
    use ::rawler::decoders::{FormatHint, WellKnownIFD};
    let named = |s: &Option<String>| s.as_deref().is_some_and(|s| !s.trim().is_empty());
    if decoder.format_hint() != FormatHint::DNG
        || metadata.lens.is_some()
        || named(&metadata.exif.lens_model)
    {
        return;
    }
    let Some(root) = dng_ifd(decoder, source, WellKnownIFD::Root) else {
        return;
    };
    let Some(lens) = pentax_dng_lens(&root, &metadata.make, &metadata.model) else {
        return;
    };
    log::debug!("lens {} from the DNG's Pentax maker note", lens.lens_name);
    let exif = &mut metadata.exif;
    exif.lens_spec = Some([
        lens.focal_range[0],
        lens.focal_range[1],
        lens.aperture_range[0],
        lens.aperture_range[1],
    ]);
    exif.lens_make = Some(lens.lens_make.clone());
    exif.lens_model = Some(lens.lens_model.clone());
    metadata.lens = Some(lens.clone());
}

/// The lens a Pentax DNG's maker note names ([`pentax_lens_rec`]) in
/// rawler's table of K-mount lenses. A first byte of 0 to 2 is a lens
/// with no id of its own (none, a K or M lens, an A lens), as rawler's
/// PEF decoder reads it.
fn pentax_dng_lens(
    root: &::rawler::formats::tiff::IFD,
    make: &str,
    model: &str,
) -> Option<&'static ::rawler::lens::LensDescription> {
    use ::rawler::formats::tiff::Value;
    use ::rawler::tags::DngTag;
    let data = match &root.get_entry(DngTag::DNGPrivateData)?.value {
        Value::Byte(d) | Value::Undefined(d) => d,
        _ => return None,
    };
    let (kind, id) = pentax_lens_rec(data)?;
    if kind <= 2 {
        return None;
    }
    ::rawler::lens::LensResolver::new()
        .with_camera_make(make)
        .with_camera_model(model)
        .with_lens_id((u32::from(kind), u32::from(id)))
        .with_mounts(&["k-mount".into()])
        .resolve()
}

/// The most bytes a `LensRec` is taken at: Pentax writes four.
const LENS_REC_MAX: usize = 64;

/// The first two bytes of the `LensRec` (0x003f) of the Pentax maker
/// note a Pentax DNG keeps in `DNGPrivateData`: "PENTAX \0", the byte
/// order, then an IFD whose offsets count from the data's start. Read
/// by hand, not through rawler's IFD reader, which allocates what an
/// entry's count says before it finds the data short: the entries are
/// walked only as far as the data holds them, and the tag is taken only
/// as BYTE or UNDEFINED of 2 to [`LENS_REC_MAX`] bytes, inline or
/// wholly inside the data.
fn pentax_lens_rec(data: &[u8]) -> Option<(u8, u8)> {
    const HEADER: &[u8] = b"PENTAX \0";
    const LENS_REC: u16 = 0x003f;
    // The header, the byte order, and the entry count.
    const FIRST: usize = 12;
    const ENTRY: usize = 12;
    if !data.starts_with(HEADER) {
        return None;
    }
    let little = match data.get(8..10)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let u16_at = |at: usize| -> Option<u16> {
        let b: [u8; 2] = data.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if little {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    };
    let u32_at = |at: usize| -> Option<u32> {
        let b: [u8; 4] = data.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    };
    let count = usize::from(u16_at(10)?);
    let fit = data.len().saturating_sub(FIRST) / ENTRY;
    for i in 0..count.min(fit) {
        let at = FIRST + i * ENTRY;
        if u16_at(at)? != LENS_REC {
            continue;
        }
        let kind = u16_at(at + 2)?;
        let n = usize::try_from(u32_at(at + 4)?).ok()?;
        // BYTE or UNDEFINED.
        if !matches!(kind, 1 | 7) || !(2..=LENS_REC_MAX).contains(&n) {
            return None;
        }
        let bytes = if n <= 4 {
            data.get(at + 8..at + 8 + n)?
        } else {
            let from = usize::try_from(u32_at(at + 8)?).ok()?;
            data.get(from..from.checked_add(n)?)?
        };
        return Some((bytes[0], bytes[1]));
    }
    None
}

/// The ISO speed, from whichever tag the camera filled. `ISOSpeedRatings`
/// is sixteen bits, so a camera past 65534 writes 65535 there and means
/// it elsewhere: in `ISOSpeed`, or, when `SensitivityType` says the
/// speed recorded is the exposure index (which the Canon, Sony and
/// Nikon samples all say), in `RecommendedExposureIndex`. Zero is a
/// camera saying nothing, in any of the three.
pub(crate) fn iso_of(exif: &::rawler::exif::Exif) -> Option<u32> {
    exif.iso_speed_ratings
        .map(u32::from)
        .filter(|&iso| iso > 0 && iso < u16::MAX as u32)
        .or(exif.iso_speed)
        .or(exif.recommended_exposure_index)
        .filter(|&iso| iso > 0)
}

/// Reshape a decoded rawler image into the engine's frame.
pub fn frame_from_rawler(image: RawImage) -> Result<RawFrame> {
    let layout = match &image.photometric {
        _ if is_monochrome(&image) => SensorLayout::Monochrome,
        RawPhotometricInterpretation::Cfa(config) => SensorLayout::Cfa(config_pattern(config)?),
        _ => SensorLayout::Linear,
    };

    let black = {
        let bl = &image.blacklevel;
        let values = bl.levels.iter().map(|l| l.as_f32()).collect();
        LevelPattern::new(bl.width, bl.height, bl.cpp, values)?
    };
    let black_deltas = black_deltas(&image);
    let white = white_pattern(&image.whitelevel.0, image.cpp)?;

    let as_shot_coefficients = as_shot_of(&image);
    let calibrations = calibrations_of(&image);

    let crop = image.crop_area.or(image.active_area).map(|r| Rect {
        x: r.p.x,
        y: r.p.y,
        width: r.d.w,
        height: r.d.h,
    });

    let orientation = match image.orientation {
        None | Some(RawlerOrientation::Normal) => Orientation::Normal,
        Some(RawlerOrientation::HorizontalFlip) => Orientation::FlipHorizontal,
        Some(RawlerOrientation::Rotate180) => Orientation::Rotate180,
        Some(RawlerOrientation::VerticalFlip) => Orientation::FlipVertical,
        Some(RawlerOrientation::Transpose) => Orientation::Transpose,
        Some(RawlerOrientation::Rotate90) => Orientation::Rotate90,
        Some(RawlerOrientation::Transverse) => Orientation::Transverse,
        Some(RawlerOrientation::Rotate270) => Orientation::Rotate270,
    };

    let RawImage {
        make,
        model,
        clean_make,
        clean_model,
        width,
        height,
        cpp,
        data,
        linearization_table,
        ..
    } = image;
    let samples = match data {
        RawImageData::Integer(mut v) => {
            // rawler hands a DNG's table over unapplied (its develop
            // applies it, which we do not call) and clears it once
            // applied, so a table it reports is one still owed.
            if let Some(table) = linearization_table.as_deref() {
                linearize(&mut v, table);
                log::info!("LinearizationTable of {} entries applied", table.len());
            }
            Samples::U16(v)
        }
        // rawler drops a table on float samples, which the
        // specification does not allow one on.
        RawImageData::Float(v) => Samples::F32(v),
    };

    let frame = RawFrame {
        other_names: other_names(&clean_make, &clean_model),
        make: clean_make,
        model: clean_model,
        width,
        height,
        channels: cpp,
        layout,
        samples,
        levels: Levels {
            black,
            white,
            black_deltas,
            saturation: None,
        },
        as_shot_coefficients,
        calibrations,
        crop,
        orientation,
        shot: Shot {
            camera: CameraTags::new(&make, &model),
            ..Default::default()
        },
        dng: DngTags::default(),
    };
    frame.validate()?;
    Ok(frame)
}

/// A DNG's `LinearizationTable` on its stored samples, in place: each
/// sample is replaced by the table's entry at it, and one past the
/// table's end by its last entry (DNG 1.7, chapter 5). The black and
/// white levels are in the table's units, so they apply after it, as
/// does every reader of the frame's samples. An empty table leaves the
/// samples as they are.
pub(crate) fn linearize(samples: &mut [u16], table: &[u16]) {
    use rayon::prelude::*;
    let Some(&last) = table.last() else {
        return;
    };
    samples.par_chunks_mut(1 << 16).for_each(|run| {
        run.iter_mut()
            .for_each(|s| *s = *table.get(usize::from(*s)).unwrap_or(&last))
    });
}

/// A DNG's `OpcodeList1` constant bad-pixel tests made lists of the
/// photosites they find, read on the stored samples (`stored`, `width`
/// wide), for a frame whose samples a `LinearizationTable` is about to
/// change: the first list runs on the stored values, before the table
/// (DNG 1.7, chapter 7), and the develop reads the frame's samples,
/// which are the table's by then. A value is listed once.
fn list_stored_constants(mosaic: &mut [crate::opcodes::MosaicOp], stored: &[u16], width: usize) {
    use crate::opcodes::{BadPixels, MosaicOp, OpcodeList};
    let mut listed = std::collections::HashSet::new();
    for op in mosaic {
        if let MosaicOp::BadPixels(OpcodeList::One, BadPixels::Constant { value, phase }) = op {
            let first = listed.insert(*value);
            let points = stored
                .iter()
                .enumerate()
                .filter(|&(_, &s)| first && u32::from(s) == *value)
                .map(|(i, _)| [(i / width) as i32, (i % width) as i32])
                .collect();
            *op = MosaicOp::BadPixels(
                OpcodeList::One,
                BadPixels::List {
                    phase: *phase,
                    points,
                    rects: Vec::new(),
                },
            );
        }
    }
}

/// A capture of a Canon body whose CR3 white (Canon's "specular"
/// level, which rawler reads from the color data) sits under where
/// every channel saturates: the body, one shutter, and the ISOs at
/// which a blown frame of it was measured.
pub(crate) struct CanonCell {
    /// rawler's clean model name, or one the body is also sold under
    /// ([`RawFrame::other_names`]).
    pub model: &'static str,
    /// The ShutterMode code (0 mechanical, 1 electronic first curtain,
    /// 2 electronic).
    pub shutter: i64,
    /// The ISO speeds measured, each on its own: no speed between two
    /// of them is taken on trust.
    pub isos: &'static [u32],
    /// The full frame's width and height, as AspectInfo gives them: a
    /// crop mode or another aspect reads otherwise.
    pub frame: (i64, i64),
}

const R6_II: (i64, i64) = (6000, 4000);
const R5_II: (i64, i64) = (8192, 5464);
const EOS_850D: (i64, i64) = (6000, 4000);

/// The captures with headroom over their white. An ISO is in a cell
/// only when a frame of that body, shutter, and ISO, under a second,
/// is blown in every channel: each of the four positions of the
/// pattern has 20 or more samples in the top 32 levels (16351 to
/// 16383), so each channel's clip was seen at the top. Counted over
/// the 838 CR3s measured (design.md has the evidence). A saturation set
/// too high leaves saturated photosites unflagged, which paints them
/// magenta, so nothing is in on less: the R5, R6, and R7 (no pile),
/// the R6 II's electronic shutter and the R5 II's mechanical (no
/// frame), the R5 II's electronic ISO 125 (no blue at the top), and
/// the R6 II's first curtain 640, 800, 4000, and 5000. At 640 and 800
/// green piles and red does not (at the top in 2 of 8 frames at 640,
/// by at most 11 samples at 800); at none does blue reach it. The four
/// positions share one converter, so a channel short of the top is
/// the scenes', and the rule errs toward leaving a frame out. The 850D
/// (Rebel T8i, Kiss X10i), in live view, from three frames: its white
/// 14338 at ISO 200, every channel at exactly 16383. Its ISO 100 was
/// blown in every channel too and is out: the white sits at 0.70 of
/// the range, 0.45 stops no bracket has shown linear.
pub(crate) const CANON_HEADROOM: [CanonCell; 5] = [
    CanonCell {
        model: "EOS R6 Mark II",
        shutter: 0,
        isos: &[100, 320],
        frame: R6_II,
    },
    CanonCell {
        model: "EOS R6 Mark II",
        shutter: 1,
        isos: &[
            100, 125, 160, 200, 250, 320, 400, 500, 1250, 1600, 2500, 12800,
        ],
        frame: R6_II,
    },
    CanonCell {
        model: "EOS R5 Mark II",
        shutter: 1,
        isos: &[100],
        frame: R5_II,
    },
    CanonCell {
        model: "EOS R5 Mark II",
        shutter: 2,
        isos: &[100],
        frame: R5_II,
    },
    CanonCell {
        model: "EOS 850D",
        shutter: 1,
        isos: &[200],
        frame: EOS_850D,
    },
];

/// The 14-bit top every channel of [`CANON_HEADROOM`]'s bodies clips at.
const CANON_TOP: f32 = 16383.0;

/// How far from the black to the top the response is trusted. Brackets
/// of the R6 II at ISO 100 read linear within about 1% to 0.955 of the
/// way and 1.5 to 2.5% low past 0.96; the saturation pile is the last
/// 32 levels. At 0.955 nothing past the measured linear range is read
/// as light, and opposed flags a photosite at 0.987 of it, 0.943 of
/// the way. 0.98 read greens in the low band as light, which leans
/// magenta; the margin study (design.md) has what each share costs.
pub(crate) const SATURATION_SHARE: f32 = 0.955;

/// A CR3's saturation level, for a capture in a cell of
/// [`CANON_HEADROOM`]: its body, shutter, and an ISO measured, its full frame, no
/// highlight tone priority, no dual pixel raw, no HDR, no long exposure
/// noise reduction, and under a second (where Canon would run it); a
/// white of 14 bits under the top and a black under the white. `None`
/// for anything else, and for anything the maker note does not say.
/// Taken from the highest black, so no channel's is over-stated.
pub(crate) fn canon_saturation(
    frame: &RawFrame,
    modes: Option<&super::style::CanonModes>,
) -> Option<f32> {
    if frame.make != "Canon" {
        return None;
    }
    let modes = modes?;
    let iso = frame.shot.iso?;
    let exposure = frame.shot.exposure_time?;
    let shutter = modes.shutter?;
    let measured = CANON_HEADROOM.iter().any(|cell| {
        (cell.model == frame.model || frame.other_names.iter().any(|n| n == cell.model))
            && cell.shutter == shutter
            && cell.isos.contains(&iso)
            && modes
                .aspect
                .is_some_and(|(a, w, h)| a == 0 && (w, h) == cell.frame)
    }) && exposure < 1.0
        && modes.highlight_tone_priority == Some(0)
        && modes.long_exposure_nr == Some(0)
        && modes.dual_pixel_raw == Some(0)
        && modes.hdr == Some(0);
    if !measured {
        return None;
    }
    if !matches!(frame.samples, Samples::U16(_)) || frame.levels.black_deltas.is_some() {
        return None;
    }
    let levels = &frame.levels;
    let white = levels
        .white
        .values
        .iter()
        .copied()
        .fold(f32::INFINITY, f32::min);
    let top_white = levels.white.values.iter().copied().fold(0.0f32, f32::max);
    let black = levels.black.values.iter().copied().fold(0.0f32, f32::max);
    if !(white > 8191.0 && top_white < CANON_TOP && black < white) {
        return None;
    }
    Some(black + SATURATION_SHARE * (CANON_TOP - black))
}

/// Whether the image is a monochrome sensor's: DNG's form of one is
/// LinearRaw with one sample a pixel, rawler's own BlackIsZero.
fn is_monochrome(image: &RawImage) -> bool {
    match image.photometric {
        RawPhotometricInterpretation::LinearRaw => image.cpp == 1,
        RawPhotometricInterpretation::BlackIsZero => true,
        RawPhotometricInterpretation::Cfa(_) => false,
    }
}

/// The as-shot gains: the file's, or the neutral for a monochrome
/// sensor, whose one channel has no white of its own to record.
fn as_shot_of(image: &RawImage) -> Option<[f64; 3]> {
    if is_monochrome(image) {
        Some([1.0; 3])
    } else {
        as_shot(image.wb_coeffs)
    }
}

/// Whether rawler hands `image` out balanced by the camera, with the
/// camera's gains dropped: a Sony ARW of three samples a pixel that is
/// not a pixel shift merge (the M and S sizes, stored as YCbCr), whose
/// as-shot gains rawler sets to one, unmarked by NaN in the fourth.
/// An image that already carries an analog balance, or gains of its
/// own, is not one: rawler has said what it knows.
fn balanced_by_camera(hint: ::rawler::decoders::FormatHint, image: &RawImage) -> bool {
    let [r, g, b, e] = image.wb_coeffs;
    hint == ::rawler::decoders::FormatHint::ARW
        && image.cpp == 3
        && matches!(image.photometric, RawPhotometricInterpretation::LinearRaw)
        && image.analog_balance.is_none()
        && [r, g, b] == [1.0; 3]
        && e.is_nan()
}

/// Give an image the camera balanced ([`balanced_by_camera`]) the gains
/// it was balanced by, read from `file`, as its analog balance: DNG's
/// form of samples scaled before they were stored. The samples stay as
/// they are and its as-shot gains stay one, while its matrices take the
/// gains in (`xyz_to_camera`), so the white they make of the as-shot
/// gains is the scene's, the matrices are mixed for that white, and a
/// white chosen by temperature is the gains on the balanced samples it
/// would be on the sensor's. A file whose gains will not read is left
/// as rawler gives it, with a warning.
fn with_camera_balance(hint: ::rawler::decoders::FormatHint, image: &mut RawImage, file: &[u8]) {
    if !balanced_by_camera(hint, image) {
        return;
    }
    match super::sony::sr2_gains(file) {
        Some(gains) => {
            log::info!(
                "balanced by the camera: gains R {:.4} G 1 B {:.4} read from SR2",
                gains[0],
                gains[2]
            );
            image.analog_balance = Some(gains.to_vec());
        }
        None => log::warn!("balanced by the camera, and its gains will not read from SR2"),
    }
}

/// A DNG's column and row differences of the black level, counted from
/// its active area (the whole frame without one); `None` when it has
/// neither.
fn black_deltas(image: &RawImage) -> Option<BlackDeltas> {
    let bl = &image.blacklevel;
    if bl.delta_h.is_empty() && bl.delta_v.is_empty() {
        return None;
    }
    let area = image.active_area.map_or(
        Rect {
            x: 0,
            y: 0,
            width: image.width,
            height: image.height,
        },
        |r| Rect {
            x: r.p.x,
            y: r.p.y,
            width: r.d.w,
            height: r.d.h,
        },
    );
    let floats = |v: &[::rawler::formats::tiff::SRational]| v.iter().map(|d| d.as_f32()).collect();
    Some(BlackDeltas {
        area,
        columns: floats(&bl.delta_h),
        rows: floats(&bl.delta_v),
    })
}

/// The color matrices of the image's primary camera profile (a DNG's
/// own, or the decoder's table's for every other raw) as the engine's
/// calibrations, one per illuminant, the first slot's kept where two
/// share one. The first two slots only (no table entry has more): a
/// third illuminant is a triangle of interpolation the engine's pair
/// does not make. A slot whose illuminant tag is missing is read as
/// D65, as rawler read it before its camera profiles; the
/// specification's unknown would leave such a file with no calibration
/// the engine can use.
///
/// Each matrix is the DNG specification's XYZ to camera, `AnalogBalance
/// x CameraCalibration x ColorMatrix`, the calibration taken when its
/// signature matches the profile's: the matrix the file's as-shot
/// neutral is measured against. The forward matrices are left as the
/// file has them, which is exact while the calibration is diagonal, as
/// it is on every file seen.
fn calibrations_of(image: &RawImage) -> Vec<Calibration> {
    use ::rawler::imgop::xyz::Illuminant;
    let Some(profile) = image.primary_camera_profile() else {
        return Vec::new();
    };
    let mut calibrations: Vec<Calibration> = Vec::new();
    for slot in profile.slots().filter(|&slot| slot < 2) {
        let Some(calibration) = profile.calibration_slot(slot, Some(&image.camera_calibration))
        else {
            continue;
        };
        let illuminant = u16::from(profile.calibration_illuminant[slot].unwrap_or(Illuminant::D65));
        if calibrations.iter().any(|c| c.illuminant == illuminant) {
            continue;
        }
        calibrations.push(Calibration {
            illuminant,
            color_matrix: xyz_to_camera(
                calibration.color_matrix,
                calibration.camera_calibration.map(Vec::as_slice),
                image.analog_balance.as_deref(),
            ),
            // rawler leaves ForwardMatrix as a tag; a DNG's are put on
            // by `with_forward_matrices`.
            forward_matrix: None,
        });
    }
    calibrations.sort_by_key(|c| c.illuminant);
    calibrations
}

/// `analog_balance x camera_calibration x color_matrix` for a color
/// matrix of one row per camera plane and three columns; a calibration
/// or a balance not of the matrix's planes is left out, with a warning.
fn xyz_to_camera(
    color_matrix: &[f32],
    camera_calibration: Option<&[f32]>,
    analog_balance: Option<&[f32]>,
) -> Vec<f32> {
    let planes = color_matrix.len() / 3;
    let mut m = color_matrix.to_vec();
    if let Some(cc) = camera_calibration {
        if cc.len() == planes * planes && color_matrix.len() == planes * 3 {
            m = (0..planes)
                .flat_map(|i| (0..3).map(move |j| (i, j)))
                .map(|(i, j)| (0..planes).map(|k| cc[i * planes + k] * m[k * 3 + j]).sum())
                .collect();
        } else {
            log::warn!(
                "CameraCalibration of {} values for {planes} planes left out",
                cc.len()
            );
        }
    }
    if let Some(ab) = analog_balance {
        if ab.len() == planes && color_matrix.len() == planes * 3 {
            for (row, gain) in m.as_chunks_mut::<3>().0.iter_mut().zip(ab) {
                row.iter_mut().for_each(|v| *v *= gain);
            }
        } else {
            log::warn!(
                "AnalogBalance of {} values for {planes} planes left out",
                ab.len()
            );
        }
    }
    m
}

/// A mosaic's pattern and layout: [`cfa_pattern`], staggered when its
/// photosites are (a DNG's `CFALayout` other than 1, a Super CCD RAF
/// as rawler hands it out), which no demosaic of ours reads.
fn config_pattern(config: &::rawler::rawimage::CFAConfig) -> Result<CfaPattern> {
    let staggered = config.layout != ::rawler::cfa::CFALayout::Rectangular;
    Ok(cfa_pattern(&config.cfa)?.with_stagger(staggered))
}

fn cfa_pattern(cfa: &CFA) -> Result<CfaPattern> {
    if cfa.width == 0 || cfa.height == 0 {
        return Err(Error::Unsupported("CFA image without a pattern".into()));
    }
    let colors = (0..cfa.height)
        .flat_map(|r| (0..cfa.width).map(move |c| (r, c)))
        .map(|(r, c)| match cfa.color_at(r, c) {
            0 => CfaColor::Red,
            1 => CfaColor::Green,
            2 => CfaColor::Blue,
            other => CfaColor::Other(other.min(u8::MAX as usize) as u8),
        })
        .collect();
    CfaPattern::new(cfa.width, cfa.height, colors)
}

/// rawler stores white levels as a flat list: one value, one per component,
/// or four laid out positionally over a 2x2 Bayer cell (the reading rawler's
/// own develop path gives them).
fn white_pattern(levels: &[u32], cpp: usize) -> Result<LevelPattern> {
    let values: Vec<f32> = levels.iter().map(|&v| v as f32).collect();
    match values.len() {
        0 => Err(Error::Unsupported("no white level".into())),
        1 => Ok(LevelPattern::uniform(values[0], cpp)),
        n if n == cpp => LevelPattern::new(1, 1, cpp, values),
        4 if cpp == 1 => LevelPattern::new(2, 2, 1, values),
        n => Err(Error::Unsupported(format!(
            "{n} white levels for {cpp} samples per pixel"
        ))),
    }
}

/// rawler reports `wb_coeffs` in RGBE order and signals "absent" with NaN.
fn as_shot(wb: [f32; 4]) -> Option<[f64; 3]> {
    let [r, g, b, _] = wb;
    if [r, g, b].iter().all(|c| c.is_finite() && *c > 0.0) {
        Some([(r / g) as f64, 1.0, (b / g) as f64])
    } else {
        None
    }
}

// The rest of the file comes after the tests; moving either is a diff of
// its own.
#[allow(clippy::items_after_test_module)]
#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn a_body_s_other_names_come_from_the_decoder_s_table() {
        // Cleaned, as a decoded frame names it, and as the EXIF does.
        for (make, model) in [("Canon", "EOS 850D"), ("Canon", "Canon EOS 850D")] {
            assert_eq!(
                other_names(make, model),
                [
                    "Canon EOS Kiss X10i",
                    "Canon EOS Rebel T8i",
                    "EOS Kiss X10i",
                    "EOS Rebel T8i"
                ],
                "{make} {model}"
            );
        }
        // An alias's other names are the body's own and the rest.
        assert_eq!(
            other_names("Canon", "EOS Rebel T8i"),
            [
                "Canon EOS 850D",
                "Canon EOS Kiss X10i",
                "EOS 850D",
                "EOS Kiss X10i"
            ]
        );
        // A body whose EXIF make is not its clean make, either way.
        for (make, model) in [("Nikon", "D800"), ("NIKON CORPORATION", "NIKON D800")] {
            assert_eq!(
                other_names(make, model),
                ["D800E", "NIKON D800E"],
                "{make} {model}"
            );
        }
        assert!(other_names("Canon", "EOS R5").is_empty());
        assert!(other_names("Nikon", "EOS 850D").is_empty());
        assert!(other_names("", "").is_empty());
    }

    /// A body whose EXIF model is not its clean name goes by both, from
    /// whichever it is given: a decoded frame's clean names, a probe's
    /// EXIF ones.
    #[test]
    fn a_body_s_exif_name_is_one_of_its_names() {
        for (make, exif, clean_make, clean) in [
            ("Panasonic", "DC-G9M2", "Panasonic", "DC-G9 II"),
            ("Panasonic", "DC-GH5M2", "Panasonic", "DC-GH5 II"),
            ("Panasonic", "DMC-GX7MK2", "Panasonic", "DMC-GX7 II"),
            ("Panasonic", "DC-GX7MK3", "Panasonic", "DC-GX7 III"),
            ("Panasonic", "DC-FZ10002", "Panasonic", "DC-FZ1000M2"),
            ("NIKON CORPORATION", "NIKON Z50_2", "Nikon", "Z 50 II"),
            ("NIKON CORPORATION", "NIKON Z5_2", "Nikon", "Z 5 II"),
        ] {
            assert_eq!(other_names(clean_make, clean), [exif], "{clean}");
            assert_eq!(
                other_names(make, exif),
                [format!("{clean_make} {clean}")],
                "{exif}"
            );
        }
        // A company's whole name in the EXIF make: the probe learns the
        // short one, and the frame has nothing to learn.
        assert_eq!(
            other_names("OLYMPUS IMAGING CORP.", "E-30"),
            ["Olympus E-30"]
        );
        assert!(other_names("Olympus", "E-30").is_empty());
        // One name spaced and cased another way is not a second one.
        assert!(other_names("Nikon", "Z 5").is_empty());
        assert!(other_names("NIKON CORPORATION", "NIKON Z 5").is_empty());
        assert!(other_names("Panasonic", "DC-G9").is_empty());
    }

    /// No name we give a body is another body's, over the whole table:
    /// a profile taken for the wrong camera would be taken silently.
    #[test]
    fn no_body_is_given_another_body_s_name() {
        use crate::raw::folded_name;
        use std::collections::{BTreeMap, BTreeSet};
        // Which clean names each body holds, and who owns each spelling.
        let mut owners: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
        for (i, b) in bodies().iter().enumerate() {
            for (exif, clean) in &b.models {
                for make in [&b.make, &b.clean_make] {
                    for model in [exif, clean] {
                        for n in [format!("{make} {model}"), model.clone()] {
                            owners.entry(folded_name(&n)).or_default().insert(i);
                        }
                    }
                }
            }
        }
        let mut checked = 0;
        for (i, b) in bodies().iter().enumerate() {
            let own: BTreeSet<String> = b
                .models
                .iter()
                .map(|(_, c)| folded_name(&format!("{} {c}", b.clean_make)))
                .collect();
            for (exif, clean) in &b.models {
                for (make, model) in [(&b.make, exif), (&b.clean_make, clean)] {
                    for n in other_names(make, model) {
                        for full in [format!("{make} {n}"), n] {
                            for &o in owners.get(&folded_name(&full)).into_iter().flatten() {
                                // Two entries of one clean name are one
                                // camera (a raw some firmware writes).
                                let one = o == i
                                    || bodies()[o].models.iter().any(|(_, c)| {
                                        own.contains(&folded_name(&format!(
                                            "{} {c}",
                                            bodies()[o].clean_make
                                        )))
                                    });
                                assert!(one, "{make} {model} goes by {full}, another body's");
                                checked += 1;
                            }
                        }
                    }
                }
            }
        }
        assert!(checked > 100, "{checked}");
    }

    #[test]
    fn an_exif_model_cleans_to_the_index_s_camera_and_back() {
        assert_eq!(
            cleaned_camera("Canon EOS R6m2").as_deref(),
            Some("Canon EOS R6 Mark II")
        );
        assert_eq!(
            cleaned_camera("canon eos r6m2").as_deref(),
            Some("Canon EOS R6 Mark II"),
            "case ignored"
        );
        assert_eq!(cleaned_camera("No Such Camera 9000"), None);
        assert!(
            exif_models("Canon EOS R6 Mark II")
                .iter()
                .any(|m| m == "Canon EOS R6m2")
        );
        assert!(exif_models("No Such Camera 9000").is_empty());
    }

    /// A description that will not read, or a decoder that panics on
    /// it, is an error's words and nothing worse; the index stores it
    /// as an unknown mosaic.
    #[test]
    fn a_mosaic_read_that_fails_is_an_error_not_a_panic() {
        assert_eq!(
            described(|| Err(Error::Decode("no".into()))),
            Err("decode failed: no".into())
        );
        assert_eq!(
            described(|| panic!("rawler")),
            Err("the decoder panicked".into())
        );
        assert_eq!(described(|| Ok(None)), Ok(None));
        assert_eq!(
            described(|| Ok(Some(Mosaic::XTrans))),
            Ok(Some(Mosaic::XTrans))
        );
    }

    /// A DNG's CFA tags out of shape are a mosaic of no kind the engine
    /// takes, decided before a value past the repeat is read.
    #[test]
    fn a_dngs_cfa_tags_are_taken_only_in_shape() {
        let rggb = [0, 1, 1, 2];
        assert_eq!(mosaic_from_tags(&[2, 2], &rggb, None), Mosaic::Bayer);
        let xtrans: Vec<u32> = "GGRGGBGGBGGRBRGRBGGGBGGRGGRGGBRBGBRG"
            .chars()
            .map(|c| match c {
                'R' => 0,
                'G' => 1,
                _ => 2,
            })
            .collect();
        assert_eq!(mosaic_from_tags(&[6, 6], &xtrans, None), Mosaic::XTrans);
        // The planes map the pattern's values to colors: here blue's
        // and red's are swapped, which is still Bayer; a value past the
        // planes is out of shape.
        assert_eq!(
            mosaic_from_tags(&[2, 2], &rggb, Some(&[2, 1, 0])),
            Mosaic::Bayer
        );
        assert_eq!(
            mosaic_from_tags(&[2, 2], &[0, 1, 1, 3], Some(&[0, 1, 2])),
            Mosaic::Other
        );
        // Out of shape: oversized, empty, short of the repeat, one
        // dimension only.
        assert_eq!(
            mosaic_from_tags(&[65535, 65535], &rggb, None),
            Mosaic::Other
        );
        assert_eq!(mosaic_from_tags(&[17, 1], &rggb, None), Mosaic::Other);
        assert_eq!(mosaic_from_tags(&[0, 0], &rggb, None), Mosaic::Other);
        assert_eq!(mosaic_from_tags(&[0, 2], &rggb, None), Mosaic::Other);
        assert_eq!(mosaic_from_tags(&[2, 2], &[0, 1, 1], None), Mosaic::Other);
        assert_eq!(mosaic_from_tags(&[2], &rggb, None), Mosaic::Other);
        assert_eq!(mosaic_from_tags(&[], &[], None), Mosaic::Other);
    }

    /// A panic inside the guard is the file's decode error, and says
    /// a copy in progress when the tail is zeros; the thread knows it
    /// is inside only while it is.
    #[test]
    fn a_panic_in_the_decoder_is_an_error_that_names_a_half_copy() {
        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let zeros = || half_copied(&[], TAIL as u64, &[0; TAIL], |_| None);
        let data = || half_copied(&[], TAIL as u64, &[7; TAIL], |_| None);
        let seen = std::cell::Cell::new(false);
        let copying = guarded::<()>(zeros, || {
            seen.set(inside_decoder());
            panic!("capacity overflow")
        });
        let other = guarded::<()>(data, || panic!("capacity overflow"));
        std::panic::set_hook(hook);
        assert!(seen.get(), "inside while it runs");
        assert!(!inside_decoder(), "and not after");
        let copying = copying.unwrap_err().to_string();
        assert!(copying.contains("half-copied"), "{copying}");
        assert!(copying.contains("capacity overflow"), "{copying}");
        let other = other.unwrap_err().to_string();
        assert!(!other.contains("half-copied"), "{other}");
        assert!(other.contains("gave up"), "{other}");
        // No panic, nothing changed.
        assert_eq!(guarded(zeros, || Ok(3)).unwrap(), 3);
    }

    /// A RAF head: the magic, then the six words, the offset and the
    /// length of the preview, the metadata, and the CFA data, then
    /// filler to 0x400, where the CFA data of [`a_raf`] starts.
    fn a_raf_head(words: [u32; 6]) -> Vec<u8> {
        let mut head = b"FUJIFILMCCD-RAW 0201FF383501".to_vec();
        head.resize(0x54, 0);
        for v in words {
            head.extend_from_slice(&u32::to_be_bytes(v));
        }
        head.resize(0x400, 0x55);
        head
    }

    /// A RAF of `body` after the head, its header naming `cfa` bytes
    /// of CFA data from 0x400.
    fn a_raf(cfa: usize, body: &[u8]) -> Vec<u8> {
        let words = [0x100, 0x200, 0x300, 0x100, 0x400, cfa as u32];
        [a_raf_head(words), body.to_vec()].concat()
    }

    /// A folder of a test's own, removed when the test ends, passed or
    /// not.
    struct Scratch(std::path::PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "greycard-{name}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            crate::testing::remove_dir_retry(&self.0);
        }
    }

    /// A RAF is judged by its header and its sensor data, not its
    /// tail: one that holds all its sections, its CFA data not ending
    /// in zeros, is whole with a tail of zeros past them; one whose
    /// sections run past its end is refused up front; one whose CFA
    /// data ends in zeros is refused up front when it is compressed,
    /// rotated, or of a shape the dummy read cannot give, and when it
    /// is none of those is left to its decoded rows; a panic on it
    /// names a half copy either way. One too short for a header falls
    /// back to the tail.
    #[test]
    fn a_raf_is_judged_by_its_header() {
        let data = vec![0x33; 3 * TAIL];
        let padded = [data.clone(), vec![0; TAIL]].concat();
        let whole = a_raf(data.len(), &padded);
        assert_eq!(half_copied_bytes(&whole), None);
        // The dummy read is asked for only when the data ends in zeros.
        let unasked = || -> Result<Option<RafShape>> { panic!("the shape is not needed") };
        assert_eq!(refuse_a_half_copy(&whole, unasked).unwrap(), UpFront::Whole);

        let past = a_raf(data.len() + 1, &data);
        assert_eq!(half_copied_bytes(&past), Some(RAF_HALF_COPIED));
        match refuse_a_half_copy(&past, unasked) {
            Err(Error::Decode(text)) => assert_eq!(text, RAF_HALF_COPIED),
            other => panic!("{other:?}"),
        }

        // Full size, as a copier that sets the length first leaves it,
        // the CFA data's last 64 KiB zeros, as a whole uncompressed
        // X-Trans 5 HR file's are too. Stored uncompressed (the data
        // as long as width * height * bps / 8) and not rotated, it is
        // left to its rows; compressed, rotated, or with no shape to
        // be had, it is refused. A panic on it names a half copy; one
        // byte of data in them, and it is whole.
        let preallocated = a_raf(padded.len(), &padded);
        let shape = |width, rotated| {
            move || {
                Ok(Some(RafShape {
                    width,
                    height: 512,
                    bps: 16,
                    rotated,
                }))
            }
        };
        assert_eq!(
            refuse_a_half_copy(&preallocated, shape(256, false)).unwrap(),
            UpFront::JudgeRows
        );
        for refused in [
            refuse_a_half_copy(&preallocated, shape(257, false)),
            refuse_a_half_copy(&preallocated, shape(256, true)),
            refuse_a_half_copy(&preallocated, || Ok(None)),
        ] {
            match refused {
                Err(Error::Decode(text)) => assert_eq!(text, HALF_COPIED),
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(half_copied_bytes(&preallocated), Some(HALF_COPIED));
        let mut one = preallocated.clone();
        one[0x400 + padded.len() - TAIL] = 1;
        assert_eq!(half_copied_bytes(&one), None);
        // CFA data shorter than the span: the header alone.
        assert_eq!(half_copied_bytes(&a_raf(TAIL - 1, &[0; TAIL])), None);

        // An offset at u32::MAX lies past the end, without overflow;
        // a section of no length ends where it starts.
        let far = [0x100, 0x200, u32::MAX, 0x100, 0x400, 0x100];
        let far = [a_raf_head(far), vec![0x33; 0x100]].concat();
        assert_eq!(half_copied_bytes(&far), Some(RAF_HALF_COPIED));
        let empty = [0x100, 0, 0x300, 0, 0x400, 0x100];
        let empty = [a_raf_head(empty), vec![0x33; 0x100]].concat();
        assert_eq!(half_copied_bytes(&empty), None);

        // Not a RAF: the tail rule, up front too.
        let other = [b"II*\0".to_vec(), padded.clone()].concat();
        assert_eq!(half_copied_bytes(&other), Some(HALF_COPIED));
        match refuse_a_half_copy(&other, unasked) {
            Err(Error::Decode(text)) => assert_eq!(text, HALF_COPIED),
            other => panic!("{other:?}"),
        }
        let mut wrong = whole.clone();
        wrong[0] = b'X';
        assert_eq!(half_copied_bytes(&wrong), Some(HALF_COPIED));
        // A head too short for a RAF's header: the tail rule too.
        let short = &a_raf(0, &[])[..RAF_HEAD - 1];
        let len = TAIL as u64;
        let none = |_| None;
        assert_eq!(half_copied(short, len, &[0; TAIL], none), Some(HALF_COPIED));
        assert_eq!(half_copied(short, len, &[1; TAIL], none), None);
        assert_eq!(half_copied_bytes(short), None, "too short to say");

        // From a path, and in a panic's words.
        let dir = Scratch::new("raf-head");
        let read = |bytes: &[u8], name: &str| {
            let path = dir.0.join(name);
            std::fs::write(&path, bytes).unwrap();
            half_copy_at(&path)
        };
        assert_eq!(read(&whole, "whole.RAF"), None);
        assert_eq!(read(&past, "past.RAF"), Some(RAF_HALF_COPIED));
        assert_eq!(read(&preallocated, "copying.RAF"), Some(HALF_COPIED));
        assert_eq!(read(&one, "one.RAF"), None);
        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let gave_up = guarded::<()>(|| half_copied_bytes(&past), || panic!("off the end"));
        std::panic::set_hook(hook);
        let gave_up = gave_up.unwrap_err().to_string();
        assert!(gave_up.contains(RAF_HALF_COPIED), "{gave_up}");
    }

    /// A RAF rawler parses, its header, EXIF, and metadata built here:
    /// `model`'s, naming a picture of 256 by `height` and 256 KiB of
    /// CFA data, all zeros.
    fn a_raf_ending_in_zeros(model: &str, height: u16) -> Vec<u8> {
        const CFA: usize = 256 * 512 * 2;
        let entry = |tag: u16, kind: u16, count: usize, value: usize| {
            let mut e = [tag.to_le_bytes(), kind.to_le_bytes()].concat();
            e.extend((count as u32).to_le_bytes());
            e.extend((value as u32).to_le_bytes());
            e
        };
        // IFD0 of three entries at 8, the EXIF IFD of one at 50, then
        // the values.
        let make = b"FUJIFILM\0";
        let model = [model.as_bytes(), b"\0"].concat();
        // The maker note: its name, its IFD's offset, and an empty IFD.
        let note = b"FUJIFILM\x0c\0\0\0\0\0\0\0\0\0".as_slice();
        assert!(model.len() > 4, "a value of four bytes sits in its entry");
        let (make_at, model_at) = (68, 68 + make.len());
        let note_at = model_at + model.len();
        let tiff = [
            b"II*\0\x08\0\0\0\x03\0".to_vec(),
            entry(0x010f, 2, make.len(), make_at),
            entry(0x0110, 2, model.len(), model_at),
            entry(0x8769, 4, 1, 50),
            vec![0; 4],
            vec![1, 0],
            entry(0x927c, 7, note.len(), note_at),
            vec![0; 4],
            make.to_vec(),
            model,
            note.to_vec(),
        ]
        .concat();
        // The metadata: the size, height first, and the white balance.
        let mut meta = 2u32.to_be_bytes().to_vec();
        for v in [0x0100, 4, height, 256, 0x2ff0, 8, 302, 600, 302, 500] {
            meta.extend(v.to_be_bytes());
        }
        let exif = [b"\xff\xd8\xff\xe1\0\0Exif\0\0".to_vec(), tiff].concat();
        let meta_at = 0x100 + exif.len();
        let words = [0x100, exif.len(), meta_at, meta.len(), 0x400, CFA];
        let mut file = a_raf_head(words.map(|w| w as u32));
        file[0x100..meta_at].copy_from_slice(&exif);
        file[meta_at..meta_at + meta.len()].copy_from_slice(&meta);
        file.resize(0x400 + CFA, 0);
        file
    }

    /// A RAF whose CFA data ends in zeros, from a body rawler does not
    /// know, is told as the unknown camera it is, not as a half copy;
    /// a known body's is still judged: refused when compressed, left to
    /// its rows when not. One cut short is a half copy from any body.
    #[test]
    fn a_raf_of_an_unknown_body_is_no_half_copy() {
        let judged = |file: &[u8]| {
            let source = RawSource::new_from_slice(file);
            refuse_a_half_copy(source.buf(), || raf_shape(&source))
        };
        let unknown = a_raf_ending_in_zeros("X-T99", 512);
        assert_eq!(half_copied_bytes(&unknown), Some(HALF_COPIED));
        match RawlerDecoder.decode_bytes(&unknown) {
            Err(Error::Unsupported(text)) => assert_eq!(text, "FUJIFILM X-T99: Unknown camera"),
            other => panic!("{other:?}"),
        }

        let whole = a_raf_ending_in_zeros("X-T5", 512);
        assert_eq!(judged(&whole).unwrap(), UpFront::JudgeRows);
        let compressed = a_raf_ending_in_zeros("X-T5", 513);
        match judged(&compressed) {
            Err(Error::Decode(text)) => assert_eq!(text, HALF_COPIED),
            other => panic!("{other:?}"),
        }

        for file in [unknown, whole] {
            match judged(&file[..file.len() - 1]) {
                Err(Error::Decode(text)) => assert_eq!(text, RAF_HALF_COPIED),
                other => panic!("{other:?}"),
            }
        }
    }

    /// A copy that stopped short leaves the last row inside the crop
    /// zeros; dead rows below the crop may be zeros in a whole file,
    /// and are not looked at, nor are columns beside the crop. Without
    /// a crop, the frame's last row. Only a frame the up-front check
    /// left to its rows, with a black above zero, is refused.
    #[test]
    fn a_raf_is_judged_by_its_last_cropped_row() {
        let frame = |crop, zero_rows: std::ops::Range<usize>, f32: bool| {
            let mut f = crate::develop::tests::flat_frame();
            (f.width, f.height, f.crop) = (6, 6, crop);
            let v: Vec<u16> = (0..36)
                .map(|i| {
                    if zero_rows.contains(&(i / 6)) {
                        0
                    } else {
                        1020 + i as u16
                    }
                })
                .collect();
            f.samples = if f32 {
                Samples::F32(v.iter().map(|&s| f32::from(s)).collect())
            } else {
                Samples::U16(v)
            };
            f
        };
        let cropped = Rect {
            x: 0,
            y: 0,
            width: 6,
            height: 5,
        };
        let crop = Some(cropped);
        for f32 in [false, true] {
            assert!(!last_row_unwritten(&frame(crop, 0..0, f32)));
            assert!(!last_row_unwritten(&frame(crop, 5..6, f32)), "dead row");
            assert!(last_row_unwritten(&frame(crop, 4..6, f32)));
            assert!(last_row_unwritten(&frame(crop, 4..5, f32)));
            assert!(last_row_unwritten(&frame(None, 5..6, f32)));
            assert!(!last_row_unwritten(&frame(None, 4..5, f32)));
        }
        // One sample of data in the row is enough; a column beside the
        // crop is not looked at.
        let inset = Some(Rect {
            x: 2,
            width: 3,
            ..cropped
        });
        let with = |crop, at: usize| {
            let mut f = frame(crop, 4..6, false);
            if let Samples::U16(v) = &mut f.samples {
                v[4 * 6 + at] = 1;
            }
            f
        };
        assert!(!last_row_unwritten(&with(crop, 3)));
        assert!(!last_row_unwritten(&with(inset, 2)));
        assert!(!last_row_unwritten(&with(inset, 4)));
        assert!(last_row_unwritten(&with(inset, 1)), "left of the crop");
        assert!(last_row_unwritten(&with(inset, 5)), "right of the crop");
        // A crop that `validate` would refuse says nothing, and does
        // not panic.
        let past = Some(Rect {
            height: 7,
            ..cropped
        });
        assert!(!last_row_unwritten(&frame(past, 0..6, false)));
        let empty = Some(Rect {
            height: 0,
            ..cropped
        });
        assert!(!last_row_unwritten(&frame(empty, 0..6, false)));

        // What `decode_source` asks: only a frame left to its rows is
        // judged, and only under a black above zero.
        let unwritten = frame(crop, 4..6, false);
        match judge_rows(&unwritten, UpFront::JudgeRows) {
            Err(Error::Decode(text)) => assert_eq!(text, HALF_COPIED),
            other => panic!("{other:?}"),
        }
        assert!(judge_rows(&unwritten, UpFront::Whole).is_ok());
        assert!(judge_rows(&frame(crop, 5..6, false), UpFront::JudgeRows).is_ok());
        let mut no_black = unwritten.clone();
        no_black.levels.black = LevelPattern::uniform(0.0, 1);
        assert!(judge_rows(&no_black, UpFront::JudgeRows).is_ok());
    }

    /// The wiring, on a real RAF named by `GREYCARD_RAF_SAMPLE` (none
    /// may sit in the repo): it decodes whole, and with the second half
    /// of its CFA data zeroed, as a copier that sets the length first
    /// leaves it, it is refused as a half copy and does not panic. An
    /// uncompressed X-H2 or X-T5 file is the case this pins: refused
    /// by its rows after the decode, where a compressed one is refused
    /// by its bytes before it. It swaps the process's panic hook, as
    /// the header test does, so run it on its own, by name.
    #[test]
    #[ignore = "needs a RAF in GREYCARD_RAF_SAMPLE"]
    fn a_half_copied_raf_sample_is_refused() {
        let path = std::env::var_os("GREYCARD_RAF_SAMPLE").expect("GREYCARD_RAF_SAMPLE");
        let whole = std::fs::read(path).unwrap();
        assert!(whole.starts_with(RAF_MAGIC), "not a RAF");
        RawlerDecoder.decode_bytes(&whole).unwrap();
        let (at, len) = (be_u32_at(&whole, 0x64), be_u32_at(&whole, 0x68));
        let (at, len) = (at as usize, len as usize);
        let mut copying = whole.clone();
        copying[at + len / 2..at + len].fill(0);
        let hook = std::panic::take_hook();
        let panicked = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = panicked.clone();
        std::panic::set_hook(Box::new(move |_| {
            seen.store(true, std::sync::atomic::Ordering::SeqCst)
        }));
        let refused = RawlerDecoder.decode_bytes(&copying);
        std::panic::set_hook(hook);
        match refused {
            Err(Error::Decode(text)) => assert_eq!(text, HALF_COPIED),
            other => panic!("{other:?}"),
        }
        assert!(
            !panicked.load(std::sync::atomic::Ordering::SeqCst),
            "no panic on the way"
        );
    }

    #[test]
    fn only_a_whole_tail_of_zeros_is_a_copy_in_progress() {
        assert!(ends_in_zeros(&vec![0; TAIL]));
        assert!(
            !ends_in_zeros(&vec![0; TAIL - 1]),
            "a file too short to say"
        );
        let mut one = vec![0; TAIL];
        one[TAIL / 2] = 1;
        assert!(!ends_in_zeros(&one));
    }

    /// How [`a_tiff_raw`] lays out its raw data.
    #[derive(Clone, Copy)]
    struct TiffRaw {
        little: bool,
        tiles: bool,
        /// Strips or tiles the raw data is cut into.
        pieces: usize,
        /// Bytes of zeros the second image names at the end.
        aux: usize,
        /// The second image's NewSubfileType, if it has one.
        aux_subfile: Option<u16>,
        /// Bytes of zeros after everything named.
        appended: usize,
        /// Bytes the piece ending last claims past the file's end.
        past: u32,
        /// The pieces listed last to first, out of file order.
        reversed: bool,
        /// Offsets, counts listed as SHORT rather than LONG.
        short_offsets: bool,
        short_counts: bool,
        /// Counts left off the end of the counts list.
        counts_dropped: usize,
        /// Every count 0, as a Panasonic RW2's are.
        zero_counts: bool,
    }

    const Z6III: TiffRaw = TiffRaw {
        little: true,
        tiles: false,
        pieces: 1,
        aux: 384 * 256 * 3 / 2,
        aux_subfile: None,
        appended: 0,
        past: 0,
        reversed: false,
        short_offsets: false,
        short_counts: false,
        counts_dropped: 0,
        zero_counts: false,
    };

    /// A TIFF-shaped raw as a Nikon Z6III on firmware 2.01 writes one:
    /// a first directory (NewSubfileType 1) naming two sub-directories,
    /// the raw's (NewSubfileType 0) and a second image's, then `raw` as
    /// the raw's strips or tiles, the second image's zeros last. No
    /// real raw's bytes: the shape alone.
    fn a_tiff_raw(raw: &[u8], t: TiffRaw) -> Vec<u8> {
        let w16 = |v: u16| {
            if t.little {
                v.to_le_bytes()
            } else {
                v.to_be_bytes()
            }
        };
        let w32 = |v: u32| {
            if t.little {
                v.to_le_bytes()
            } else {
                v.to_be_bytes()
            }
        };
        let (offsets_tag, counts_tag) = if t.tiles {
            (0x0144, 0x0145)
        } else {
            (0x0111, 0x0117)
        };
        // Header 8, first directory 30, its list of two 8, the raw's
        // directory 42, the second image's 42.
        let (ifd0, list, sub_a, sub_b, arrays) = (8u32, 38u32, 46u32, 88u32, 130u32);
        let n = t.pieces;
        let list_bytes = |short: bool, n: usize| if short { 2 * n } else { 4 * n };
        let off_bytes = list_bytes(t.short_offsets, n);
        let cnt_n = n - t.counts_dropped;
        let cnt_bytes = list_bytes(t.short_counts, cnt_n);
        let outside = |b: usize| if b > 4 { b } else { 0 };
        let data = (arrays as usize + outside(off_bytes) + outside(cnt_bytes) + 15) & !15;
        let cut = raw.len() / n;
        let mut starts: Vec<u32> = (0..n).map(|i| (data + i * cut) as u32).collect();
        let mut lengths: Vec<u32> = (0..n)
            .map(|i| if i + 1 == n { raw.len() - i * cut } else { cut } as u32)
            .collect();
        *lengths.last_mut().unwrap() += t.past;
        if t.zero_counts {
            lengths.fill(0);
        }
        if t.reversed {
            starts.reverse();
            lengths.reverse();
        }
        lengths.truncate(cnt_n);
        let encode = |short: bool, vals: &[u32]| -> Vec<u8> {
            vals.iter()
                .flat_map(|&v| {
                    if short {
                        w16(u16::try_from(v).unwrap()).to_vec()
                    } else {
                        w32(v).to_vec()
                    }
                })
                .collect()
        };
        let (off_list, cnt_list) = (
            encode(t.short_offsets, &starts),
            encode(t.short_counts, &lengths),
        );
        let mut cursor = arrays;
        let mut place = |list: &[u8]| -> [u8; 4] {
            if list.len() <= 4 {
                let mut v = [0; 4];
                v[..list.len()].copy_from_slice(list);
                v
            } else {
                let at = cursor;
                cursor += list.len() as u32;
                w32(at)
            }
        };
        let (off_value, cnt_value) = (place(&off_list), place(&cnt_list));
        let kind = |short: bool| if short { 3 } else { 4 };
        let aux_at = (data + raw.len()) as u32;
        let mut f = Vec::new();
        f.extend_from_slice(if t.little { b"II" } else { b"MM" });
        f.extend_from_slice(&w16(42));
        f.extend_from_slice(&w32(ifd0));
        let dir = |f: &mut Vec<u8>, entries: &[(u16, u16, u32, [u8; 4])]| {
            f.extend_from_slice(&w16(entries.len() as u16));
            for &(tag, kind, count, value) in entries {
                f.extend_from_slice(&w16(tag));
                f.extend_from_slice(&w16(kind));
                f.extend_from_slice(&w32(count));
                f.extend_from_slice(&value);
            }
            f.extend_from_slice(&w32(0));
        };
        let short = |v: u16| {
            let b = w16(v);
            [b[0], b[1], 0, 0]
        };
        dir(
            &mut f,
            &[(0x00fe, 3, 1, short(1)), (0x014a, 4, 2, w32(list))],
        );
        f.extend_from_slice(&w32(sub_a));
        f.extend_from_slice(&w32(sub_b));
        dir(
            &mut f,
            &[
                (0x00fe, 3, 1, short(0)),
                (offsets_tag, kind(t.short_offsets), n as u32, off_value),
                (counts_tag, kind(t.short_counts), cnt_n as u32, cnt_value),
            ],
        );
        // Without a NewSubfileType, an ImageWidth in its place.
        let first = match t.aux_subfile {
            Some(v) => (0x00fe, 3, 1, short(v)),
            None => (0x0100, 3, 1, short(384)),
        };
        dir(
            &mut f,
            &[
                first,
                (0x0111, 4, 1, w32(aux_at)),
                (0x0117, 4, 1, w32(t.aux as u32)),
            ],
        );
        assert_eq!(f.len(), arrays as usize);
        for list in [&off_list, &cnt_list] {
            if list.len() > 4 {
                f.extend_from_slice(list);
            }
        }
        f.resize(data, 0);
        f.extend_from_slice(raw);
        f.resize(f.len() + t.aux + t.appended, 0);
        f
    }

    /// Where [`super::tiff_budget::raw_data`] finds `file`'s raw data
    /// to end.
    fn raw_end(file: &[u8]) -> Option<u64> {
        crate::decode::tiff_budget::raw_data(file.len() as u64, |at, n| {
            crate::decode::tiff_budget::slice(file, at, n)
        })
        .map(|r| r.end)
    }

    /// A half-copy judgment, up front, by bytes, and by path, which
    /// must agree.
    fn judged_in(dir: &Scratch, file: &[u8]) -> Option<&'static str> {
        let path = dir.0.join("frame.NEF");
        std::fs::write(&path, file).unwrap();
        let up_front = match refuse_a_half_copy(file, || panic!("no RAF")) {
            Ok(UpFront::Whole) => None,
            Err(Error::Decode(why)) => Some(why),
            other => panic!("{other:?}"),
        };
        let (bytes, at) = (half_copied_bytes(file), half_copy_at(&path));
        assert_eq!(up_front.as_deref(), bytes);
        assert_eq!(bytes, at);
        bytes
    }

    /// Bytes of data, none of them zero.
    fn raw_bytes(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i % 251) as u8 + 1).collect()
    }

    /// A TIFF-based raw is judged by its raw data's tail where its
    /// directories place it, not the file's: a Z6III's file, its raw
    /// data ending in data and a declared image of zeros after it, is
    /// whole (issue 760); with the raw data's own tail zeros, or zeros
    /// after everything named, it is refused as before; raw data that
    /// runs past the end by more than [`PAST_END_SLACK`] is refused;
    /// where no raw data can be found, or it is too short to say, the
    /// file's tail decides. Strips or tiles, one or many, either byte
    /// order; up front, by bytes, and by path alike.
    #[test]
    fn a_tiff_raw_is_judged_by_its_raw_datas_tail() {
        let dir = Scratch::new("tiff-raw-tail");
        let judged = |file: &[u8]| judged_in(&dir, file);
        let data = raw_bytes(3 * TAIL);
        let mut zero_tail = data.clone();
        zero_tail[3 * TAIL - RAW_TAIL..].fill(0);
        let shapes = [
            Z6III,
            TiffRaw { pieces: 7, ..Z6III },
            TiffRaw {
                tiles: true,
                pieces: 4,
                ..Z6III
            },
            TiffRaw {
                little: false,
                ..Z6III
            },
            TiffRaw {
                little: false,
                tiles: true,
                pieces: 3,
                ..Z6III
            },
            TiffRaw {
                pieces: 7,
                reversed: true,
                ..Z6III
            },
            TiffRaw {
                pieces: 7,
                short_counts: true,
                ..Z6III
            },
            TiffRaw {
                little: false,
                pieces: 7,
                short_counts: true,
                reversed: true,
                ..Z6III
            },
        ];
        for t in shapes {
            let whole = a_tiff_raw(&data, t);
            assert!(ends_in_zeros(&whole[whole.len() - TAIL..]), "the old rule");
            assert_eq!(judged(&whole), None);
            assert_eq!(judged(&a_tiff_raw(&zero_tail, t)), Some(HALF_COPIED));
            let appended = TiffRaw {
                aux: 0,
                appended: TAIL,
                ..t
            };
            assert_eq!(judged(&a_tiff_raw(&zero_tail, appended)), Some(HALF_COPIED));
            assert_eq!(judged(&a_tiff_raw(&data, appended)), Some(HALF_COPIED));
            // Zeros past the images named, short of a whole tail: the
            // named image's zeros decide, as in a whole Z6III file.
            let little_more = TiffRaw {
                appended: TAIL - 1,
                ..t
            };
            assert_eq!(judged(&a_tiff_raw(&data, little_more)), None);
            // Raw data ending in zeros, the file in data: no more
            // refused than before, as a black edge stored uncompressed
            // may be zeros.
            let aux = TiffRaw { aux: 0, ..t };
            let mut ends_in_data = a_tiff_raw(&zero_tail, aux);
            ends_in_data.extend_from_slice(&[9; 16]);
            assert_eq!(judged(&ends_in_data), None);
            // Past the end by more than the slack: refused; within it,
            // the file's tail decides (zeros here). A SHORT count cannot
            // claim so much.
            if t.short_counts {
                continue;
            }
            let past = TiffRaw {
                past: (t.aux + t.appended) as u32 + PAST_END_SLACK as u32 + 1,
                ..t
            };
            assert_eq!(judged(&a_tiff_raw(&data, past)), Some(RAF_HALF_COPIED));
            let near = TiffRaw {
                past: (t.aux + t.appended) as u32 + PAST_END_SLACK as u32,
                ..t
            };
            assert_eq!(judged(&a_tiff_raw(&data, near)), Some(HALF_COPIED));
        }

        // A copy cut short mid-raw, its last bytes data: the old rule
        // let it through, its directories name data past the end.
        let aux = TiffRaw { aux: 0, ..Z6III };
        let whole = a_tiff_raw(&data, aux);
        let mid = &whole[..whole.len() - 3 * TAIL / 2];
        assert_eq!(judged(mid), Some(RAF_HALF_COPIED));
        // A whole file whose count overshoots a little, as rawler reads
        // past for some formats: the file's tail decides, and it is data.
        let short_by = &whole[..whole.len() - 100];
        assert_eq!(judged(short_by), None);

        // No raw data to be found (the first directory's SubIFDs point
        // past the end), or too short to say: the file's tail decides.
        let mut lost = a_tiff_raw(&data, Z6III);
        lost[30..34].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(raw_end(&lost), None);
        assert_eq!(judged(&lost), Some(HALF_COPIED));
        let lost_len = lost.len();
        lost[lost_len - 1] = 1;
        assert_eq!(judged(&lost), None);
        let appended = TiffRaw {
            aux: 0,
            appended: TAIL,
            ..Z6III
        };
        let short = a_tiff_raw(&data[..RAW_TAIL - 1], appended);
        assert_eq!(judged(&short), Some(HALF_COPIED));
    }

    /// The raw data is the largest image marked NewSubfileType 0 or not
    /// marked: a larger one marked 1 (a preview) is passed over, a
    /// larger unmarked one taken. The piece ending last gives the end,
    /// wherever it is listed; SHORT lists read as LONG ones.
    #[test]
    fn the_raw_data_is_the_largest_full_image() {
        let dir = Scratch::new("tiff-raw-pick");
        let data = raw_bytes(3 * TAIL);
        let big = TiffRaw {
            aux: 4 * TAIL,
            ..Z6III
        };
        let marked = a_tiff_raw(
            &data,
            TiffRaw {
                aux_subfile: Some(1),
                ..big
            },
        );
        let raw_ends = (marked.len() - 4 * TAIL) as u64;
        assert_eq!(raw_end(&marked), Some(raw_ends));
        assert_eq!(judged_in(&dir, &marked), None);
        let unmarked = a_tiff_raw(&data, big);
        assert_eq!(raw_end(&unmarked), Some(unmarked.len() as u64));
        assert_eq!(judged_in(&dir, &unmarked), Some(HALF_COPIED), "its zeros");
        let zero_marked = a_tiff_raw(
            &data,
            TiffRaw {
                aux_subfile: Some(0),
                ..big
            },
        );
        assert_eq!(raw_end(&zero_marked), Some(zero_marked.len() as u64));

        let ends = |t: TiffRaw, raw: &[u8]| {
            let file = a_tiff_raw(raw, t);
            assert_eq!(raw_end(&file), Some((file.len() - t.aux) as u64));
        };
        let reversed = TiffRaw {
            pieces: 7,
            reversed: true,
            ..Z6III
        };
        ends(reversed, &data);
        // SHORT offsets need a raw near the head; inline when one.
        let small = raw_bytes(40_000);
        for (pieces, short_offsets, short_counts) in [
            (4, true, true),
            (4, true, false),
            (4, false, true),
            (1, true, true),
            (2, true, true),
        ] {
            for little in [true, false] {
                let t = TiffRaw {
                    little,
                    pieces,
                    short_offsets,
                    short_counts,
                    aux_subfile: Some(1),
                    ..Z6III
                };
                ends(t, &small);
                assert_eq!(judged_in(&dir, &a_tiff_raw(&small, t)), None);
            }
        }
    }

    /// Strip lists of two lengths, or counts of 0 (a Panasonic RW2's),
    /// name no raw data: the file's tail decides.
    #[test]
    fn a_raw_named_by_mismatched_or_empty_lists_falls_back() {
        let dir = Scratch::new("tiff-raw-lists");
        let data = raw_bytes(3 * TAIL);
        let shape = TiffRaw {
            aux_subfile: Some(1),
            pieces: 4,
            ..Z6III
        };
        // Matched, the raw's tail holds data and the file is whole.
        assert_eq!(judged_in(&dir, &a_tiff_raw(&data, shape)), None);
        for t in [
            TiffRaw {
                counts_dropped: 1,
                ..shape
            },
            TiffRaw {
                zero_counts: true,
                ..shape
            },
        ] {
            let file = a_tiff_raw(&data, t);
            assert_eq!(raw_end(&file), None);
            assert_eq!(judged_in(&dir, &file), Some(HALF_COPIED));
        }
    }

    /// An RW2-shaped file: its header's magic (85 for an RW2), its
    /// PanaWidth, PanaLength, BitsPerSample, and RawFormat, its
    /// StripByteCounts, and whether a RawDataOffset names the data's
    /// place, beside a StripOffsets of 0xFFFFFFFF, as a DC-S1R writes
    /// them, or its StripOffsets does.
    #[derive(Clone, Copy)]
    struct Rw2Shape {
        magic: u16,
        width: u32,
        height: u32,
        bits: u32,
        format: u32,
        count: u32,
        raw_data_offset: bool,
    }

    /// The file of an [`Rw2Shape`]: one directory, then `raw` to the
    /// end of the file. No real raw's bytes: the shape alone.
    fn an_rw2(raw: &[u8], t: Rw2Shape) -> Vec<u8> {
        // Header 8, the directory at most 90, and the data at a round
        // place.
        let data = 128u32;
        let mut entries = vec![
            (0x0002u16, t.width),
            (0x0003, t.height),
            (0x000a, t.bits),
            (0x002d, t.format),
            (0x0111, if t.raw_data_offset { u32::MAX } else { data }),
            (0x0117, t.count),
        ];
        if t.raw_data_offset {
            entries.push((0x0118, data));
        }
        let mut f = b"II".to_vec();
        f.extend_from_slice(&t.magic.to_le_bytes());
        f.extend_from_slice(&8u32.to_le_bytes());
        f.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        for (tag, value) in entries {
            f.extend_from_slice(&tag.to_le_bytes());
            f.extend_from_slice(&4u16.to_le_bytes());
            f.extend_from_slice(&1u32.to_le_bytes());
            f.extend_from_slice(&value.to_le_bytes());
        }
        f.resize(data as usize, 0);
        f.extend_from_slice(raw);
        f
    }

    /// A DC-S1R's shape, of 14-bit samples in RawFormat 6 (16 bytes to
    /// 11 pixels), and the bytes its raw data takes.
    const S1R: Rw2Shape = Rw2Shape {
        magic: 85,
        width: 440,
        height: 320,
        bits: 14,
        format: 6,
        count: S1R_BYTES as u32,
        raw_data_offset: true,
    };
    const S1R_BYTES: usize = 440 / 11 * 16 * 320;

    /// An RW2's raw data starts at its RawDataOffset, whatever its
    /// StripOffsets says: a DC-S1R's file, whose StripOffsets is a
    /// placeholder, is whole (issue 865); cut short, or ending in
    /// zeros, it is still refused. In a TIFF that is no RW2 the tag is
    /// MinSampleValue, and names no place.
    #[test]
    fn an_rw2_is_judged_from_its_raw_data_offset() {
        let dir = Scratch::new("rw2-raw-data-offset");
        let data = raw_bytes(S1R_BYTES);
        let whole = an_rw2(&data, S1R);
        assert_eq!(raw_end(&whole), Some(whole.len() as u64));
        assert_eq!(judged_in(&dir, &whole), None);

        let cut = &whole[..whole.len() - PAST_END_SLACK as usize - 1];
        assert_eq!(judged_in(&dir, cut), Some(RAF_HALF_COPIED));

        let mut zero_tail = data.clone();
        zero_tail[S1R_BYTES - TAIL..].fill(0);
        let preallocated = an_rw2(&zero_tail, S1R);
        assert_eq!(judged_in(&dir, &preallocated), Some(HALF_COPIED));

        let no_rw2 = an_rw2(&data, Rw2Shape { magic: 42, ..S1R });
        assert_eq!(
            raw_end(&no_rw2),
            Some(u64::from(u32::MAX) + data.len() as u64)
        );
    }

    /// An RW2's StripByteCounts is not judged by, since rawler never
    /// reads it: a whole file whose count claims two bytes a pixel for
    /// compressed or packed data, or anything else, is not refused, its
    /// data placed by StripOffsets or by RawDataOffset. A file that
    /// holds less than its format needs is, whatever its count.
    #[test]
    fn an_rw2s_strip_byte_counts_is_not_believed() {
        let dir = Scratch::new("rw2-strip-byte-counts");
        let (width, height) = (1260u32, 330u32);
        let pixels = (width * height) as usize;
        let block = |a_block: usize| pixels / a_block * 16;
        let shape = |format, bits, raw_data_offset| Rw2Shape {
            magic: 85,
            width,
            height,
            bits,
            format,
            count: 0,
            raw_data_offset,
        };
        let v5 = |a_packet: usize| pixels.div_ceil(1024 * a_packet) * 0x4000;
        // 11 pixels to a block: a width of its own.
        let v6 = Rw2Shape {
            width: 1265,
            ..shape(6, 14, true)
        };
        let compressed = [
            (shape(3, 12, false), block(14)),
            (shape(4, 12, false), block(14)),
            (shape(4, 12, true), block(14)),
            (shape(5, 12, true), v5(10)),
            (shape(5, 14, true), v5(9)),
            (shape(6, 12, true), block(14)),
            (v6, 1265 / 11 * 16 * height as usize),
            (shape(7, 14, true), block(9)),
        ];
        for (t, need) in compressed {
            let data = raw_bytes(need);
            for count in [2 * pixels as u32, u32::MAX, need as u32, 0] {
                let whole = an_rw2(&data, Rw2Shape { count, ..t });
                let of = (t.format, t.bits, t.raw_data_offset, count);
                assert_eq!(judged_in(&dir, &whole), None, "{of:?}");
                assert_eq!(raw_end(&whole), Some(whole.len() as u64), "{of:?}");
                let cut = &whole[..whole.len() - PAST_END_SLACK as usize - 1];
                assert_eq!(judged_in(&dir, cut), Some(RAF_HALF_COPIED), "{of:?}");
            }
        }

        // Without a RawDataOffset, two bytes a pixel and packed 12-bit
        // samples are told by how much the file holds, as rawler does.
        let old = Rw2Shape {
            count: u32::MAX,
            ..shape(0, 12, false)
        };
        let packed = (width * 3 / 2 + (width + 2) / 10) as usize * height as usize;
        for need in [2 * pixels, packed] {
            let whole = an_rw2(&raw_bytes(need), old);
            assert_eq!(raw_end(&whole), Some(whole.len() as u64));
            assert_eq!(judged_in(&dir, &whole), None);
        }

        // A format whose size we cannot tell is left to the file's tail.
        let v8 = Rw2Shape {
            count: u32::MAX,
            ..shape(8, 14, true)
        };
        let mut file = an_rw2(&raw_bytes(3 * TAIL), v8);
        assert_eq!(raw_end(&file), None);
        assert_eq!(judged_in(&dir, &file), None);
        let tail = file.len() - TAIL;
        file[tail..].fill(0);
        assert_eq!(judged_in(&dir, &file), Some(HALF_COPIED));

        // Sizes no sensor has do not overflow.
        for (format, raw_data_offset) in [(0, false), (4, true), (5, true), (6, true)] {
            let huge = Rw2Shape {
                width: u32::MAX,
                height: u32::MAX,
                ..shape(format, 14, raw_data_offset)
            };
            let _ = judged_in(&dir, &an_rw2(&raw_bytes(TAIL), huge));
        }
    }

    /// An RW2 of a body rawler knows, in RawFormat 8, whose directory
    /// says `width` by `height`: the directory and a few bytes of data.
    fn an_rw2_of(width: u32, height: u32) -> Vec<u8> {
        let (make_at, model_at, data) = (256u32, 272, 512);
        let long = |tag: u16, value: u32| (tag, 4u16, 1u32, value);
        let entries = [
            long(0x0002, width),
            long(0x0003, height),
            long(0x000a, 14),
            long(0x002d, 8),
            (0x010f, 2, 10, make_at),
            (0x0110, 2, 7, model_at),
            long(0x0111, u32::MAX),
            long(0x0117, 0),
            long(0x0118, data),
        ];
        let mut f = b"IIU\0".to_vec();
        f.extend_from_slice(&8u32.to_le_bytes());
        f.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        for (tag, kind, count, value) in entries {
            f.extend_from_slice(&tag.to_le_bytes());
            f.extend_from_slice(&kind.to_le_bytes());
            f.extend_from_slice(&count.to_le_bytes());
            f.extend_from_slice(&value.to_le_bytes());
        }
        f.resize(make_at as usize, 0);
        f.extend_from_slice(b"Panasonic\0");
        f.resize(model_at as usize, 0);
        f.extend_from_slice(b"DC-GH7\0");
        f.resize(data as usize, 0);
        f.extend_from_slice(&raw_bytes(4096));
        f
    }

    /// An RW2 is held to [`MAX_RAW_PIXELS`] before rawler is asked for
    /// its image, for its samples or for a description of it; at the cap
    /// and under it, it is rawler's to read or refuse. Every way into a
    /// raw comes back with an answer.
    #[test]
    fn an_rw2_past_the_pixel_cap_is_refused_before_the_decoder() {
        let past = |e: &str| e.contains("more than the 1073 megapixels");
        let asked = |file: &[u8], dummy| {
            let source = RawSource::new_from_slice(file);
            let decoder = decoder_of(&source).unwrap();
            raw_image_of(
                decoder.as_ref(),
                &source,
                &RawDecodeParams::default(),
                dummy,
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
        };
        for dummy in [false, true] {
            let over = asked(&an_rw2_of(1 << 15, (1 << 15) + 1), dummy);
            assert!(over.as_ref().is_err_and(|e| past(e)), "{over:?}");
            let at = asked(&an_rw2_of(1 << 15, 1 << 15), dummy);
            assert!(!at.as_ref().is_err_and(|e| past(e)), "{at:?}");
        }

        let dir = Scratch::new("rw2-pixel-cap");
        let path = dir.0.join("claims.RW2");
        std::fs::write(&path, an_rw2_of(1 << 24, 1 << 24)).unwrap();
        let refused = |r: Result<()>| match r {
            Err(Error::Decode(e)) => assert!(past(&e), "{e}"),
            r => panic!("{r:?}"),
        };
        refused(RawlerDecoder.decode_path(&path).map(|_| ()));
        refused(white_path(&path).map(|_| ()));
        refused(mosaic_path(&path).map(|_| ()));
        let _ = index_read_path(&path);
        let _ = probe_path(&path);
        let _ = stance_path(&path);
        let _ = probe_and_stance_counted(&path);
        let _ = preview_path(&path);
    }

    /// Each format's claimed size is read by its decoder's own tags and
    /// held to the one cap: at it the size stands, past it it does not.
    #[test]
    fn a_raws_claimed_size_is_read_by_its_formats_tags() {
        use ::rawler::decoders::FormatHint;
        use ::rawler::formats::tiff::reader::{GenericTiffReader, TiffReader};
        let sized = |hint, tags: [u16; 2], w: u32, h: u32| {
            let mut f = b"II*\0\x08\0\0\0\x02\0".to_vec();
            for (tag, value) in tags.into_iter().zip([w, h]) {
                f.extend(tag.to_le_bytes());
                f.extend(4u16.to_le_bytes());
                f.extend(1u32.to_le_bytes());
                f.extend(value.to_le_bytes());
            }
            f.extend(0u32.to_le_bytes());
            let tiff =
                GenericTiffReader::new(&mut std::io::Cursor::new(f), 0, 0, None, &[]).unwrap();
            claimed_size(hint, tiff.root_ifd())
        };
        let image = [0x0100, 0x0101];
        for (hint, tags) in [
            (FormatHint::RW2, [0x0002, 0x0003]),
            (FormatHint::RAF, [0xf001, 0xf002]),
            (FormatHint::KDC, [0xfd00, 0xfd01]),
            (FormatHint::NEF, image),
            (FormatHint::ARW, image),
            (FormatHint::TFR, image),
        ] {
            let at = sized(hint, tags, 1 << 15, 1 << 15).unwrap();
            assert_eq!(at, (1 << 15, 1 << 15), "{hint:?}");
            assert_eq!(within_raw_cap(at.0, at.1), Ok(()));
            let (w, h) = sized(hint, tags, u32::MAX, u32::MAX).unwrap();
            assert!(within_raw_cap(w, h).is_err(), "{hint:?}");
        }
        assert_eq!(sized(FormatHint::RAF, image, 10, 10), None);
    }

    /// The cap is looked at for a format other than an RW2 or a DNG
    /// before rawler is asked for its image.
    #[test]
    fn a_3fr_past_the_pixel_cap_is_refused_before_the_decoder() {
        let tfr = |w: u32, h: u32| {
            let entries = [
                (0x0100u16, 4u16, 1u32, w),
                (0x0101, 4, 1, h),
                (0x010f, 2, 11, 256),
                (0x0110, 2, 4, 272),
                (0x0111, 4, 1, 512),
                (0xc61d, 4, 1, 65535),
            ];
            let mut f = b"II*\0\x08\0\0\0\x06\0".to_vec();
            for (tag, kind, count, value) in entries {
                f.extend(tag.to_le_bytes());
                f.extend(kind.to_le_bytes());
                f.extend(count.to_le_bytes());
                f.extend(value.to_le_bytes());
            }
            f.resize(256, 0);
            f.extend(b"Hasselblad\0");
            f.resize(272, 0);
            f.extend(b"X1D\0");
            f.resize(1024, 0);
            f
        };
        assert_eq!(refused_ahead(&tfr(1 << 15, 1 << 15)), [None, None]);
        for r in refused_ahead(&tfr(1 << 15, (1 << 15) + 1)) {
            assert!(r.is_some_and(|r| r.contains("1073 megapixels")));
        }
    }

    /// A CR3's claimed size is read from its image's `CMP1` box and held
    /// to the same cap, whichever trak it is in.
    #[test]
    fn a_cr3s_claimed_size_is_read_from_its_boxes() {
        use ::rawler::formats::bmff::ext_cr3::{cmp1::Cmp1Box, craw::CrawBox};
        use ::rawler::formats::bmff::{BoxHeader, ReadBox, trak::TrakBox};
        let trak = |w: u32, h: u32| {
            let mut body = vec![0; 8];
            body.extend(w.to_be_bytes());
            body.extend(h.to_be_bytes());
            body.resize(52, 0);
            let mut file = std::io::Cursor::new(crate::testing::heif::boxed(b"CMP1", &body));
            let header = BoxHeader::parse(&mut file).unwrap();
            let mut trak = TrakBox::default();
            trak.mdia.minf.stbl.stsd.craw = Some(CrawBox {
                cmp1: Some(Cmp1Box::read_box(&mut file, header).unwrap()),
                ..CrawBox::default()
            });
            trak
        };
        let side = 1 << 15;
        assert_eq!(traks_believed(&[]), Ok(()));
        assert_eq!(
            traks_believed(&[TrakBox::default(), trak(side, side)]),
            Ok(())
        );
        for (w, h) in [(side, side + 1), (u32::MAX, u32::MAX)] {
            let said = traks_believed(&[trak(6000, 4000), trak(w, h)]);
            assert!(said.is_err_and(|e| e.contains("1073 megapixels")));
        }
    }

    /// A strip list longer than the walk reads gives no raw data, and
    /// the file's tail decides, without reading it.
    #[test]
    fn a_huge_strip_list_falls_back_to_the_files_tail() {
        let data = vec![7u8; 3 * TAIL];
        let mut file = a_tiff_raw(&data, Z6III);
        // The raw's StripOffsets and StripByteCounts at 8M entries.
        for entry in [46 + 2 + 12, 46 + 2 + 24] {
            file[entry + 4..entry + 8].copy_from_slice(&(8u32 << 20).to_le_bytes());
        }
        assert_eq!(raw_end(&file), None);
        assert_eq!(half_copied_bytes(&file), Some(HALF_COPIED));
    }

    /// The scrubbed fixture the library's tests keep (see its note
    /// there), on which rawler's RW2 decoder once divided by zero, does
    /// not decode, by path or by bytes, and its probe and stance return
    /// rather than panic. rawler now refuses it itself (it checks the
    /// image size since dnglab d31f883f9).
    #[test]
    fn a_damaged_file_does_not_decode() {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../greycard-library/tests/fixtures/rawler-rw2-divide-by-zero.RW2");
        let _ = (probe_path(&fixture), stance_path(&fixture));
        assert!(RawlerDecoder.decode_path(&fixture).is_err());
        assert!(
            RawlerDecoder
                .decode_bytes(&std::fs::read(&fixture).unwrap())
                .is_err()
        );
    }

    thread_local! {
        /// Set, every call [`guarded`] makes panics, as rawler did on
        /// a damaged file before it learned to refuse it.
        pub(in crate::decode) static RAWLER_PANICS: std::cell::Cell<bool> =
            const { std::cell::Cell::new(false) };
    }

    /// Every way in comes back an error, not a panic, when rawler
    /// panics: what the fixture above showed while it made rawler panic.
    #[test]
    fn rawler_panicking_comes_back_an_error_every_way_in() {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../greycard-library/tests/fixtures/rawler-rw2-divide-by-zero.RW2");
        let bytes = std::fs::read(&fixture).unwrap();
        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        RAWLER_PANICS.set(true);
        let probe = probe_path(&fixture);
        let stance = stance_path(&fixture);
        let decode = RawlerDecoder.decode_path(&fixture);
        let from_bytes = RawlerDecoder.decode_bytes(&bytes);
        RAWLER_PANICS.set(false);
        std::panic::set_hook(hook);
        for e in [
            probe.map(|_| ()),
            stance.map(|_| ()),
            decode.map(|_| ()),
            from_bytes.map(|_| ()),
        ] {
            let e = e.expect_err("a panic is an error").to_string();
            assert!(e.contains("gave up"), "{e}");
        }
    }

    /// A DNG's own render read through the decoder wherever the file
    /// keeps its map (the first tag on the raw image's SubIFD, as an
    /// iPhone does, or the second on IFD 0), in the file's order, with
    /// IFD 0's tone curve; every probe says it is offered, the head's
    /// ends alone too. A file that carries none says none.
    #[test]
    fn a_dngs_own_render_is_read_where_the_file_keeps_it() {
        use crate::testing::own_render::{MapAt, map, own_render_dng};
        let dir = std::env::temp_dir().join(format!("greycard-own-render-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for at in [MapAt::RawImage, MapAt::Profile] {
            let bytes = own_render_dng(at);
            let frame = RawlerDecoder.decode_bytes(&bytes).unwrap();
            assert!(frame.own_render(), "{at:?}");
            assert_eq!(frame.dng.gain_table.as_deref(), Some(&map()), "{at:?}");
            let curve = frame.dng.tone_curve.as_ref().expect("the curve");
            assert!((curve.at(0.3) - 0.55).abs() < 1e-3, "{at:?}");
            let path = dir.join(format!("{at:?}.dng"));
            std::fs::write(&path, &bytes).unwrap();
            assert!(probe_path(&path).unwrap().own_render, "{at:?}");
            assert!(probe_ends_path(&path).unwrap().own_render, "{at:?}");
            assert!(crate::decode::own_render_path(&path), "{at:?}");
        }
        let plain = dng_bytes(
            &a_mosaic(::rawler::rawimage::BlackLevel::new(&[100u16], 1, 1, 1)),
            |_| {},
        );
        let frame = RawlerDecoder.decode_bytes(&plain).unwrap();
        assert!(!frame.own_render() && frame.dng.gain_table.is_none());
        crate::testing::remove_dir_retry(&dir);
    }

    /// A linear DNG with a gain table map and no tone curve, as a
    /// Galaxy's is, offers its own render toned by the default curve,
    /// its `BaselineExposure` carried; with the curve it tones by the
    /// file's; with neither it offers none, nor with the curve alone.
    /// Every probe says the same.
    #[test]
    fn a_linear_dngs_map_without_a_curve_is_its_own_render() {
        use crate::testing::own_render::{Linear, linear_dng};
        let dir = std::env::temp_dir().join(format!("greycard-linear-own-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let galaxy = Linear {
            level: 900,
            gain: Some(1.0),
            curve: false,
            baseline: Some(3.75),
        };
        for (l, own, file_curve) in [
            (galaxy, true, false),
            (
                Linear {
                    curve: true,
                    ..galaxy
                },
                true,
                true,
            ),
            (
                Linear {
                    gain: None,
                    ..galaxy
                },
                false,
                false,
            ),
            (
                Linear {
                    gain: None,
                    curve: true,
                    ..galaxy
                },
                false,
                true,
            ),
        ] {
            let bytes = linear_dng(l);
            let frame = RawlerDecoder.decode_bytes(&bytes).unwrap();
            assert_eq!(frame.layout, SensorLayout::Linear, "{l:?}");
            assert_eq!(frame.dng.baseline_exposure, Some(3.75), "{l:?}");
            assert_eq!(frame.own_render(), own, "{l:?}");
            assert_eq!(frame.dng.tone_curve.is_some(), file_curve, "{l:?}");
            let curve = frame.own_curve();
            match (own, file_curve) {
                (false, _) => assert!(curve.is_none(), "{l:?}"),
                (true, true) => assert!((curve.unwrap().at(0.3) - 0.55).abs() < 1e-3),
                (true, false) => {
                    assert_eq!(curve, Some(crate::tone_curve::ToneCurve::default_render()));
                }
            }
            let path = dir.join("frame.dng");
            std::fs::write(&path, &bytes).unwrap();
            assert_eq!(probe_path(&path).unwrap().own_render, own, "{l:?}");
            assert_eq!(probe_ends_path(&path).unwrap().own_render, own, "{l:?}");
            assert_eq!(crate::decode::own_render_path(&path), own, "{l:?}");
        }
        crate::testing::remove_dir_retry(&dir);
    }

    /// A small table that moves every color, its values its own.
    fn stepped_table(hues: usize, sats: usize, vals: usize) -> crate::dcp::HueSatMap {
        let mut map = crate::dcp::HueSatMap::identity(hues, sats, vals);
        for (i, e) in map.data.iter_mut().enumerate() {
            *e = [
                (i % 7) as f32 - 3.0,
                0.8 + (i % 5) as f32 * 0.05,
                0.9 - (i % 3) as f32 * 0.1,
            ];
        }
        map
    }

    /// The file's own hue maps and look table are read off IFD 0 with
    /// their encodings, each map under its illuminant, and make the
    /// file's own profile; a file with none has none.
    #[test]
    fn a_dngs_own_tables_are_read() {
        use crate::testing::own_render::{Linear, linear_dng, linear_dng_with, table_tags};
        let l = Linear {
            level: 9000,
            gain: Some(1.0),
            curve: true,
            baseline: None,
        };
        let (d65, a) = (stepped_table(4, 3, 1), stepped_table(4, 3, 1));
        let mut look = stepped_table(5, 2, 3);
        look.encoding = crate::dcp::Encoding::Srgb;
        let bytes = linear_dng_with(l, table_tags(&[(21, d65), (17, a)], Some(&look)));
        let frame = RawlerDecoder.decode_bytes(&bytes).unwrap();
        let tables = frame.dng.tables.as_ref().expect("the tables");
        let map = stepped_table(4, 3, 1);
        assert_eq!(tables.maps, [(21, map.clone()), (17, map.clone())]);
        assert_eq!(tables.look.as_deref(), Some(&look));
        let profile = crate::color::Profile::from_frame(&frame).unwrap();
        assert_eq!(profile.maps.as_ref().unwrap().primary, map);
        assert_eq!(profile.maps.as_ref().unwrap().secondary, Some(map));
        assert_eq!(profile.look.as_deref(), Some(&look));

        let plain = RawlerDecoder.decode_bytes(&linear_dng(l)).unwrap();
        assert!(plain.own_render() && plain.dng.tables.is_none());
        // The tables alone offer no render of their own.
        let alone = linear_dng_with(Linear { gain: None, ..l }, table_tags(&[], Some(&look)));
        let alone = RawlerDecoder.decode_bytes(&alone).unwrap();
        assert!(alone.dng.tables.is_some() && !alone.own_render());
    }

    /// A table whose counts do not agree with the bytes there, or whose
    /// entries are not numbers a develop can use, is left out, the file
    /// still read: a bad look table alone, a bad hue map with its pair.
    #[test]
    fn a_dngs_malformed_tables_are_left_out() {
        use crate::testing::own_render::{Linear, linear_dng_with, table_tags};
        use ::rawler::formats::tiff::Value;
        use ::rawler::tags::DngTag;
        let l = Linear {
            level: 9000,
            gain: Some(1.0),
            curve: true,
            baseline: None,
        };
        let map = stepped_table(4, 3, 1);
        let look = stepped_table(5, 2, 3);
        let good = || table_tags(&[(17, map.clone()), (21, map.clone())], Some(&look));
        // How many maps are left, and whether the look table is.
        let left = |bytes: &[u8]| {
            let frame = RawlerDecoder.decode_bytes(bytes).unwrap();
            assert!(frame.own_render());
            let tables = frame.dng.tables.as_deref().cloned().unwrap_or_default();
            (tables.maps.len(), tables.look.is_some())
        };
        let with = |tag: DngTag, value: Option<Value>| {
            let mut tags = good();
            tags.retain(|(t, _)| *t as u16 != tag as u16);
            tags.extend(value.map(|v| (tag, v)));
            left(&linear_dng_with(l, tags))
        };
        assert_eq!(left(&linear_dng_with(l, good())), (2, true));

        let huge = 4_194_304;
        let past = crate::dcp::MAX_DIVISIONS as u32 + 1;
        let dims: [Option<Vec<u32>>; 9] = [
            None,
            Some(vec![4, 3]),
            Some(vec![4, 3, 1, 1]),
            Some(vec![0, 3, 1]),
            Some(vec![12, 1, 1]),
            Some(vec![4, 3, 2]),
            Some(vec![4, 2, 1]),
            Some(vec![huge, huge, huge]),
            Some(vec![past, 2, 1]),
        ];
        for d in dims {
            let v = d.clone().map(Value::Long);
            assert_eq!(
                with(DngTag::ProfileHueSatMapDims, v.clone()),
                (0, true),
                "{d:?}"
            );
            assert_eq!(with(DngTag::ProfileLookTableDims, v), (2, false), "{d:?}");
        }
        let floats =
            |m: &crate::dcp::HueSatMap| -> Vec<f32> { m.data.iter().flatten().copied().collect() };
        let spoiled = |m: &crate::dcp::HueSatMap, v: f32| {
            let mut data = floats(m);
            data[4] = v;
            Value::Float(data)
        };
        let short = |m: &crate::dcp::HueSatMap, by: usize| {
            let mut data = floats(m);
            data.truncate(data.len() - by);
            Value::Float(data)
        };
        let bad = |m: &crate::dcp::HueSatMap| {
            [
                spoiled(m, f32::NAN),
                spoiled(m, f32::INFINITY),
                spoiled(m, 1e30),
                short(m, 1),
                short(m, 3),
                Value::Long(vec![1; m.data.len() * 3]),
            ]
        };
        for v in bad(&map) {
            assert_eq!(
                with(DngTag::ProfileHueSatMapData1, Some(v.clone())),
                (0, true)
            );
            assert_eq!(with(DngTag::ProfileHueSatMapData2, Some(v)), (0, true));
        }
        for v in bad(&look) {
            assert_eq!(with(DngTag::ProfileLookTableData, Some(v)), (2, false));
        }

        // The look table's entry rewritten in the file's own bytes: an
        // offset past the end, one that leaves the last value past it,
        // and a count of more than the file holds.
        let bytes = linear_dng_with(l, good());
        let mut head = (DngTag::ProfileLookTableData as u16).to_le_bytes().to_vec();
        head.extend(11u16.to_le_bytes());
        head.extend((look.data.len() as u32 * 3).to_le_bytes());
        let at = bytes
            .windows(head.len())
            .position(|w| w == head)
            .expect("the look table's entry");
        let len = bytes.len() as u32;
        for (field, v) in [
            (8, u32::MAX),
            (8, u32::MAX - 64),
            (8, len),
            (8, len - 4),
            (4, len),
        ] {
            let mut bytes = bytes.clone();
            bytes[at + field..at + field + 4].copy_from_slice(&v.to_le_bytes());
            assert_eq!(left(&bytes), (2, false), "field {field} at {v}");
        }
    }

    /// A Galaxy's layout (the raw in IFD 0 with its `ProfileGainTableMap`
    /// and `BaselineExposure`, a same-size YCbCr preview its SubIFD, four
    /// `GainMap`s in `OpcodeList2`): the decode and every probe agree
    /// that it offers its own render, toned by the default curve, and
    /// the decode keeps the four gain maps for the develop.
    #[test]
    fn a_galaxys_layout_is_its_own_render_to_the_decode_and_the_probe() {
        use crate::testing::own_render::galaxy_dng;
        let dir = std::env::temp_dir().join(format!("greycard-galaxy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bytes = galaxy_dng(1300, 1.0, 3.0);
        let frame = RawlerDecoder.decode_bytes(&bytes).unwrap();
        assert_eq!(frame.layout, SensorLayout::Linear);
        assert_eq!(frame.dng.baseline_exposure, Some(3.0));
        assert!(frame.own_render() && frame.dng.tone_curve.is_none());
        assert_eq!(crate::opcodes::gain_maps_of(&frame.dng.mosaic).count(), 4);
        let path = dir.join("galaxy.dng");
        std::fs::write(&path, &bytes).unwrap();
        assert!(probe_path(&path).unwrap().own_render);
        assert!(probe_ends_path(&path).unwrap().own_render);
        assert!(crate::decode::own_render_path(&path));
        let facts = crate::decode::dng_facts_stream(std::io::Cursor::new(&bytes)).unwrap();
        assert_eq!(facts[0].new_subfile_type, Some(0));
        assert!(facts[0].gain_table.is_some());
        assert_eq!(facts[0].opcode_lists[1].as_ref().map(Vec::len), Some(4));
        assert_eq!(facts[1].name, "IFD 0 SubIFD 0");
        assert_eq!(
            (facts[1].new_subfile_type, facts[1].photometric),
            (Some(1), Some(6))
        );
        crate::testing::remove_dir_retry(&dir);
    }

    /// A 12x10 RGGB mosaic of rawler's, to be written as a DNG by
    /// [`written_dng`].
    fn a_mosaic(black: ::rawler::rawimage::BlackLevel) -> RawImage {
        use ::rawler::cfa::PlaneColor;
        use ::rawler::decoders::Camera;
        use ::rawler::pixarray::PixU16;
        use ::rawler::rawimage::{CFAConfig, WhiteLevel};

        let (w, h) = (12usize, 10usize);
        let data: Vec<u16> = (0..w * h).map(|i| 600 + (i as u16 * 37) % 900).collect();
        let cfa = CFA::new("RGGB");
        let mut camera = Camera::new();
        camera.make = "Test".into();
        camera.model = "Mosaic".into();
        camera.clean_make = camera.make.clone();
        camera.clean_model = camera.model.clone();
        camera.cfa = cfa.clone();
        RawImage::new(
            camera,
            PixU16::new_with(data, w, h),
            1,
            [1.0, 1.0, 1.0, f32::NAN],
            RawPhotometricInterpretation::Cfa(CFAConfig::new(&cfa, &PlaneColor::default())),
            Some(black),
            Some(WhiteLevel::new(vec![4000])),
            false,
        )
    }

    /// A 16x8 mosaic of the 4x2 RGBGBGRG a converter writes for a Super
    /// CCD body, its photosites laid out as `layout` says, to be
    /// written as a DNG.
    fn a_super_ccd_mosaic(layout: ::rawler::cfa::CFALayout) -> RawImage {
        use ::rawler::cfa::PlaneColor;
        use ::rawler::decoders::Camera;
        use ::rawler::pixarray::PixU16;
        use ::rawler::rawimage::{BlackLevel, CFAConfig, WhiteLevel};

        let (w, h) = (16usize, 8usize);
        let data: Vec<u16> = (0..w * h).map(|i| 600 + (i as u16 * 37) % 900).collect();
        let cfa = CFA::try_new_with_size("RGBGBGRG", 4, 2).unwrap();
        let mut camera = Camera::new();
        camera.make = "Test".into();
        camera.model = "Super CCD".into();
        camera.clean_make = camera.make.clone();
        camera.clean_model = camera.model.clone();
        camera.cfa = cfa.clone();
        RawImage::new(
            camera,
            PixU16::new_with(data, w, h),
            1,
            [1.0, 1.0, 1.0, f32::NAN],
            RawPhotometricInterpretation::Cfa(CFAConfig {
                layout,
                ..CFAConfig::new(&cfa, &PlaneColor::default())
            }),
            Some(BlackLevel::new(&[100u16], 1, 1, 1)),
            Some(WhiteLevel::new(vec![4000])),
            false,
        )
    }

    /// A DNG whose photosites are staggered (`CFALayout` 2, the S100FS
    /// DNG's) is a mosaic of no kind, in the decode's pattern and in
    /// the index's read of its tags alike, and the develop refuses it
    /// as such; the same pattern on a square grid is another RGB
    /// mosaic, which the develop takes.
    #[test]
    fn a_staggered_dng_is_no_mosaic_of_ours() {
        use ::rawler::cfa::CFALayout;
        for (layout, want) in [
            (CFALayout::Rectangular, Mosaic::OtherRgb),
            (CFALayout::StaggeredA, Mosaic::Other),
            (CFALayout::StaggeredC, Mosaic::Other),
        ] {
            let bytes = dng_bytes(&a_super_ccd_mosaic(layout), |_| {});
            let frame = RawlerDecoder.decode_bytes(&bytes).unwrap();
            let SensorLayout::Cfa(pattern) = &frame.layout else {
                panic!("{layout:?}: a mosaic");
            };
            assert_eq!(pattern.staggered, layout != CFALayout::Rectangular);
            assert_eq!(pattern.mosaic(), want, "{layout:?}");
            let source = RawSource::new_from_slice(&bytes);
            assert_eq!(dng_mosaic(&source).unwrap(), Some(want), "{layout:?}");
            let developed = crate::develop::develop(&frame, &Default::default());
            match want {
                // Past the door: it stops only on the fixture's want of
                // a color matrix.
                Mosaic::OtherRgb => assert!(
                    !matches!(developed, Err(Error::Unsupported(_))),
                    "{developed:?}"
                ),
                _ => assert_eq!(
                    developed.unwrap_err().to_string(),
                    "unsupported: this build does not develop a 4x2 RGBGBGRG mosaic; \
                     it demosaics 2x2 Bayer and 6x6 X-Trans",
                ),
            }
        }
    }

    /// `raw` written as an uncompressed DNG through rawler's writer,
    /// `root` given the root directory last.
    fn dng_bytes(
        raw: &RawImage,
        root: impl FnOnce(&mut ::rawler::formats::tiff::writer::DirectoryWriter),
    ) -> Vec<u8> {
        dng_bytes_stored(raw, ::rawler::dng::DngCompression::Uncompressed, root)
    }

    /// [`dng_bytes`] with the samples stored as `compression` says.
    fn dng_bytes_stored(
        raw: &RawImage,
        compression: ::rawler::dng::DngCompression,
        root: impl FnOnce(&mut ::rawler::formats::tiff::writer::DirectoryWriter),
    ) -> Vec<u8> {
        use ::rawler::dng::writer::DngWriter;
        use ::rawler::dng::{
            CompressionParams, CropMode, DNG_VERSION_V1_4, DngPhotometricConversion,
        };
        let mut file = std::io::Cursor::new(Vec::new());
        let mut dng = DngWriter::new(&mut file, DNG_VERSION_V1_4).unwrap();
        let mut main = dng.subframe_on_root(0);
        main.raw_image(
            raw,
            CropMode::ActiveArea,
            compression,
            DngPhotometricConversion::Original,
            &CompressionParams::default(),
        )
        .unwrap();
        main.finalize().unwrap();
        dng.load_base_tags(raw).unwrap();
        root(dng.root_ifd_mut());
        dng.close().unwrap();
        file.into_inner()
    }

    /// [`dng_bytes`] decoded back by rawler.
    fn written_dng(
        raw: &RawImage,
        root: impl FnOnce(&mut ::rawler::formats::tiff::writer::DirectoryWriter),
    ) -> RawImage {
        let bytes = dng_bytes(raw, root);
        let source = RawSource::new_from_slice(&bytes);
        let decoder = ::rawler::get_decoder(&source).unwrap();
        decoder
            .raw_image(&source, &RawDecodeParams::default(), false)
            .unwrap()
    }

    /// A Pentax maker note as a Pentax DNG keeps it in
    /// `DNGPrivateData`, in byte order `ii` (or big-endian): the header,
    /// the order, and one IFD of a `LensRec` of `rec` and a long kept
    /// out of line, so the note's offsets count from the data's start.
    fn pentax_note(rec: [u8; 4], ii: bool) -> Vec<u8> {
        let u16b = |v: u16| if ii { v.to_le_bytes() } else { v.to_be_bytes() };
        let u32b = |v: u32| if ii { v.to_le_bytes() } else { v.to_be_bytes() };
        let mut note = b"PENTAX \0".to_vec();
        note.extend(if ii { b"II" } else { b"MM" });
        note.extend(u16b(2));
        // 0x003f, BYTE, four of them, in the entry.
        note.extend(u16b(0x003f));
        note.extend(u16b(1));
        note.extend(u32b(4));
        note.extend(rec);
        // 0x0200, LONG, two of them, out of line at the end.
        note.extend(u16b(0x0200));
        note.extend(u16b(4));
        note.extend(u32b(2));
        note.extend(u32b(10 + 2 + 2 * 12 + 4));
        note.extend(u32b(0));
        note.extend(u32b(64));
        note.extend(u32b(64));
        note
    }

    /// A mosaic DNG with `note` as its `DNGPrivateData` and `lens` as
    /// its `LensModel` when given, through rawler's metadata and ours.
    fn pentax_dng_metadata(note: Option<Vec<u8>>, lens: Option<&str>) -> RawMetadata {
        use ::rawler::formats::tiff::Value;
        use ::rawler::tags::{DngTag, ExifTag};
        let raw = a_mosaic(::rawler::rawimage::BlackLevel::new(&[100u16], 1, 1, 1));
        let bytes = dng_bytes(&raw, |root| {
            if let Some(note) = note {
                root.add_tag(DngTag::DNGPrivateData, Value::Byte(note));
            }
            if let Some(lens) = lens {
                root.add_tag(ExifTag::LensModel, lens);
            }
        });
        let source = RawSource::new_from_slice(&bytes);
        let decoder = ::rawler::get_decoder(&source).unwrap();
        metadata_of(decoder.as_ref(), &source, &RawDecodeParams::default()).unwrap()
    }

    /// An ARW's metadata, its EXIF naming `lens` when given and its
    /// maker note naming rawler's Tamron 18-300mm by id.
    fn sony_arw_metadata(lens: Option<&str>) -> RawMetadata {
        use ::rawler::formats::tiff::{DirectoryWriter, TiffWriter};
        use ::rawler::tags::{ExifTag, TiffCommonTag};

        // One undefined tag 0x940c of eleven bytes at offset 18, with
        // lens id 49468 enciphered at its offset 9.
        let mut note = 1u16.to_le_bytes().to_vec();
        note.extend(0x940cu16.to_le_bytes());
        note.extend(7u16.to_le_bytes());
        note.extend(11u32.to_le_bytes());
        note.extend(18u32.to_le_bytes());
        note.extend(0u32.to_le_bytes());
        note.extend([0, 0, 0, 0, 0, 0, 0, 0, 0, 0x75, 0xb2]);

        let mut file = std::io::Cursor::new(Vec::new());
        let mut tiff = TiffWriter::new(&mut file).unwrap();
        let mut exif = DirectoryWriter::default();
        if let Some(lens) = lens {
            exif.add_tag(ExifTag::LensModel, lens);
        }
        exif.add_tag_undefined(ExifTag::MakerNotes, note);
        let exif_at = exif.build(&mut tiff).unwrap();
        let mut root = DirectoryWriter::default();
        root.add_tag(ExifTag::Make, "SONY");
        root.add_tag(ExifTag::Model, "ILCE-7M4");
        root.add_tag(TiffCommonTag::ExifIFDPointer, exif_at);
        tiff.build(root).unwrap();

        // This note's values are addressed from the file's start.
        let data_at = file
            .get_ref()
            .windows(2)
            .position(|w| w == [0x75, 0xb2])
            .map(|at| at - 9)
            .unwrap() as u32;
        let entry_at = file
            .get_ref()
            .windows(8)
            .position(|w| w == [0x0c, 0x94, 7, 0, 11, 0, 0, 0])
            .unwrap();
        file.get_mut()[entry_at + 8..entry_at + 12].copy_from_slice(&data_at.to_le_bytes());

        let source = RawSource::new_from_slice(file.get_ref());
        let decoder = ::rawler::get_decoder(&source).unwrap();
        let makernote = decoder
            .ifd(
                &source,
                &RawDecodeParams::default(),
                ::rawler::decoders::WellKnownIFD::Makernote,
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            makernote.get_entry(0x940c).unwrap().value,
            ::rawler::formats::tiff::Value::Undefined(vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 0x75, 0xb2])
        );
        let rawler = decoder
            .raw_metadata(&source, &RawDecodeParams::default())
            .unwrap();
        assert_eq!(
            rawler.exif.lens_model.as_deref(),
            Some("18-300mm F3.5-6.3 Di III-A VC VXD"),
            "{rawler:?}"
        );
        metadata_of(decoder.as_ref(), &source, &RawDecodeParams::default()).unwrap()
    }

    /// A Sony's standard EXIF name stands beside rawler's resolved lens;
    /// without it, rawler's name is the fallback.
    #[test]
    fn a_sonys_exif_lens_model_wins_over_the_resolved_lens_name() {
        let named = sony_arw_metadata(Some("E 18-300mm F3.5-6.3 B061"));
        assert_eq!(
            named.exif.lens_model.as_deref(),
            Some("E 18-300mm F3.5-6.3 B061")
        );
        assert_eq!(
            named.lens.as_ref().map(|l| l.lens_name.as_str()),
            Some("Tamron 18-300mm F3.5-6.3 Di III-A VC VXD")
        );
        assert_eq!(
            shot_of(&named).lens_model.as_deref(),
            Some("E 18-300mm F3.5-6.3 B061")
        );
        // rawler's name goes along, for finding the profile.
        assert_eq!(
            shot_of(&named).decoder_lens_model.as_deref(),
            Some("18-300mm F3.5-6.3 Di III-A VC VXD")
        );

        let unnamed = sony_arw_metadata(None);
        assert_eq!(
            unnamed.exif.lens_model.as_deref(),
            Some("18-300mm F3.5-6.3 Di III-A VC VXD")
        );
        assert_eq!(shot_of(&unnamed).decoder_lens_model, None, "the same name");
    }

    /// A Sony's EXIF name with no letter or digit names no lens, so
    /// rawler's stands.
    #[test]
    fn a_sonys_lens_model_of_dashes_or_spaces_is_no_name() {
        for blank in ["----", "   ", "- - -"] {
            let shot = shot_of(&sony_arw_metadata(Some(blank)));
            assert_eq!(
                shot.lens_model.as_deref(),
                Some("18-300mm F3.5-6.3 Di III-A VC VXD"),
                "{blank:?}"
            );
            assert_eq!(shot.decoder_lens_model, None, "{blank:?}");
        }
    }

    /// A Nikon's metadata as rawler gives it, with the zones `standard`
    /// says (`OffsetTimeOriginal`, `OffsetTimeDigitized`), after ours
    /// have read the NEF `nef`.
    fn nikon_zoned(nef: &[u8], standard: (Option<&str>, Option<&str>)) -> RawMetadata {
        let mut m = RawMetadata {
            exif: ::rawler::exif::Exif {
                date_time_original: Some("2026:07:04 18:30:00".into()),
                offset_time_original: standard.0.map(str::to_string),
                offset_time_digitized: standard.1.map(str::to_string),
                ..Default::default()
            },
            make: "Nikon".into(),
            model: "Z 6_3".into(),
            ..Default::default()
        };
        with_maker_note_zone(&mut m, nef);
        m
    }

    #[test]
    fn probe_matches_fractional_seconds_to_the_capture_date() {
        let mut metadata = RawMetadata {
            exif: ::rawler::exif::Exif {
                date_time_original: Some("2026:07:04 18:30:00".into()),
                create_date: Some("2026:07:04 18:30:01".into()),
                sub_sec_time_original: Some("07".into()),
                sub_sec_time_digitized: Some("9876".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(Probe::from_metadata(&metadata).milliseconds, Some(70));
        metadata.exif.sub_sec_time_original = Some("1239".into());
        assert_eq!(Probe::from_metadata(&metadata).milliseconds, Some(123));
        metadata.exif.sub_sec_time_original = Some("12x".into());
        assert_eq!(Probe::from_metadata(&metadata).milliseconds, None);
        metadata.exif.sub_sec_time_original = Some("4".into());
        metadata.exif.date_time_original = Some("2026:07:04".into());
        assert_eq!(Probe::from_metadata(&metadata).milliseconds, None);
        metadata.exif.date_time_original = None;
        assert_eq!(Probe::from_metadata(&metadata).milliseconds, Some(987));
        metadata.exif.create_date = None;
        assert_eq!(Probe::from_metadata(&metadata).milliseconds, None);
    }

    /// A body's metadata as rawler gives it, its EXIF naming the lens
    /// `exif` or none, after ours have read the raw `file`.
    fn lensed(make: &str, file: &[u8], exif: Option<&str>) -> RawMetadata {
        let mut m = RawMetadata {
            exif: ::rawler::exif::Exif {
                lens_model: exif.map(str::to_string),
                focal_length: Some(::rawler::formats::tiff::Rational::new(17, 1)),
                ..Default::default()
            },
            make: make.into(),
            model: "a body".into(),
            ..Default::default()
        };
        with_maker_note_lens_name(&mut m, file);
        m
    }

    /// A Panasonic, Olympus, or OM System raw that names its lens only
    /// in the maker note has it as `LensModel`, and so in its shot,
    /// whatever the lens; the maker is not guessed.
    #[test]
    fn a_lens_named_only_in_the_maker_note_is_the_frames_lens() {
        use crate::decode::style::tests::{orf_lensed, rw2_lensed};
        let name = "OLYMPUS M.17mm F2.8";
        for (make, file) in [
            ("Panasonic", rw2_lensed(name.as_bytes())),
            (
                "OM Digital Solutions",
                orf_lensed("OM Digital Solutions", name.as_bytes()),
            ),
            (
                "Olympus",
                orf_lensed("OLYMPUS CORPORATION", name.as_bytes()),
            ),
        ] {
            let m = lensed(make, &file, None);
            assert_eq!(m.exif.lens_model.as_deref(), Some(name), "{make}");
            let shot = shot_of(&m);
            assert_eq!(shot.lens_model.as_deref(), Some(name), "{make}");
            assert_eq!(shot.lens_make, None, "{make}");
            // An EXIF that names it in spaces only names nothing.
            let m = lensed(make, &file, Some("  "));
            assert_eq!(m.exif.lens_model.as_deref(), Some(name), "{make}");
        }
        let leica = rw2_lensed(b"LEICA DG SUMMILUX 15/F1.7");
        assert_eq!(
            shot_of(&lensed("Panasonic", &leica, None))
                .lens_model
                .as_deref(),
            Some("LEICA DG SUMMILUX 15/F1.7")
        );
    }

    /// Where the EXIF and the maker note name different lenses, the
    /// EXIF's `LensModel` stands: it is the standard tag every other
    /// reader of the file sees, and an export never writes over it.
    /// A lens rawler found by its id stands too. A note that names no
    /// lens, or names one in junk, adds nothing, and another maker's
    /// file is not read for one.
    #[test]
    fn a_maker_notes_lens_yields_to_the_exif_and_names_nothing_from_junk() {
        use crate::decode::style::tests::rw2_lensed;
        let note = rw2_lensed(b"OLYMPUS M.17mm F2.8");
        let m = lensed("Panasonic", &note, Some("LUMIX G 20/F1.7 II"));
        assert_eq!(m.exif.lens_model.as_deref(), Some("LUMIX G 20/F1.7 II"));
        let mut m = lensed("Panasonic", &[], None);
        m.lens = ::rawler::lens::get_lenses().first().cloned();
        assert!(m.lens.is_some());
        with_maker_note_lens_name(&mut m, &note);
        assert_eq!(m.exif.lens_model, None, "rawler's lens is left as it is");
        for junk in [&b""[..], b"   ", b"None", b"\x01\x02\xff9"] {
            let m = lensed("Panasonic", &rw2_lensed(junk), None);
            assert_eq!(m.exif.lens_model, None, "{junk:?}");
        }
        assert_eq!(lensed("Canon", &note, None).exif.lens_model, None);
        assert_eq!(
            lensed("Panasonic", &note[..note.len() / 3], None)
                .exif
                .lens_model,
            None
        );
        assert_eq!(lensed("Panasonic", b"", None).exif.lens_model, None);
    }

    /// An export of a frame whose lens came from the maker note names
    /// it as `LensModel` in its EXIF, as a frame whose own EXIF names
    /// it does, with no `LensMake`.
    #[test]
    fn an_export_of_a_maker_note_lens_names_it() {
        use crate::decode::style::tests::rw2_lensed;
        use crate::exif::{NO_RIGHTS, Provenance, Tags};
        use ::rawler::formats::tiff::GenericTiffReader;
        use ::rawler::formats::tiff::reader::TiffReader;
        use ::rawler::tags::{ExifTag, TiffCommonTag};

        let m = lensed("Panasonic", &rw2_lensed(b"OLYMPUS M.17mm F2.8"), None);
        let provenance = Provenance {
            metadata: &m,
            software: "greycard test",
            width: 2,
            height: 1,
            srgb: true,
            written: None,
            source_name: None,
            output: None,
            edit: None,
            rights: &NO_RIGHTS,
            focal_length_35mm: None,
        };
        let mut tiff = std::io::Cursor::new(Vec::new());
        crate::exif::write_rgb8_tiff_tagged(
            &mut tiff,
            2,
            1,
            &[0; 6],
            None,
            Tags::Provenance(&provenance),
        )
        .unwrap();
        let reader = GenericTiffReader::new_with_buffer(tiff.get_ref(), 0, 0, None).unwrap();
        let exif = reader
            .root_ifd()
            .get_sub_ifd(TiffCommonTag::ExifIFDPointer)
            .expect("an EXIF directory")
            .clone();
        let text = |tag: ExifTag| {
            exif.get_entry(tag)
                .and_then(|e| e.value.as_string().cloned())
        };
        assert_eq!(
            text(ExifTag::LensModel).as_deref(),
            Some("OLYMPUS M.17mm F2.8")
        );
        assert_eq!(text(ExifTag::LensMake), None);
    }

    fn zones(m: &RawMetadata) -> (Option<&str>, Option<&str>) {
        (
            m.exif.offset_time_original.as_deref(),
            m.exif.offset_time_digitized.as_deref(),
        )
    }

    /// A High Res Shot's pixels a photosite are its valid area over its
    /// body's sensor: 8160 by 6120 from an OM-3's 5184 by 3888 is
    /// 1.574; a Live ND, stacked into the sensor's own pixels, and a
    /// single frame are taken at their pixels.
    #[test]
    fn a_high_res_shot_has_more_pixels_than_photosites() {
        use crate::decode::style::tests::orf_stacked;
        let om = "OM Digital Solutions";
        let merge = orf_stacked(om, "OM-3", Some([11, 12]));
        let scale = pixels_per_site_of(&RawSource::new_from_slice(&merge), (8160, 6120));
        assert_eq!(scale, Some(8160.0 / 5184.0));
        assert!((scale.unwrap() - 1.574).abs() < 1e-3);
        assert_eq!(
            pixels_per_site_of(&RawSource::new_from_slice(&merge), (5184, 3888)),
            None
        );
        // A tripod's merge, a few pixels over twice the sensor, is 2;
        // one a hundredth and more over is taken at its pixels.
        let tripod = orf_stacked(om, "OM-1", Some([8, 8]));
        let at = |area| pixels_per_site_of(&RawSource::new_from_slice(&tripod), area);
        assert_eq!(at((10368, 7776)), Some(2.0));
        assert_eq!(at((10400, 7800)), Some(2.0));
        assert_eq!(at((10480, 7860)), None);
        let single = orf_stacked(om, "OM-3", Some([0, 0]));
        assert_eq!(
            pixels_per_site_of(&RawSource::new_from_slice(&single), (5184, 3888)),
            None
        );
    }

    /// A Nikon that keeps its zone only in the maker note's World Time
    /// carries it as the standard tags would, in either byte order.
    #[test]
    fn a_nikons_world_time_is_its_capture_zone() {
        use crate::decode::style::tests::{nef_with_world_time, world_time};
        for big in [false, true] {
            for (zone, dst, want) in [
                (-480, 0, "-08:00"),
                (-480, 1, "-07:00"),
                (330, 0, "+05:30"),
                (840, 0, "+14:00"),
                (-720, 0, "-12:00"),
                (0, 0, "+00:00"),
            ] {
                let nef = nef_with_world_time(Some(world_time(zone, dst, big)), big);
                let m = nikon_zoned(&nef, (None, None));
                assert_eq!(zones(&m), (Some(want), Some(want)), "{zone} {dst} {big}");
                assert_eq!(m.exif.offset_time, None, "the modify date's is not ours");
            }
        }
    }

    /// A file's own zone wins, a note with none adds none, and a zone
    /// no place keeps is no zone.
    #[test]
    fn a_nikons_standard_zone_tags_win_over_its_world_time() {
        use crate::decode::style::tests::{nef_with_world_time, world_time};
        let nef = nef_with_world_time(Some(world_time(-480, 0, true)), true);
        let m = nikon_zoned(&nef, (Some("+09:00"), Some("+09:00")));
        assert_eq!(zones(&m), (Some("+09:00"), Some("+09:00")));
        let m = nikon_zoned(&nef, (Some("+09:00"), None));
        assert_eq!(zones(&m), (Some("+09:00"), None));
        // A digitized zone the file has is kept beside ours.
        let m = nikon_zoned(&nef, (None, Some("+09:00")));
        assert_eq!(zones(&m), (Some("-08:00"), Some("+09:00")));
        // TIFF/EP's zone, in hours, is the file's word too.
        let mut m = nikon_zoned(&[], (None, None));
        m.exif.timezone_offset = Some(vec![9]);
        with_maker_note_zone(&mut m, &nef);
        assert_eq!(zones(&m), (None, None));

        let none = nef_with_world_time(None, true);
        assert_eq!(zones(&nikon_zoned(&none, (None, None))), (None, None));
        let absurd = nef_with_world_time(Some(world_time(901, 0, true)), true);
        assert_eq!(zones(&nikon_zoned(&absurd, (None, None))), (None, None));
        let cut = &nef[..nef.len() / 2];
        assert_eq!(zones(&nikon_zoned(cut, (None, None))), (None, None));
        // Another maker's file is not walked for a Nikon's note.
        let mut m = nikon_zoned(&[], (None, None));
        m.make = "Canon".into();
        with_maker_note_zone(&mut m, &nef);
        assert_eq!(zones(&m), (None, None));
    }

    /// An export of a frame whose zone came from the maker note carries
    /// `OffsetTimeOriginal` and `OffsetTimeDigitized`, in the EXIF a
    /// JPEG or PNG takes and in a TIFF's, beside the export's own
    /// `OffsetTime`.
    #[test]
    fn an_export_of_a_nikon_carries_its_world_time_zone() {
        use crate::decode::style::tests::{nef_with_world_time, world_time};
        use crate::exif::{NO_RIGHTS, Provenance, Tags};
        use ::rawler::formats::tiff::reader::TiffReader;
        use ::rawler::formats::tiff::{GenericTiffReader, IFD};
        use ::rawler::tags::{ExifTag, TiffCommonTag};

        let nef = nef_with_world_time(Some(world_time(-480, 1, false)), false);
        let m = nikon_zoned(&nef, (None, None));
        let provenance = Provenance {
            metadata: &m,
            software: "greycard test",
            width: 2,
            height: 1,
            srgb: true,
            written: Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_000)),
            source_name: None,
            output: None,
            edit: None,
            rights: &NO_RIGHTS,
            focal_length_35mm: None,
        };
        let text = |ifd: &IFD, tag: ExifTag| {
            ifd.get_entry(tag)
                .and_then(|e| e.value.as_string().cloned())
        };
        let check = |bytes: &[u8], what: &str| {
            let reader = GenericTiffReader::new_with_buffer(bytes, 0, 0, None).unwrap();
            let exif = reader
                .root_ifd()
                .get_sub_ifd(TiffCommonTag::ExifIFDPointer)
                .expect("an EXIF directory")
                .clone();
            for (tag, want) in [
                (ExifTag::OffsetTimeOriginal, "-07:00"),
                (ExifTag::OffsetTimeDigitized, "-07:00"),
                (ExifTag::OffsetTime, "+00:00"),
                (ExifTag::DateTimeOriginal, "2026:07:04 18:30:00"),
            ] {
                assert_eq!(text(&exif, tag).as_deref(), Some(want), "{what} {tag:?}");
            }
        };
        check(&crate::exif::payload(&provenance).unwrap(), "payload");
        let mut tiff = std::io::Cursor::new(Vec::new());
        crate::exif::write_rgb8_tiff_tagged(
            &mut tiff,
            2,
            1,
            &[0; 6],
            None,
            Tags::Provenance(&provenance),
        )
        .unwrap();
        check(tiff.get_ref(), "TIFF");
    }

    /// A Pentax DNG's lens is the one its maker note's `LensRec` names
    /// in rawler's table, as a PEF's is: the EXIF names none.
    #[test]
    fn a_pentax_dngs_lens_is_read_from_its_maker_note() {
        for ii in [true, false] {
            let m = pentax_dng_metadata(Some(pentax_note([7, 58, 0, 0], ii)), None);
            assert_eq!(
                m.exif.lens_model.as_deref(),
                Some("smc PENTAX-D FA Macro 100mm F2.8 WR"),
                "little-endian {ii}"
            );
            assert_eq!(m.exif.lens_make.as_deref(), Some("Pentax"));
            let shot = shot_of(&m);
            assert_eq!(
                shot.lens_model.as_deref(),
                Some("smc PENTAX-D FA Macro 100mm F2.8 WR")
            );
            assert_eq!(shot.lens_make.as_deref(), Some("Pentax"));
        }
    }

    /// The EXIF's lens stands over the note's; a lens with no id of its
    /// own (a first byte of 0 to 2), an id the table lacks, a note of
    /// another maker's, or one cut short, names none and fails nothing.
    #[test]
    fn a_dngs_maker_note_lens_yields_to_the_exif_and_to_nonsense() {
        let named = |m: &RawMetadata| m.exif.lens_model.clone();
        let m = pentax_dng_metadata(Some(pentax_note([7, 58, 0, 0], true)), Some("My Lens 50mm"));
        assert_eq!(named(&m).as_deref(), Some("My Lens 50mm"));
        assert!(m.lens.is_none());
        for rec in [[0, 0, 0, 0], [1, 7, 0, 0], [2, 58, 0, 0], [7, 255, 255, 0]] {
            let m = pentax_dng_metadata(Some(pentax_note(rec, true)), None);
            assert_eq!(named(&m), None, "{rec:?}");
        }
        let mut other = pentax_note([7, 58, 0, 0], true);
        other[..6].copy_from_slice(b"RICOH\0");
        assert_eq!(named(&pentax_dng_metadata(Some(other), None)), None);
        let mut cut = pentax_note([7, 58, 0, 0], true);
        cut.truncate(14);
        assert_eq!(named(&pentax_dng_metadata(Some(cut), None)), None);
        assert_eq!(named(&pentax_dng_metadata(None, None)), None);
    }

    /// A maker note's entries as a hostile file may give them, read
    /// without a large allocation and without a panic: a count of four
    /// billion bytes, a value past the data's end, more entries counted
    /// than the data holds, a type that is not bytes, too short a tag.
    /// A well-formed note with its tag out of line or after another
    /// entry reads.
    #[test]
    fn a_maker_notes_lens_rec_is_read_within_its_data() {
        // One entry of `tag`, `kind`, `count`, `value`, big-endian, then
        // `tail`, after an entry count of `entries`.
        let note = |entries: u16, tag: u16, kind: u16, count: u32, value: [u8; 4], tail: &[u8]| {
            let mut n = b"PENTAX \0MM".to_vec();
            n.extend(entries.to_be_bytes());
            n.extend(tag.to_be_bytes());
            n.extend(kind.to_be_bytes());
            n.extend(count.to_be_bytes());
            n.extend(value);
            n.extend(tail);
            n
        };
        let rec = [7, 58, 0, 0];
        assert_eq!(
            pentax_lens_rec(&note(1, 0x3f, 1, 4, rec, &[])),
            Some((7, 58))
        );
        assert_eq!(
            pentax_lens_rec(&note(1, 0x3f, 7, 4, rec, &[])),
            Some((7, 58))
        );
        // Out of line, at 28, past the entry and four bytes more.
        let at = 28u32.to_be_bytes();
        assert_eq!(
            pentax_lens_rec(&note(1, 0x3f, 1, 6, at, &[0, 0, 0, 0, 7, 58, 1, 2, 3, 4])),
            Some((7, 58))
        );
        // The hostile ones.
        for (what, n) in [
            ("a LONG of 4G", note(1, 0x3f, 4, u32::MAX, rec, &[])),
            ("BYTEs of 4G", note(1, 0x3f, 1, u32::MAX, rec, &[])),
            (
                "past the end",
                note(1, 0x3f, 1, 8, 24u32.to_be_bytes(), &[0; 4]),
            ),
            (
                "at u32::MAX",
                note(1, 0x3f, 1, 8, u32::MAX.to_be_bytes(), &[]),
            ),
            ("one byte", note(1, 0x3f, 1, 1, rec, &[])),
            ("a SHORT", note(1, 0x3f, 3, 2, rec, &[])),
            ("another tag", note(1, 0x40, 1, 4, rec, &[])),
            ("counted, not there", note(u16::MAX, 0x40, 1, 4, rec, &[])),
        ] {
            assert_eq!(pentax_lens_rec(&n), None, "{what}");
        }
        // A count past the data, the tag in the one entry there is.
        assert_eq!(
            pentax_lens_rec(&note(u16::MAX, 0x3f, 1, 4, rec, &[])),
            Some((7, 58))
        );
        // Cut anywhere, nothing panics.
        let whole = pentax_note([7, 58, 0, 0], false);
        for end in 0..whole.len() {
            let _ = pentax_lens_rec(&whole[..end]);
        }
        assert_eq!(pentax_lens_rec(&whole), Some((7, 58)));
    }

    /// A linear DNG's image, three samples a pixel, 8 by 6.
    fn a_linear() -> RawImage {
        use ::rawler::decoders::Camera;
        use ::rawler::pixarray::PixU16;
        use ::rawler::rawimage::{BlackLevel, WhiteLevel};

        let (w, h) = (8usize, 6usize);
        let data: Vec<u16> = (0..w * h * 3)
            .map(|i| 700 + (i as u16 * 53) % 1300)
            .collect();
        let mut camera = Camera::new();
        camera.make = "Test".into();
        camera.model = "Linear".into();
        camera.clean_make = camera.make.clone();
        camera.clean_model = camera.model.clone();
        RawImage::new(
            camera,
            PixU16::new_with(data, w * 3, h),
            3,
            [1.0, 1.0, 1.0, f32::NAN],
            RawPhotometricInterpretation::LinearRaw,
            Some(BlackLevel::new(&[100u16, 100, 100], 1, 1, 3)),
            Some(WhiteLevel::new(vec![4000; 3])),
            false,
        )
    }

    /// `raw` with `table` written as its `LinearizationTable`, decoded
    /// whole as a file is.
    fn decoded_with_table(raw: RawImage, table: Option<Vec<u16>>) -> RawFrame {
        decoded_stored_with_table(raw, ::rawler::dng::DngCompression::Uncompressed, table)
    }

    /// [`decoded_with_table`] with the samples stored as `compression`
    /// says.
    fn decoded_stored_with_table(
        mut raw: RawImage,
        compression: ::rawler::dng::DngCompression,
        table: Option<Vec<u16>>,
    ) -> RawFrame {
        raw.linearization_table = table;
        RawlerDecoder
            .decode_bytes(&dng_bytes_stored(&raw, compression, |_| {}))
            .unwrap()
    }

    fn u16_samples(frame: &RawFrame) -> &[u16] {
        match &frame.samples {
            Samples::U16(v) => v,
            Samples::F32(_) => panic!("float samples"),
        }
    }

    /// A DNG's `LinearizationTable` maps every stored sample, a mosaic's
    /// and a linear one's, stored plain or as lossless JPEG (as an Apple
    /// ProRAW keeps its linear image): an identity table changes
    /// nothing, a curve gives its entries, and a sample past a short
    /// table's end takes its last entry. The levels stay as the file
    /// has them, in the table's units.
    #[test]
    fn a_dngs_linearization_table_maps_its_samples() {
        // The fixtures' samples 0 and 7 are 600 and 859 (the mosaic),
        // 700 and 1071 (the linear), so three halves of them are these.
        use ::rawler::dng::DngCompression;
        let images = [
            (
                a_mosaic(::rawler::rawimage::BlackLevel::new(&[100u16], 1, 1, 1)),
                [900, 1288],
            ),
            (a_linear(), [1050, 1606]),
        ];
        for ((raw, by_hand), compression) in images.iter().flat_map(|image| {
            [DngCompression::Uncompressed, DngCompression::Lossless].map(|c| (image, c))
        }) {
            let decoded = |table| decoded_stored_with_table(raw.clone(), compression, table);
            let stored = u16_samples(&decoded(None)).to_vec();
            assert!(stored.iter().all(|&s| (600..2000).contains(&s)));

            let identity: Vec<u16> = (0..=4095).collect();
            let same = decoded(Some(identity));
            assert_eq!(u16_samples(&same), &stored[..]);

            let curve: Vec<u16> = (0..4096u32).map(|i| (i * 3 / 2) as u16).collect();
            let mapped = decoded(Some(curve));
            let got = u16_samples(&mapped);
            assert_eq!([got[0], got[7]], *by_hand);
            assert!(got.iter().zip(&stored).all(|(&g, &s)| g == s * 3 / 2));
            assert_eq!(mapped.levels.black.values[0], 100.0);
            assert_eq!(mapped.levels.white.values[0], 4000.0);

            // A table of 1000 entries: every sample at or past 1000
            // takes entry 999.
            let short: Vec<u16> = (0..1000u16).map(|i| i * 2).collect();
            let clamped = decoded(Some(short));
            for (&g, &s) in u16_samples(&clamped).iter().zip(&stored) {
                assert_eq!(g, if s < 1000 { s * 2 } else { 1998 }, "stored {s}");
            }
            assert!(stored.iter().any(|&s| s >= 1000) && stored.iter().any(|&s| s < 1000));
        }
    }

    /// The levels apply after the table: a stored value the table maps
    /// to the white normalizes to 1, and one it maps to the black to 0,
    /// whatever the stored values themselves.
    #[test]
    fn a_dngs_levels_apply_after_its_table() {
        let raw = a_linear();
        let stored = u16_samples(&decoded_with_table(raw.clone(), None)).to_vec();
        let (low, high) = (stored[0], stored[1]);
        assert!(low < high);
        let table: Vec<u16> = (0..4096u16)
            .map(|i| match i {
                i if i == low => 100,
                i if i == high => 4000,
                _ => 2050,
            })
            .collect();
        let frame = decoded_with_table(raw, Some(table));
        let norm = crate::develop::normalize_levels(&frame);
        for (&n, &s) in norm.iter().zip(&stored) {
            let want = match s {
                s if s == low => 0.0,
                s if s == high => 1.0,
                _ => 0.5,
            };
            assert!((n - want).abs() < 1e-6, "stored {s}: {n}");
        }
    }

    /// `linearize` on its own: an empty table leaves the samples, and a
    /// table of one entry gives every sample that entry.
    #[test]
    fn linearize_holds_past_the_tables_end() {
        let mut v = vec![0u16, 1, 65535];
        linearize(&mut v, &[]);
        assert_eq!(v, [0, 1, 65535]);
        linearize(&mut v, &[7]);
        assert_eq!(v, [7, 7, 7]);
        let mut v = vec![0u16, 2, 3, 65535];
        linearize(&mut v, &[10, 20, 30]);
        assert_eq!(v, [10, 30, 30, 30]);
    }

    /// The first opcode list's constant bad-pixel tests, which run on
    /// the stored values, are made lists of the photosites found while
    /// those values are at hand; every other opcode stays as it was.
    #[test]
    fn a_first_list_constant_is_listed_on_the_stored_values() {
        use crate::opcodes::{BadPixels, MosaicOp, OpcodeList};
        let stored = [5u16, 0, 9, 0, 0, 3];
        let constant = |list| MosaicOp::BadPixels(list, BadPixels::Constant { value: 0, phase: 1 });
        let mut ops = vec![constant(OpcodeList::One), constant(OpcodeList::Two)];
        list_stored_constants(&mut ops, &stored, 3);
        assert_eq!(
            ops,
            vec![
                MosaicOp::BadPixels(
                    OpcodeList::One,
                    BadPixels::List {
                        phase: 1,
                        points: vec![[0, 1], [1, 0], [1, 1]],
                        rects: Vec::new(),
                    }
                ),
                constant(OpcodeList::Two),
            ]
        );
        // The same value again finds nothing new.
        let mut ops = vec![constant(OpcodeList::One); 2];
        list_stored_constants(&mut ops, &stored, 3);
        let found = |op: &MosaicOp| match op {
            MosaicOp::BadPixels(_, BadPixels::List { points, .. }) => points.len(),
            _ => panic!("not listed"),
        };
        assert_eq!((found(&ops[0]), found(&ops[1])), (3, 0));
    }

    /// A monochrome DNG's first-list constant, read from the file: the
    /// develop makes the stuck photosite again, as the clean file has it.
    #[test]
    fn a_monochrome_dngs_first_list_is_repaired() {
        use ::rawler::dng::opcodes::{FixBadPixelsConstant, Opcode, OpcodeList};
        use ::rawler::pixarray::PixU16;
        use ::rawler::rawimage::{BlackLevel, WhiteLevel};
        let (w, h) = (8usize, 6usize);
        // Columns apart, so the eight beside a photosite have its own
        // level for their median.
        let clean: Vec<u16> = (0..w * h).map(|i| 700 + 300 * (i % w) as u16).collect();
        let decoded = |stuck: &[usize]| {
            let mut data = clean.clone();
            stuck.iter().for_each(|&i| data[i] = 4000);
            let mut raw = RawImage::new(
                a_linear().camera,
                PixU16::new_with(data, w, h),
                1,
                [1.0, 1.0, 1.0, f32::NAN],
                RawPhotometricInterpretation::LinearRaw,
                Some(BlackLevel::new(&[100u16], 1, 1, 1)),
                Some(WhiteLevel::new(vec![4000])),
                false,
            );
            raw.dng_opcodes_1 = Some(OpcodeList::new(vec![Opcode::FixBadPixelsConstant(
                FixBadPixelsConstant {
                    version: 0x01030000,
                    flags: 0,
                    constant: 4000,
                    bayer_phase: 0,
                },
            )]));
            decoded_with_table(raw, None)
        };
        let stuck = decoded(&[10, 29]);
        assert_eq!(stuck.layout, SensorLayout::Monochrome);
        assert_eq!(stuck.dng.mosaic.len(), 1);
        let develop = |f: &RawFrame| {
            let s = crate::develop::DevelopSettings::default();
            crate::develop::develop(f, &s).unwrap().image.data
        };
        let (made, want) = (develop(&stuck), develop(&decoded(&[])));
        for (a, b) in made.iter().zip(&want) {
            assert!((a - b).abs() < 1e-6, "{a} is not {b}");
        }
    }

    /// A DNG with a first-list constant bad-pixel test and a table:
    /// the decode lists the photosites whose stored value is the
    /// constant (none of the table's values is), the develop repairs
    /// them, and with an identity table the picture is the one the
    /// constant gives with no table.
    #[test]
    fn a_first_list_constant_with_a_table_is_listed_and_repaired() {
        use crate::opcodes::{BadPixels, MosaicOp, OpcodeList};
        use ::rawler::dng::opcodes::{FixBadPixelsConstant, Opcode, OpcodeList as RList};
        let mut raw = a_mosaic(::rawler::rawimage::BlackLevel::new(&[100u16], 1, 1, 1));
        let RawImageData::Integer(v) = &mut raw.data else {
            panic!("integer samples")
        };
        // Under every other sample, and three halves of it is none.
        let constant = 555u16;
        for i in [13usize, 50, 51, 119] {
            v[i] = constant;
        }
        let stored = v.clone();
        raw.dng_opcodes_1 = Some(RList::new(vec![Opcode::FixBadPixelsConstant(
            FixBadPixelsConstant {
                version: 0x01030000,
                flags: 0,
                constant: u32::from(constant),
                bayer_phase: 0,
            },
        )]));
        let identity: Vec<u16> = (0..=4095).collect();
        let curve: Vec<u16> = (0..4096u32).map(|i| (i * 3 / 2) as u16).collect();
        let none = decoded_with_table(raw.clone(), None);
        let same = decoded_with_table(raw.clone(), Some(identity));
        let mapped = decoded_with_table(raw.clone(), Some(curve));
        let MosaicOp::BadPixels(OpcodeList::One, BadPixels::List { points, .. }) =
            &mapped.dng.mosaic[0]
        else {
            panic!("not listed: {:?}", mapped.dng.mosaic)
        };
        let w = mapped.width;
        assert_eq!(
            points,
            &[13usize, 50, 51, 119].map(|i| [(i / w) as i32, (i % w) as i32])
        );
        assert!(stored.iter().filter(|&&s| s == constant).count() == 4);
        let s = crate::develop::DevelopSettings::default();
        // The fixture has no matrix: the camera's own space will do.
        let develop = |f: &RawFrame| {
            let mut f = f.clone();
            f.calibrations = vec![Calibration {
                illuminant: 21,
                color_matrix: vec![1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
                forward_matrix: None,
            }];
            crate::develop::develop(&f, &s).unwrap().image.data
        };
        assert_eq!(
            develop(&none),
            develop(&same),
            "listed as the constant finds them"
        );
        let mut unrepaired = mapped.clone();
        unrepaired.dng.mosaic.clear();
        assert_ne!(
            develop(&mapped),
            develop(&unrepaired),
            "the listed sites repaired"
        );
    }

    /// How a test preview is written wrong, or not.
    #[derive(Clone, Copy, PartialEq)]
    enum Spoil {
        None,
        /// Its strip past the file's end.
        Outside,
        /// A strip of no bytes.
        Empty,
        /// A strip of four billion bytes.
        Absurd,
        /// Bytes that are not a JPEG.
        NotJpeg,
        /// Its tags say twice the JPEG's width.
        Lying,
    }

    /// A mosaic DNG with a thumbnail on its root, as Adobe writes one
    /// (rawler's writer makes it 180 by 120), the raw in its first `SubIFDs` entry, and a JPEG
    /// preview in one after it of each size given, in that order,
    /// spoiled as given.
    fn dng_with_previews(previews: &[(u32, u32, Spoil)]) -> Vec<u8> {
        use ::rawler::dng::writer::DngWriter;
        use ::rawler::dng::{
            CompressionParams, CropMode, DNG_VERSION_V1_4, DngCompression, DngPhotometricConversion,
        };
        use ::rawler::formats::tiff::Value;
        use ::rawler::tags::TiffCommonTag;
        let raw = a_mosaic(::rawler::rawimage::BlackLevel::new(&[100u16], 1, 1, 1));
        let mut file = std::io::Cursor::new(Vec::new());
        let mut dng = DngWriter::new(&mut file, DNG_VERSION_V1_4).unwrap();
        let picture = |w: u32, h: u32| {
            image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(w, h, |x, y| {
                image::Rgb([(x * 7) as u8, (y * 5) as u8, 128])
            }))
        };
        dng.thumbnail(&picture(48, 32), None).unwrap();
        let mut main = dng.subframe(0);
        main.raw_image(
            &raw,
            CropMode::ActiveArea,
            DngCompression::Uncompressed,
            DngPhotometricConversion::Original,
            &CompressionParams::default(),
        )
        .unwrap();
        main.finalize().unwrap();
        for &(w, h, spoil) in previews {
            let mut sub = dng.subframe(1);
            sub.preview(&picture(w, h), 0.9, None).unwrap();
            let ifd = sub.ifd_mut();
            match spoil {
                Spoil::None => {}
                Spoil::Outside => {
                    ifd.add_tag(TiffCommonTag::StripOffsets, Value::Long(vec![1 << 30]))
                }
                Spoil::Empty => ifd.add_tag(TiffCommonTag::StripByteCounts, Value::Long(vec![0])),
                Spoil::Absurd => {
                    ifd.add_tag(TiffCommonTag::StripByteCounts, Value::Long(vec![u32::MAX]))
                }
                // The raw's own samples, which are not a JPEG.
                Spoil::NotJpeg => ifd.add_tag(TiffCommonTag::StripOffsets, Value::Long(vec![8])),
                Spoil::Lying => ifd.add_tag(TiffCommonTag::ImageWidth, Value::Long(vec![w * 2])),
            }
            sub.finalize().unwrap();
        }
        dng.load_base_tags(&raw).unwrap();
        dng.close().unwrap();
        file.into_inner()
    }

    /// A reader that counts what is read through it.
    struct Counting<R> {
        inner: R,
        read: std::rc::Rc<std::cell::Cell<u64>>,
    }

    impl<R: std::io::Read> std::io::Read for Counting<R> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = self.inner.read(buf)?;
            self.read.set(self.read.get() + n as u64);
            Ok(n)
        }
    }

    impl<R: std::io::Seek> std::io::Seek for Counting<R> {
        fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
            self.inner.seek(to)
        }
    }

    /// The shape of `bytes` and what of them its read took.
    fn shape_and_read(bytes: Vec<u8>) -> (Result<DngShape>, u64) {
        let read = std::rc::Rc::new(std::cell::Cell::new(0));
        let file = Counting {
            inner: std::io::Cursor::new(bytes),
            read: read.clone(),
        };
        (dng_shape_from(file), read.get())
    }

    /// A mosaic DNG whose raw comes after a transparency mask, a depth
    /// map, and an enhanced image larger than it, each its own
    /// `NewSubFileType` and uncompressed as a raw is, with `root` tags
    /// added to its root.
    fn dng_behind_masks(root: &[(u16, Vec<u8>)]) -> Vec<u8> {
        use ::rawler::dng::writer::DngWriter;
        use ::rawler::dng::{
            CompressionParams, CropMode, DNG_VERSION_V1_4, DngCompression, DngPhotometricConversion,
        };
        let raw = a_mosaic(::rawler::rawimage::BlackLevel::new(&[100u16], 1, 1, 1));
        let mut file = std::io::Cursor::new(Vec::new());
        let mut dng = DngWriter::new(&mut file, DNG_VERSION_V1_4).unwrap();
        for kind in [4, 8, 16] {
            let mut sub = dng.subframe(kind);
            sub.rgb_image_u8(
                &[9; 40 * 30 * 3],
                40,
                30,
                DngCompression::Uncompressed,
                &CompressionParams::default(),
            )
            .unwrap();
            sub.finalize().unwrap();
        }
        let mut main = dng.subframe(0);
        main.raw_image(
            &raw,
            CropMode::None,
            DngCompression::Uncompressed,
            DngPhotometricConversion::Original,
            &CompressionParams::default(),
        )
        .unwrap();
        main.finalize().unwrap();
        for (tag, value) in root {
            dng.root_ifd_mut().add_tag_undefined(*tag, value.clone());
        }
        dng.load_base_tags(&raw).unwrap();
        dng.close().unwrap();
        file.into_inner()
    }

    /// A DNG's shape is its raw's, `NewSubFileType` 0, never a larger
    /// mask's or map's before it, and its mosaic is read from the same.
    #[test]
    fn a_dngs_shape_is_its_raws_not_a_mask_beside_it() {
        let bytes = dng_behind_masks(&[]);
        let (shape, _) = shape_and_read(bytes.clone());
        assert_eq!(
            shape.unwrap(),
            DngShape {
                width: 12,
                height: 10,
                samples: 1
            }
        );
        let mosaic = dng_mosaic(&RawSource::new_from_slice(&bytes)).unwrap();
        assert!(mosaic.is_some_and(|m| m != Mosaic::Other), "{mosaic:?}");
    }

    /// A DNG with an embedded original past the shape read's cap is an
    /// error, read no further than the cap, and not a whole read.
    #[test]
    fn a_dng_with_an_embedded_original_stops_at_the_cap() {
        let original = vec![7u8; (DNG_SHAPE_CAP + (1 << 20)) as usize];
        let original_raw_file_data = 50828;
        let bytes = dng_behind_masks(&[(original_raw_file_data, original)]);
        let (shape, read) = shape_and_read(bytes);
        assert!(shape.is_err(), "{shape:?}");
        assert!(read <= DNG_SHAPE_CAP, "{read} bytes read");
    }

    /// A small file whose every entry's value is the same bytes, the
    /// whole file, is read once, whatever its entries ask in all.
    #[test]
    fn entries_over_the_same_bytes_are_read_once() {
        let entries = 4000u32;
        let len = 8 + 2 + 12 * entries + 4;
        let mut bytes = Vec::with_capacity(len as usize);
        bytes.extend_from_slice(b"II*\0");
        bytes.extend_from_slice(&8u32.to_le_bytes());
        bytes.extend_from_slice(&(entries as u16).to_le_bytes());
        for i in 0..entries {
            bytes.extend_from_slice(&(0x1000 + i as u16).to_le_bytes());
            bytes.extend_from_slice(&7u16.to_le_bytes());
            bytes.extend_from_slice(&(len - 8).to_le_bytes());
            bytes.extend_from_slice(&8u32.to_le_bytes());
        }
        bytes.extend_from_slice(&0u32.to_le_bytes());
        assert_eq!(bytes.len() as u32, len);
        // Every entry's value whole, more than the cap in all.
        assert!(u64::from(entries) * u64::from(len) > DNG_SHAPE_CAP);
        let (shape, read) = shape_and_read(bytes);
        assert!(shape.is_err(), "{shape:?}");
        assert!(read <= u64::from(len), "{read} bytes read of {len}");
    }

    /// The size of the preview `want` gets of `bytes`.
    fn preview_size(bytes: &[u8], want: PreviewSize) -> Option<(u32, u32)> {
        let source = RawSource::new_from_slice(bytes);
        preview_source(&source, true, want)
            .unwrap()
            .map(|(rgb, _)| rgb.dimensions())
    }

    /// Of a DNG's several previews, the largest is taken whatever their
    /// order in the file, and for a picture made smaller the smallest at
    /// its size or past it, else the largest; rawler alone takes the
    /// first, a thumbnail when the file lists that first.
    #[test]
    fn a_dngs_preview_is_picked_by_size_not_order() {
        use PreviewSize::{AtLeast, Largest};
        let ok = |w, h| (w, h, Spoil::None);
        for order in [
            [ok(40, 30), ok(400, 300), ok(200, 150), ok(96, 64)],
            [ok(400, 300), ok(96, 64), ok(40, 30), ok(200, 150)],
            [ok(96, 64), ok(200, 150), ok(400, 300), ok(40, 30)],
        ] {
            let bytes = dng_with_previews(&order);
            assert_eq!(preview_size(&bytes, Largest), Some((400, 300)));
            assert_eq!(preview_size(&bytes, AtLeast(1)), Some((40, 30)));
            assert_eq!(preview_size(&bytes, AtLeast(41)), Some((96, 64)));
            assert_eq!(preview_size(&bytes, AtLeast(96)), Some((96, 64)));
            assert_eq!(preview_size(&bytes, AtLeast(150)), Some((200, 150)));
            assert_eq!(preview_size(&bytes, AtLeast(401)), Some((400, 300)));
        }
        // A portrait preview is measured on its long edge too.
        let bytes = dng_with_previews(&[ok(30, 40), ok(150, 200)]);
        assert_eq!(preview_size(&bytes, AtLeast(41)), Some((150, 200)));
        assert_eq!(preview_size(&bytes, AtLeast(40)), Some((30, 40)));
        // rawler's own pick, the first listed.
        let first = dng_with_previews(&[ok(40, 30), ok(400, 300)]);
        let source = RawSource::new_from_slice(&first);
        let decoder = ::rawler::get_decoder(&source).unwrap();
        let theirs = decoder
            .preview_image(&source, &RawDecodeParams::default())
            .unwrap()
            .unwrap();
        assert_eq!((theirs.width(), theirs.height()), (40, 30));
    }

    /// Of a PEF's JPEGs, its directories' and rawler's (the maker
    /// note's, here 72x48), the largest for a picture looked at whole,
    /// and the smallest at the size or past it for one made smaller: a
    /// grid's picture under the maker note's size takes it, decoded
    /// already, and nothing of the full one is decoded.
    #[test]
    fn a_pefs_preview_is_picked_by_size() {
        use super::super::pef::testing::{Spoil, pef_like};
        use PreviewSize::{AtLeast, Largest};
        let theirs = || Some(image::RgbImage::new(72, 48));
        let size = |bytes: &[u8], theirs: Option<image::RgbImage>, want| {
            pef_preview(bytes, theirs, want).map(|rgb| rgb.dimensions())
        };
        let ok = |w, h| (w, h, Spoil::None);
        for strips in [false, true] {
            let bytes = pef_like(&[ok(16, 12), ok(400, 300)], strips, false);
            assert_eq!(size(&bytes, theirs(), Largest), Some((400, 300)));
            assert_eq!(size(&bytes, theirs(), AtLeast(1)), Some((16, 12)));
            assert_eq!(size(&bytes, theirs(), AtLeast(17)), Some((72, 48)));
            assert_eq!(size(&bytes, theirs(), AtLeast(72)), Some((72, 48)));
            assert_eq!(size(&bytes, theirs(), AtLeast(73)), Some((400, 300)));
            assert_eq!(size(&bytes, theirs(), AtLeast(4000)), Some((400, 300)));
            assert_eq!(size(&bytes, None, AtLeast(17)), Some((400, 300)));
        }
        // The full one spoiled, each way: the next down, then rawler's.
        for spoil in [
            Spoil::Outside,
            Spoil::Truncated,
            Spoil::NotJpeg,
            Spoil::Lying,
            Spoil::Huge,
            Spoil::Bomb,
        ] {
            let bytes = pef_like(&[ok(16, 12), (400, 300, spoil)], false, false);
            assert_eq!(size(&bytes, theirs(), Largest), Some((72, 48)), "{spoil:?}");
            assert_eq!(size(&bytes, None, Largest), Some((16, 12)), "{spoil:?}");
            let none_good = pef_like(&[(400, 300, spoil)], false, false);
            assert_eq!(size(&none_good, theirs(), Largest), Some((72, 48)));
            assert_eq!(size(&none_good, None, Largest), None, "{spoil:?}");
        }
        // No TIFF at all: rawler's, else nothing.
        assert_eq!(size(b"not a tiff", theirs(), Largest), Some((72, 48)));
        assert_eq!(size(b"", None, AtLeast(10)), None);
        // Two of one tagged size, the first's header another size: the
        // first is tried once and the second taken.
        let twins = pef_like(&[(64, 48, Spoil::Lying), ok(128, 48)], false, false);
        assert_eq!(size(&twins, None, Largest), Some((128, 48)));
        let twins = pef_like(&[ok(128, 48), (64, 48, Spoil::Lying)], false, false);
        assert_eq!(size(&twins, None, Largest), Some((128, 48)));
    }

    /// A preview's JPEG too short for the size its header and its tags
    /// both claim is passed over before its frame is set aside.
    #[test]
    fn a_preview_too_short_for_its_size_is_passed_over() {
        let mut bytes = Vec::new();
        image::DynamicImage::new_luma8(8, 8)
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Jpeg,
            )
            .unwrap();
        assert!(jpeg_of_size(&bytes, (8, 8)).is_ok());
        let frame = bytes.windows(2).position(|b| b == [0xFF, 0xC0]).unwrap();
        let side = 12_000u16.to_be_bytes();
        bytes[frame + 5..frame + 9].copy_from_slice(&[side, side].concat());
        let why = jpeg_of_size(&bytes, (12_000, 12_000)).expect_err("too short");
        assert!(why.contains("too short"), "{why}");
    }

    /// A preview whose strip lies outside the file, is empty or absurdly
    /// long, is not a JPEG, or is a JPEG of another size than its tags
    /// say gives way to the next; with none left, the root's thumbnail,
    /// as rawler reads it, and with no previews at all the same.
    #[test]
    fn a_dngs_spoiled_previews_give_way_to_the_next() {
        use PreviewSize::{AtLeast, Largest};
        for spoil in [
            Spoil::Outside,
            Spoil::Empty,
            Spoil::Absurd,
            Spoil::NotJpeg,
            Spoil::Lying,
        ] {
            let bytes = dng_with_previews(&[
                (40, 30, Spoil::None),
                (400, 300, spoil),
                (200, 150, Spoil::None),
            ]);
            assert_eq!(preview_size(&bytes, Largest), Some((200, 150)));
            assert_eq!(preview_size(&bytes, AtLeast(300)), Some((200, 150)));
            assert_eq!(preview_size(&bytes, AtLeast(10)), Some((40, 30)));
            let none_good = dng_with_previews(&[(400, 300, spoil)]);
            assert_eq!(preview_size(&none_good, Largest), Some((180, 120)));
            // Passed over for its own fault, by the check meant for it.
            let source = RawSource::new_from_slice(&none_good);
            let decoder = ::rawler::get_decoder(&source).unwrap();
            let root = decoder
                .ifd(
                    &source,
                    &RawDecodeParams::default(),
                    ::rawler::decoders::WellKnownIFD::Root,
                )
                .unwrap()
                .unwrap();
            let subs = root
                .get_sub_ifd_all(::rawler::tags::TiffCommonTag::SubIFDs)
                .unwrap();
            let width = if spoil == Spoil::Lying { 800 } else { 400 };
            let why = dng_preview_of(
                &DngPreview {
                    ifd: &subs[1],
                    width,
                    height: 300,
                },
                &source,
            )
            .unwrap_err();
            let said = match spoil {
                Spoil::Outside | Spoil::Empty | Spoil::Absurd => "a strip of",
                Spoil::NotJpeg => "not a JPEG",
                Spoil::Lying => "a JPEG of (400, 300)",
                Spoil::None => unreachable!(),
            };
            assert!(why.starts_with(said), "{why}");
        }
        let bare = dng_with_previews(&[]);
        assert_eq!(preview_size(&bare, Largest), Some((180, 120)));
        assert_eq!(preview_size(&bare, AtLeast(100)), Some((180, 120)));
    }

    /// No more than [`MAX_PREVIEWS`] previews are tried, the first
    /// listed, and entries that share a strip are tried once.
    #[test]
    fn a_dngs_previews_are_capped_and_one_a_strip() {
        let candidates = |bytes: &[u8]| -> Vec<(u32, u32)> {
            let source = RawSource::new_from_slice(bytes);
            let decoder = ::rawler::get_decoder(&source).unwrap();
            let root = decoder
                .ifd(
                    &source,
                    &RawDecodeParams::default(),
                    ::rawler::decoders::WellKnownIFD::Root,
                )
                .unwrap()
                .unwrap();
            dng_previews_of(&root)
                .iter()
                .map(|p| (p.width, p.height))
                .collect()
        };
        let many: Vec<_> = (1..=40).map(|i| (8 * i, 6 * i, Spoil::None)).collect();
        let bytes = dng_with_previews(&many);
        let tried = candidates(&bytes);
        assert_eq!(tried.len(), MAX_PREVIEWS);
        assert_eq!(tried[15], (128, 96), "the first listed");
        // Of the sixteen the largest, not the 40th listed.
        assert_eq!(preview_size(&bytes, PreviewSize::Largest), Some((128, 96)));
        // Forty entries at one strip (all past the file's end): one.
        let shared: Vec<_> = (1..=40).map(|i| (8 * i, 6 * i, Spoil::Outside)).collect();
        assert_eq!(candidates(&dng_with_previews(&shared)), [(8, 6)]);
    }

    /// [`preview_path_at_least`] reads the file as [`preview_path`] does
    /// and picks by the size.
    #[test]
    fn a_dngs_preview_by_size_from_its_file() {
        let dir = std::env::temp_dir().join(format!("greycard-previews-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("several.dng");
        std::fs::write(
            &path,
            dng_with_previews(&[
                (40, 30, Spoil::None),
                (400, 300, Spoil::None),
                (96, 64, Spoil::None),
            ]),
        )
        .unwrap();
        let largest = preview_path(&path);
        let small = preview_path_at_least(&path, 50);
        crate::testing::remove_dir_retry(&dir);
        assert_eq!(largest.unwrap().unwrap().0.dimensions(), (400, 300));
        assert_eq!(small.unwrap().unwrap().0.dimensions(), (96, 64));
    }

    /// A mosaic DNG's `BlackLevelDeltaH` and `BlackLevelDeltaV` come
    /// through as the frame's differences, counted from its active
    /// area, and its black pattern stays as rawler gives it.
    #[test]
    fn a_dngs_black_deltas_are_read_from_its_active_area() {
        use ::rawler::formats::tiff::SRational;
        use ::rawler::imgop::{Dim2, Point};
        use ::rawler::rawimage::BlackLevel;

        let columns: Vec<i32> = vec![2, -4, 6, 0, 8, -2, 4, 10];
        let rows: Vec<i32> = vec![-6, 12, 0, 4, 2, -8];
        let halves = |v: &[i32]| v.iter().map(|&d| SRational::new(d, 2)).collect::<Vec<_>>();
        let black = BlackLevel::new(&[100u16, 104, 108, 112], 2, 2, 1)
            .with_deltas(halves(&columns), halves(&rows));
        let mut raw = a_mosaic(black);
        raw.active_area = Some(::rawler::imgop::Rect::new(
            Point::new(2, 2),
            Dim2::new(8, 6),
        ));
        let frame = frame_from_rawler(written_dng(&raw, |_| {})).unwrap();
        let half = |v: &[i32]| v.iter().map(|&d| d as f32 / 2.0).collect::<Vec<_>>();
        assert_eq!(
            frame.levels.black_deltas,
            Some(BlackDeltas {
                area: Rect {
                    x: 2,
                    y: 2,
                    width: 8,
                    height: 6
                },
                columns: half(&columns),
                rows: half(&rows),
            })
        );
        assert_eq!(frame.levels.black.values, vec![100.0, 104.0, 108.0, 112.0]);
        // Row 3 and column 4: the pattern's 108, the area's second row
        // (+6) and third column (+3).
        assert_eq!(frame.levels.black_at(3, 4, 0), 108.0 + 6.0 + 3.0);
        // Above the area its column's goes on and no row's, as rawler
        // adds them; above and left of it, neither.
        assert_eq!(frame.levels.black_at(1, 4, 0), 108.0 + 3.0);
        assert_eq!(frame.levels.black_at(1, 1, 0), 112.0);
    }

    /// A DNG's `CameraCalibration` and `AnalogBalance` go into its
    /// color matrix, as the specification builds XYZ to camera, so the
    /// as-shot white a phone gives as `AsShotWhiteXY` reads back as that
    /// white: the same temperature and tint with a calibration as
    /// without one.
    #[test]
    fn a_dngs_camera_calibration_goes_into_its_matrix() {
        use ::rawler::camera_profile::CameraProfile;
        use ::rawler::formats::tiff::Rational;
        use ::rawler::imgop::xyz::Illuminant;
        use ::rawler::rawimage::BlackLevel;
        use ::rawler::tags::DngTag;

        let cm = vec![
            0.7107, -0.0861, -0.1265, -0.5989, 1.571, -0.0016, -0.2112, 0.4405, 0.4113,
        ];
        let decoded = |calibrate: bool| {
            let mut raw = a_mosaic(BlackLevel::new(&[100u16], 1, 1, 1));
            let mut profile = CameraProfile::default();
            profile.calibration_illuminant[0] = Some(Illuminant::D65);
            profile.color_matrix[0] = Some(cm.clone());
            raw.camera_profiles = vec![profile];
            if calibrate {
                raw.camera_calibration.matrices[0] =
                    Some(vec![1.0251, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.9713]);
                raw.analog_balance = Some(vec![1.05, 1.0, 0.98]);
            }
            frame_from_rawler(written_dng(&raw, |root| {
                root.remove_tag(DngTag::AsShotNeutral);
                root.add_tag(
                    DngTag::AsShotWhiteXY,
                    [
                        Rational::new(360849, 1_000_000),
                        Rational::new(378146, 1_000_000),
                    ],
                );
            }))
            .unwrap()
        };
        let plain = decoded(false);
        let calibrated = decoded(true);
        assert_eq!(plain.calibrations[0].color_matrix, cm);
        let want: Vec<f32> = cm
            .as_chunks::<3>()
            .0
            .iter()
            .zip([1.0251 * 1.05, 1.0, 0.9713 * 0.98])
            .flat_map(|(row, g)| row.iter().map(move |v| v * g))
            .collect();
        for (got, want) in calibrated.calibrations[0].color_matrix.iter().zip(&want) {
            assert!((got - want).abs() < 1e-5, "{got} != {want}");
        }
        let temp_tint = |frame: &RawFrame| {
            let profile = crate::color::profile_from_frame(frame).unwrap();
            crate::color::as_shot_temp_tint(frame, &profile).unwrap()
        };
        let file = rawcolor::cct::chromaticity_to_temp_tint(rawcolor::Chromaticity {
            x: 0.360849,
            y: 0.378146,
        })
        .unwrap();
        assert_ne!(plain.as_shot_coefficients, calibrated.as_shot_coefficients);
        for got in [temp_tint(&plain), temp_tint(&calibrated)] {
            assert!((got.cct - file.cct).abs() < 1.0, "{got:?} != {file:?}");
            assert!((got.duv - file.duv).abs() < 1e-4, "{got:?} != {file:?}");
        }
    }

    /// A pair of matrices, under illuminant A and D65, for the tests of
    /// a raw the camera balanced.
    fn a_and_d65_profile() -> ::rawler::camera_profile::CameraProfile {
        use ::rawler::imgop::xyz::Illuminant;
        ::rawler::camera_profile::CameraProfile {
            calibration_illuminant: [Some(Illuminant::A), Some(Illuminant::D65), None],
            color_matrix: [
                Some(vec![
                    1.0426, -0.4594, -0.0588, -0.3576, 1.2977, 0.0571, -0.03, 0.1922, 0.6598,
                ]),
                Some(vec![
                    0.7107, -0.0861, -0.1265, -0.5989, 1.571, -0.0016, -0.2112, 0.4405, 0.4113,
                ]),
                None,
            ],
            ..Default::default()
        }
    }

    /// Only a Sony linear raw that rawler set to gains of one, unmarked,
    /// is taken as balanced by the camera: not a linear DNG, not a pixel
    /// shift merge (which keeps its gains), not a mosaic, and not an
    /// image with an analog balance already.
    #[test]
    fn only_a_sony_linear_raw_with_its_gains_dropped_is_balanced_by_the_camera() {
        use ::rawler::decoders::FormatHint;
        use ::rawler::rawimage::BlackLevel;
        let linear = a_linear();
        assert!(balanced_by_camera(FormatHint::ARW, &linear));
        assert!(!balanced_by_camera(FormatHint::DNG, &linear));
        let mut arq = a_linear();
        arq.wb_coeffs = [2.1, 1.0, 1.6, f32::NAN];
        assert!(!balanced_by_camera(FormatHint::ARW, &arq));
        let mut analog = a_linear();
        analog.analog_balance = Some(vec![2.0, 1.0, 1.5]);
        assert!(!balanced_by_camera(FormatHint::ARW, &analog));
        let mut mosaic = a_mosaic(BlackLevel::new(&[100u16], 1, 1, 1));
        mosaic.wb_coeffs = [1.0, 1.0, 1.0, f32::NAN];
        assert!(!balanced_by_camera(FormatHint::ARW, &mosaic));

        // A DNG is left as it is, SR2 or not.
        let arw = super::super::sony::an_arw_with_levels(0x7313, [2048, 1024, 1024, 1536]);
        let mut dng = a_linear();
        with_camera_balance(FormatHint::DNG, &mut dng, &arw);
        assert_eq!(dng.analog_balance, None);
    }

    /// A Sony raw the camera balanced before it stored it (the M and S
    /// sizes) develops each pixel as the sensor's own samples of the
    /// scene would at the camera's gains: the same scene white, the
    /// matrices mixed for it, the same camera to working matrix with
    /// the gains taken out, at As shot and at a temperature chosen, and
    /// its greys grey. Read with rawler's gains of one, its white was
    /// some two thousand kelvin off, far below the locus.
    #[test]
    fn a_raw_the_camera_balanced_develops_as_its_sensor_would() {
        use crate::color::{
            WhitePoint, as_shot_temp_tint, matrix_rows, primary_weight, profile_from_frame,
            resolve_white_balance, white_balance_at,
        };
        use ::rawler::decoders::FormatHint;

        let truth = rawcolor::TempTint {
            cct: 4300.0,
            duv: 0.004,
        };
        let mut sensor = a_linear();
        sensor.camera_profiles = vec![a_and_d65_profile()];
        let mut sensor = frame_from_rawler(sensor).unwrap();
        let profile = profile_from_frame(&sensor).unwrap();
        let g = white_balance_at(&profile, truth).unwrap().coefficients.0;
        // The camera's levels, as Sony writes them, green at 1024.
        let levels = g.map(|v| (v * 1024.0).round() as u16);
        let g = levels.map(|l| f64::from(l) / 1024.0);
        sensor.as_shot_coefficients = Some(g);

        let arw = super::super::sony::an_arw_with_levels(
            0x7313,
            [levels[0], levels[1], levels[1], levels[2]],
        );
        let mut camera = a_linear();
        camera.camera_profiles = vec![a_and_d65_profile()];
        let rawlers = frame_from_rawler(camera.clone()).unwrap();
        with_camera_balance(FormatHint::ARW, &mut camera, &arw);
        let camera = frame_from_rawler(camera).unwrap();
        assert_eq!(camera.as_shot_coefficients, Some([1.0; 3]));

        let camera_profile = profile_from_frame(&camera).unwrap();
        let white = as_shot_temp_tint(&camera, &camera_profile).unwrap();
        let sensors = as_shot_temp_tint(&sensor, &profile).unwrap();
        assert!(
            (white.cct - sensors.cct).abs() < 1.0,
            "{white:?} != {sensors:?}"
        );
        assert!(
            (white.duv - sensors.duv).abs() < 1e-5,
            "{white:?} != {sensors:?}"
        );
        assert!(
            (white.cct - truth.cct).abs() < 25.0,
            "{white:?} != {truth:?}"
        );
        assert!(
            (primary_weight(&camera_profile, white.cct) - primary_weight(&profile, sensors.cct))
                .abs()
                < 1e-4
        );
        let unread = as_shot_temp_tint(&rawlers, &profile_from_frame(&rawlers).unwrap()).unwrap();
        assert!((unread.cct - truth.cct).abs() > 1000.0, "{unread:?}");

        // Balanced samples to working space, against the sensor's
        // samples to working space with the camera's gains divided out.
        for point in [
            WhitePoint::AsShot,
            WhitePoint::TempTint(rawcolor::TempTint {
                cct: 3000.0,
                duv: 0.0,
            }),
            WhitePoint::TempTint(rawcolor::TempTint {
                cct: 7500.0,
                duv: -0.006,
            }),
        ] {
            let ours = resolve_white_balance(&camera, &camera_profile, point).unwrap();
            let theirs = resolve_white_balance(&sensor, &profile, point).unwrap();
            let (m, c) = (matrix_rows(&ours), ours.coefficients.0);
            let (n, d) = (matrix_rows(&theirs), theirs.coefficients.0);
            if point == WhitePoint::AsShot {
                for v in c {
                    assert!((v - 1.0).abs() < 1e-6, "{c:?}");
                }
            }
            for r in 0..3 {
                for k in 0..3 {
                    let ours = m[r][k] as f64 * c[k];
                    let theirs = n[r][k] as f64 * d[k] / g[k];
                    assert!(
                        (ours - theirs).abs() < 1e-4 * theirs.abs().max(1.0),
                        "{point:?} [{r}][{k}]: {ours} != {theirs}"
                    );
                }
            }
        }

        // A grey the camera stored is grey.
        let wb = resolve_white_balance(&camera, &camera_profile, WhitePoint::AsShot).unwrap();
        let c = wb.coefficients_f32();
        let grey = crate::color::apply3(&matrix_rows(&wb), [0.4 * c[0], 0.4 * c[1], 0.4 * c[2]]);
        assert!(
            (grey[0] - grey[1]).abs() < 1e-5 && (grey[2] - grey[1]).abs() < 1e-5,
            "{grey:?}"
        );
    }

    /// A DNG with a white for each of two illuminants reads its
    /// `AsShotWhiteXY` back as that white through both, where rawler's
    /// gains, made with one illuminant's matrix, read back hundreds of
    /// kelvin off; [`white_path`]'s gains are the frame's.
    #[test]
    fn a_dngs_white_xy_reads_back_through_both_its_matrices() {
        use ::rawler::camera_profile::CameraProfile;
        use ::rawler::formats::tiff::Rational;
        use ::rawler::imgop::xyz::Illuminant;
        use ::rawler::rawimage::BlackLevel;
        use ::rawler::tags::DngTag;

        let mut raw = a_mosaic(BlackLevel::new(&[100u16], 1, 1, 1));
        raw.camera_profiles = vec![CameraProfile {
            calibration_illuminant: [Some(Illuminant::A), Some(Illuminant::D65), None],
            color_matrix: [
                Some(vec![
                    1.0426, -0.4594, -0.0588, -0.3576, 1.2977, 0.0571, -0.03, 0.1922, 0.6598,
                ]),
                Some(vec![
                    0.7107, -0.0861, -0.1265, -0.5989, 1.571, -0.0016, -0.2112, 0.4405, 0.4113,
                ]),
                None,
            ],
            ..Default::default()
        }];
        let white_xy = |root: &mut ::rawler::formats::tiff::writer::DirectoryWriter| {
            root.remove_tag(DngTag::AsShotNeutral);
            root.add_tag(
                DngTag::AsShotWhiteXY,
                [
                    Rational::new(360849, 1_000_000),
                    Rational::new(378146, 1_000_000),
                ],
            );
        };
        let rawlers = as_shot(written_dng(&raw, white_xy).wb_coeffs).unwrap();
        let dir = std::env::temp_dir().join(format!("greycard-white-xy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("white.dng");
        std::fs::write(&path, dng_bytes(&raw, white_xy)).unwrap();
        let frame = RawlerDecoder.decode_path(&path);
        let white = white_path(&path);
        crate::testing::remove_dir_retry(&dir);
        let (frame, white) = (frame.unwrap(), white.unwrap());
        assert_eq!(white.as_shot_coefficients, frame.as_shot_coefficients);

        let file = rawcolor::cct::chromaticity_to_temp_tint(rawcolor::Chromaticity {
            x: 0.360849,
            y: 0.378146,
        })
        .unwrap();
        let profile = crate::color::profile_from_frame(&frame).unwrap();
        let got = crate::color::as_shot_temp_tint(&frame, &profile).unwrap();
        assert!((got.cct - file.cct).abs() < 1.0, "{got:?} != {file:?}");
        assert!((got.duv - file.duv).abs() < 1e-4, "{got:?} != {file:?}");
        let theirs = crate::color::temp_tint_of_gains(&profile, rawlers).unwrap();
        assert!((theirs.cct - file.cct).abs() > 50.0, "{theirs:?}");
    }

    /// A raw without differences has none, and its black is the
    /// pattern's alone.
    #[test]
    fn a_dng_without_black_deltas_has_none() {
        let frame = RawlerDecoder.decode_bytes(&a_dng()).unwrap();
        assert_eq!(frame.levels.black_deltas, None);
    }

    /// A DNG with a damaged directory chained after its own, 200
    /// entries each pointing at the same 256 KB: rawler would hold 50
    /// MB of it, 150 times the file. Every read refuses it before
    /// rawler parses it, the index's from its pieces and with no read
    /// of the whole after; the DNG without it reads as before.
    #[test]
    fn a_raw_whose_directories_ask_too_much_is_refused_before_rawler_reads_it() {
        use crate::decode::tiff_budget::tests::{rawler_holds, with_garbage_ifd};
        let dng = with_garbage_ifd(a_dng(), 200, 256 << 10);
        assert!(rawler_holds(&dng) > 150 * dng.len() as u64);
        let dir = crate::testing::Scratch::new("tiff-budget");
        let path = dir.path().join("damaged.dng");
        std::fs::write(&path, &dng).unwrap();
        let refused = |r: Result<()>| match r {
            Err(Error::Decode(e)) => assert!(e.contains("MB of values"), "{e}"),
            r => panic!("{r:?}"),
        };
        refused(index_read_path(&path).map(|_| ()));
        refused(probe_path(&path).map(|_| ()));
        refused(probe_pieces_counted(&path).map(|_| ()));
        refused(stance_path(&path).map(|_| ()));
        refused(preview_path(&path).map(|_| ()));
        refused(RawlerDecoder.decode_bytes(&dng).map(|_| ()));
        refused(RawlerDecoder.decode_path(&path).map(|_| ()));

        let fine = dir.path().join("fine.dng");
        std::fs::write(&fine, a_dng()).unwrap();
        assert!(index_read_path(&fine).is_ok());
        assert!(RawlerDecoder.decode_path(&fine).is_ok());
    }

    /// A linear DNG of our own writing: a raw rawler reads, which no
    /// sample raw in the repo may stand in for.
    fn a_dng() -> Vec<u8> {
        a_dng_of(16, 12)
    }

    /// A linear DNG `width` by `height`, its directory written last.
    fn a_dng_of(width: usize, height: usize) -> Vec<u8> {
        let frame = crate::develop::tests::flat_frame();
        let data = (0..width * height * 3)
            .map(|i| 0.05 + (i % 97) as f32 / 100.0)
            .collect();
        let image = crate::image::CameraImage::from_data(width, height, data).unwrap();
        let mut buf = std::io::Cursor::new(Vec::new());
        crate::dng::write_linear_dng(
            &mut buf,
            &frame,
            &image,
            [2.0, 1.0, 4.0],
            &Default::default(),
        )
        .unwrap();
        buf.into_inner()
    }

    /// A file rawler reads to the end without complaint, as it does a
    /// half-copied ARW, is refused when its tail is zeros, with the
    /// same words as a panic on one; one byte short of a whole tail of
    /// zeros, or none at all, and it decodes as before. The DNG writes
    /// its directory last, so the zeros go after it: rawler finds
    /// everything it needs ahead of them, which is the ARW's case.
    #[test]
    fn a_decode_that_reads_zeros_to_the_end_is_refused_as_a_half_copy() {
        let dng = a_dng();
        let padded = |zeros: usize| [dng.clone(), vec![0; zeros]].concat();
        let copying = padded(TAIL);
        let dir = std::env::temp_dir().join(format!("greycard-half-copy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("copying.dng");
        std::fs::write(&path, &copying).unwrap();

        // rawler on its own takes it for a finished file.
        let source = RawSource::new_from_slice(&copying);
        let decoder = ::rawler::get_decoder(&source).unwrap();
        assert!(
            decoder
                .raw_image(&source, &RawDecodeParams::default(), false)
                .is_ok()
        );

        let refusals = [
            RawlerDecoder.decode_bytes(&copying).map(|_| ()),
            RawlerDecoder.decode_path(&path).map(|_| ()),
            RawlerDecoder.decode_path_with_metadata(&path).map(|_| ()),
        ];
        // What sits at the head of the file still reads; a browser
        // shows the frame while it copies.
        let probe = probe_path(&path);
        let stance = stance_path(&path);
        crate::testing::remove_dir_retry(&dir);
        for e in refusals {
            match e {
                Err(Error::Decode(text)) => assert_eq!(text, HALF_COPIED),
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(probe.unwrap().make, "Test");
        assert!(stance.is_ok());

        // The DNG ends in a few zeros of its own; one data byte in the
        // last 64 KiB is enough.
        let own = dng.len() - 1 - dng.iter().rposition(|&b| b != 0).unwrap();
        for finished in [dng.clone(), padded(TAIL - 1 - own)] {
            let frame = RawlerDecoder.decode_bytes(&finished).unwrap();
            assert_eq!((frame.width, frame.height), (16, 12));
        }
    }

    /// The white read without a sample is the decoded frame's.
    #[test]
    fn the_white_without_the_samples_is_the_frames() {
        let dir = std::env::temp_dir().join(format!("greycard-white-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("white.dng");
        std::fs::write(&path, a_dng()).unwrap();
        let white = white_path(&path);
        let frame = RawlerDecoder.decode_path(&path);
        crate::testing::remove_dir_retry(&dir);
        let (white, frame) = (white.unwrap(), frame.unwrap());
        assert!(white.as_shot_coefficients.is_some());
        assert_eq!(white.as_shot_coefficients, frame.as_shot_coefficients);
        assert_eq!(white.calibrations, frame.calibrations);
        assert!(!white.calibrations.is_empty());
    }

    /// A monochrome sensor's DNG (LinearRaw, one sample a pixel) is a
    /// monochrome frame, neutral as shot with no matrix, whether read
    /// whole, for its white alone, or for the index.
    #[test]
    fn a_monochrome_dng_is_a_monochrome_frame() {
        let frame = crate::develop::tests::mono_frame(16, 12, |y, x| 100 + (y + x) as u16 * 30);
        let out = crate::develop::demosaic(&frame, &Default::default()).unwrap();
        let mut dng = std::io::Cursor::new(Vec::new());
        crate::dng::write_linear_dng(&mut dng, &frame, &out.image, [1.0; 3], &Default::default())
            .unwrap();
        let dir = std::env::temp_dir().join(format!("greycard-mono-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("mono.dng");
        std::fs::write(&path, dng.into_inner()).unwrap();
        let decoded = RawlerDecoder.decode_path(&path);
        let white = white_path(&path);
        let index = index_read_path(&path);
        crate::testing::remove_dir_retry(&dir);
        let decoded = decoded.unwrap();
        assert_eq!(decoded.layout, SensorLayout::Monochrome);
        assert_eq!(decoded.as_shot_coefficients, Some([1.0; 3]));
        let white = white.unwrap();
        assert_eq!(white.as_shot_coefficients, Some([1.0; 3]));
        assert!(white.calibrations.is_empty() && white.monochrome);
        let profile = white.profile().unwrap();
        let tt = crate::color::temp_tint_of_gains(&profile, [1.0; 3]).unwrap();
        assert!((tt.cct - 6504.0).abs() < 10.0);
        assert_eq!(index.unwrap().1, MosaicRead::NotMosaic);
    }

    /// The table is the ISOs of each body and shutter measured blown in
    /// every channel, and its margin is SHARE of the way from the black
    /// to the 14-bit top: an ISO, a cell, or a margin added or changed
    /// fails here, on purpose.
    #[test]
    fn the_headroom_table_is_the_isos_measured() {
        let cells: Vec<_> = CANON_HEADROOM
            .iter()
            .map(|c| (c.model, c.shutter, c.isos, c.frame))
            .collect();
        let (r6, r5) = ((6000, 4000), (8192, 5464));
        let first_curtain: &[u32] = &[
            100, 125, 160, 200, 250, 320, 400, 500, 1250, 1600, 2500, 12800,
        ];
        assert_eq!(
            cells,
            [
                ("EOS R6 Mark II", 0, &[100u32, 320][..], r6),
                ("EOS R6 Mark II", 1, first_curtain, r6),
                ("EOS R5 Mark II", 1, &[100u32][..], r5),
                ("EOS R5 Mark II", 2, &[100u32][..], r5),
                ("EOS 850D", 1, &[200u32][..], (6000, 4000)),
            ]
        );
        assert_eq!(SATURATION_SHARE, SHARE);
        assert_eq!(CANON_TOP, 16383.0);
    }

    /// The margin, written out: what the table's share is pinned to.
    const SHARE: f32 = 0.955;

    /// The modes of a full-frame R6 II capture with every mode said and
    /// off, first curtain.
    fn plain(frame: (i64, i64)) -> super::super::style::CanonModes {
        super::super::style::CanonModes {
            shutter: Some(1),
            highlight_tone_priority: Some(0),
            long_exposure_nr: Some(0),
            dual_pixel_raw: Some(0),
            hdr: Some(0),
            bracket: Some(0),
            aspect: Some((0, frame.0, frame.1)),
        }
    }

    /// A Canon frame of `model` at `black`, `white`, `iso`, and an
    /// exposure of `t`.
    fn canon_frame(model: &str, black: f32, white: f32, iso: u32, t: f32) -> RawFrame {
        let mut frame = crate::develop::tests::flat_frame();
        frame.make = "Canon".into();
        frame.model = model.into();
        frame.levels.black = LevelPattern::uniform(black, 1);
        frame.levels.white = LevelPattern::uniform(white, 1);
        frame.shot.iso = Some(iso);
        frame.shot.exposure_time = Some(t);
        frame
    }

    /// The camera's presets are for a Canon mosaic as the sensor left
    /// it: not for one the camera balanced (a multiple exposure), for
    /// three samples a pixel, or for another format.
    #[test]
    fn the_cameras_presets_are_for_samples_it_has_not_balanced() {
        use ::rawler::decoders::FormatHint;
        let mut frame = canon_frame("EOS 5D Mark III", 2048.0, 15000.0, 100, 0.01);
        frame.as_shot_coefficients = Some([2.0, 1.0, 1.5]);
        assert!(takes_camera_whites(&frame, FormatHint::CR2));
        assert!(takes_camera_whites(&frame, FormatHint::CR3));
        assert!(!takes_camera_whites(&frame, FormatHint::DNG));
        let mut balanced = frame.clone();
        balanced.as_shot_coefficients = Some([1.0; 3]);
        assert!(!takes_camera_whites(&balanced, FormatHint::CR2));
        frame.layout = SensorLayout::Linear;
        assert!(!takes_camera_whites(&frame, FormatHint::CR2));
    }

    /// A measured capture gets its saturation; another body, ISO,
    /// shutter, frame, a white of fewer bits, and a white at the top get
    /// none.
    #[test]
    fn a_measured_canon_saturates_under_its_top() {
        use super::super::style::CanonModes;
        let r6 = plain((6000, 4000));
        let canon = |model: &str, black: f32, white: f32, iso: u32, modes: &CanonModes| {
            canon_saturation(&canon_frame(model, black, white, iso, 0.01), Some(modes))
        };
        let top = |black: f32| black + SHARE * (16383.0 - black);
        assert_eq!(
            canon("EOS R6 Mark II", 512.0, 14008.0, 100, &r6),
            Some(top(512.0))
        );
        assert_eq!(
            canon("EOS R6 Mark II", 2048.0, 14888.0, 12800, &r6),
            Some(top(2048.0))
        );
        // Each ISO of each cell in, the ones between out.
        for cell in &CANON_HEADROOM {
            let modes = CanonModes {
                shutter: Some(cell.shutter),
                aspect: Some((0, cell.frame.0, cell.frame.1)),
                ..r6
            };
            for iso in 50..=25600u32 {
                let got = canon(cell.model, 512.0, 14888.0, iso, &modes);
                assert_eq!(
                    got.is_some(),
                    cell.isos.contains(&iso),
                    "{} {} {iso}",
                    cell.model,
                    cell.shutter
                );
            }
        }
        for unmeasured in ["EOS R5", "EOS R6", "EOS R7", "EOS R8", "EOS R3"] {
            assert_eq!(
                canon(unmeasured, 512.0, 14008.0, 100, &r6),
                None,
                "{unmeasured}"
            );
        }
        let with = |shutter| CanonModes {
            shutter: Some(shutter),
            ..r6
        };
        assert_eq!(
            canon("EOS R6 Mark II", 512.0, 14888.0, 400, &with(0)),
            None,
            "mechanical 400"
        );
        assert_eq!(
            canon("EOS R6 Mark II", 512.0, 14008.0, 100, &with(2)),
            None,
            "R6 II electronic"
        );
        let r5 = |shutter| CanonModes {
            shutter: Some(shutter),
            ..plain((8192, 5464))
        };
        assert_eq!(
            canon("EOS R5 Mark II", 512.0, 14008.0, 100, &r5(0)),
            None,
            "R5 II mechanical"
        );
        assert_eq!(
            canon("EOS R5 Mark II", 512.0, 14888.0, 125, &r5(2)),
            None,
            "R5 II 125"
        );
        assert!(canon("EOS R5 Mark II", 512.0, 14008.0, 100, &r5(2)).is_some());
        assert_eq!(
            canon("EOS R6 Mark II", 128.0, 3500.0, 100, &r6),
            None,
            "12-bit"
        );
        assert_eq!(
            canon("EOS R6 Mark II", 512.0, 16383.0, 100, &r6),
            None,
            "at the top"
        );
        let mut sony = canon_frame("EOS R6 Mark II", 512.0, 14008.0, 100, 0.01);
        sony.make = "Sony".into();
        assert_eq!(canon_saturation(&sony, Some(&r6)), None);
    }

    /// The 850D is in under each name it is sold by, as rawler reads
    /// them: first curtain at ISO 200, and no other ISO or shutter. A
    /// name with no other names behind it is only itself.
    #[test]
    fn the_850d_is_in_under_each_of_its_names() {
        use super::super::style::CanonModes;
        let fc = plain((6000, 4000));
        let named = |model: &str, white: f32, iso: u32| {
            let mut frame = canon_frame(model, 511.0, white, iso, 0.5);
            frame.other_names = other_names("Canon", model);
            frame
        };
        let top = 511.0 + SHARE * (16383.0 - 511.0);
        for model in ["EOS 850D", "EOS Rebel T8i", "EOS Kiss X10i"] {
            assert_eq!(
                canon_saturation(&named(model, 14338.0, 200), Some(&fc)),
                Some(top),
                "{model} 200"
            );
            // ISO 100's white sits at 0.70 of the range: 0.45 stops
            // unverified, lavender in that band on one frame; it waits
            // on a bracket.
            assert_eq!(
                canon_saturation(&named(model, 11606.0, 100), Some(&fc)),
                None,
                "{model} 100"
            );
            for iso in [125, 160, 250, 400, 800] {
                assert_eq!(
                    canon_saturation(&named(model, 14338.0, iso), Some(&fc)),
                    None,
                    "{model} {iso}"
                );
            }
            for shutter in [0, 2] {
                let modes = CanonModes {
                    shutter: Some(shutter),
                    ..fc
                };
                assert_eq!(
                    canon_saturation(&named(model, 14338.0, 200), Some(&modes)),
                    None,
                    "{model} shutter {shutter}"
                );
            }
        }
        let alone = canon_frame("EOS Rebel T8i", 511.0, 14338.0, 200, 0.5);
        assert_eq!(canon_saturation(&alone, Some(&fc)), None);
    }

    /// Never a wrong yes: a frame that is in the table in every other
    /// way gets no saturation when its maker note is missing, when any
    /// mode that can move the clip is on or not said, when the frame is
    /// cropped or of another aspect or not said, when its exposure is a
    /// second or more or not said, and when its ISO is not said.
    #[test]
    fn a_mode_on_or_unsaid_gets_no_saturation() {
        use super::super::style::CanonModes;
        let r6 = plain((6000, 4000));
        let frame = canon_frame("EOS R6 Mark II", 512.0, 14008.0, 100, 0.01);
        assert!(
            canon_saturation(&frame, Some(&r6)).is_some(),
            "the frame is in"
        );
        assert_eq!(canon_saturation(&frame, None), None, "no maker note");
        let off: [(&str, CanonModes); 16] = [
            (
                "HTP on",
                CanonModes {
                    highlight_tone_priority: Some(1),
                    ..r6
                },
            ),
            (
                "HTP unsaid",
                CanonModes {
                    highlight_tone_priority: None,
                    ..r6
                },
            ),
            (
                "LENR auto",
                CanonModes {
                    long_exposure_nr: Some(1),
                    ..r6
                },
            ),
            (
                "LENR on",
                CanonModes {
                    long_exposure_nr: Some(2),
                    ..r6
                },
            ),
            (
                "LENR unsaid",
                CanonModes {
                    long_exposure_nr: None,
                    ..r6
                },
            ),
            (
                "dual pixel raw",
                CanonModes {
                    dual_pixel_raw: Some(1),
                    ..r6
                },
            ),
            (
                "dual pixel raw unsaid",
                CanonModes {
                    dual_pixel_raw: None,
                    ..r6
                },
            ),
            ("HDR", CanonModes { hdr: Some(1), ..r6 }),
            ("HDR unsaid", CanonModes { hdr: None, ..r6 }),
            (
                "shutter unsaid",
                CanonModes {
                    shutter: None,
                    ..r6
                },
            ),
            (
                "crop",
                CanonModes {
                    aspect: Some((0, 3744, 2496)),
                    ..r6
                },
            ),
            (
                "another aspect",
                CanonModes {
                    aspect: Some((1, 6000, 4000)),
                    ..r6
                },
            ),
            ("aspect unsaid", CanonModes { aspect: None, ..r6 }),
            (
                "the R5 II's frame",
                CanonModes {
                    aspect: Some((0, 8192, 5464)),
                    ..r6
                },
            ),
            (
                "a narrower frame",
                CanonModes {
                    aspect: Some((0, 5999, 4000)),
                    ..r6
                },
            ),
            (
                "a shorter frame",
                CanonModes {
                    aspect: Some((0, 6000, 3999)),
                    ..r6
                },
            ),
        ];
        for (what, modes) in off {
            assert_eq!(canon_saturation(&frame, Some(&modes)), None, "{what}");
        }
        let second = canon_frame("EOS R6 Mark II", 512.0, 14008.0, 100, 1.0);
        assert_eq!(canon_saturation(&second, Some(&r6)), None, "a second");
        let mut no_time = frame.clone();
        no_time.shot.exposure_time = None;
        assert_eq!(
            canon_saturation(&no_time, Some(&r6)),
            None,
            "exposure unsaid"
        );
        let mut no_iso = frame.clone();
        no_iso.shot.iso = None;
        assert_eq!(canon_saturation(&no_iso, Some(&r6)), None, "ISO unsaid");
    }

    #[test]
    fn white_levels_take_the_shapes_rawler_produces() {
        assert_eq!(
            white_pattern(&[4095], 1).unwrap(),
            LevelPattern::uniform(4095.0, 1)
        );
        assert_eq!(
            white_pattern(&[4095], 3).unwrap(),
            LevelPattern::uniform(4095.0, 3)
        );
        let per_component = white_pattern(&[1, 2, 3], 3).unwrap();
        assert_eq!(
            (per_component.width, per_component.height, per_component.cpp),
            (1, 1, 3)
        );
        let bayer = white_pattern(&[1, 2, 3, 4], 1).unwrap();
        assert_eq!((bayer.width, bayer.height), (2, 2));
        assert_eq!(bayer.at(1, 0, 0), 3.0);
        assert!(white_pattern(&[], 1).is_err());
        assert!(white_pattern(&[1, 2], 1).is_err());
    }

    #[test]
    fn iso_comes_from_whichever_tag_the_camera_filled() {
        use ::rawler::exif::Exif;
        let iso = |ratings, speed, index| {
            iso_of(&Exif {
                iso_speed_ratings: ratings,
                iso_speed: speed,
                recommended_exposure_index: index,
                ..Exif::default()
            })
        };
        assert_eq!(iso(Some(400), None, None), Some(400));
        // Past sixteen bits the ratings tag saturates and the speed
        // says it.
        assert_eq!(iso(Some(65535), Some(102400), None), Some(102400));
        // A zero in the first tag is not an answer either.
        assert_eq!(iso(Some(0), Some(800), None), Some(800));
        assert_eq!(iso(Some(0), None, Some(800)), Some(800));
        // SensitivityType 2: the speed recorded is the exposure index.
        assert_eq!(iso(None, None, Some(1600)), Some(1600));
        assert_eq!(iso(None, Some(200), Some(1600)), Some(200));
        // Nothing, or nothing but zeros.
        assert_eq!(iso(None, None, None), None);
        assert_eq!(iso(Some(0), Some(0), Some(0)), None);
    }

    /// A forward matrix goes to the calibration of its own illuminant,
    /// and one for an illuminant with no color matrix is dropped.
    #[test]
    fn forward_matrices_land_on_their_illuminants_calibration() {
        let cal = |illuminant| Calibration {
            illuminant,
            color_matrix: vec![1.0; 9],
            forward_matrix: None,
        };
        let mut cals = vec![cal(17), cal(21)];
        let a = vec![0.5; 9];
        let d65 = vec![0.25; 9];
        with_forward_matrices(
            &mut cals,
            &[(21, d65.clone()), (17, a.clone()), (23, vec![0.0; 9])],
        );
        assert_eq!(cals[0].forward_matrix.as_ref(), Some(&a));
        assert_eq!(cals[1].forward_matrix.as_ref(), Some(&d65));
        let mut none = vec![cal(21)];
        with_forward_matrices(&mut none, &[]);
        assert_eq!(none[0].forward_matrix, None);
    }

    /// A DNG's forward matrices land on its calibrations, except in a
    /// file CHDK wrote, which develops through its color matrices alone.
    #[test]
    fn a_chdk_dngs_forward_matrices_are_left() {
        use ::rawler::camera_profile::CameraProfile;
        use ::rawler::imgop::xyz::Illuminant;
        use ::rawler::rawimage::BlackLevel;
        use ::rawler::tags::TiffCommonTag;

        let color = |d: f32| vec![1.0 + d, -0.4, -0.1, -0.3, 1.3, 0.05, -0.03, 0.2, 0.6];
        let forward = |d: f32| vec![0.6 + d, 0.2, 0.1643 - d, 0.25, 0.7, 0.05, 0.03, 0.0, 0.7949];
        let mut raw = a_mosaic(BlackLevel::new(&[100u16], 1, 1, 1));
        raw.camera_profiles = vec![CameraProfile {
            calibration_illuminant: [Some(Illuminant::A), Some(Illuminant::D65), None],
            color_matrix: [Some(color(0.1)), Some(color(0.0)), None],
            forward_matrix: [Some(forward(0.05)), Some(forward(0.0)), None],
            ..Default::default()
        }];
        let decoded = |software: Option<&str>| {
            let bytes = dng_bytes(&raw, |root| {
                if let Some(s) = software {
                    root.add_tag(TiffCommonTag::Software, s);
                }
            });
            RawlerDecoder.decode_bytes(&bytes).unwrap()
        };
        let forwards = |frame: &RawFrame| {
            let mut f: Vec<_> = frame
                .calibrations
                .iter()
                .map(|c| (c.illuminant, c.forward_matrix.clone()))
                .collect();
            f.sort_by_key(|(illuminant, _)| *illuminant);
            f
        };
        let near = |got: &Option<Vec<f32>>, want: Vec<f32>| {
            let got = got.as_ref().expect("a forward matrix");
            got.iter().zip(&want).all(|(g, w)| (g - w).abs() < 1e-3)
        };
        for software in [None, Some("Adobe DNG Converter 17.0"), Some("HDR+ 1.0")] {
            let f = forwards(&decoded(software));
            assert_eq!(f.len(), 2, "{software:?}");
            assert!(near(&f[0].1, forward(0.05)), "{software:?}: {f:?}");
            assert!(near(&f[1].1, forward(0.0)), "{software:?}: {f:?}");
        }
        for software in ["CHDK ver. 1.6.1", "CHDK_DE ver. 1.6.1"] {
            let frame = decoded(Some(software));
            assert_eq!(frame.calibrations.len(), 2, "{software}");
            assert!(
                frame
                    .calibrations
                    .iter()
                    .all(|c| c.forward_matrix.is_none()),
                "{software}: {:?}",
                forwards(&frame)
            );
        }
        assert!(reads_forward_matrices("Adobe DNG Converter 17.0"));
        assert!(reads_forward_matrices(""));
        assert!(!reads_forward_matrices(" CHDK 1.5.1"));
    }

    #[test]
    fn as_shot_normalizes_to_green_and_rejects_nan() {
        assert_eq!(as_shot([2.0, 1.0, 1.5, f32::NAN]), Some([2.0, 1.0, 1.5]));
        let c = as_shot([4.0, 2.0, 3.0, 0.0]).unwrap();
        assert!((c[0] - 2.0).abs() < 1e-6 && c[1] == 1.0 && (c[2] - 1.5).abs() < 1e-6);
        assert_eq!(as_shot([f32::NAN; 4]), None);
        assert_eq!(as_shot([1.0, 0.0, 1.0, 1.0]), None);
    }

    /// A raw of the body `make` `model`, 320 by 212 in twelve bits of
    /// sixteen, its as-shot levels `white`.
    fn an_old_rw2(make: &str, model: &str, white: [u32; 3]) -> Vec<u8> {
        let (w, h) = (320u32, 212u32);
        let (make_at, model_at, data) = (256u32, 272, 512);
        let text = |s: &str| [s.as_bytes(), b"\0"].concat();
        let (make, model) = (text(make), text(model));
        let entries = [
            (0x0002u16, 4u16, 1u32, w),
            (0x0003, 4, 1, h),
            (0x000a, 4, 1, 12),
            (0x0024, 4, 1, white[0]),
            (0x0025, 4, 1, white[1]),
            (0x0026, 4, 1, white[2]),
            (0x010f, 2, make.len() as u32, make_at),
            (0x0110, 2, model.len() as u32, model_at),
            (0x0111, 4, 1, data),
        ];
        let mut f = b"IIU\0".to_vec();
        f.extend_from_slice(&8u32.to_le_bytes());
        f.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        for (tag, kind, count, value) in entries {
            f.extend_from_slice(&tag.to_le_bytes());
            f.extend_from_slice(&kind.to_le_bytes());
            f.extend_from_slice(&count.to_le_bytes());
            f.extend_from_slice(&value.to_le_bytes());
        }
        f.resize(make_at as usize, 0);
        f.extend_from_slice(&make);
        f.resize(model_at as usize, 0);
        f.extend_from_slice(&model);
        f.resize(data as usize, 0);
        for i in 0..w * h {
            f.extend_from_slice(&((300 + (i * 37 % 900) as u16) << 4).to_le_bytes());
        }
        f
    }

    /// The as-shot gains of the raw `bytes`, the same from its decode
    /// and from the white read alone, and their temperature.
    fn as_shot_both_ways(bytes: &[u8]) -> ([f64; 3], rawcolor::TempTint) {
        let dir = crate::testing::Scratch::new("as-shot-both-ways");
        let path = dir.path().join("a.RW2");
        std::fs::write(&path, bytes).unwrap();
        let frame = RawlerDecoder.decode_path(&path).unwrap();
        let white = white_path(&path).unwrap();
        let gains = frame.as_shot_coefficients.unwrap();
        assert_eq!(white.as_shot_coefficients, Some(gains));
        let profile = crate::color::profile_from_frame(&frame).unwrap();
        let light = crate::color::as_shot_temp_tint(&frame, &profile).unwrap();
        (gains, light)
    }

    /// A Lumix LX3's raw shot in the camera's black and white mode
    /// records blue equal to green: its white is the light with no tint
    /// that gives its red, which is kept; so is that of the Leica made
    /// from the same body.
    #[test]
    fn a_panasonics_blue_recorded_as_green_is_taken_from_red() {
        for (make, model) in [("Panasonic", "DMC-LX3"), ("LEICA", "D-LUX 4")] {
            for (red, kelvin, blue) in [(546, 5100.0, 1.62), (527, 4860.0, 1.66)] {
                let (gains, light) = as_shot_both_ways(&an_old_rw2(make, model, [red, 263, 263]));
                let said = format!("{model} {red}: {gains:?} {light:?}");
                assert!((gains[0] - f64::from(red) / 263.0).abs() < 1e-6, "{said}");
                assert_eq!(gains[1], 1.0, "{said}");
                assert!((gains[2] - blue).abs() < 0.015, "{said}");
                assert!((light.cct - kelvin).abs() < 40.0, "{said}");
                assert!(light.duv.abs() < 1e-4, "{said}");
            }
        }
    }

    /// A Panasonic's white stands as recorded when its blue is its own,
    /// one level off green included, and when its red is no light's.
    #[test]
    fn a_panasonics_other_whites_stand_as_recorded() {
        for white in [
            [548, 263, 437],
            [546, 263, 264],
            [546, 263, 262],
            [263, 263, 263],
            [2630, 263, 263],
        ] {
            let bytes = an_old_rw2("Panasonic", "DMC-LX3", white);
            let (gains, _) = as_shot_both_ways(&bytes);
            let recorded = white.map(|v| v as f32 / white[1] as f32);
            assert_eq!(gains.map(|g| g as f32), recorded, "{white:?}");
        }
        // A body whose red at 2500 K is under one, so one is a light's.
        let (gains, _) = as_shot_both_ways(&an_old_rw2("Panasonic", "DMC-FZ100", [263; 3]));
        assert_eq!(gains, [1.0; 3]);
    }

    /// Only a Panasonic raw's: another format's equal blue stands, a
    /// DNG's among them, and so does one with no matrix to ask.
    #[test]
    fn only_a_panasonic_raws_blue_is_taken_from_red() {
        use ::rawler::decoders::FormatHint;
        let mut image = a_linear();
        image.camera_profiles = vec![a_and_d65_profile()];
        let calibrations = calibrations_of(&image);
        let recorded = [2.0, 1.0, 1.0];
        assert!(white_of_red_alone(FormatHint::RW2, recorded, &calibrations).is_some());
        for hint in [FormatHint::DNG, FormatHint::ARW, FormatHint::ORF] {
            assert_eq!(white_of_red_alone(hint, recorded, &calibrations), None);
        }
        assert_eq!(white_of_red_alone(FormatHint::RW2, recorded, &[]), None);
    }

    #[test]
    fn an_unreadable_file_says_so_without_rawlers_empty_fields() {
        let none = decoder_error(::rawler::RawlerError::Unsupported {
            what: "No decoder found".into(),
            model: String::new(),
            make: String::new(),
            mode: String::new(),
            reason: None,
        });
        let text = none.to_string();
        assert!(text.contains("not a raw this build reads"), "{text}");
        assert!(!text.contains("''"), "{text}");
        // A camera rawler knows of but cannot decode keeps its name.
        let camera = decoder_error(::rawler::RawlerError::Unsupported {
            what: "Unknown camera".into(),
            model: "EOS R9".into(),
            make: "Canon".into(),
            mode: "sraw".into(),
            reason: None,
        })
        .to_string();
        assert!(camera.contains("Canon EOS R9"), "{camera}");
        assert!(camera.contains("in sraw mode"), "{camera}");
        // Anything else is passed through as rawler wrote it.
        let other = decoder_error(::rawler::RawlerError::decoder_failed("truncated"));
        assert!(other.to_string().contains("truncated"));
    }

    #[test]
    fn a_nikon_high_efficiency_raw_says_this_build_does_not_read_it() {
        // rawler's words for HE and HE* without its JPEG XS decoder,
        // spelled as rawler spells them and as it might one day.
        for mode in [
            "HighEfficency",
            "HighEfficencyStar",
            "HighEfficiency",
            "HighEfficiencyStar",
        ] {
            let e = decoder_error(::rawler::RawlerError::decoder_failed(format!(
                "NEF compression Some({mode}) is not supported"
            )));
            assert!(matches!(e, Error::Unsupported(_)), "{e}");
            let text = e.to_string();
            assert!(text.contains("Nikon High Efficiency"), "{text}");
            assert!(text.contains("not supported in this build"), "{text}");
        }
        // Any other NEF failure is passed through.
        let other = decoder_error(::rawler::RawlerError::decoder_failed(
            "NEF: JPEG XS decoded a 2x2 mosaic but the IFD says 4x4",
        ));
        assert!(matches!(other, Error::Decode(_)), "{other}");
    }

    /// The head of a sample CR3 through its `mdat` box's header with
    /// every byte zeroed but the top-level boxes' headers and the `ftyp`
    /// box, which is the brands: 82 bytes of 204,288 not zero, and no
    /// picture, maker note or serial number in it. For the walk only:
    /// rawler given a `moov` box that zeros cut short asked for 6 GiB.
    fn cr3_head_fixture() -> Vec<u8> {
        std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/scrubbed-cr3-head.CR3"),
        )
        .unwrap()
    }

    /// The walk over a CR3's top-level boxes ends with the `mdat` box's
    /// header, whether that box's size is 32 or 64 bits, whatever the
    /// rest of the file; a file that is not boxes, or whose boxes do not
    /// hold together or run out first, has no head to read.
    #[test]
    fn the_box_walk_ends_with_the_mdat_boxs_header() {
        use std::io::Cursor;
        let head = cr3_head_fixture();
        // The camera's file ran 15,570,066 bytes; the walk reads none
        // past the header.
        let walk = |bytes: &[u8], len: u64| cr3_head(&mut Cursor::new(bytes), len).unwrap();
        assert_eq!(walk(&head, 15_570_066), Some(204_288));
        assert_eq!(walk(&head, head.len() as u64), Some(204_288));
        // The camera wrote `mdat` with a 64-bit size; the same box with
        // a 32-bit one has an 8-byte header.
        let at = head.len() - 16;
        assert_eq!(&head[at + 4..at + 8], b"mdat");
        let mut short = head[..at].to_vec();
        short.extend_from_slice(&[0, 0, 0, 8]);
        short.extend_from_slice(b"mdat");
        assert_eq!(walk(&short, 1 << 24), Some(at as u64 + 8));

        // Not a CR3: no `ftyp` first.
        let mut other = head.clone();
        other[4..8].copy_from_slice(b"free");
        assert_eq!(walk(&other, 15_570_066), None);
        // A box smaller than its own header.
        let mut broken = head.clone();
        broken[24..28].copy_from_slice(&4u32.to_be_bytes());
        assert_eq!(walk(&broken, 15_570_066), None);
        // A file that ends before its `mdat`.
        assert_eq!(walk(&head[..at], at as u64), None);
        // A first box whose size reaches past the end of the file.
        assert_eq!(walk(&head[..24], 20), None);
    }

    /// A RAF's head runs through its JPEG's EXIF segment, by the length
    /// that segment gives; a file with another magic, or a JPEG that
    /// does not open with EXIF, has none.
    #[test]
    fn a_rafs_head_is_its_jpegs_exif_segment() {
        use std::io::Cursor;
        let raf = |magic: &[u8], app: u8| {
            let mut bytes = vec![0u8; 148];
            bytes[..magic.len()].copy_from_slice(magic);
            bytes[84..88].copy_from_slice(&148u32.to_be_bytes());
            bytes.extend_from_slice(&[0xff, 0xd8, 0xff, app, 0xff, 0xa8]);
            bytes.resize(1 << 20, 0);
            bytes
        };
        let head = |bytes: &[u8]| raf_head(&mut Cursor::new(bytes), bytes.len() as u64).unwrap();
        assert_eq!(
            head(&raf(b"FUJIFILMCCD-RAW 0201", 0xe1)),
            Some(148 + 4 + 0xffa8)
        );
        assert_eq!(head(&raf(b"FUJIFILMCCD-RAX 0201", 0xe1)), None);
        assert_eq!(head(&raf(b"FUJIFILMCCD-RAW 0201", 0xdb)), None);
        assert_eq!(head(&raf(b"FUJIFILMCCD-RAW 0201", 0xe1)[..100]), None);
    }

    /// Ends that do not parse fall back to the whole file and give its
    /// answer; ends that do give the same answer from fewer bytes; a
    /// file that is not of its extension's format is read whole.
    #[test]
    fn ends_that_do_not_parse_fall_back_to_the_whole_file() {
        let dng = a_dng();
        // Named as the picture probe's tests name theirs, so a run beside
        // another, or after one that stopped short, has its own.
        let dir = std::env::temp_dir().join(format!(
            "greycard-ends-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("frame.dng");
        std::fs::write(&path, &dng).unwrap();
        let len = dng.len() as u64;
        let whole = probe_path(&path).unwrap();
        assert_eq!(whole.make, "Test");

        // Eight bytes of head: the TIFF header and nothing it points to.
        let (probe, read) = probe_ends_with(&path, |_, _, _| Ok(Some((8, 0)))).unwrap();
        assert_eq!(
            (probe, read),
            (whole.clone(), len + 8),
            "the ends, then the whole"
        );
        // The DNG writes its directory last, so its samples' first byte
        // is not wanted for the probe.
        let (probe, read) = probe_ends_with(&path, |_, _, len| Ok(Some((8, len - 9)))).unwrap();
        assert_eq!((probe, read), (whole.clone(), len - 1));
        // Called a CR3 or a RAF, it has neither one's head.
        for name in ["frame.CR3", "frame.RAF"] {
            let named = dir.join(name);
            std::fs::write(&named, &dng).unwrap();
            assert_eq!(probe_ends_counted(&named).unwrap(), (whole.clone(), len));
        }
        // Not a raw at all: the whole file's error.
        let junk = dir.join("junk.CR3");
        std::fs::write(&junk, b"not a raw").unwrap();
        assert_eq!(
            probe_ends_path(&junk).unwrap_err().to_string(),
            probe_path(&junk).unwrap_err().to_string()
        );
        crate::testing::remove_dir_retry(&dir);
    }

    /// The probe and the stance read together give what the two calls
    /// apart give, from the whole file for a format read whole and when
    /// the ends will not parse.
    #[test]
    fn the_probe_and_the_stance_together_are_the_two_apart() {
        let dng = a_dng();
        let dir = std::env::temp_dir().join(format!(
            "greycard-both-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        watch_direct_reads_under(&dir);
        let len = dng.len() as u64;
        let mut maps = 0;
        for name in ["frame.dng", "frame.CR3", "frame.RAF"] {
            let path = dir.join(name);
            std::fs::write(&path, &dng).unwrap();
            let apart = (probe_path(&path).unwrap(), stance_path(&path).unwrap(), len);
            // Apart, from the pieces, as the whole file gives them, which
            // is read at once; together, from the ends or whole, in turn.
            assert_eq!(direct_reads_under(&dir), maps, "{name} read whole");
            assert_eq!(probe_whole(&path).unwrap(), apart.0, "{name}");
            assert_eq!(stance_whole(&path).unwrap(), apart.1, "{name}");
            assert_eq!(direct_reads_under(&dir), maps + 2, "{name}");
            maps += 2;
            let (probe, stance, read) = probe_and_stance_counted(&path).unwrap();
            assert_eq!((probe, stance), (apart.0.clone(), apart.1), "{name}");
            assert!(read <= len, "{name}: {read} of {len}");
            // No pieces known, and ends that cut the directory off: the
            // whole file's answer, the ends counted with it, and its
            // head.
            let short =
                probe_and_stance_with(&path, |_, _, _| Ok(Some((8, 0))), |_| Ok(false)).unwrap();
            assert_eq!(
                short,
                (
                    apart.0.clone(),
                    apart.1,
                    len + 8,
                    Some((
                        dng[..dng.len().min(super::super::sparse::HEAD as usize)].to_vec(),
                        len
                    ))
                ),
                "{name}"
            );
            // Pieces that leave the directory out: on to the ends and the
            // whole file, the pieces counted too.
            let cut = probe_and_stance_with(
                &path,
                |_, _, _| Ok(None),
                |s| {
                    s.fetch(0, 8)?;
                    Ok(true)
                },
            )
            .unwrap();
            assert_eq!((cut.0, cut.1), (apart.0.clone(), apart.1), "{name}");
            assert!(cut.2 > len, "{name}: the pieces' block and the whole");
            assert_eq!(probe_ends_counted(&path).unwrap(), (apart.0.clone(), len));
            assert_eq!(direct_reads_under(&dir), maps, "{name} read out of turn");
        }
        // Not a raw by its name: nothing read, none of it probed.
        let clip = dir.join("clip.mov");
        std::fs::write(&clip, &dng).unwrap();
        assert!(probe_and_stance_counted(&clip).is_err());
        assert!(probe_ends_counted(&clip).is_err());
        assert_eq!(direct_reads_under(&dir), maps);
        let junk = dir.join("junk.CR3");
        std::fs::write(&junk, b"not a raw").unwrap();
        assert_eq!(
            probe_and_stance_counted(&junk).unwrap_err().to_string(),
            probe_path(&junk).unwrap_err().to_string()
        );
        crate::testing::remove_dir_retry(&dir);
    }

    /// With `GREYCARD_TEST_RAWS` a folder of raws: each raw's probe and
    /// stance read together against the two read apart, required to
    /// agree, and the bytes printed by format. Ignored, since it wants
    /// the samples.
    #[test]
    #[ignore]
    fn the_probe_and_the_stance_together_agree_on_the_samples() {
        let Some(dir) = std::env::var_os("GREYCARD_TEST_RAWS") else {
            eprintln!("GREYCARD_TEST_RAWS names no folder; nothing measured");
            return;
        };
        let mut raws = Vec::new();
        let mut folders = vec![std::path::PathBuf::from(dir)];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).unwrap().flatten() {
                let path = entry.path();
                if entry.file_name().to_string_lossy().starts_with('.') {
                    continue;
                }
                if path.is_dir() {
                    folders.push(path);
                } else if crate::decode::is_raw_path(&path) {
                    raws.push(path);
                }
            }
        }
        raws.sort();
        assert!(!raws.is_empty(), "no raws under GREYCARD_TEST_RAWS");
        let mut totals: std::collections::BTreeMap<String, (usize, u64, u64)> = Default::default();
        for path in &raws {
            let len = std::fs::metadata(path).unwrap().len();
            let format = path
                .extension()
                .unwrap()
                .to_string_lossy()
                .to_ascii_uppercase();
            match (probe_whole(path), probe_and_stance_counted(path)) {
                (Ok(probe), Ok((together, stance, read))) => {
                    assert_eq!(together, probe, "{}", path.display());
                    assert_eq!(stance, stance_whole(path).unwrap(), "{}", path.display());
                    let t = totals.entry(format).or_default();
                    *t = (t.0 + 1, t.1 + read, t.2 + len);
                }
                (Err(a), Err(b)) => {
                    assert_eq!(a.to_string(), b.to_string(), "{}", path.display());
                }
                (whole, together) => {
                    panic!("{}: {whole:?} apart, {together:?} together", path.display())
                }
            }
        }
        for (format, (n, r, l)) in &totals {
            println!(
                "{format}: {n} files, {:.1} MB read of {:.1} MB ({:.2}%)",
                *r as f64 / 1e6,
                *l as f64 / 1e6,
                100.0 * *r as f64 / *l as f64
            );
        }
    }

    /// With `GREYCARD_TEST_RAWS` a folder of raws: each raw's white as
    /// [`white_path`] reads it against the whole file's, required to
    /// agree, and by format how many the pieces answered and the bytes
    /// read. Ignored, since it wants the samples.
    #[test]
    #[ignore]
    fn the_whites_agree_on_the_samples() {
        let Some(dir) = std::env::var_os("GREYCARD_TEST_RAWS") else {
            eprintln!("GREYCARD_TEST_RAWS names no folder; nothing measured");
            return;
        };
        let mut raws = Vec::new();
        let mut folders = vec![std::path::PathBuf::from(dir)];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).unwrap().flatten() {
                let path = entry.path();
                if entry.file_name().to_string_lossy().starts_with('.') {
                    continue;
                }
                if path.is_dir() {
                    folders.push(path);
                } else if crate::decode::is_raw_path(&path) {
                    raws.push(path);
                }
            }
        }
        assert!(!raws.is_empty(), "no raws under GREYCARD_TEST_RAWS");
        // Files, those refused, those read whole, and the bytes read and
        // in the files.
        let mut totals: std::collections::BTreeMap<String, [u64; 5]> = Default::default();
        for path in &raws {
            let len = std::fs::metadata(path).unwrap().len();
            let format = path.extension().unwrap().to_string_lossy();
            let row = totals.entry(format.to_ascii_uppercase()).or_default();
            row[0] += 1;
            match (white_whole(path), white_counted(path)) {
                (Ok((whole, _)), Ok((white, read))) => {
                    assert_eq!(white, whole, "{}", path.display());
                    row[2] += u64::from(read >= len);
                    row[3] += read;
                    row[4] += len;
                }
                (Err(a), Err(b)) => {
                    assert_eq!(a.to_string(), b.to_string(), "{}", path.display());
                    row[1] += 1;
                }
                (a, b) => panic!("{}: {a:?} whole, {b:?}", path.display()),
            }
        }
        for (format, [n, refused, whole, read, len]) in &totals {
            println!(
                "{format}: {n} files, {refused} refused, {whole} read whole, \
                 {:.1} MB read of {:.1} MB",
                *read as f64 / 1e6,
                *len as f64 / 1e6
            );
        }
    }

    /// A raw's orientation is read from the pieces its metadata is in,
    /// a directory at the file's end among them, and is the whole file's
    /// for every way up; and no read of it takes the whole file.
    #[test]
    fn an_orientation_is_read_from_a_raw_s_pieces() {
        let dir = crate::testing::Scratch::new("orientation-pieces");
        for (i, orientation) in [
            Orientation::Normal,
            Orientation::FlipHorizontal,
            Orientation::Rotate180,
            Orientation::FlipVertical,
            Orientation::Transpose,
            Orientation::Rotate90,
            Orientation::Transverse,
            Orientation::Rotate270,
        ]
        .into_iter()
        .enumerate()
        {
            let mut frame = crate::develop::tests::flat_frame();
            frame.orientation = orientation;
            let (w, h) = (400, 300);
            // Noise, which the writer's compression leaves near its size.
            let data = (0..(w * h * 3) as u32)
                .map(|i| (i.wrapping_mul(2_654_435_761) >> 16) as f32 / 65536.0)
                .collect();
            let image = crate::image::CameraImage::from_data(w, h, data).unwrap();
            let mut buf = std::io::Cursor::new(Vec::new());
            crate::dng::write_linear_dng(
                &mut buf,
                &frame,
                &image,
                [2.0, 1.0, 4.0],
                &Default::default(),
            )
            .unwrap();
            let path = dir.join(format!("{i}.dng"));
            std::fs::write(&path, buf.into_inner()).unwrap();
            let len = std::fs::metadata(&path).unwrap().len();
            let (probe, read) = probe_pieces_counted(&path).unwrap();
            assert!(2 * read < len, "{read} bytes read of {len}");
            assert_eq!(probe, probe_path(&path).unwrap());
            // A beat is a stretch of a whole file's read.
            let beats = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let count = beats.clone();
            let got = crate::decode::beating_reads(
                std::sync::Arc::new(move || {
                    count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }),
                || crate::decode::orientation_path(&path).unwrap(),
            );
            let beats = beats.load(std::sync::atomic::Ordering::Relaxed);
            assert_eq!((got, beats), (orientation, 0), "no read of the whole file");
        }
    }

    /// With `GREYCARD_TEST_RAWS` a folder of raws: each raw probed from
    /// its pieces alone ([`probe_pieces_counted`]) against the whole
    /// file's probe, required to agree, and the bytes and time of each
    /// read printed by format, with the probe and stance read together
    /// beside them. Ignored, since it wants the samples.
    #[test]
    #[ignore]
    fn the_pieces_give_the_whole_files_probe_on_the_samples() {
        let Some(dir) = std::env::var_os("GREYCARD_TEST_RAWS") else {
            eprintln!("GREYCARD_TEST_RAWS names no folder; nothing measured");
            return;
        };
        let mut raws = Vec::new();
        let mut folders = vec![std::path::PathBuf::from(dir)];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).unwrap().flatten() {
                let path = entry.path();
                if entry.file_name().to_string_lossy().starts_with('.') {
                    continue;
                }
                if path.is_dir() {
                    folders.push(path);
                } else if crate::decode::is_raw_path(&path) {
                    raws.push(path);
                }
            }
        }
        raws.sort();
        // Per format: files, bytes long, and for the whole probe, the
        // pieces' probe, and the probe and stance together, bytes read
        // and seconds.
        type Row = (usize, u64, [(u64, f64); 3]);
        let mut totals: std::collections::BTreeMap<String, Row> = Default::default();
        for path in &raws {
            let len = std::fs::metadata(path).unwrap().len();
            let format = path
                .extension()
                .unwrap()
                .to_string_lossy()
                .to_ascii_uppercase();
            let t = std::time::Instant::now();
            let whole = probe_whole(path);
            let whole_s = t.elapsed().as_secs_f64();
            let t = std::time::Instant::now();
            let pieces = probe_pieces_counted(path);
            let pieces_s = t.elapsed().as_secs_f64();
            let t = std::time::Instant::now();
            let together = probe_and_stance_counted(path);
            let together_s = t.elapsed().as_secs_f64();
            match (whole, pieces) {
                (Ok(whole), Ok((probe, read))) => {
                    assert_eq!(probe, whole, "{}", path.display());
                    assert_eq!(
                        crate::decode::orientation_path(path).unwrap(),
                        whole.orientation,
                        "{}",
                        path.display()
                    );
                    let row = totals.entry(format).or_default();
                    row.0 += 1;
                    row.1 += len;
                    row.2[0].0 += len;
                    row.2[0].1 += whole_s;
                    row.2[1].0 += read;
                    row.2[1].1 += pieces_s;
                    if let Ok((_, _, r)) = together {
                        row.2[2].0 += r;
                    }
                    row.2[2].1 += together_s;
                }
                (Err(_), Err(_)) => {}
                (whole, pieces) => {
                    panic!(
                        "{}: {whole:?} whole, {pieces:?} from its pieces",
                        path.display()
                    )
                }
            }
        }
        for (format, (n, len, [whole, pieces, together])) in &totals {
            let ms = |s: f64| 1000.0 * s / *n as f64;
            let kb = |b: u64| b as f64 / 1e3 / *n as f64;
            println!(
                "{format}: {n} files, {:.0} KB a file; whole {:.0} KB {:.1} ms, \
                 pieces {:.0} KB {:.1} ms, with stance {:.0} KB {:.1} ms",
                kb(*len),
                kb(whole.0),
                ms(whole.1),
                kb(pieces.0),
                ms(pieces.1),
                kb(together.0),
                ms(together.1)
            );
        }
    }

    /// With `GREYCARD_TEST_RAWS` a folder of raws: every raw in it and
    /// its subfolders probed from its ends and whole, the two required
    /// to agree, and the bytes each read printed, a file and a format
    /// at a time. One file at a time, its buffers dropped before the
    /// next. Ignored, since it wants the samples.
    #[test]
    #[ignore]
    fn the_ends_give_the_whole_files_probe_on_the_samples() {
        let Some(dir) = std::env::var_os("GREYCARD_TEST_RAWS") else {
            eprintln!("GREYCARD_TEST_RAWS names no folder; nothing measured");
            return;
        };
        let mut raws = Vec::new();
        let mut folders = vec![std::path::PathBuf::from(dir)];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).unwrap().flatten() {
                let path = entry.path();
                if entry.file_name().to_string_lossy().starts_with('.') {
                    continue;
                }
                if path.is_dir() {
                    folders.push(path);
                } else if crate::decode::is_raw_path(&path) {
                    raws.push(path);
                }
            }
        }
        raws.sort();
        assert!(!raws.is_empty(), "no raws under GREYCARD_TEST_RAWS");
        // By format: files, bytes the ends read, bytes in the files.
        let mut totals: std::collections::BTreeMap<String, (usize, u64, u64)> = Default::default();
        for path in &raws {
            let len = std::fs::metadata(path).unwrap().len();
            let whole = probe_whole(path);
            let ends = probe_ends_counted(path);
            let format = path
                .extension()
                .unwrap()
                .to_string_lossy()
                .to_ascii_uppercase();
            match (&whole, &ends) {
                (Ok(whole), Ok((probe, read))) => {
                    assert_eq!(probe, whole, "{}", path.display());
                    println!(
                        "{}: {read} of {len} bytes ({:.1}%)",
                        path.display(),
                        100.0 * *read as f64 / len as f64
                    );
                    let t = totals.entry(format).or_default();
                    *t = (t.0 + 1, t.1 + read, t.2 + len);
                }
                (Err(a), Err(b)) => {
                    assert_eq!(a.to_string(), b.to_string(), "{}", path.display());
                    println!("{}: {a}, both ways", path.display());
                }
                _ => panic!(
                    "{}: {whole:?} whole, {ends:?} from the ends",
                    path.display()
                ),
            }
        }
        let (mut read, mut all) = (0, 0);
        for (format, (n, r, l)) in &totals {
            println!(
                "{format}: {n} files, {:.1} MB read of {:.1} MB ({:.2}%)",
                *r as f64 / 1e6,
                *l as f64 / 1e6,
                100.0 * *r as f64 / *l as f64
            );
            (read, all) = (read + r, all + l);
        }
        println!(
            "all: {} files, {:.1} MB read of {:.1} MB",
            raws.len(),
            read as f64 / 1e6,
            all as f64 / 1e6
        );
    }

    /// A raw read is held whole: the file cut short under the read, as a
    /// copy begun again over it does, changes nothing of what a decode
    /// goes on to read.
    #[test]
    fn a_raw_cut_short_after_its_read_is_still_whole() {
        let dir =
            std::env::temp_dir().join(format!("greycard-cut-after-read-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("frame.dng");
        let dng = a_dng();
        std::fs::write(&path, &dng).unwrap();
        let source = read_now(&path).unwrap();
        std::fs::File::create(&path).unwrap();
        assert!(source.buf() == dng);
        assert!(decode_source(&source).is_ok());
        assert!(RawlerDecoder.decode_path(&path).is_err());
        crate::testing::remove_dir_retry(&dir);
    }

    /// What the library's index and the thumbnails read of a raw (its
    /// probe and mosaic, its mosaic alone, its orientation, its preview,
    /// and the quick develop of one with none) gives what the whole
    /// reads give, each in its turn at the gate. A format read whole reads
    /// its length once; ends that will not parse cost the whole file
    /// besides. Our DNG named a CR3 or a RAF has neither one's ends, so
    /// the reads from a CR3's or a RAF's ends are covered by the ignored
    /// test on the samples alone.
    #[test]
    fn the_index_and_thumbnail_reads_take_their_turn() {
        let dng = a_dng();
        let dir = std::env::temp_dir().join(format!(
            "greycard-unmapped-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let len = dng.len() as u64;
        for name in ["frame.dng", "frame.CR3", "frame.RAF"] {
            // A folder a file, each watched once its whole reads'
            // answers are in hand.
            let folder = dir.join(name.replace('.', "-"));
            std::fs::create_dir_all(&folder).unwrap();
            let path = folder.join(name);
            std::fs::write(&path, &dng).unwrap();
            let probe = probe_path(&path).unwrap();
            let stance = stance_path(&path).unwrap();
            let frame = RawlerDecoder.decode_path(&path).unwrap();
            watch_direct_reads_under(&folder);

            let whole = mosaic_source(&read_whole(&path).unwrap().0, &path).unwrap();
            let mosaic = whole.map_or(MosaicRead::NotMosaic, MosaicRead::Mosaic);
            assert_eq!(
                probe_and_mosaic_with(&path, cr3_ends).unwrap(),
                (probe.clone(), mosaic, len),
                "{name}"
            );
            let ((p, m, style, ..), _) = index_read_counted(&path).unwrap();
            assert_eq!((p, m), (probe.clone(), mosaic), "{name}");
            assert_eq!(
                format!("{style:?}"),
                format!("{:?}", super::super::style::CameraStyle::read(&path)),
                "{name}"
            );
            let short = probe_and_mosaic_with(&path, |_, _, _| Ok(Some((8, 0)))).unwrap();
            assert_eq!(short, (probe.clone(), mosaic, len + 8), "{name}");
            assert_eq!(
                mosaic_with(&path, cr3_ends).unwrap(),
                (whole, len),
                "{name}"
            );
            assert_eq!(
                crate::decode::orientation_path(&path).unwrap(),
                stance.0,
                "{name}"
            );
            let unmapped = crate::decode::stance_path_unmapped(&path).unwrap();
            assert_eq!(
                (unmapped.orientation, unmapped.size, unmapped.mosaic),
                stance,
                "{name}"
            );
            // Our DNG carries no preview; asked for one, the file is
            // read whole once and says so.
            assert_eq!(
                preview_counted(&path, PreviewSize::Largest).unwrap().1,
                len,
                "{name}"
            );
            assert!(preview_path(&path).unwrap().is_none(), "{name}");
            let unmapped = RawlerDecoder.decode_path_in_turn(&path).unwrap();
            assert_eq!(
                (
                    unmapped.width,
                    unmapped.height,
                    unmapped.as_shot_coefficients
                ),
                (frame.width, frame.height, frame.as_shot_coefficients),
                "{name}"
            );
            assert_eq!(direct_reads_under(&folder), 0, "{name} read out of turn");
            // The decode the editor opens a frame with does not wait.
            let _ = RawlerDecoder.decode_path(&path);
            assert_eq!(direct_reads_under(&folder), 1, "{name}");
        }
        // Not a raw by its name: the probe reads nothing.
        let clip = dir.join("clip.mov");
        std::fs::write(&clip, &dng).unwrap();
        assert!(probe_and_mosaic_with(&clip, cr3_ends).is_err());
        assert!(index_read_path(&clip).is_err());
        assert!(mosaic_path(&clip).is_err());
        crate::testing::remove_dir_retry(&dir);
    }

    /// A DNG past the head the hash reads is read in its pieces, its
    /// directory at the end and not its samples, with the answers the
    /// whole file gives; pieces rawler will not read, and a CR3 head on
    /// which rawler's box parser panics, fall back to the whole file
    /// instead.
    #[test]
    fn the_index_reads_a_raws_pieces_and_falls_back_to_the_whole() {
        let dir = std::env::temp_dir().join(format!(
            "greycard-pieces-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let dng = a_dng_of(160, 120);
        let len = dng.len() as u64;
        assert!(len > 2 * super::super::sparse::HEAD, "{len}");
        let path = dir.join("frame.dng");
        std::fs::write(&path, &dng).unwrap();
        let (probe, mosaic) =
            probe_and_mosaic_source(&read_whole(&path).unwrap().0, &path).unwrap();
        let whole = (
            probe,
            mosaic.unwrap(),
            format!("{:?}", super::super::style::CameraStyle::read(&path)),
        );
        let ((p, m, style, ..), read) = index_read_counted(&path).unwrap();
        assert_eq!((p, m, format!("{style:?}")), whole);
        assert!(read < len / 2, "{read} of {len}");

        // Every compression tag in the pieces turned to one no raw
        // has: rawler finds no raw image in them, and the whole file
        // answers. (A DNG's metadata and its mosaic pick the raw image
        // by the same tags, so the two fail together here; a mosaic
        // failing alone falls through to the same whole read.)
        let unknown: Pieces = |sparse| {
            super::super::sparse::fetch_metadata(sparse)?;
            let compression = [0x03, 0x01, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00];
            let buf = sparse.buf_mut();
            let mut at = 0;
            while let Some(i) = buf[at..].windows(8).position(|w| w == compression) {
                buf[at + i + 8] = 99;
                at += i + 8;
            }
            assert!(at > 0, "no compression tag");
            Ok(true)
        };
        let ((p, m, style, ..), read) = index_read_with(&path, unknown).unwrap();
        assert_eq!((p, m, format!("{style:?}")), whole);
        assert!(read > len, "{read} of {len}");

        // A CR3 whose media header has a version rawler asserts on.
        let boxed = |kind: &[u8], body: &[u8]| {
            let mut b = ((body.len() + 8) as u32).to_be_bytes().to_vec();
            b.extend_from_slice(kind);
            b.extend_from_slice(body);
            b
        };
        let mdhd = boxed(b"mdhd", &[[2, 0, 0, 0].as_slice(), &[0; 20]].concat());
        let moov = boxed(b"moov", &boxed(b"trak", &boxed(b"mdia", &mdhd)));
        let mut cr3 = boxed(b"ftyp", b"crx \0\0\0\x01crx isom");
        cr3.extend_from_slice(&moov);
        cr3.extend_from_slice(&boxed(b"mdat", &vec![7; 200_000]));
        let path = dir.join("frame.CR3");
        std::fs::write(&path, &cr3).unwrap();
        assert!(index_read_path(&path).is_err());
        crate::testing::remove_dir_retry(&dir);
    }

    /// What the window's thread asks of a frame's header, its stance and
    /// its probe, reads the pieces and not the samples, and gives what the
    /// whole file gives; one whose pieces will not say is read whole.
    #[test]
    fn a_header_read_leaves_the_samples() {
        let dir = std::env::temp_dir().join(format!("greycard-header-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        watch_direct_reads_under(&dir);
        let dng = a_dng_of(160, 120);
        let path = dir.join("frame.dng");
        std::fs::write(&path, &dng).unwrap();
        let (stance, probe) = (stance_path(&path).unwrap(), probe_path(&path).unwrap());
        assert_eq!(direct_reads_under(&dir), 0);
        assert_eq!(stance.1, Some((160, 120)));
        let half = dng.len() as u64 / 2;
        assert!(probe_and_stance_counted(&path).unwrap().2 < half);
        assert!(probe_pieces_counted(&path).unwrap().1 < half);
        assert_eq!(stance, stance_whole(&path).unwrap());
        assert_eq!(probe, probe_whole(&path).unwrap());
        assert_eq!(direct_reads_under(&dir), 2);
        // Not a raw's name: its pieces are not asked, and it is read as
        // it always was.
        let odd = dir.join("frame.bin");
        std::fs::write(&odd, &dng).unwrap();
        assert_eq!(stance_path(&odd).unwrap(), stance);
        assert_eq!(probe_path(&odd).unwrap(), probe);
        assert_eq!(direct_reads_under(&dir), 4);
        // The white alike, waiting its turn; a format not compared, or no
        // raw's name, is read whole.
        let (whole, read) = white_whole(&path).unwrap();
        assert_eq!(read, dng.len() as u64);
        assert!(whole.as_shot_coefficients.is_some());
        let before = whole_reads_under(&dir);
        let (white, read) = white_counted(&path).unwrap();
        assert!(read < half, "{read}");
        assert_eq!(white, whole);
        assert_eq!(whole_reads_under(&dir), before);
        for (n, name) in (1..).zip(["frame.CR2", "frame.bin"]) {
            let odd = dir.join(name);
            std::fs::write(&odd, &dng).unwrap();
            assert_eq!(white_path(&odd).unwrap(), whole);
            assert_eq!(whole_reads_under(&dir), before + n);
        }
        assert_eq!(direct_reads_under(&dir), 4);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A RAF's preview is read through its embedded JPEG's end, by the
    /// offset and the length its header gives; a length that ends
    /// before the EXIF the probe wants, or past the file, or a file
    /// that is no RAF, has none.
    #[test]
    fn a_rafs_preview_ends_where_its_jpeg_does() {
        use std::io::Cursor;
        let raf = |magic: &[u8], jpeg_len: u32| {
            let mut bytes = vec![0u8; 148];
            bytes[..magic.len()].copy_from_slice(magic);
            bytes[84..88].copy_from_slice(&148u32.to_be_bytes());
            bytes[88..92].copy_from_slice(&jpeg_len.to_be_bytes());
            bytes.extend_from_slice(&[0xff, 0xd8, 0xff, 0xe1, 0x10, 0x00]);
            bytes.resize(1 << 20, 0);
            bytes
        };
        let end = |bytes: &[u8]| raf_jpeg_end(&mut Cursor::new(bytes), bytes.len() as u64).unwrap();
        assert_eq!(end(&raf(b"FUJIFILMCCD-RAW 0201", 300_000)), Some(300_148));
        // The EXIF segment alone runs to 148 + 4 + 0x1000.
        assert_eq!(end(&raf(b"FUJIFILMCCD-RAW 0201", 0x1000)), None);
        assert_eq!(end(&raf(b"FUJIFILMCCD-RAW 0201", 1 << 20)), None);
        assert_eq!(end(&raf(b"FUJIFILMCCD-RAX 0201", 300_000)), None);
    }

    /// With `GREYCARD_TEST_RAWS` a folder of raws: what the index and
    /// the thumbnails read of each raw against the same read of the
    /// whole file, required to agree (the preview pixel for pixel), and
    /// the bytes printed by format. Ignored, since it wants the samples.
    #[test]
    #[ignore]
    fn the_index_and_thumbnail_reads_agree_on_the_samples() {
        let Some(dir) = std::env::var_os("GREYCARD_TEST_RAWS") else {
            eprintln!("GREYCARD_TEST_RAWS names no folder; nothing measured");
            return;
        };
        let mut raws = Vec::new();
        let mut folders = vec![std::path::PathBuf::from(dir)];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).unwrap().flatten() {
                let path = entry.path();
                if entry.file_name().to_string_lossy().starts_with('.') {
                    continue;
                }
                if path.is_dir() {
                    folders.push(path);
                } else if crate::decode::is_raw_path(&path) {
                    raws.push(path);
                }
            }
        }
        raws.sort();
        assert!(!raws.is_empty(), "no raws under GREYCARD_TEST_RAWS");
        // Files, their bytes, and what the probe and the mosaic, and
        // the preview, read of them.
        let mut totals: std::collections::BTreeMap<String, (usize, u64, u64, u64, u64)> =
            Default::default();
        let mut framed = 0usize;
        for path in &raws {
            let len = std::fs::metadata(path).unwrap().len();
            let format = path
                .extension()
                .unwrap()
                .to_string_lossy()
                .to_ascii_uppercase();
            let whole = || read_whole(path).unwrap().0;
            let apart = guarded(|| None, || probe_and_mosaic_source(&whole(), path));
            let together = probe_and_mosaic_with(path, cr3_ends);
            let read = match (apart, together) {
                (Ok((probe, mosaic)), Ok((p, m, read))) => {
                    assert_eq!(p, probe, "{}", path.display());
                    assert_eq!(
                        m,
                        mosaic.unwrap_or(MosaicRead::Unknown),
                        "{}",
                        path.display()
                    );
                    let alone = match m {
                        MosaicRead::Mosaic(k) => Some(Some(k)),
                        MosaicRead::NotMosaic => Some(None),
                        MosaicRead::Unknown => None,
                    };
                    assert_eq!(mosaic_path(path).ok(), alone, "{}", path.display());
                    assert_eq!(
                        crate::decode::orientation_path(path).unwrap(),
                        stance_path(path).unwrap().0,
                        "{}",
                        path.display()
                    );
                    read
                }
                (Err(a), Err(b)) => {
                    assert_eq!(a.to_string(), b.to_string(), "{}", path.display());
                    assert_eq!(
                        index_read_counted(path).unwrap_err().to_string(),
                        a.to_string(),
                        "{}",
                        path.display()
                    );
                    continue;
                }
                (a, b) => panic!("{}: {a:?} whole, {b:?} from the ends", path.display()),
            };
            // The index's read: the probe and the mosaic as the whole
            // file gives them, and the style as the file read whole.
            let ((probe, mosaic, style, frame, ..), index_read) = index_read_counted(path).unwrap();
            let (whole_probe, whole_mosaic) = probe_and_mosaic_source(&whole(), path).unwrap();
            assert_eq!(probe, whole_probe, "{}", path.display());
            assert_eq!(
                mosaic,
                whole_mosaic.unwrap_or(MosaicRead::Unknown),
                "{}",
                path.display()
            );
            assert_eq!(
                format!("{style:?}"),
                format!("{:?}", super::super::style::CameraStyle::read(path)),
                "{}",
                path.display()
            );
            // The camera's frame read from the same pieces after the
            // style as read alone: a folder with a frame shot at a
            // ratio says so (the count below), so this compares a frame
            // and not two nothings.
            assert_eq!(
                frame,
                super::super::camera_frame_path(path).ok().flatten(),
                "{}",
                path.display()
            );
            if frame.is_some() {
                framed += 1;
            }
            // The pieces alone, the blocks not read filled with 0x00 and
            // then 0xFF: rawler's metadata the same both ways, so it
            // looked at no byte it was not given.
            let file = std::fs::File::open(path).unwrap();
            let mut sparse = super::super::sparse::Sparse::new(file, len).unwrap();
            let _ = super::super::style::read_stream(&mut sparse);
            if super::super::sparse::fetch_metadata(&mut sparse).unwrap() {
                for byte in [0x00, 0xff] {
                    let source =
                        RawSource::new_from_shared_vec(std::sync::Arc::new(sparse.filled(byte)));
                    let filled = guarded(|| None, || probe_source(&source));
                    assert_eq!(
                        filled.ok().as_ref(),
                        Some(&whole_probe),
                        "{} filled with {byte:#x}",
                        path.display()
                    );
                }
            }
            let (preview, preview_read) = preview_counted(path, PreviewSize::Largest).unwrap();
            let expected = guarded(
                || None,
                || preview_source(&whole(), true, PreviewSize::Largest),
            )
            .unwrap();
            assert_eq!(
                preview.as_ref().map(|(i, o)| (i.dimensions(), *o)),
                expected.as_ref().map(|(i, o)| (i.dimensions(), *o)),
                "{}",
                path.display()
            );
            assert!(
                preview.map(|(i, _)| i.into_raw()) == expected.map(|(i, _)| i.into_raw()),
                "{}: the preview's pixels",
                path.display()
            );
            println!(
                "{}: probe and mosaic {read}, the index's read {index_read}, \
                 preview {preview_read} of {len} bytes",
                path.display()
            );
            let t = totals.entry(format).or_default();
            *t = (
                t.0 + 1,
                t.1 + len,
                t.2 + read,
                t.3 + preview_read,
                t.4 + index_read,
            );
        }
        for (format, (n, l, r, p, i)) in &totals {
            println!(
                "{format}: {n} files of {:.1} MB; probe and mosaic {:.1} MB ({:.2}%), \
                 the index's read {:.2} MB ({:.2}%), preview {:.1} MB ({:.2}%)",
                *l as f64 / 1e6,
                *r as f64 / 1e6,
                100.0 * *r as f64 / *l as f64,
                *i as f64 / 1e6,
                100.0 * *i as f64 / *l as f64,
                *p as f64 / 1e6,
                100.0 * *p as f64 / *l as f64
            );
        }
        println!("{framed} of {} framed by the camera", raws.len());
    }

    #[test]
    fn bayer_pattern_maps_color_indices() {
        let cfa = CFA::new("RGGB");
        let p = cfa_pattern(&cfa).unwrap();
        assert_eq!(p, CfaPattern::rggb());
    }

    /// A 3FR's sensor in [`tfr_like`], its crop, and the levels an RGGB
    /// site holds inside the crop over the black (4096 outside it).
    const TFR_SENSOR: (u32, u32) = (512, 384);
    const TFR_CROP: [u16; 4] = [8, 6, 496, 372];
    const TFR_RGGB: [u16; 4] = [16000, 24000, 24000, 8000];

    /// A TIFF laid out as a Hasselblad X2D 100C's 3FR is, built in
    /// code: IFD0 the camera's JPEG (`preview` by its size, a strip at
    /// the file's end) with the make, model, orientation, and as-shot
    /// neutral; its SubIFD the raw (16-bit, uncompressed, little-endian,
    /// black 4096 as a RATIONAL, white 65535, the default crop); an Exif
    /// IFD with the exposure and the lens.
    fn tfr_like(preview: (u32, u32), orientation: u16) -> Vec<u8> {
        tfr_like_of("Hasselblad X2D 100C", preview, orientation)
    }

    /// [`tfr_like`] of the body `model` names, as its Model and
    /// UniqueCameraModel say it.
    fn tfr_like_of(model: &str, preview: (u32, u32), orientation: u16) -> Vec<u8> {
        type Entry = (u16, u16, u32, Vec<u8>);
        let short = |tag, v: &[u16]| -> Entry {
            (
                tag,
                3,
                v.len() as u32,
                v.iter().flat_map(|n| n.to_le_bytes()).collect(),
            )
        };
        let long = |tag, v: u32| -> Entry { (tag, 4, 1, v.to_le_bytes().to_vec()) };
        let ascii = |tag, s: &str| -> Entry {
            let mut b = s.as_bytes().to_vec();
            b.push(0);
            (tag, 2, b.len() as u32, b)
        };
        let rational = |tag, typ, v: &[(u32, u32)]| -> Entry {
            let b = v
                .iter()
                .flat_map(|(n, d)| n.to_le_bytes().into_iter().chain(d.to_le_bytes()))
                .collect();
            (tag, typ, v.len() as u32, b)
        };
        let ifd_len = |e: &[Entry]| {
            2 + 12 * e.len()
                + 4
                + e.iter()
                    .map(|e| e.3.len())
                    .filter(|&n| n > 4)
                    .sum::<usize>()
        };
        let ifd_at = |entries: &[Entry], at: usize| {
            let mut data_at = at + 2 + 12 * entries.len() + 4;
            let mut out = (entries.len() as u16).to_le_bytes().to_vec();
            let mut data: Vec<u8> = Vec::new();
            for (tag, typ, count, bytes) in entries {
                out.extend(tag.to_le_bytes());
                out.extend(typ.to_le_bytes());
                out.extend(count.to_le_bytes());
                if bytes.len() <= 4 {
                    let mut inline = bytes.clone();
                    inline.resize(4, 0);
                    out.extend(inline);
                } else {
                    out.extend((data_at as u32).to_le_bytes());
                    data_at += bytes.len();
                    data.extend(bytes);
                }
            }
            out.extend(0u32.to_le_bytes());
            out.extend(data);
            out
        };
        let jpeg = super::super::pef::testing::jpeg(preview.0, preview.1);
        let (w, h) = TFR_SENSOR;
        let raw_len = w * h * 2;
        // Placeholders first, for the IFDs' sizes; the offsets after.
        let ifd0 = |sub: u32, exif: u32, jpeg_at: u32| {
            vec![
                long(0x00fe, 1),
                short(0x0100, &[preview.0 as u16]),
                short(0x0101, &[preview.1 as u16]),
                short(0x0102, &[8, 8, 8]),
                short(0x0103, &[7]),
                short(0x0106, &[6]),
                ascii(0x010f, "Hasselblad"),
                ascii(0x0110, model),
                long(0x0111, jpeg_at),
                short(0x0112, &[orientation]),
                short(0x0115, &[3]),
                long(0x0116, preview.1),
                long(0x0117, jpeg.len() as u32),
                long(0x014a, sub),
                long(0x8769, exif),
                ascii(0xc614, model),
                rational(
                    0xc628,
                    5,
                    &[(65536, 172486), (65536, 65536), (65536, 106282)],
                ),
            ]
        };
        let raw_ifd = |raw_at: u32| {
            vec![
                long(0x00fe, 0),
                short(0x0100, &[w as u16]),
                short(0x0101, &[h as u16]),
                short(0x0102, &[16]),
                short(0x0103, &[1]),
                short(0x0106, &[32803]),
                long(0x0111, raw_at),
                short(0x0115, &[1]),
                long(0x0116, h),
                long(0x0117, raw_len),
                rational(0xc61a, 5, &[(4096, 1)]),
                short(0xc61d, &[65535]),
                short(0xc61f, &TFR_CROP[..2]),
                short(0xc620, &TFR_CROP[2..]),
            ]
        };
        let exif = vec![
            rational(0x829a, 5, &[(1, 125)]),
            rational(0x829d, 5, &[(68, 10)]),
            short(0x8827, &[800]),
            rational(0x920a, 5, &[(75, 1)]),
            ascii(0xa433, "Hasselblad"),
            ascii(0xa434, "XCD 75P"),
        ];
        let sub_at = 8 + ifd_len(&ifd0(0, 0, 0));
        let exif_at = sub_at + ifd_len(&raw_ifd(0));
        let raw_at = (exif_at + ifd_len(&exif)).next_multiple_of(16);
        let jpeg_at = raw_at + raw_len as usize;
        let mut out = b"II*\0".to_vec();
        out.extend(8u32.to_le_bytes());
        out.extend(ifd_at(
            &ifd0(sub_at as u32, exif_at as u32, jpeg_at as u32),
            8,
        ));
        assert_eq!(out.len(), sub_at);
        out.extend(ifd_at(&raw_ifd(raw_at as u32), sub_at));
        assert_eq!(out.len(), exif_at);
        out.extend(ifd_at(&exif, exif_at));
        out.resize(raw_at, 0);
        let [x0, y0, cw, ch] = TFR_CROP.map(u32::from);
        for y in 0..h {
            for x in 0..w {
                let inside = (x0..x0 + cw).contains(&x) && (y0..y0 + ch).contains(&y);
                let site = TFR_RGGB[(y % 2 * 2 + x % 2) as usize];
                let v = 4096 + if inside { site } else { 0 };
                out.extend(v.to_le_bytes());
            }
        }
        assert_eq!(out.len(), jpeg_at);
        out.extend(jpeg);
        out
    }

    /// A Hasselblad 3FR decodes on rawler's 3FR decoder with its levels,
    /// its mosaic in phase, its default crop, its as-shot white, and its
    /// lens and exposure: the X2D 100C's layout, built in code.
    #[test]
    fn a_3fr_decodes_with_its_levels_mosaic_crop_and_white() {
        let bytes = tfr_like((64, 48), 1);
        let frame = RawlerDecoder.decode_bytes(&bytes).unwrap();
        assert_eq!(
            (frame.make.as_str(), frame.model.as_str()),
            ("Hasselblad", "X2D 100C")
        );
        assert_eq!((frame.width, frame.height), (512, 384));
        assert_eq!(frame.layout, SensorLayout::Cfa(CfaPattern::rggb()));
        assert_eq!(frame.levels.black.values, [4096.0]);
        assert_eq!(frame.levels.white.values, [65535.0]);
        let crop = frame.crop.unwrap();
        assert_eq!((crop.x, crop.y, crop.width, crop.height), (8, 6, 496, 372));
        assert_eq!(frame.orientation, Orientation::Normal);
        let Samples::U16(s) = &frame.samples else {
            panic!("16-bit samples");
        };
        // The crop's first 2x2 is R, G, G, B, and the border is black.
        let at = |x: usize, y: usize| s[y * 512 + x];
        assert_eq!(
            [at(8, 6), at(9, 6), at(8, 7), at(9, 7)],
            TFR_RGGB.map(|v| 4096 + v)
        );
        assert_eq!((at(0, 0), at(511, 383)), (4096, 4096));
        let gains = frame.as_shot_coefficients.unwrap();
        for (got, want) in gains
            .iter()
            .zip([172486.0 / 65536.0, 1.0, 106282.0 / 65536.0])
        {
            assert!((got - want).abs() < 1e-3, "{gains:?}");
        }
        assert!(!frame.calibrations.is_empty());
        assert_eq!(frame.shot.lens_model.as_deref(), Some("XCD 75P"));
        assert_eq!(frame.shot.iso, Some(800));
    }

    /// A 3FR's preview, the JPEG in IFD0's strip at the file's end, is
    /// read with its directories and not the samples between, and is
    /// the one the whole file gives, in its orientation.
    #[test]
    fn a_3frs_preview_is_read_without_its_samples() {
        let dir = Scratch::new("3fr-preview");
        for orientation in [1u16, 6] {
            let bytes = tfr_like((80, 60), orientation);
            let path = dir.0.join(format!("B{orientation}.3FR"));
            std::fs::write(&path, &bytes).unwrap();
            let (preview, read) = preview_counted(&path, PreviewSize::Largest).unwrap();
            let (image, o) = preview.unwrap();
            assert_eq!(image.dimensions(), (80, 60));
            let want = Orientation::from_exif(orientation).unwrap();
            assert_eq!(o, want);
            let len = bytes.len() as u64;
            assert!(read < len / 2, "{read} of {len}");
            let whole = preview_source(&read_whole(&path).unwrap().0, true, PreviewSize::Largest)
                .unwrap()
                .unwrap();
            assert_eq!((whole.0.dimensions(), whole.1), ((80, 60), want));
        }
        // A strip that runs past the end is no preview from the ends,
        // and the whole file is read for one.
        let mut bytes = tfr_like((80, 60), 1);
        let cut = bytes.len() - 100;
        bytes.truncate(cut);
        let path = dir.0.join("CUT.3FR");
        std::fs::write(&path, &bytes).unwrap();
        let (_, read) = preview_counted(&path, PreviewSize::Largest).unwrap();
        assert!(read >= bytes.len() as u64, "{read}");
    }

    /// The index reads a 3FR's camera, lens, and exposure from its
    /// directories alone.
    #[test]
    fn a_3frs_index_read_skips_its_samples() {
        let dir = Scratch::new("3fr-index");
        let bytes = tfr_like((80, 60), 1);
        let path = dir.0.join("B.3FR");
        std::fs::write(&path, &bytes).unwrap();
        let ((probe, mosaic, ..), read) = index_read_counted(&path).unwrap();
        assert_eq!(
            (probe.make.as_str(), probe.model.as_str()),
            ("Hasselblad", "X2D 100C")
        );
        assert_eq!(probe.lens_model.as_deref(), Some("XCD 75P"));
        assert_eq!(probe.iso, Some(800));
        assert_eq!(mosaic, MosaicRead::Mosaic(crate::raw::Mosaic::Bayer));
        assert!(read < bytes.len() as u64 / 2, "{read} of {}", bytes.len());
    }

    /// A little-endian TIFF built piece by piece, each blob at the end
    /// of what is written, so its offset is known as it goes.
    struct HandTiff(Vec<u8>);

    /// A directory entry: its tag, its type (BYTE 1, ASCII 2, SHORT 3,
    /// LONG 4), and its values.
    type HandEntry = (u16, u16, Vec<u32>);

    impl HandTiff {
        fn new() -> Self {
            HandTiff(b"II\x2a\x00\0\0\0\0".to_vec())
        }

        fn blob(&mut self, bytes: &[u8]) -> u32 {
            if self.0.len() % 2 == 1 {
                self.0.push(0);
            }
            let at = self.0.len() as u32;
            self.0.extend_from_slice(bytes);
            at
        }

        /// A directory of `entries`, its values outside it written first,
        /// pointing at `next`.
        fn ifd(&mut self, entries: &[HandEntry], next: u32) -> u32 {
            let mut entries = entries.to_vec();
            entries.sort_by_key(|e| e.0);
            let mut fields = Vec::new();
            for (tag, kind, values) in &entries {
                let bytes: Vec<u8> = values
                    .iter()
                    .flat_map(|&v| match kind {
                        1 | 2 => vec![v as u8],
                        3 => (v as u16).to_le_bytes().to_vec(),
                        _ => v.to_le_bytes().to_vec(),
                    })
                    .collect();
                // UNDEFINED as `[count, offset]`: bytes written elsewhere.
                if *kind == 7 {
                    fields.push((*tag, 7, values[0], values[1].to_le_bytes().to_vec()));
                    continue;
                }
                let field = if bytes.len() <= 4 {
                    let mut b = bytes;
                    b.resize(4, 0);
                    b
                } else {
                    self.blob(&bytes).to_le_bytes().to_vec()
                };
                fields.push((*tag, *kind, values.len() as u32, field));
            }
            let mut dir = (fields.len() as u16).to_le_bytes().to_vec();
            for (tag, kind, n, field) in fields {
                dir.extend(tag.to_le_bytes());
                dir.extend(kind.to_le_bytes());
                dir.extend(n.to_le_bytes());
                dir.extend(field);
            }
            dir.extend(next.to_le_bytes());
            self.blob(&dir)
        }
    }

    /// An image a hand-built DNG's directory describes: its
    /// `NewSubFileType`, its size, samples a pixel, bits a sample, and
    /// compression, and the size of its tiles, or none for one strip.
    #[derive(Clone, Copy)]
    struct Claimed {
        kind: u32,
        size: (u32, u32),
        samples: u32,
        bits: u32,
        compression: u32,
        tile: Option<(u32, u32)>,
    }

    /// An uncompressed 16-bit mosaic of `size` in one strip.
    fn mosaic_claimed(size: (u32, u32)) -> Claimed {
        Claimed {
            kind: 0,
            size,
            samples: 1,
            bits: 16,
            compression: 1,
            tile: None,
        }
    }

    /// A DNG whose directories describe `images`, over the same `held`
    /// bytes of data.
    fn a_dng_claiming(images: &[Claimed], held: usize) -> Vec<u8> {
        let text = |s: &str| s.bytes().map(u32::from).collect::<Vec<_>>();
        let mut t = HandTiff::new();
        let data = t.blob(&raw_bytes(held));
        let subs = images
            .iter()
            .map(|i| {
                let mut e: Vec<HandEntry> = vec![
                    (0x00fe, 4, vec![i.kind]),
                    (0x0100, 4, vec![i.size.0]),
                    (0x0101, 4, vec![i.size.1]),
                    (0x0102, 3, vec![i.bits]),
                    (0x0103, 3, vec![i.compression]),
                    (0x0106, 3, vec![if i.kind == 4 { 4 } else { 34892 }]),
                    (0x0115, 3, vec![i.samples]),
                ];
                match i.tile {
                    Some((w, h)) => e.extend([
                        (0x0142, 4, vec![w]),
                        (0x0143, 4, vec![h]),
                        (0x0144, 4, vec![data]),
                        (0x0145, 4, vec![held as u32]),
                    ]),
                    None => e.extend([
                        (0x0111, 4, vec![data]),
                        (0x0116, 4, vec![i.size.1]),
                        (0x0117, 4, vec![held as u32]),
                    ]),
                }
                t.ifd(&e, 0)
            })
            .collect();
        let root = [
            (0x00fe, 4, vec![1]),
            (0x010f, 2, text("Hand\0")),
            (0x0110, 2, text("Built\0")),
            (0x014a, 4, subs),
            (0xc612, 1, vec![1, 4, 0, 0]),
            (0xc614, 2, text("Hand Built\0")),
        ];
        let ifd0 = t.ifd(&root, 0);
        t.0[4..8].copy_from_slice(&ifd0.to_le_bytes());
        t.0
    }

    /// Why a DNG's image is refused before rawler is asked for it, for
    /// its samples and for a description alike; none when it is let
    /// through.
    fn refused_ahead(dng: &[u8]) -> [Option<String>; 2] {
        let source = RawSource::new_from_slice(dng);
        let decoder = decoder_of(&source).unwrap();
        let params = RawDecodeParams::default();
        [false, true].map(|d| raw_size_believed(decoder.as_ref(), &source, &params, d).err())
    }

    /// A DNG's raw image is held to a cap on its pixels and its samples,
    /// its tiles counted whole, and to what its file can hold at the
    /// most its compression expands, before rawler is asked for it.
    #[test]
    fn a_dngs_raw_image_is_held_to_its_caps_and_its_file() {
        const JXL: u32 = 52546;
        let of = |i: Claimed| refused_ahead(&a_dng_claiming(&[i], 4096));
        let both = |i: Claimed, why: &str| {
            for r in of(i) {
                assert!(r.as_deref().is_some_and(|r| r.contains(why)), "{r:?}");
            }
        };
        let through = |i: Claimed| assert_eq!(of(i), [None, None]);
        // JPEG XL has no bound by the file: the caps alone.
        let jxl = |size, samples| Claimed {
            compression: JXL,
            samples,
            ..mosaic_claimed(size)
        };
        let side = 1 << 15;
        through(jxl((side, side), 1));
        both(jxl((side, side + 1), 1), "1073 megapixels");
        both(jxl((u32::MAX, u32::MAX), 1), "1073 megapixels");
        through(jxl((side, side / 2), 3));
        both(jxl((side, side / 2 + 1), 3), "samples a pixel");
        both(jxl((1024, 1024), u16::MAX.into()), "samples a pixel");
        // A small picture in large tiles is as large as its tiles.
        let tiled = |tile| Claimed {
            tile: Some(tile),
            ..jxl((64, 64), 1)
        };
        through(tiled((64, 64)));
        both(tiled((side, side + 1)), "1073 megapixels");

        // The file holds 4 KB and the slack is 64: 34 kilopixels.
        let stored = |compression, size| Claimed {
            compression,
            ..mosaic_claimed(size)
        };
        let past = "names data past its end";
        through(stored(1, (1 << 10, 34)));
        both(stored(1, (1 << 10, 40)), past);
        for (compression, a_byte) in [(8, 1032 / 2), (7, 512), (0x884c, 512)] {
            through(stored(compression, (68 << 10, a_byte)));
            both(stored(compression, (80 << 10, a_byte)), past);
        }
    }

    /// The masks rawler reads with a DNG's samples are held to the cap
    /// together, and not looked at where they are not read; another
    /// image of the file, which rawler does not decode, is nothing to it.
    #[test]
    fn a_dngs_masks_are_held_to_the_cap_together() {
        let raw = mosaic_claimed((32, 32));
        let image = |kind, height| Claimed {
            kind,
            compression: 52546,
            bits: 8,
            ..mosaic_claimed((1 << 15, height))
        };
        let of = |images: &[Claimed]| refused_ahead(&a_dng_claiming(images, 4096));
        let half = 1 << 14;
        assert_eq!(
            of(&[raw, image(4, half), image(0x10004, half)]),
            [None, None]
        );
        let [samples, described] = of(&[raw, image(4, half), image(0x10004, half + 1)]);
        assert!(
            samples.is_some_and(|r| r.contains("its masks are too large: over 1073 megapixels"))
        );
        assert_eq!(described, None);
        assert_eq!(of(&[raw, image(16, u32::MAX)]), [None, None]);
    }

    /// Every way into a DNG whose raw image is past the cap comes back
    /// with an answer, and the decodes with why.
    #[test]
    fn a_dng_past_the_pixel_cap_is_refused_every_way_in() {
        let dir = Scratch::new("dng-pixel-cap");
        for compression in [1, 7, 8, 52546] {
            let dng = a_dng_claiming(
                &[Claimed {
                    compression,
                    ..mosaic_claimed((1 << 22, 1 << 22))
                }],
                4096,
            );
            let path = dir.0.join(format!("claims-{compression}.dng"));
            std::fs::write(&path, &dng).unwrap();
            let refused = |r: Result<()>| match r {
                Err(Error::Decode(e)) => assert!(e.contains("1073 megapixels"), "{e}"),
                r => panic!("{r:?}"),
            };
            refused(RawlerDecoder.decode_bytes(&dng).map(|_| ()));
            refused(RawlerDecoder.decode_path(&path).map(|_| ()));
            refused(white_path(&path).map(|_| ()));
            let _ = index_read_path(&path);
            let _ = probe_path(&path);
            let _ = stance_path(&path);
            let _ = probe_and_stance_counted(&path);
            let _ = preview_path(&path);
        }
    }

    /// How a hand-built DNG's preview is stored.
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Stored {
        /// A JPEG in one strip.
        Jpeg,
        /// 8-bit RGB samples in strips of this many rows.
        Strips(u32),
        /// 8-bit RGB samples in 16-pixel tiles.
        Tiles,
    }

    /// A DNG laid out as the shapes the preview's pieces must read
    /// alike: a root thumbnail of `thumb` (none for `None`), a raw of
    /// `raw_len` bytes of three-channel linear samples (a scanner's)
    /// first in its `SubIFDs`, then a preview of each of `previews`;
    /// the thumbnail and previews' bytes and every directory past the
    /// raw at the file's end when `at_end`, else ahead of it; IFD0 turned
    /// as `orientation`, its next directory one with a garbage tag when
    /// `bad_next`.
    ///
    /// Crafted: the raw's pointer listed `raw_repeats` times before the
    /// previews'; each preview's directory padded with `padding` entries
    /// of no meaning past its own; `undefined_subs` makes the root's
    /// `SubIFDs` one UNDEFINED value at the first preview's directory;
    /// `gap` bytes of filler each side of every preview's directory.
    #[derive(Clone)]
    struct HandDng {
        thumb: Option<(u32, u32, Stored)>,
        raw_len: usize,
        previews: Vec<(u32, u32, Stored)>,
        at_end: bool,
        orientation: u16,
        bad_next: bool,
        raw_repeats: usize,
        padding: u16,
        undefined_subs: bool,
        gap: usize,
    }

    impl HandDng {
        fn scanner(raw_len: usize) -> Self {
            HandDng {
                thumb: Some((256, 171, Stored::Strips(171))),
                raw_len,
                previews: Vec::new(),
                at_end: false,
                orientation: 1,
                bad_next: false,
                raw_repeats: 1,
                padding: 0,
                undefined_subs: false,
                gap: 0,
            }
        }

        fn bytes(&self) -> Vec<u8> {
            let rgb = |w: u32, h: u32, seed: u32| {
                image::RgbImage::from_fn(w, h, |x, y| {
                    image::Rgb([(x * 3 + seed) as u8, (y * 5) as u8, (x ^ y) as u8])
                })
            };
            // A picture's entries and its bytes' pieces.
            let stored = |t: &mut HandTiff, w: u32, h: u32, how: Stored, seed: u32| {
                let mut e: Vec<HandEntry> = vec![
                    (0x0100, 4, vec![w]),
                    (0x0101, 4, vec![h]),
                    (0x0102, 3, vec![8, 8, 8]),
                    (0x0115, 3, vec![3]),
                ];
                let pixels = rgb(w, h, seed);
                match how {
                    Stored::Jpeg => {
                        let mut out = std::io::Cursor::new(Vec::new());
                        image::DynamicImage::ImageRgb8(pixels)
                            .write_to(&mut out, image::ImageFormat::Jpeg)
                            .unwrap();
                        let jpeg = out.into_inner();
                        let at = t.blob(&jpeg);
                        e.extend([
                            (0x0103, 3, vec![7]),
                            (0x0106, 3, vec![6]),
                            (0x0111, 4, vec![at]),
                            (0x0116, 4, vec![h]),
                            (0x0117, 4, vec![jpeg.len() as u32]),
                        ]);
                    }
                    Stored::Strips(rows) => {
                        let row = (w * 3) as usize;
                        let (mut offsets, mut counts) = (Vec::new(), Vec::new());
                        for chunk in pixels.as_raw().chunks(row * rows as usize) {
                            offsets.push(t.blob(chunk));
                            counts.push(chunk.len() as u32);
                        }
                        e.extend([
                            (0x0103, 3, vec![1]),
                            (0x0106, 3, vec![2]),
                            (0x0111, 4, offsets),
                            (0x0116, 4, vec![rows]),
                            (0x0117, 4, counts),
                        ]);
                    }
                    Stored::Tiles => {
                        const T: u32 = 16;
                        let (mut offsets, mut counts) = (Vec::new(), Vec::new());
                        for ty in 0..h.div_ceil(T) {
                            for tx in 0..w.div_ceil(T) {
                                let mut tile = Vec::new();
                                for y in ty * T..ty * T + T {
                                    for x in tx * T..tx * T + T {
                                        let p = if x < w && y < h {
                                            pixels.get_pixel(x, y).0
                                        } else {
                                            [0; 3]
                                        };
                                        tile.extend(p);
                                    }
                                }
                                offsets.push(t.blob(&tile));
                                counts.push(tile.len() as u32);
                            }
                        }
                        e.extend([
                            (0x0103, 3, vec![1]),
                            (0x0106, 3, vec![2]),
                            (0x0142, 4, vec![T]),
                            (0x0143, 4, vec![T]),
                            (0x0144, 4, offsets),
                            (0x0145, 4, counts),
                        ]);
                    }
                }
                e
            };
            let mut t = HandTiff::new();
            let raw: Vec<u8> = (0..self.raw_len).map(|i| (i % 251) as u8).collect();
            let raw_at = if self.at_end { t.blob(&raw) } else { 0 };
            let thumb = self.thumb.map(|(w, h, how)| stored(&mut t, w, h, how, 0));
            let previews: Vec<_> = self
                .previews
                .iter()
                .enumerate()
                .map(|(i, &(w, h, how))| stored(&mut t, w, h, how, 40 * (i as u32 + 1)))
                .collect();
            // Ahead of the raw: the raw a MB in, past all of these.
            let raw_at = if self.at_end { raw_at } else { 1 << 20 };
            let (rw, rh) = (1000, (self.raw_len / 6000).max(1) as u32);
            let mut subs = vec![t.ifd(
                &[
                    (0x00fe, 4, vec![0]),
                    (0x0100, 4, vec![rw]),
                    (0x0101, 4, vec![rh]),
                    (0x0102, 3, vec![16, 16, 16]),
                    (0x0103, 3, vec![1]),
                    (0x0106, 3, vec![34892]),
                    (0x0111, 4, vec![raw_at]),
                    (0x0115, 3, vec![3]),
                    (0x0116, 4, vec![rh]),
                    (0x0117, 4, vec![self.raw_len as u32]),
                ],
                0,
            )];
            subs.extend(std::iter::repeat_n(subs[0], self.raw_repeats - 1));
            let mut preview_ifds = Vec::new();
            for mut e in previews {
                e.push((0x00fe, 4, vec![1]));
                e.extend((0..self.padding).map(|i| (0xd000 + i, 3, vec![u32::from(i)])));
                t.blob(&vec![0; self.gap]);
                let at = t.ifd(&e, 0);
                preview_ifds.push((at, 2 + 12 * e.len() as u32 + 4));
                subs.push(at);
            }
            t.blob(&vec![0; self.gap]);
            let subs_entry: HandEntry = match (self.undefined_subs, preview_ifds.first()) {
                (true, Some(&(at, len))) => (0x014a, 7, vec![len, at]),
                _ => (0x014a, 4, subs),
            };
            let mut root: Vec<HandEntry> = vec![
                (0x010f, 2, b"Scan\0".iter().map(|&b| u32::from(b)).collect()),
                (0x0110, 2, b"Hand\0".iter().map(|&b| u32::from(b)).collect()),
                (0x0112, 3, vec![u32::from(self.orientation)]),
                subs_entry,
                (0xc612, 1, vec![1, 4, 0, 0]),
                (
                    0xc614,
                    2,
                    b"Hand Scan\0".iter().map(|&b| u32::from(b)).collect(),
                ),
            ];
            match thumb {
                Some(e) => {
                    root.extend(e);
                    root.push((0x00fe, 4, vec![1]));
                }
                None => root.push((0x00fe, 4, vec![0])),
            }
            // A directory of a garbage tag (of no type) and one more.
            let next = if self.bad_next {
                let mut garbage = 2u16.to_le_bytes().to_vec();
                for (tag, kind, value) in [(0x1234u16, 99u16, 5u32), (0x9999, 4, 7)] {
                    garbage.extend(tag.to_le_bytes());
                    garbage.extend(kind.to_le_bytes());
                    garbage.extend(1u32.to_le_bytes());
                    garbage.extend(value.to_le_bytes());
                }
                garbage.extend(0u32.to_le_bytes());
                t.blob(&garbage)
            } else {
                0
            };
            let ifd0 = t.ifd(&root, next);
            t.0[4..8].copy_from_slice(&ifd0.to_le_bytes());
            if !self.at_end {
                assert!(t.0.len() <= raw_at as usize, "{} past the raw", t.0.len());
                t.0.resize(raw_at as usize, 0);
                t.0.extend_from_slice(&raw);
            }
            t.0
        }
    }

    /// A reader that counts the bytes read through it.
    struct Counted<R> {
        inner: R,
        read: std::rc::Rc<std::cell::Cell<u64>>,
    }

    impl<R: std::io::Read> std::io::Read for Counted<R> {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            let n = self.inner.read(out)?;
            self.read.set(self.read.get() + n as u64);
            Ok(n)
        }
    }

    impl<R: std::io::Seek> std::io::Seek for Counted<R> {
        fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
            self.inner.seek(to)
        }
    }

    /// `bytes`' preview for `want` from the whole file, as it always
    /// was read, and from its pieces, with the bytes the pieces read
    /// as the reader under them counted them.
    fn previews_whole_and_pieces(
        bytes: &[u8],
        want: PreviewSize,
    ) -> (Preview, Option<Preview>, u64) {
        let whole = preview_source(&RawSource::new_from_slice(bytes), true, want)
            .unwrap_or_else(|e| panic!("{want:?} from the whole file: {e}"));
        let read = std::rc::Rc::new(std::cell::Cell::new(0));
        let file = Counted {
            inner: std::io::Cursor::new(bytes.to_vec()),
            read: read.clone(),
        };
        let (pieces, said) =
            dng_preview_in_pieces(file, bytes.len() as u64, Path::new("hand.dng"), want).unwrap();
        assert_eq!(said, read.get(), "the bytes said read are those read");
        (whole, pieces, read.get())
    }

    /// Every shape of DNG gives from its pieces the preview its whole
    /// file gives, pixel for pixel and turned alike: a camera's medium
    /// JPEG in a `SubIFDs` entry; a converter's several, picked by size;
    /// a scanner's lone uncompressed thumbnail; previews and thumbnails
    /// in strips and in tiles (a tiled preview passed over, a tiled
    /// thumbnail read); everything at the file's end; and a next
    /// directory with a garbage tag, which rawler passes over. Each reads
    /// a small part of the file.
    #[test]
    fn a_dngs_preview_from_its_pieces_is_the_whole_files() {
        use PreviewSize::{AtLeast, Largest};
        let raw_len = 8 << 20;
        let camera = HandDng {
            thumb: Some((160, 120, Stored::Strips(120))),
            previews: vec![(1024, 768, Stored::Jpeg)],
            ..HandDng::scanner(raw_len)
        };
        let converter = HandDng {
            thumb: Some((256, 171, Stored::Strips(16))),
            previews: vec![
                (1024, 683, Stored::Jpeg),
                (400, 267, Stored::Jpeg),
                (2048, 1365, Stored::Jpeg),
            ],
            orientation: 6,
            ..HandDng::scanner(raw_len)
        };
        let tiled = HandDng {
            thumb: Some((100, 70, Stored::Tiles)),
            previews: vec![(600, 400, Stored::Tiles)],
            ..HandDng::scanner(raw_len)
        };
        let striped = HandDng {
            previews: vec![(300, 200, Stored::Strips(7)), (64, 48, Stored::Jpeg)],
            thumb: None,
            ..HandDng::scanner(raw_len)
        };
        let shapes = [
            ("camera", camera),
            ("converter", converter),
            ("scanner", HandDng::scanner(raw_len)),
            ("tiled", tiled),
            ("striped", striped),
        ];
        let mut seen = 0;
        for (name, shape) in shapes {
            for (at_end, bad_next) in [(false, false), (true, false), (false, true)] {
                let dng = HandDng {
                    at_end,
                    bad_next,
                    ..shape.clone()
                };
                let bytes = dng.bytes();
                for want in [
                    Largest,
                    AtLeast(1),
                    AtLeast(300),
                    AtLeast(500),
                    AtLeast(5000),
                ] {
                    let case = format!("{name} at_end {at_end} bad_next {bad_next} {want:?}");
                    let (whole, pieces, read) = previews_whole_and_pieces(&bytes, want);
                    let whole = whole.unwrap_or_else(|| panic!("{case}: no preview"));
                    let pieces = pieces.unwrap_or_else(|| panic!("{case}: read whole"));
                    let pieces = pieces.unwrap_or_else(|| panic!("{case}: none"));
                    assert_eq!(pieces.1, whole.1, "{case}");
                    assert!(pieces.0 == whole.0, "{case}: other pixels");
                    assert!(read < bytes.len() as u64 / 4, "{case}: {read}");
                    seen += 1;
                }
            }
        }
        assert_eq!(seen, 5 * 3 * 5);
        // What was picked, so the shapes test what they say.
        let size = |d: &HandDng, want| {
            previews_whole_and_pieces(&d.bytes(), want)
                .0
                .map(|(rgb, o)| (rgb.dimensions(), o))
        };
        let scanner = HandDng::scanner(raw_len);
        assert_eq!(
            size(&scanner, Largest),
            Some(((256, 171), Orientation::Normal))
        );
        let converter = HandDng {
            previews: vec![
                (1024, 683, Stored::Jpeg),
                (400, 267, Stored::Jpeg),
                (2048, 1365, Stored::Jpeg),
            ],
            orientation: 6,
            ..HandDng::scanner(raw_len)
        };
        assert_eq!(
            size(&converter, Largest),
            Some(((2048, 1365), Orientation::Rotate90))
        );
        assert_eq!(size(&converter, AtLeast(500)).unwrap().0, (1024, 683));
        let tiled = HandDng {
            thumb: Some((100, 70, Stored::Tiles)),
            previews: vec![(600, 400, Stored::Tiles)],
            ..HandDng::scanner(raw_len)
        };
        assert_eq!(size(&tiled, Largest).unwrap().0, (100, 70));
    }

    /// A DNG as rawler's writer makes one (a converter's thumbnail on its
    /// root, JPEG previews after the raw), its previews spoiled each way:
    /// the pieces give what the whole file gives, the thumbnail when no
    /// preview holds up.
    #[test]
    fn a_written_dngs_preview_from_its_pieces_is_the_whole_files() {
        use PreviewSize::{AtLeast, Largest};
        let mut files = vec![
            dng_with_previews(&[]),
            dng_with_previews(&[(400, 300, Spoil::None)]),
        ];
        for spoil in [
            Spoil::Outside,
            Spoil::Empty,
            Spoil::Absurd,
            Spoil::NotJpeg,
            Spoil::Lying,
        ] {
            files.push(dng_with_previews(&[
                (40, 30, Spoil::None),
                (400, 300, spoil),
                (200, 150, Spoil::None),
            ]));
            files.push(dng_with_previews(&[(400, 300, spoil)]));
        }
        for (i, bytes) in files.iter().enumerate() {
            for want in [Largest, AtLeast(10), AtLeast(300)] {
                let (whole, pieces, _) = previews_whole_and_pieces(bytes, want);
                let pieces = pieces.unwrap_or_else(|| panic!("{i} {want:?}: read whole"));
                assert!(whole.is_some(), "{i}");
                assert!(pieces == whole, "{i} {want:?}");
            }
        }
    }

    /// A scanner's DNG of 64 MB with only its 256-pixel thumbnail: its
    /// preview through the file reads under 1% of it and the thumbnail's
    /// 131 KB, where it read all of it before.
    #[test]
    fn a_scanners_dng_preview_reads_a_sliver_of_it() {
        let dir = Scratch::new("dng-pieces");
        let bytes = HandDng::scanner(64 << 20).bytes();
        let len = bytes.len() as u64;
        let path = dir.0.join("scan.dng");
        std::fs::write(&path, &bytes).unwrap();
        let (preview, read) = preview_counted(&path, PreviewSize::AtLeast(512)).unwrap();
        let (rgb, _) = preview.unwrap();
        assert_eq!(rgb.dimensions(), (256, 171));
        let thumbnail = 256 * 171 * 3;
        assert!(read < len / 100 + thumbnail, "{read} of {len}");
        let whole = preview_source(
            &read_whole(&path).unwrap().0,
            true,
            PreviewSize::AtLeast(512),
        )
        .unwrap()
        .unwrap();
        assert!(whole.0 == rgb);
    }

    /// A DNG of a 64x48 root thumbnail and a 128x96 uncompressed
    /// preview past 80 KB of padding, `preview_extra` in the preview's
    /// directory and `root_extra(t)` in the root's.
    fn bulk_dng(
        preview_extra: Vec<HandEntry>,
        root_extra: impl FnOnce(&mut HandTiff) -> Vec<HandEntry>,
    ) -> Vec<u8> {
        let mut t = HandTiff::new();
        let thumb: Vec<u8> = (0..64 * 48 * 3).map(|i| (i % 200) as u8).collect();
        let thumb_at = t.blob(&thumb);
        let prev: Vec<u8> = (0..128 * 96 * 3).map(|i| (i % 97) as u8 + 50).collect();
        let prev_at = t.blob(&prev);
        t.blob(&vec![7u8; 80 * 1024]);
        let raw: Vec<u8> = (0..6000u32).map(|i| (i % 251) as u8).collect();
        let raw_at = t.blob(&raw);
        let raw_ifd = t.ifd(
            &[
                (0x00fe, 4, vec![0]),
                (0x0100, 4, vec![1000]),
                (0x0101, 4, vec![1]),
                (0x0102, 3, vec![16, 16, 16]),
                (0x0103, 3, vec![1]),
                (0x0106, 3, vec![34892]),
                (0x0111, 4, vec![raw_at]),
                (0x0115, 3, vec![3]),
                (0x0116, 4, vec![1]),
                (0x0117, 4, vec![6000]),
            ],
            0,
        );
        t.blob(&vec![7u8; 16384]);
        let mut pe: Vec<HandEntry> = vec![
            (0x00fe, 4, vec![1]),
            (0x0100, 4, vec![128]),
            (0x0101, 4, vec![96]),
            (0x0102, 3, vec![8]),
            (0x0103, 3, vec![1]),
            (0x0106, 3, vec![2]),
            (0x0111, 4, vec![prev_at]),
            (0x0115, 3, vec![3]),
            (0x0116, 4, vec![96]),
            (0x0117, 4, vec![prev.len() as u32]),
        ];
        pe.extend(preview_extra);
        let preview_ifd = t.ifd(&pe, 0);
        t.blob(&vec![7u8; 16384]);
        let mut root: Vec<HandEntry> = vec![
            (0x00fe, 4, vec![1]),
            (0x0100, 4, vec![64]),
            (0x0101, 4, vec![48]),
            (0x0102, 3, vec![8]),
            (0x0103, 3, vec![1]),
            (0x0106, 3, vec![2]),
            (0x0111, 4, vec![thumb_at]),
            (0x0112, 3, vec![1]),
            (0x0115, 3, vec![3]),
            (0x0116, 4, vec![48]),
            (0x0117, 4, vec![thumb.len() as u32]),
            (0x014a, 4, vec![raw_ifd, preview_ifd]),
            (0xc612, 1, vec![1, 4, 0, 0]),
        ];
        root.extend(root_extra(&mut t));
        let ifd0 = t.ifd(&root, 0);
        t.0[4..8].copy_from_slice(&ifd0.to_le_bytes());
        t.0.extend(vec![9u8; 64 * 1024]);
        t.0
    }

    /// A bulk value the walk leaves out makes the file read whole, but
    /// for a tag no preview depends on: a long `RowInterleaveFactor`
    /// in the preview's directory and an `ExifIFD` pointer listed past
    /// 256 KB are read whole, a long XMP packet in pieces.
    #[test]
    fn a_dngs_bulk_value_the_walk_leaves_out_reads_it_whole() {
        let exif_pointer = |t: &mut HandTiff| {
            let exif = t.ifd(&[(0x0112, 3, vec![6])], 0);
            t.blob(&vec![7u8; 16384]);
            vec![(0x8769, 4, vec![exif; 70_000])]
        };
        let cases = [
            ("plain", bulk_dng(vec![], |_| vec![]), true),
            (
                "row interleave",
                bulk_dng(vec![(0xc71f, 4, vec![1; 70_000])], |_| vec![]),
                false,
            ),
            ("exif pointer", bulk_dng(vec![], exif_pointer), false),
            (
                "xmp",
                bulk_dng(vec![], |_| vec![(0x02bc, 1, vec![32; 300_000])]),
                true,
            ),
        ];
        for (name, bytes, in_pieces) in cases {
            let (whole, pieces, _) = previews_whole_and_pieces(&bytes, PreviewSize::Largest);
            let size = whole.as_ref().map(|(rgb, _)| rgb.dimensions());
            assert_eq!(size, Some((128, 96)), "{name}");
            assert_eq!(pieces.is_some(), in_pieces, "{name}");
            if let Some(pieces) = pieces {
                assert!(pieces == whole, "{name}");
            }
        }
    }

    /// With `GREYCARD_DNG_CENSUS` a folder: every DNG under it read in
    /// pieces against its whole file, required to agree, and those read
    /// whole counted with what the walk left out. Ignored, since it
    /// wants the samples.
    #[test]
    #[ignore]
    fn dng_pieces_census() {
        let root = std::env::var_os("GREYCARD_DNG_CENSUS").expect("GREYCARD_DNG_CENSUS");
        let mut todo = vec![std::path::PathBuf::from(root)];
        let mut paths = Vec::new();
        while let Some(dir) = todo.pop() {
            for entry in std::fs::read_dir(&dir).unwrap().flatten() {
                let path = entry.path();
                if entry.file_type().unwrap().is_dir() {
                    todo.push(path);
                } else if is_dng(&path) {
                    paths.push(path);
                }
            }
        }
        paths.sort();
        let (mut pieces_n, mut whole_n, mut failed, mut read_all, mut len_all) = (0, 0, 0, 0, 0);
        let mut causes = std::collections::BTreeMap::new();
        for path in &paths {
            let len = std::fs::metadata(path).unwrap().len();
            let file = std::fs::File::open(path).unwrap();
            let pieces = dng_preview_in_pieces(file, len, path, PreviewSize::Largest);
            let whole = std::fs::read(path)
                .map_err(Error::from)
                .and_then(|bytes| preview_whole_from(&bytes, PreviewSize::Largest));
            match (pieces, whole) {
                (Ok((Some(p), read)), Ok(w)) => {
                    assert!(p == w, "{}", path.display());
                    pieces_n += 1;
                    read_all += read;
                    len_all += len;
                    eprintln!("pieces {read:>10} of {len:>10} {}", path.display());
                }
                (Ok((None, _)), w) => {
                    whole_n += 1;
                    let w = match w {
                        Ok(Some((rgb, _))) => format!("{:?}", rgb.dimensions()),
                        Ok(None) => "none".to_string(),
                        Err(e) => e.to_string(),
                    };
                    let file = std::fs::File::open(path).unwrap();
                    let mut sparse = super::super::sparse::Sparse::new(file, len).unwrap();
                    sparse.fetch(0, super::super::sparse::HEAD).ok();
                    let cause = match super::super::sparse::tiff(&mut sparse, 0, &[]) {
                        Ok(Some(w)) => match w.left_out {
                            Some((why, tag)) => format!("{why} {tag:#06x}"),
                            None => "the plan".to_string(),
                        },
                        _ => "no TIFF".to_string(),
                    };
                    eprintln!("whole ({cause}, whole {w}) {}", path.display());
                    *causes.entry(cause).or_insert(0) += 1;
                }
                (p, w) => {
                    failed += 1;
                    eprintln!(
                        "failed pieces {:?} whole {:?} {}",
                        p.map(|(p, _)| p.is_some()),
                        w.map(|w| w.is_some()),
                        path.display()
                    );
                }
            }
        }
        eprintln!(
            "{} DNGs: {pieces_n} in pieces ({read_all} of {len_all} bytes read), {whole_n} whole, \
             {failed} failed; whole for {causes:?}",
            paths.len()
        );
    }

    /// Writes the `dng_preview_pieces` fuzz target's seeds into the
    /// folder `GREYCARD_PREVIEW_SEEDS` names (fuzz/README.md): small
    /// hand DNGs as `seed-*`, the larger bulk ones as `probe-*`. Each
    /// starts with the target's byte for the size wanted.
    #[test]
    #[ignore]
    fn write_dng_preview_seeds() {
        let dir = std::path::PathBuf::from(
            std::env::var_os("GREYCARD_PREVIEW_SEEDS")
                .expect("GREYCARD_PREVIEW_SEEDS names a folder"),
        );
        std::fs::create_dir_all(&dir).unwrap();
        let small = HandDng {
            thumb: Some((32, 24, Stored::Strips(8))),
            previews: vec![(64, 48, Stored::Strips(16))],
            at_end: true,
            ..HandDng::scanner(6000)
        };
        let seeds = [
            ("seed-strips", 0, small.clone()),
            (
                "seed-jpeg-and-tiles",
                3,
                HandDng {
                    previews: vec![(64, 48, Stored::Jpeg), (48, 32, Stored::Tiles)],
                    ..small.clone()
                },
            ),
            (
                "seed-thumbnail-turned",
                0,
                HandDng {
                    previews: Vec::new(),
                    orientation: 6,
                    bad_next: true,
                    ..small.clone()
                },
            ),
            (
                "seed-repeats",
                0,
                HandDng {
                    raw_repeats: 3,
                    ..small.clone()
                },
            ),
            (
                "seed-undefined-subs",
                0,
                HandDng {
                    undefined_subs: true,
                    ..small.clone()
                },
            ),
        ];
        // Each as the target takes it, its pieces the whole file's.
        let write = |name: &str, want: u8, bytes: Vec<u8>| {
            let size = match want {
                0 => PreviewSize::Largest,
                n => PreviewSize::AtLeast(u32::from(n) * 16),
            };
            let (whole, pieces, _) = previews_whole_and_pieces(&bytes, size);
            assert!(pieces.is_none_or(|p| p == whole), "{name}");
            std::fs::write(dir.join(name), [vec![want], bytes].concat()).unwrap();
        };
        for (name, want, dng) in seeds {
            write(name, want, dng.bytes());
        }
        write("probe-plain", 0, bulk_dng(vec![], |_| vec![]));
        write(
            "probe-row-interleave",
            0,
            bulk_dng(vec![(0xc71f, 4, vec![1; 70_000])], |_| vec![]),
        );
        write(
            "probe-xmp",
            0,
            bulk_dng(vec![], |_| vec![(0x02bc, 1, vec![32; 300_000])]),
        );
    }

    /// Files crafted so the directory walk could cover less than
    /// rawler parses: the pieces give the whole file's preview, or read
    /// the file whole. The raw listed 64 times before the preview, its
    /// directory blocks away from any other (rawler drops the repeats
    /// before its cap of 64, and so does the walk) is read in pieces; a preview directory of 4100 entries
    /// (rawler reads the first 4096, the walk none), `SubIFDs` of type
    /// UNDEFINED (rawler follows it, the walk does not), and strip
    /// offsets past 256 KB (a value the walk leaves out) are read whole.
    #[test]
    fn a_dng_crafted_past_the_walk_reads_as_its_whole_file() {
        let dir = Scratch::new("dng-pieces-crafted");
        let base = HandDng {
            thumb: Some((64, 48, Stored::Strips(48))),
            previews: vec![(512, 384, Stored::Jpeg)],
            at_end: true,
            ..HandDng::scanner(1 << 20)
        };
        let cases = [
            (
                "repeats",
                HandDng {
                    raw_repeats: 64,
                    gap: 8192,
                    ..base.clone()
                },
                true,
            ),
            (
                "entries",
                HandDng {
                    padding: 4100,
                    ..base.clone()
                },
                false,
            ),
            (
                "undefined",
                HandDng {
                    undefined_subs: true,
                    ..base.clone()
                },
                false,
            ),
            (
                "offsets",
                HandDng {
                    previews: vec![(1, 70_000, Stored::Strips(1))],
                    ..base.clone()
                },
                false,
            ),
        ];
        for (name, dng, in_pieces) in cases {
            let bytes = dng.bytes();
            let want = PreviewSize::Largest;
            let (whole, pieces, _) = previews_whole_and_pieces(&bytes, want);
            let size = whole.as_ref().map(|(rgb, _)| rgb.dimensions());
            assert!(size.is_some_and(|s| s != (64, 48)), "{name}: {size:?}");
            assert_eq!(pieces.is_some(), in_pieces, "{name}");
            if let Some(pieces) = pieces {
                assert!(pieces == whole, "{name}");
            }
            let path = dir.0.join(format!("{name}.dng"));
            std::fs::write(&path, &bytes).unwrap();
            let (preview, _) = preview_counted(&path, want).unwrap();
            assert!(preview == whole, "{name}");
        }
    }

    /// What its pieces cannot tell is read whole, with the same answer:
    /// a `.dng` that is a TIFF and no DNG, a thumbnail of more strips
    /// than are read so, and a next directory past the file's end.
    #[test]
    fn a_dng_its_pieces_cannot_tell_is_read_whole() {
        let dir = Scratch::new("dng-pieces-whole");
        // No DNGVersion: a TIFF rawler takes for no DNG.
        let mut plain = HandDng::scanner(1 << 20).bytes();
        let ifd0 = u32::from_le_bytes(plain[4..8].try_into().unwrap()) as usize;
        let count = u16::from_le_bytes([plain[ifd0], plain[ifd0 + 1]]) as usize;
        for e in 0..count {
            let at = ifd0 + 2 + 12 * e;
            if plain[at..at + 2] == 0xc612u16.to_le_bytes() {
                plain[at..at + 2].copy_from_slice(&0xc7ffu16.to_le_bytes());
            }
        }
        // A thumbnail of a strip a row, past the most read in pieces.
        let many = HandDng {
            thumb: Some((8, MAX_THUMBNAIL_PIECES as u32 + 1, Stored::Strips(1))),
            ..HandDng::scanner(1 << 20)
        }
        .bytes();
        // A next directory past the file's end, which rawler's TIFF
        // reader refuses, the whole file's read too.
        let mut past = HandDng::scanner(1 << 20).bytes();
        let ifd0 = u32::from_le_bytes(past[4..8].try_into().unwrap()) as usize;
        let count = u16::from_le_bytes([past[ifd0], past[ifd0 + 1]]) as usize;
        let next = ifd0 + 2 + 12 * count;
        past[next..next + 4].copy_from_slice(&0xffff_fff0u32.to_le_bytes());
        for (name, bytes) in [("plain", plain), ("many", many), ("past", past)] {
            let want = PreviewSize::Largest;
            let (pieces, read) = dng_preview_in_pieces(
                std::io::Cursor::new(bytes.clone()),
                bytes.len() as u64,
                Path::new("hand.dng"),
                want,
            )
            .unwrap();
            assert!(pieces.is_none(), "{name}: told by its pieces");
            assert!(read < bytes.len() as u64 / 4, "{name}: {read}");
            let whole = preview_source(&RawSource::new_from_slice(&bytes), true, want)
                .map_err(|e| e.to_string());
            let path = dir.0.join(format!("{name}.dng"));
            std::fs::write(&path, &bytes).unwrap();
            let read_whole = std::cell::Cell::new(0);
            let preview = preview_counted(&path, want).map(|(p, read)| {
                read_whole.set(read);
                p
            });
            assert!(preview.map_err(|e| e.to_string()) == whole, "{name}");
            if name == "many" {
                assert!(whole.unwrap().is_some());
                assert!(read_whole.get() >= bytes.len() as u64, "{name}");
            }
        }
    }

    /// A synthetic 128x96 mosaic written as a GPR by GoPro's own
    /// `gpr_tools` (its camera tags the tool's defaults): a DNG whose
    /// raw tile is VC-5 coded.
    fn gpr_fixture() -> Vec<u8> {
        std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/synth-vc5.GPR"))
            .unwrap()
    }

    /// A GoPro GPR decodes through rawler's DNG decoder and its VC-5
    /// decompressor to the samples GoPro's own decoder gives, with the
    /// DNG's levels and mosaic.
    #[test]
    fn a_gpr_decodes_as_gopros_codec_does() {
        let frame = RawlerDecoder.decode_bytes(&gpr_fixture()).unwrap();
        assert_eq!(frame.make, "GoPro");
        assert_eq!((frame.width, frame.height), (128, 96));
        assert_eq!(frame.layout, SensorLayout::Cfa(CfaPattern::rggb()));
        assert_eq!(frame.levels.black.values, [0.0; 4]);
        assert_eq!(frame.levels.white.values, [16383.0]);
        let Samples::U16(s) = &frame.samples else {
            panic!("16-bit samples");
        };
        // gpr_tools' own decode of the file, to the sample.
        let at = |x: usize, y: usize| s[y * 128 + x];
        assert_eq!(
            [at(0, 0), at(1, 0), at(0, 1), at(1, 1)],
            [132, 276, 245, 326]
        );
        assert_eq!((at(50, 40), at(10, 90)), (9461, 21));
        assert_eq!(s.iter().map(|&v| u64::from(v)).sum::<u64>(), 81_285_948);
        assert!(frame.as_shot_coefficients.is_some());
    }

    /// A GPR is a DNG to the index: its mosaic is read from its tags,
    /// not from a decode of its samples.
    #[test]
    fn a_gprs_mosaic_is_read_from_its_tags() {
        let dir = Scratch::new("gpr-index");
        let path = dir.0.join("GOPR0001.GPR");
        std::fs::write(&path, gpr_fixture()).unwrap();
        let ((probe, mosaic, ..), _) = index_read_counted(&path).unwrap();
        assert_eq!(probe.make, "GoPro");
        assert_eq!(mosaic, MosaicRead::Mosaic(crate::raw::Mosaic::Bayer));
    }

    /// A body the decoder's table lacks (a made-up one, so that no new
    /// camera file upstream makes it known) is told by its make and model,
    /// which the directories hold: its row comes from them, its mosaic
    /// unknown, and its samples are never read; its preview still comes
    /// from its directories and strip. Its decode fails as unsupported,
    /// the camera named once.
    #[test]
    fn an_unknown_hasselblad_is_indexed_without_its_samples() {
        let dir = Scratch::new("3fr-unknown");
        let bytes = tfr_like_of("Hasselblad X9D 400C", (80, 60), 1);
        let path = dir.0.join("B.3FR");
        std::fs::write(&path, &bytes).unwrap();
        let len = bytes.len() as u64;
        let ((probe, mosaic, ..), read) = index_read_counted(&path).unwrap();
        assert_eq!(probe.make, "Hasselblad");
        assert!(probe.model.contains("X9D 400C"), "{}", probe.model);
        assert_eq!(probe.lens_model.as_deref(), Some("XCD 75P"));
        assert_eq!(mosaic, MosaicRead::Unknown);
        assert!(read < len / 2, "{read} of {len}");
        let (preview, read) = preview_counted(&path, PreviewSize::Largest).unwrap();
        assert_eq!(preview.unwrap().0.dimensions(), (80, 60));
        assert!(read < len / 2, "{read} of {len}");
        let Err(Error::Unsupported(why)) = RawlerDecoder.decode_bytes(&bytes) else {
            panic!("an unknown body decodes");
        };
        assert_eq!(why, "Hasselblad X9D 400C: Unknown camera");
    }

    /// An error names the camera by its make and model, the make once
    /// where the model already says it, in any case.
    #[test]
    fn an_error_names_the_make_once() {
        assert_eq!(
            camera_of("Hasselblad", "Hasselblad X2D II 100C"),
            "Hasselblad X2D II 100C"
        );
        assert_eq!(camera_of(" Canon ", "canon EOS R5 "), "canon EOS R5");
        assert_eq!(
            camera_of("NIKON CORPORATION", "NIKON Z 8"),
            "NIKON CORPORATION NIKON Z 8"
        );
        assert_eq!(camera_of("SONY", "ILCE-7M4"), "SONY ILCE-7M4");
        assert_eq!(camera_of("", "X"), " X");
    }
}

/// What a file says about itself, read without decoding the samples:
/// enough to pick files from a folder by camera and ISO, and for a
/// library to index it by.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Probe {
    pub make: String,
    pub model: String,
    /// The body's other names; see [`RawFrame::other_names`].
    pub other_names: Vec<String>,
    /// The lens's name as the camera wrote it, or as the decoder's
    /// lens table names it; see [`Shot::lens_model`].
    pub lens_model: Option<String>,
    /// Millimeters.
    pub focal_length: Option<f64>,
    pub iso: Option<u32>,
    /// Seconds.
    pub exposure_time: Option<f64>,
    pub fnumber: Option<f64>,
    /// How the camera was set to take it, beyond the exposure.
    pub taking: crate::raw::Taking,
    /// EXIF `ExposureMode`, the tag's own number: 0 auto, 1 manual,
    /// 2 auto bracket. A bracket shot in manual may say 1 (Canon's does).
    pub exposure_mode: Option<u16>,
    /// EXIF `BodySerialNumber`, trimmed; none where it is blank.
    pub body_serial: Option<String>,
    /// When the frame was taken, as the file spells it:
    /// `DateTimeOriginal`, or `CreateDate` when only that is there,
    /// in EXIF's `YYYY:MM:DD HH:MM:SS`. Not parsed here; a consumer
    /// that sorts by it normalizes it.
    pub taken: Option<String>,
    /// The matching capture time's fractional second, in milliseconds.
    pub milliseconds: Option<u16>,
    /// The EXIF orientation tag, the file's own; `Normal` when it
    /// carries none or one this build does not know.
    pub orientation: Orientation,
    /// The stops a dynamic-range setting exposed the raw under its
    /// camera's rendering, where the file says; see
    /// [`Shot::exposure_lift`].
    pub exposure_lift: Option<f32>,
    /// The file carries its own render (`RawFrame::own_render`), as its
    /// IFDs say (`style::dng_start_stream`): a phone's DNG.
    pub own_render: bool,
    /// Where the camera's GPS put the frame, when it had a fix
    /// ([`crate::exif::gps_of`]).
    pub gps: Option<crate::exif::Position>,
    /// EXIF `Artist` and `Copyright` as the file has them, trimmed;
    /// none where one is blank.
    pub artist: Option<String>,
    pub copyright: Option<String>,
    /// A DNG's `BaselineExposure` as its maker's word
    /// ([`crate::raw::makers_baseline`]), as its IFD 0 says
    /// (`style::dng_start_stream`); none for any other file.
    pub makers_baseline: Option<f32>,
}

impl Probe {
    /// The probe of a file's metadata, however that was read: a
    /// raw's through its decoder, a picture's from its EXIF chunk.
    pub(crate) fn from_metadata(metadata: &RawMetadata) -> Probe {
        let shot = shot_of(metadata);
        let exif = &metadata.exif;
        let text = |s: &Option<String>| {
            s.as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        // In double precision from the rational itself, not through
        // the shot's f32: an index compares these, and f/2.8 read
        // as 2.7999999 is under f/2.8.
        let rational = |r: &Option<::rawler::formats::tiff::Rational>| {
            r.as_ref()
                .filter(|r| r.d != 0)
                .map(|r| f64::from(r.n) / f64::from(r.d))
                .filter(|v| v.is_finite() && *v > 0.0)
        };
        let (make, model) = (metadata.make.trim(), metadata.model.trim());
        let original = text(&exif.date_time_original);
        let digitized = text(&exif.create_date);
        let subsecond = if original.is_some() {
            text(&exif.sub_sec_time_original)
        } else if digitized.is_some() {
            text(&exif.sub_sec_time_digitized)
        } else {
            None
        };
        let taken = original.or(digitized);
        let milliseconds = taken
            .as_deref()
            .filter(|s| s.len() >= 19 && crate::exif::seconds_of(s).is_some())
            .and(subsecond)
            .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|s| {
                let mut digits: String = s.chars().take(3).collect();
                while digits.len() < 3 {
                    digits.push('0');
                }
                digits.parse().ok()
            });
        Probe {
            make: make.to_string(),
            model: model.to_string(),
            other_names: other_names(make, model),
            lens_model: shot.lens_model,
            focal_length: rational(&exif.focal_length),
            iso: shot.iso,
            exposure_time: rational(&exif.exposure_time),
            fnumber: rational(&exif.fnumber),
            taking: crate::raw::Taking {
                bias: bias_of(exif),
                program: exif.exposure_program,
                metering: exif.metering_mode,
                flash: exif.flash,
                white_balance: exif.white_balance,
                light_source: exif.light_source,
            },
            exposure_mode: exif.exposure_mode,
            body_serial: text(&exif.serial_number),
            taken,
            milliseconds,
            orientation: exif
                .orientation
                .and_then(Orientation::from_exif)
                .unwrap_or_default(),
            exposure_lift: None,
            own_render: false,
            gps: exif.gps.as_ref().and_then(crate::exif::gps_of),
            artist: text(&exif.artist),
            copyright: text(&exif.copyright),
            makers_baseline: None,
        }
    }

    /// [`Probe::from_metadata`] of a raw, with what its head says
    /// beside the metadata ([`Probe::exposure_lift`],
    /// [`Probe::own_render`]).
    fn of_source(metadata: &RawMetadata, source: &RawSource) -> Probe {
        let dng = dng_start_of(source);
        Probe {
            exposure_lift: exposure_lift_of(source),
            own_render: dng.own_render,
            makers_baseline: dng.makers_baseline,
            ..Probe::from_metadata(metadata)
        }
    }
}

/// The orientation tag, the size and the kind of mosaic.
pub type RawStance = (Orientation, Option<(u32, u32)>, Option<Mosaic>);

/// The frame's orientation tag and the size a develop of it comes
/// out at before that tag turns it, without decoding a sample.
///
/// rawler's `raw_image` takes a `dummy` flag that fills in everything
/// but the pixels, which is where the crop rectangle lives; the
/// develop's picture is that rectangle, so this is the shape a mask's
/// coordinates are in (see `mask::Turned`).
///
/// From the pieces the metadata is in, or a CR3's ends, where they give
/// it ([`stance_without_whole_read`]), else the whole file: the window's
/// thread asks this of a frame, on a share as well. At once either way,
/// never in turn ([`super::foreground`]).
pub fn stance_path(path: &Path) -> Result<RawStance> {
    match super::foreground(|| stance_without_whole_read(path)) {
        Ok(stance) => Ok(stance),
        Err(_) => stance_whole(path),
    }
}

/// [`stance_path`] from the whole file.
fn stance_whole(path: &Path) -> Result<RawStance> {
    guarded(|| half_copy_at(path), || stance_unguarded(path))
}

fn stance_unguarded(path: &Path) -> Result<RawStance> {
    let source = read_now(path)?;
    let decoder = decoder_of(&source).map_err(decoder_error)?;
    let params = RawDecodeParams::default();
    let metadata = decoder
        .raw_metadata(&source, &params)
        .map_err(decoder_error)?;
    let orientation = metadata
        .exif
        .orientation
        .and_then(Orientation::from_exif)
        .unwrap_or_default();
    // A frame whose size cannot be had this cheaply is not worth
    // decoding for: the caller has other pictures of it to measure by.
    let image = raw_image_of(decoder.as_ref(), &source, &params, true).ok();
    let size = image.as_ref().and_then(size_of);
    let mosaic = image.as_ref().and_then(mosaic_of);
    Ok((orientation, size, mosaic))
}

/// What a frame's camera recorded of the light, and the calibrations a
/// profile is made from: a [`RawFrame`]'s `as_shot_coefficients` and
/// `calibrations`, without its samples.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CameraWhite {
    pub as_shot_coefficients: Option<[f64; 3]>,
    pub calibrations: Vec<Calibration>,
    /// A monochrome sensor's, whose calibrations are none.
    pub monochrome: bool,
}

impl CameraWhite {
    /// The profile its white is read through: the calibrations', or a
    /// monochrome sensor's own ([`crate::color::monochrome_profile`]),
    /// as [`crate::color::profile_from_frame`] gives the decoded frame.
    pub fn profile(&self) -> Result<rawcolor::CameraProfile> {
        if self.monochrome {
            return Ok(crate::color::monochrome_profile());
        }
        crate::color::profile_from_calibrations(&self.calibrations)
    }
}

/// The camera's as-shot white and its calibrations, from rawler's
/// dummy image as [`stance_path`] reads the crop: what a frame that is
/// not open needs for the kelvin its As shot means, when a preset's or
/// a Sync's white balance lands on it (the engine's
/// `preset_fit::as_shot_at`). The
/// same answer [`frame_from_rawler`] gives the decoded frame, a Sony
/// reduced-size raw's camera balance taken in alike.
///
/// From the pieces the metadata is in for the formats [`WHITE_IN_PIECES`]
/// names, else, or when they give no white, from the whole file. It waits
/// its turn at the gate like any read of a pass over a folder; for the one
/// frame the user waits on, ask it under [`super::foreground`].
pub fn white_path(path: &Path) -> Result<CameraWhite> {
    white_counted(path).map(|(white, _)| white)
}

/// The formats whose pieces were compared with the whole file on real
/// raws and gave the same white. Another maker's white may be outside
/// them, which nothing would tell, so its file is read whole.
const WHITE_IN_PIECES: [&str; 7] = ["cr3", "dng", "arw", "raf", "nef", "orf", "rw2"];

/// [`white_path`], and the bytes it read.
fn white_counted(path: &Path) -> Result<(CameraWhite, u64)> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let mut tried = 0;
    if WHITE_IN_PIECES.iter().any(|k| k.eq_ignore_ascii_case(ext)) {
        match read_pieces(path, super::sparse::fetch_metadata) {
            Ok(Some((buf, read))) => {
                let source = buf.source().with_path(path);
                match guarded(|| None, || white_source(&source)) {
                    Ok((white, true)) => return Ok((white, read)),
                    Ok(_) => log::debug!("{}: no white in its pieces; read on", path.display()),
                    Err(e) => log::debug!("{}: from its pieces: {e}; read on", path.display()),
                }
                tried = read;
            }
            Ok(None) => {}
            Err(e) => log::debug!("{}: its pieces: {e}; read on", path.display()),
        }
    }
    white_whole(path).map(|(white, read)| (white, tried + read))
}

/// [`white_counted`] from the whole file.
fn white_whole(path: &Path) -> Result<(CameraWhite, u64)> {
    guarded(
        || half_copy_at(path),
        || {
            let (source, read) = read_whole(path)?;
            white_source(&source).map(|(white, _)| (white, read))
        },
    )
}

/// The white one source gives, and whether it gave one: not when the
/// as-shot white is missing, nor when the camera balanced the samples by
/// gains that will not read.
fn white_source(source: &RawSource) -> Result<(CameraWhite, bool)> {
    let decoder = decoder_of(source).map_err(decoder_error)?;
    let mut image = raw_image_of(decoder.as_ref(), source, &RawDecodeParams::default(), true)
        .map_err(decoder_error)?;
    with_camera_balance(decoder.format_hint(), &mut image, source.buf());
    let known = !balanced_by_camera(decoder.format_hint(), &image);
    let mut calibrations = calibrations_of(&image);
    with_forward_matrices(
        &mut calibrations,
        &forward_matrices(decoder.as_ref(), source),
    );
    let white = CameraWhite {
        as_shot_coefficients: if is_monochrome(&image) {
            as_shot_of(&image)
        } else {
            as_shot_white(decoder.as_ref(), source, as_shot_of(&image), &calibrations)
        },
        calibrations,
        monochrome: is_monochrome(&image),
    };
    let known = known && white.as_shot_coefficients.is_some();
    Ok((white, known))
}

/// The kind of mosaic in an image's description, which rawler's dummy
/// read fills in without a sample; `None` for a raw that is not a
/// mosaic.
fn mosaic_of(image: &RawImage) -> Option<Mosaic> {
    match &image.photometric {
        RawPhotometricInterpretation::Cfa(config) => {
            config_pattern(config).ok().map(|p| p.mosaic())
        }
        _ => None,
    }
}

/// What [`index_read_path`] says of a raw's mosaic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MosaicRead {
    /// A mosaic of this kind.
    Mosaic(Mosaic),
    /// A raw that is not a mosaic (a linear DNG, a monochrome sensor).
    NotMosaic,
    /// The image's description would not read (a format the build's
    /// decoder takes the metadata of and not the image, a damaged
    /// file); the EXIF stands all the same.
    Unknown,
}

/// [`probe_path`] and the kind of mosaic, on one decoder, with the
/// ends of the file to read given, and the bytes read: the metadata
/// read and then the image's description without a sample, the file
/// opened and its format found once. What [`index_read_path`], which
/// reads these and the maker's style from fewer bytes, is held to. A
/// failed metadata read fails the whole, as `probe_path` does; a
/// description that will not read costs only the mosaic
/// ([`MosaicRead::Unknown`]), so a raw keeps its camera, ISO, date and
/// lens in the index whatever its image says.
///
/// Never through a memory map, since the index walks shares: a CR3 is
/// read from its ends as [`probe_and_stance_counted`] reads it, and any
/// other format whole into memory. Ends that give no mosaic, or an
/// error, or a panic, fall back to the whole file. An error for a file
/// whose name is not a raw's, before a byte of it is read.
#[cfg(test)]
fn probe_and_mosaic_with(path: &Path, ends: Ends) -> Result<(Probe, MosaicRead, u64)> {
    not_raw(path)?;
    let mut tried = 0;
    match read_ends(path, ends) {
        Ok(Some((buf, read))) => {
            let source = buf.source().with_path(path);
            match guarded(|| None, || probe_and_mosaic_source(&source, path)) {
                Ok((probe, Ok(m))) => return Ok((probe, m, read)),
                Ok((_, Err(e))) => {
                    log::debug!(
                        "{}: no mosaic from its ends: {e}; read whole",
                        path.display()
                    )
                }
                Err(e) => log::debug!("{}: from its ends: {e}; read whole", path.display()),
            }
            tried = read;
        }
        Ok(None) => {}
        Err(e) => log::debug!("{}: its ends: {e}; read whole", path.display()),
    }
    guarded(
        || half_copy_at(path),
        || {
            let (source, whole) = read_whole(path)?;
            let (probe, described) = probe_and_mosaic_source(&source, path)?;
            let mosaic = described.unwrap_or_else(|e| {
                log::warn!("{}: its mosaic: {e}", path.display());
                MosaicRead::Unknown
            });
            Ok((probe, mosaic, tried + whole))
        },
    )
}

/// What the library's index reads of a raw: its probe, its kind of
/// mosaic, the maker's style ([`CameraStyle::read`]), the style's failure
/// apart, since the probe beside it stands, the camera's frame
/// (`decode::camera_frame_path`), none where it will not read, the
/// rating the camera wrote ([`super::CameraRating`]), and the frame's
/// place in a sequence the camera shot (`decode::sequence_path`), its
/// failure apart, as the style's is.
pub type IndexRead = (
    Probe,
    MosaicRead,
    Result<Option<super::style::CameraStyle>>,
    Option<crate::raw::CameraFrame>,
    super::CameraRating,
    Result<Option<super::Sequence>>,
);

/// [`IndexRead`] from the pieces of the file its metadata is in (see
/// `decode::sparse`): the style read from the file's own bytes as it
/// asks for them, and rawler given the file's length in zeros with the
/// metadata's pieces in place. The same answers as the whole file
/// gives, a fraction of the bytes: on the samples about 200 KB a CR3,
/// where its ends were 1.5 MB, under 300 KB a NEF, ARW, RAF, DNG, or
/// RW2, which were read whole, and 1.1 MB an ORF, whose maker note
/// holds a preview. Any error, or panic, or mosaic that will not read
/// from the pieces falls back to the whole file. Never through a
/// memory map.
pub fn index_read_path(path: &Path) -> Result<IndexRead> {
    index_read_counted(path).map(|(read, _)| read)
}

/// [`index_read_path`] and the bytes it read.
fn index_read_counted(path: &Path) -> Result<(IndexRead, u64)> {
    index_read_with(path, super::sparse::fetch_metadata)
}

/// How [`index_read_counted`] reads a file's pieces into place.
type Pieces = fn(&mut super::sparse::Sparse<std::fs::File>) -> std::io::Result<bool>;

/// [`index_read_counted`] with the pieces read by `fetch`.
fn index_read_with(path: &Path, fetch: Pieces) -> Result<(IndexRead, u64)> {
    not_raw(path)?;
    crate::kept::note_read(path);
    let file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let mut sparse = super::sparse::Sparse::new(file, len)?;
    // The head first, in one read: the style and the pieces both start
    // there.
    let _ = sparse.fetch(0, super::sparse::HEAD);
    // A file whose directories would have rawler hold more than a real
    // file's do is refused before anything reads them, and not read
    // whole after: its frame is listed as one that will not read.
    super::tiff_budget::judge_sparse(&mut sparse).map_err(|e| Error::Decode(e.to_string()))?;
    let style = guarded(
        || half_copy_at(path),
        || super::style::read_stream(&mut sparse),
    );
    let frame = guarded(
        || half_copy_at(path),
        || super::style::frame_stream(&mut sparse),
    )
    .unwrap_or_else(|e| {
        log::debug!("{}: the camera's frame: {e}", path.display());
        None
    });
    // The frame's place in a sequence, from Camera Settings in the note
    // the frame's read has just walked.
    let sequence = guarded(
        || half_copy_at(path),
        || super::sequence::sequence_stream(&mut sparse),
    );
    // rawler's box parser, which the CR3's walk runs, panics on some
    // damaged heads; that is a file read whole, as an error is.
    let pieces = match guarded(|| None, || Ok(fetch(&mut sparse)?)) {
        Ok(known) => known,
        Err(e) => {
            log::debug!("{}: its pieces: {e}; read whole", path.display());
            false
        }
    };
    // The camera's rating from the same file, its packet a block or two
    // past what the pieces brought in at the most, so the pieces kept
    // for the reads after this one hold it too.
    let rating = super::rating::read(&mut sparse);
    let (buf, tried) = sparse.into_parts();
    let buf = std::sync::Arc::new(buf);
    let source = buf.source().with_path(path);
    // As the decode takes the frame: not where the decoder says it
    // develops another size than the note's valid area
    // (`decode::camera_frame_path` says why).
    let frame = frame.filter(|f| {
        let size = guarded(|| None, || probe_and_stance_source(&source, path))
            .ok()
            .and_then(|(_, stance)| stance.1);
        f.develops_at(size)
    });
    // A file small enough that its pieces were all of it is whole.
    let whole = tried >= len;
    if pieces && !whole {
        match guarded(|| None, || probe_and_mosaic_source(&source, path)) {
            Ok((probe, Ok(m))) => {
                // Kept for a probe or a stance of the file after this
                // read, which need no more of it than this one did.
                crate::kept::keep_raw(path, &buf);
                return Ok(((probe, m, style, frame, rating, sequence), tried));
            }
            // Told by the compression tag, or by a make and model the
            // decoder's table lacks, which the pieces hold: the whole
            // file would end the same way.
            Ok((probe, Err(e))) if e.contains(NIKON_HE) || e.ends_with(UNKNOWN_CAMERA) => {
                log::warn!("{}: its mosaic: {e}", path.display());
                // The probe read from them; a stance that wants more
                // reads the file again.
                crate::kept::keep_raw(path, &buf);
                return Ok((
                    (probe, MosaicRead::Unknown, style, frame, rating, sequence),
                    tried,
                ));
            }
            Ok((_, Err(e))) => {
                log::debug!(
                    "{}: no mosaic from its pieces: {e}; read whole",
                    path.display()
                )
            }
            Err(e) => log::debug!("{}: from its pieces: {e}; read whole", path.display()),
        }
    }
    guarded(
        || half_copy_at(path),
        || {
            let (source, read) = if whole {
                crate::kept::keep_raw(path, &buf);
                (
                    Whole {
                        source,
                        _permit: Permit::none(),
                    },
                    0,
                )
            } else {
                // The pieces' buffer let go before the whole is read,
                // so this thread holds one buffer at a time.
                drop(source);
                drop(buf);
                read_whole(path)?
            };
            let (probe, described) = probe_and_mosaic_source(&source, path)?;
            let mosaic = described.unwrap_or_else(|e| {
                log::warn!("{}: its mosaic: {e}", path.display());
                MosaicRead::Unknown
            });
            Ok((
                (probe, mosaic, style, frame, rating, sequence),
                tried + read,
            ))
        },
    )
}

/// The probe and the mosaic from one decoder on `source`, the mosaic's
/// failure or panic said apart, since the probe beside it stands.
fn probe_and_mosaic_source(
    source: &RawSource,
    path: &Path,
) -> Result<(Probe, std::result::Result<MosaicRead, String>)> {
    let decoder = decoder_of(source).map_err(decoder_error)?;
    let params = RawDecodeParams::default();
    let metadata = metadata_of(decoder.as_ref(), source, &params).map_err(decoder_error)?;
    let probe = Probe::of_source(&metadata, source);
    let mosaic = described(|| {
        if is_dng(path) {
            dng_mosaic(source)
        } else {
            raw_image_of(decoder.as_ref(), source, &params, true)
                .map(|image| mosaic_of(&image))
                .map_err(decoder_error)
        }
    })
    .map(|m| m.map_or(MosaicRead::NotMosaic, MosaicRead::Mosaic));
    Ok((probe, mosaic))
}

/// What a read of the image's description says, its failure and its
/// panic both an error's words.
fn described(
    read: impl FnOnce() -> Result<Option<Mosaic>>,
) -> std::result::Result<Option<Mosaic>, String> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(read)) {
        Ok(Ok(m)) => Ok(m),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err("the decoder panicked".into()),
    }
}

fn is_dng(path: &Path) -> bool {
    super::may_be_dng(path)
}

/// A DNG's raw IFD: the one rawler's DNG decoder takes, `NewSubFileType`
/// 0 exactly (none written is 0; a preview is 1, a transparency mask 4,
/// a depth map 8, an enhanced image 16, a semantic mask 65540) and
/// compressed as a raw is. Of several such, the largest by width, height,
/// and samples a pixel: rawler takes the first it finds, in an order
/// its sub-IFDs' map does not keep, and a file holds one.
fn dng_raw_ifd(
    tiff: &::rawler::formats::tiff::reader::GenericTiffReader,
) -> Result<&::rawler::formats::tiff::IFD> {
    use ::rawler::formats::tiff::reader::TiffReader;
    use ::rawler::tags::TiffCommonTag;
    let first = |ifd: &::rawler::formats::tiff::IFD, tag: TiffCommonTag| {
        ifd.get_entry(tag)
            .and_then(|e| e.value.get_u32(0).ok().flatten())
    };
    tiff.find_ifds_with_tag(TiffCommonTag::Compression)
        .into_iter()
        .filter(|ifd| {
            let subfile = first(ifd, TiffCommonTag::NewSubFileType).unwrap_or(0);
            let compression = first(ifd, TiffCommonTag::Compression).unwrap_or(0);
            // As rawler's DNG decoder takes them; 9 is a GPR's VC-5.
            subfile == 0 && matches!(compression, 1 | 7 | 8 | 9 | 0x884c | 52546)
        })
        .max_by_key(|ifd| {
            let of = |tag| u64::from(first(ifd, tag).unwrap_or(0));
            of(TiffCommonTag::ImageWidth)
                .saturating_mul(of(TiffCommonTag::ImageLength))
                .saturating_mul(of(TiffCommonTag::SamplesPerPixel).max(1))
        })
        .ok_or_else(|| Error::Decode("DNG with no raw image".into()))
}

/// The most of a file [`dng_shape_from`] reads, and the most its reader
/// hands rawler's: what a DNG's directories and their small values take,
/// many times over. rawler's TIFF reader reads every tag's whole value,
/// an embedded original raw (`OriginalRawFileData`), `DNGPrivateData`,
/// and opcode lists among them, so a file whose values pass this is
/// not read on.
pub const DNG_SHAPE_CAP: u64 = 16 << 20;

/// The block [`Capped`] reads the file in.
const SHAPE_BLOCK: u64 = 4 << 10;

/// A reader over `inner` that reads each block of it once, keeps it,
/// and fails every read once it has read [`DNG_SHAPE_CAP`] from the file
/// or handed that much on, for a TIFF reader that seeks for every entry
/// and reads every value whole.
struct Capped<R> {
    inner: R,
    len: u64,
    at: u64,
    blocks: std::collections::HashMap<u64, Vec<u8>>,
    fetched: u64,
    handed: u64,
    over: bool,
}

impl<R: std::io::Read + std::io::Seek> Capped<R> {
    fn new(mut inner: R) -> std::io::Result<Self> {
        let len = inner.seek(std::io::SeekFrom::End(0))?;
        Ok(Self {
            inner,
            len,
            at: 0,
            blocks: std::collections::HashMap::new(),
            fetched: 0,
            handed: 0,
            over: false,
        })
    }

    fn block(&mut self, n: u64) -> std::io::Result<&[u8]> {
        if !self.blocks.contains_key(&n) {
            let start = n * SHAPE_BLOCK;
            let size = SHAPE_BLOCK.min(self.len - start);
            if self.fetched + size > DNG_SHAPE_CAP {
                self.over = true;
                return Err(std::io::Error::other("past the shape read's cap"));
            }
            let mut bytes = vec![0; size as usize];
            self.inner.seek(std::io::SeekFrom::Start(start))?;
            self.inner.read_exact(&mut bytes)?;
            self.fetched += size;
            self.blocks.insert(n, bytes);
        }
        Ok(&self.blocks[&n])
    }
}

impl<R: std::io::Read + std::io::Seek> std::io::Read for Capped<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.over {
            return Err(std::io::Error::other("past the shape read's cap"));
        }
        if self.at >= self.len || buf.is_empty() {
            return Ok(0);
        }
        let (n, within) = (self.at / SHAPE_BLOCK, (self.at % SHAPE_BLOCK) as usize);
        let block = self.block(n)?;
        let take = buf.len().min(block.len() - within);
        buf[..take].copy_from_slice(&block[within..within + take]);
        self.handed += take as u64;
        if self.handed > DNG_SHAPE_CAP {
            self.over = true;
            return Err(std::io::Error::other("past the shape read's cap"));
        }
        self.at += take as u64;
        Ok(take)
    }
}

impl<R> std::io::Seek for Capped<R> {
    fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
        let at = match to {
            std::io::SeekFrom::Start(at) => Some(at),
            std::io::SeekFrom::End(by) => self.len.checked_add_signed(by),
            std::io::SeekFrom::Current(by) => self.at.checked_add_signed(by),
        };
        self.at = at.ok_or_else(|| std::io::Error::other("a seek before the start"))?;
        Ok(self.at)
    }
}

/// A DNG's raw image as stored, from its raw IFD's tags ([`dng_raw_ifd`])
/// read from the file itself: its width, height, and samples a pixel,
/// never a sample read nor a decoder asked to describe the image. For a
/// caller that must know what a decode will hold before it reads the
/// file (the background's memory gate). rawler's TIFF reader reads
/// every tag's value whole, so the read is held to [`DNG_SHAPE_CAP`] of
/// the file, each block of it read once: a DNG with an embedded
/// original raw, or values past that, is an error, and its caller's
/// count by the file's length stands. rawler sizes a value's buffer by
/// its count, within the file's length, before it reads it; those
/// pages are zeroed and untouched past the cap.
pub fn dng_shape_path(path: &Path) -> Result<DngShape> {
    not_raw(path)?;
    let read = || dng_shape_from(std::fs::File::open(path)?);
    std::panic::catch_unwind(read)
        .unwrap_or_else(|_| Err(Error::Decode("the reader panicked".into())))
}

/// [`dng_shape_path`] of a DNG's bytes, unguarded against a panic.
pub fn dng_shape_from(file: impl std::io::Read + std::io::Seek) -> Result<DngShape> {
    use ::rawler::formats::tiff::reader::GenericTiffReader;
    use ::rawler::tags::TiffCommonTag;
    let mut file = Capped::new(file)?;
    let tiff = GenericTiffReader::new(&mut file, 0, 0, None, &[]);
    // rawler passes over an entry that will not read, so a read past the
    // cap is looked for here and not in its error.
    if file.over {
        return Err(Error::Decode(format!(
            "a DNG whose tags pass {} MiB",
            DNG_SHAPE_CAP >> 20
        )));
    }
    let tiff = tiff.map_err(|e| Error::Decode(e.to_string()))?;
    let raw = dng_raw_ifd(&tiff)?;
    let first = |tag: TiffCommonTag| {
        raw.get_entry(tag)
            .and_then(|e| e.value.get_u32(0).ok().flatten())
    };
    let (Some(width), Some(height)) = (
        first(TiffCommonTag::ImageWidth),
        first(TiffCommonTag::ImageLength),
    ) else {
        return Err(Error::Decode("DNG raw image with no size".into()));
    };
    Ok(DngShape {
        width,
        height,
        samples: first(TiffCommonTag::SamplesPerPixel).unwrap_or(1),
    })
}

/// What [`dng_shape_path`] reads of a DNG's raw image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DngShape {
    pub width: u32,
    pub height: u32,
    /// Samples a pixel: one for a mosaic, three for a linear DNG.
    pub samples: u32,
}

/// A DNG's kind of mosaic from its raw IFD's tags. rawler's dummy read
/// of a DNG decodes every sample (its DNG decoder reads the image data
/// whatever the flag), 20 ms and more a file, where the tags are a
/// millisecond. The raw IFD is the one rawler takes: compressed as a
/// raw is and not a reduced copy.
fn dng_mosaic(source: &RawSource) -> Result<Option<Mosaic>> {
    use ::rawler::formats::tiff::reader::GenericTiffReader;
    use ::rawler::tags::TiffCommonTag;
    super::tiff_budget::gate_bytes(source.buf())?;
    let tiff = GenericTiffReader::new(&mut source.reader(), 0, 0, None, &[])
        .map_err(|e| Error::Decode(e.to_string()))?;
    let raw = dng_raw_ifd(&tiff)?;
    let photometric = raw
        .get_entry(TiffCommonTag::PhotometricInt)
        .map_or(0, |e| e.force_u32(0));
    if photometric != 32803 {
        return Ok(None);
    }
    // Every value read through `get_u32`, which says nothing of an
    // index past the end, where rawler's `force_*` log a backtrace.
    let values = |e: Option<&::rawler::formats::tiff::Entry>| -> Option<Vec<u32>> {
        let e = e?;
        (0..e.value.count())
            .map(|i| e.value.get_u32(i).ok().flatten())
            .collect()
    };
    let dims = raw.get_entry(TiffCommonTag::CFARepeatPatternDim);
    let pattern = raw.get_entry(TiffCommonTag::CFAPattern);
    // Counted before a value is read: a file's word for how many
    // values there are is not taken on trust.
    let (Some(dims), Some(pattern)) = (dims, pattern) else {
        return Ok(Some(Mosaic::Other));
    };
    if dims.value.count() != 2 || pattern.value.count() > MAX_CFA * MAX_CFA {
        return Ok(Some(Mosaic::Other));
    }
    // Staggered photosites (`CFALayout` other than 1) are no mosaic a
    // demosaic of ours reads, whatever the pattern, as the decode's
    // pattern says ([`config_pattern`]).
    let layout = values(raw.get_entry(::rawler::tags::DngTag::CFALayout))
        .and_then(|v| v.first().copied())
        .unwrap_or(1);
    if layout != 1 {
        return Ok(Some(Mosaic::Other));
    }
    let planes = raw
        .get_entry(::rawler::tags::DngTag::CFAPlaneColor)
        .filter(|e| e.value.count() <= 16);
    Ok(Some(mosaic_from_tags(
        &values(Some(dims)).unwrap_or_default(),
        &values(Some(pattern)).unwrap_or_default(),
        values(planes).as_deref(),
    )))
}

/// The largest repeat a DNG's CFA is taken to have either way; X-Trans
/// is 6, and DNG's own limit for a pattern is 16 a side, past which a
/// file is damaged or not a mosaic this engine reads.
const MAX_CFA: usize = 16;

/// The kind of mosaic a DNG's tags describe: `dims` the
/// `CFARepeatPatternDim` (rows, columns), `pattern` the `CFAPattern`
/// row by row, `planes` the `CFAPlaneColor` when the file has one,
/// mapping each value of the pattern to a color (0 red, 1 green, 2
/// blue), the order of the planes otherwise. Anything out of shape,
/// a repeat of nothing or past [`MAX_CFA`] a side, fewer values than
/// the repeat, a color past the planes, is [`Mosaic::Other`].
fn mosaic_from_tags(dims: &[u32], pattern: &[u32], planes: Option<&[u32]>) -> Mosaic {
    let &[rows, cols] = dims else {
        return Mosaic::Other;
    };
    let (rows, cols) = (rows as usize, cols as usize);
    if !(1..=MAX_CFA).contains(&rows) || !(1..=MAX_CFA).contains(&cols) {
        return Mosaic::Other;
    }
    let Some(n) = rows.checked_mul(cols).filter(|&n| pattern.len() >= n) else {
        return Mosaic::Other;
    };
    let color = |v: u32| -> Option<u32> {
        match planes {
            Some(planes) => planes.get(v as usize).copied(),
            None => Some(v),
        }
    };
    let colors: Option<Vec<CfaColor>> = pattern[..n]
        .iter()
        .map(|&v| {
            color(v).map(|c| match c {
                0 => CfaColor::Red,
                1 => CfaColor::Green,
                2 => CfaColor::Blue,
                other => CfaColor::Other(other.min(255) as u8),
            })
        })
        .collect();
    colors
        .and_then(|colors| CfaPattern::new(cols, rows, colors).ok())
        .map_or(Mosaic::Other, |p| p.mosaic())
}

/// The kind of mosaic alone: the image's description without a sample
/// and without the metadata read. `Ok(None)` for a raw that is not a
/// mosaic. Never through a memory map: a CR3 from its ends, any other format whole, and ends that
/// give no mosaic, or an error, fall back to the whole file.
pub fn mosaic_path(path: &Path) -> Result<Option<Mosaic>> {
    mosaic_with(path, cr3_ends).map(|(mosaic, _)| mosaic)
}

/// [`mosaic_path`] with the ends of the file to read given, and the
/// bytes read.
fn mosaic_with(path: &Path, ends: Ends) -> Result<(Option<Mosaic>, u64)> {
    not_raw(path)?;
    let mut tried = 0;
    match read_ends(path, ends) {
        Ok(Some((buf, read))) => {
            let source = buf.source().with_path(path);
            match guarded(|| None, || mosaic_source(&source, path)) {
                Ok(Some(m)) => return Ok((Some(m), read)),
                Ok(None) => log::debug!("{}: no mosaic from its ends; read whole", path.display()),
                Err(e) => log::debug!(
                    "{}: its mosaic from its ends: {e}; read whole",
                    path.display()
                ),
            }
            tried = read;
        }
        Ok(None) => {}
        Err(e) => log::debug!("{}: its ends: {e}; read whole", path.display()),
    }
    guarded(
        || half_copy_at(path),
        || {
            let (source, whole) = read_whole(path)?;
            mosaic_source(&source, path).map(|m| (m, tried + whole))
        },
    )
}

/// The kind of mosaic from one source: a DNG's from its tags (see
/// [`dng_mosaic`]), any other raw's from rawler's dummy image.
fn mosaic_source(source: &RawSource, path: &Path) -> Result<Option<Mosaic>> {
    if is_dng(path) {
        return dng_mosaic(source);
    }
    let decoder = decoder_of(source).map_err(decoder_error)?;
    let image = raw_image_of(decoder.as_ref(), source, &RawDecodeParams::default(), true)
        .map_err(decoder_error)?;
    Ok(mosaic_of(&image))
}

/// The file at `path` read whole for the frame the user waits on: what a
/// decode and the probes that read a whole file take. Into memory, never
/// a map: a mapped file that shrinks, or whose volume goes away, faults
/// on its next page as a SIGBUS no Rust code catches, and here it is an
/// error or a short file. It never waits at the gate
/// ([`super::foreground`]), so a pass over many files takes
/// [`read_whole`] or the ends instead.
fn read_now(path: &Path) -> Result<Whole> {
    let mut watched = WATCHED.lock().unwrap_or_else(|e| e.into_inner());
    for (dir, n, _) in watched.iter_mut() {
        if path.starts_with(dir) {
            *n += 1;
        }
    }
    drop(watched);
    super::foreground(|| read_whole(path)).map(|(source, _)| source)
}

/// The folders whose files' [`read_now`]s, and whole reads of any kind,
/// are counted, and the counts: on
/// every thread, and apart from the files of a test running beside.
static WATCHED: std::sync::Mutex<Vec<(std::path::PathBuf, u64, u64)>> =
    std::sync::Mutex::new(Vec::new());

/// Count from now every raw under `dir` read by [`read_now`], on any
/// thread: for a test that a pass over many files reads each in turn.
pub fn watch_direct_reads_under(dir: &Path) {
    let mut watched = WATCHED.lock().unwrap_or_else(|e| e.into_inner());
    if !watched.iter().any(|(d, ..)| d == dir) {
        watched.push((dir.to_path_buf(), 0, 0));
    }
}

/// How many raws under `dir` were read out of turn since [`watch_direct_reads_under`].
pub fn direct_reads_under(dir: &Path) -> u64 {
    let watched = WATCHED.lock().unwrap_or_else(|e| e.into_inner());
    watched
        .iter()
        .find(|(d, ..)| d == dir)
        .map_or(0, |(_, n, _)| *n)
}

/// Count a whole read of `path` ([`super::read_file_counted`]).
pub(crate) fn note_whole_read(path: &Path) {
    let mut watched = WATCHED.lock().unwrap_or_else(|e| e.into_inner());
    for (dir, _, n) in watched.iter_mut() {
        if path.starts_with(dir) {
            *n += 1;
        }
    }
}

/// How many raws under `dir` were read whole, in turn or not, since
/// [`watch_direct_reads_under`].
pub fn whole_reads_under(dir: &Path) -> u64 {
    let watched = WATCHED.lock().unwrap_or_else(|e| e.into_inner());
    watched
        .iter()
        .find(|(d, ..)| d == dir)
        .map_or(0, |(_, _, n)| *n)
}

/// The whole file at `path` read into memory, not mapped, as rawler's
/// source, and its length: a volume that goes away under it is an
/// error from `read`, not a SIGBUS. Under [`super::beating_reads`], a
/// quarter megabyte a read with a beat after each.
fn read_whole(path: &Path) -> Result<(Whole, u64)> {
    let (buf, permit) = super::read_file_counted(path)?;
    let len = buf.len() as u64;
    Ok((
        Whole {
            source: RawSource::new_from_shared_vec(std::sync::Arc::new(buf)).with_path(path),
            _permit: permit,
        },
        len,
    ))
}

/// A file read whole as rawler's source, and its place at the gate
/// (`decode::buffers`), given back after the source is dropped.
struct Whole {
    source: RawSource,
    _permit: Permit,
}

impl std::ops::Deref for Whole {
    type Target = RawSource;
    fn deref(&self) -> &RawSource {
        &self.source
    }
}

/// The probe from the pieces the metadata is in where they give it, else
/// from the whole file, and at once either way, as [`stance_path`] reads.
pub fn probe_path(path: &Path) -> Result<Probe> {
    if super::is_raw_path(path)
        && let (Some(probe), _) = super::foreground(|| probe_in_pieces(path))
    {
        return Ok(probe);
    }
    probe_whole(path)
}

/// [`probe_path`] from the whole file.
fn probe_whole(path: &Path) -> Result<Probe> {
    guarded(|| half_copy_at(path), || probe_unguarded(path))
}

fn probe_unguarded(path: &Path) -> Result<Probe> {
    probe_source(&*read_now(path)?)
}

pub(crate) fn probe_source(source: &RawSource) -> Result<Probe> {
    let decoder = decoder_of(source).map_err(decoder_error)?;
    let metadata = metadata_of(decoder.as_ref(), source, &RawDecodeParams::default())
        .map_err(decoder_error)?;
    Ok(Probe::of_source(&metadata, source))
}

/// [`probe_path`] from the file's two ends, not the whole of it.
///
/// The whole file is 27 MB for a CR3 whose metadata sits in a few
/// hundred KB at its head and a record near its end, which over a share
/// is a quarter of a second a frame on gigabit and more over Wi-Fi. Here
/// the head and the tail are read
/// into a buffer of the file's length, the gap left as zeros (which the
/// allocator hands out as pages nobody has touched), and rawler is given
/// that. What each format reads, against what the sample set's files
/// needed for the whole file's probe:
///
/// | Format | Head | Tail | The samples needed |
/// |---|---|---|---|
/// | CR3 | through the `mdat` box's header (200 KB to 1 MB) | 1 MiB | that head and 115 to 120 KiB of tail |
/// | RAF | through the embedded JPEG's EXIF segment (64 KiB) | none | 4 to 5 KiB of head |
/// | NEF, ARW, RW2, DNG, the rest | the whole file | | |
///
/// A head ends where the format's own structure says the metadata
/// does, never at a size cut through it: rawler reading a structure the
/// gap has cut short does not always fail. On a DNG whose directory
/// sits at its end and points into the middle, a gap of zeros has it
/// ask for 3.6 GB at once, and an allocation that fails is an abort no
/// guard catches. A CR3's head is its boxes up to the samples and a
/// RAF's the header and the JPEG's EXIF; what the gap leaves rawler
/// past them reads as an empty directory (the RAF's own tags and its
/// sensor's directory) or a record of size nought, on which rawler
/// panics (the CR3's CTMD, should it lie further from the end than the
/// tail). The TIFF formats would want their directories walked for a
/// head of the same kind; the samples' NEFs needed 255 to 272 KiB, the
/// ARW 135 KiB, the RW2 5 KiB, and the DNGs every byte.
///
/// Any error, or a panic, from the ends falls back to the whole file,
/// so a file this does not suit costs a little more than one read whole
/// and never gives another answer.
pub fn probe_ends_path(path: &Path) -> Result<Probe> {
    probe_ends_counted(path).map(|(probe, _)| probe)
}

/// [`probe_ends_path`] and how many bytes of the file it read.
fn probe_ends_counted(path: &Path) -> Result<(Probe, u64)> {
    probe_ends_with(path, ends_of)
}

/// [`probe_path`] from the pieces of the file its metadata is in, as
/// the index reads them ([`index_read_path`]), and how many bytes it
/// read: the probe alone, no image described, so a DNG's samples are
/// never decoded (rawler's DNG decoder reads them whatever the dummy
/// flag says, and from the pieces they are zeros). A file the pieces do
/// not suit, an error, or a panic falls to [`probe_ends_counted`], so
/// the answer is the whole file's. Pieces kept for this look at the file
/// ([`crate::kept`]) answer first, with nothing read.
pub fn probe_pieces_counted(path: &Path) -> Result<(Probe, u64)> {
    not_raw(path)?;
    match probe_in_pieces(path) {
        (Some(probe), read) => Ok((probe, read)),
        (None, tried) => probe_ends_counted(path).map(|(probe, read)| (probe, tried + read)),
    }
}

/// The probe from the file's pieces, none when they do not give it, and
/// the bytes read.
fn probe_in_pieces(path: &Path) -> (Option<Probe>, u64) {
    if let Some(probe) = probe_kept(path) {
        return (Some(probe), 0);
    }
    crate::kept::note_read(path);
    match read_pieces(path, super::sparse::fetch_metadata) {
        Ok(Some((buf, read))) => {
            let source = buf.source().with_path(path);
            match guarded(|| None, || probe_source(&source)) {
                Ok(probe) => return (Some(probe), read),
                Err(e) => log::debug!("{}: from its pieces: {e}; read on", path.display()),
            }
            return (None, read);
        }
        Ok(None) => {}
        Err(e) => log::debug!("{}: its pieces: {e}; read on", path.display()),
    }
    (None, 0)
}

/// The probe from the pieces an earlier read kept ([`crate::kept`]);
/// none where none are, or they will not give it.
fn probe_kept(path: &Path) -> Option<Probe> {
    let pieces = crate::kept::kept_raw(path)?;
    let source = pieces.source().with_path(path);
    guarded(|| None, || probe_source(&source))
        .inspect_err(|e| log::debug!("{}: from its pieces kept: {e}; read again", path.display()))
        .ok()
}

/// [`probe_ends_counted`] with the ends of the file to read given.
fn probe_ends_with(path: &Path, ends: Ends) -> Result<(Probe, u64)> {
    not_raw(path)?;
    if let Some(probe) = probe_kept(path) {
        return Ok((probe, 0));
    }
    crate::kept::note_read(path);
    let mut tried = 0;
    match read_ends(path, ends) {
        Ok(Some((buf, read))) => {
            let source = buf.source().with_path(path);
            match guarded(|| None, || probe_source(&source)) {
                Ok(probe) => return Ok((probe, read)),
                Err(e) => log::debug!("{}: from its ends: {e}; read whole", path.display()),
            }
            tried = read;
        }
        Ok(None) => {}
        Err(e) => log::debug!("{}: its ends: {e}; read whole", path.display()),
    }
    guarded(
        || half_copy_at(path),
        || {
            let (source, whole) = read_whole(path)?;
            probe_source(&source).map(|probe| (probe, tried + whole))
        },
    )
}

/// An error for a file whose name is not a raw's, before a byte of it
/// is read: a catalog's clips and layered files are no raws, and one
/// of some gigabytes read whole to find so would be a long way round.
fn not_raw(path: &Path) -> Result<()> {
    if super::is_raw_path(path) {
        Ok(())
    } else {
        Err(Error::Decode(format!(
            "{}: not a raw by its name",
            path.display()
        )))
    }
}

/// A CR3's tail: the CTMD record rawler reads sits near the end of the
/// `mdat` box, 115 to 120 KiB from the end on the samples.
const CR3_TAIL: u64 = 1 << 20;

/// How much of each end of the file at a path, open and `len` bytes
/// long, to read: the head and the tail; `None` to read it whole.
type Ends = fn(&Path, &mut std::fs::File, u64) -> std::io::Result<Option<(u64, u64)>>;

/// The head and the tail of `path` in a buffer of its length, the gap
/// zeroed, and the bytes read; `None` for a format read whole, or a
/// file whose ends would be the whole of it anyway.
fn read_ends(path: &Path, ends: Ends) -> std::io::Result<Option<(Filled, u64)>> {
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let Some((head, tail)) = ends(path, &mut file, len)? else {
        return Ok(None);
    };
    Ok(read_ends_of(&mut file, len, head, tail)?.map(|(buf, read)| (buf.into_filled(), read)))
}

/// [`probe_path`] and [`stance_path`] in one read of the file, from its
/// two ends where the format allows, and the bytes read.
///
/// A CR3's stance is its `moov` box (the image's size in `CMP1`, its
/// crop in `IAD1`) and the CTMD record the probe reads already, so its
/// ends give the stance as they give the probe. A RAF's size is in its
/// own directory past the JPEG, which its head stops short of, and the
/// TIFF formats are read whole for the probe anyway: those are read
/// whole, once, for both. A DNG's dummy image decodes its samples (see
/// [`dng_mosaic`]), as [`stance_path`]'s does; that costs time, not
/// bytes.
///
/// An image that will not describe itself leaves the stance's size and
/// mosaic `None` and the probe standing, as the two calls apart would
/// answer. Any error, panic, or stance without a size from the ends
/// falls back to the whole file.
pub fn probe_and_stance_counted(path: &Path) -> Result<(Probe, RawStance, u64)> {
    probe_and_stance_with(path, cr3_ends, super::sparse::fetch_metadata)
        .map(|(probe, stance, read, _)| (probe, stance, read))
}

/// [`probe_and_stance_counted`], and the file's first bytes, as many as
/// the content hash reads ([`super::sparse::HEAD`]) or the whole of a
/// shorter file, when the read had them in hand: none when they would
/// cost a read of their own.
pub fn probe_and_stance_head(path: &Path) -> Result<(Probe, RawStance, u64, Option<Head>)> {
    probe_and_stance_with(path, cr3_ends, super::sparse::fetch_metadata)
}

/// A file's first bytes, as many as the content hash reads, and the
/// file's length.
pub type Head = (Vec<u8>, u64);

/// [`probe_and_stance_counted`] as it read before the pieces: from the
/// pieces kept, else a CR3's ends, else the whole file. For a test that
/// an answer read from the pieces is the one read so.
#[cfg(any(test, feature = "testing"))]
pub fn probe_and_stance_without_pieces(path: &Path) -> Result<(Probe, RawStance, u64)> {
    probe_and_stance_with(path, cr3_ends, |_| Ok(false))
        .map(|(probe, stance, read, _)| (probe, stance, read))
}

/// [`probe_and_stance_head`] with the ends of the file to read given,
/// and how its pieces are read.
///
/// The pieces first, as the index reads them ([`index_read_path`]): the
/// metadata and the image's description are in them, a few hundred KB
/// of any format where the ends were a CR3's alone and every other
/// format was read whole (tens of MB a frame, which over a share is
/// seconds). A stance with no size from them, an error, or a panic
/// falls to the ends and then the whole file, so a file the pieces do
/// not suit costs a little more and never gives another answer.
fn probe_and_stance_with(
    path: &Path,
    ends: Ends,
    pieces: Pieces,
) -> Result<(Probe, RawStance, u64, Option<Head>)> {
    probe_and_stance_reading(path, ends, pieces, true)
}

/// [`probe_and_stance_counted`] from the pieces kept, the pieces, and
/// the ends alone, never the whole file: for a caller that would rather
/// go without the size than read a share's file twice (the background's
/// memory gate, before the decode that reads it whole). An error where
/// the whole file would have been read.
pub fn stance_without_whole_read(path: &Path) -> Result<RawStance> {
    probe_and_stance_reading(path, cr3_ends, super::sparse::fetch_metadata, false)
        .map(|(_, stance, _, _)| stance)
}

/// [`probe_and_stance_with`], falling to the whole file only when
/// `whole` allows it.
fn probe_and_stance_reading(
    path: &Path,
    ends: Ends,
    pieces: Pieces,
    whole: bool,
) -> Result<(Probe, RawStance, u64, Option<Head>)> {
    not_raw(path)?;
    // The pieces the index's read brought in, kept for this look at the
    // file ([`crate::kept`]): the metadata and the image's description
    // are in them, so they give what the ends or the whole file give.
    if let Some(pieces) = crate::kept::kept_raw(path) {
        let source = pieces.source().with_path(path);
        match guarded(|| None, || probe_and_stance_source(&source, path)) {
            Ok((probe, stance)) if stance.1.is_some() => return Ok((probe, stance, 0, None)),
            Ok(_) => log::debug!(
                "{}: no size from its pieces kept; read again",
                path.display()
            ),
            Err(e) => log::debug!("{}: from its pieces kept: {e}; read again", path.display()),
        }
    }
    crate::kept::note_read(path);
    let head_of = |buf: &[u8]| {
        let n = buf.len().min(super::sparse::HEAD as usize);
        (buf[..n].to_vec(), buf.len() as u64)
    };
    let mut tried = 0;
    match read_pieces(path, pieces) {
        Ok(Some((buf, read))) => {
            let head = head_of(&buf);
            let buf = std::sync::Arc::new(buf);
            let source = buf.source().with_path(path);
            match guarded(|| None, || probe_and_stance_said(&source, path)) {
                Ok((probe, stance, _)) if stance.1.is_some() => {
                    keep_for_rating(path, &buf);
                    return Ok((probe, stance, read, Some(head)));
                }
                // Told by the compression tag, or by a make and model the
                // decoder's table lacks, which the pieces hold: the whole
                // file would describe itself no better, as the index
                // takes it ([`index_read_path`]).
                Ok((probe, stance, Some(why)))
                    if why.contains(NIKON_HE) || why.ends_with(UNKNOWN_CAMERA) =>
                {
                    keep_for_rating(path, &buf);
                    return Ok((probe, stance, read, Some(head)));
                }
                Ok(_) => log::debug!("{}: no size from its pieces; read on", path.display()),
                Err(e) => log::debug!("{}: from its pieces: {e}; read on", path.display()),
            }
            tried = read;
        }
        Ok(None) => {}
        Err(e) => log::debug!("{}: its pieces: {e}; read on", path.display()),
    }
    match read_ends(path, ends) {
        Ok(Some((buf, read))) => {
            let source = buf.source().with_path(path);
            match guarded(|| None, || probe_and_stance_source(&source, path)) {
                Ok((probe, stance)) if stance.1.is_some() => {
                    return Ok((probe, stance, tried + read, None));
                }
                Ok(_) => log::debug!("{}: no size from its ends; read whole", path.display()),
                Err(e) => log::debug!("{}: from its ends: {e}; read whole", path.display()),
            }
            tried += read;
        }
        Ok(None) => {}
        Err(e) => log::debug!("{}: its ends: {e}; read whole", path.display()),
    }
    if !whole {
        return Err(Error::Unsupported(
            "no size from the file's pieces or ends".into(),
        ));
    }
    guarded(
        || half_copy_at(path),
        || {
            let (buf, _permit) = super::read_file_counted(path)?;
            let (whole, head) = (buf.len() as u64, head_of(&buf));
            let source = RawSource::new_from_shared_vec(std::sync::Arc::new(buf)).with_path(path);
            probe_and_stance_source(&source, path)
                .map(|(probe, stance)| (probe, stance, tried + whole, Some(head)))
        },
    )
}

/// The pieces a probe and stance read, kept for a caller that asks the
/// camera's rating next ([`crate::kept::Kept::for_rating`]) and for no
/// other: the buffer is the file's length.
fn keep_for_rating(path: &Path, pieces: &std::sync::Arc<Filled>) {
    if crate::kept::wants_rating() {
        crate::kept::keep_raw(path, pieces);
    }
}

/// The file at `path` in a buffer of its length, zeros but for the
/// pieces `pieces` reads into place, and the bytes read; none for a
/// format with no pieces known.
fn read_pieces(path: &Path, pieces: Pieces) -> std::io::Result<Option<(Filled, u64)>> {
    let file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let mut sparse = super::sparse::Sparse::new(file, len)?;
    // rawler's box parser, which the CR3's walk runs, panics on some
    // damaged heads; that is a file read on, as an error is.
    let known = match guarded(|| None, || Ok(pieces(&mut sparse)?)) {
        Ok(known) => known,
        Err(e) => return Err(std::io::Error::other(e.to_string())),
    };
    // For a caller that asks the camera's rating next
    // ([`crate::kept::Kept::for_rating`]), the rating too, its packet a
    // block or two past the pieces at the most: the pieces kept then
    // answer for it, as the index's do ([`index_read_with`]), and the
    // file is not opened again. A read that fails leaves the pieces
    // without the packet, and the frame without the camera's stars.
    if known && crate::kept::wants_rating() {
        sparse.take_failed();
        super::rating::read(&mut sparse);
        if let Some(e) = sparse.take_failed() {
            log::warn!("{}: its rating was not read: {e}", path.display());
        }
    }
    Ok(known.then(|| sparse.into_parts()))
}

/// A CR3's ends as [`probe_ends_path`] reads them; every other format
/// whole. See [`probe_and_stance_counted`].
fn cr3_ends(
    path: &Path,
    file: &mut std::fs::File,
    len: u64,
) -> std::io::Result<Option<(u64, u64)>> {
    let cr3 = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("cr3"));
    Ok(if cr3 {
        cr3_head(file, len)?.map(|head| (head, CR3_TAIL))
    } else {
        None
    })
}

/// The probe and the stance from one decoder on `source`: the metadata
/// read, then the image's description without a sample. A description
/// that fails or panics costs the stance's size and mosaic alone.
fn probe_and_stance_source(source: &RawSource, path: &Path) -> Result<(Probe, RawStance)> {
    probe_and_stance_said(source, path).map(|(probe, stance, _)| (probe, stance))
}

/// [`probe_and_stance_source`], and why the image would not describe
/// itself when it would not.
fn probe_and_stance_said(
    source: &RawSource,
    path: &Path,
) -> Result<(Probe, RawStance, Option<String>)> {
    let decoder = decoder_of(source).map_err(decoder_error)?;
    let params = RawDecodeParams::default();
    let metadata = metadata_of(decoder.as_ref(), source, &params).map_err(decoder_error)?;
    let probe = Probe::of_source(&metadata, source);
    let described = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        raw_image_of(decoder.as_ref(), source, &params, true)
    }));
    let (image, why) = match described {
        Ok(Ok(image)) => (Some(image), None),
        Ok(Err(e)) => {
            let e = decoder_error(e).to_string();
            log::debug!("{}: its stance: {e}", path.display());
            (None, Some(e))
        }
        Err(_) => {
            log::debug!("{}: its stance: the decoder panicked", path.display());
            (None, Some("the decoder panicked".into()))
        }
    };
    let size = image.as_ref().and_then(size_of);
    let mosaic = image.as_ref().and_then(mosaic_of);
    let orientation = probe.orientation;
    Ok((probe, (orientation, size, mosaic), why))
}

/// The size a develop of `image` comes out at before its tag turns it:
/// its crop, else its active area, else the whole.
fn size_of(image: &RawImage) -> Option<(u32, u32)> {
    Some(match image.crop_area.or(image.active_area) {
        Some(r) => (r.d.w as u32, r.d.h as u32),
        None => (image.width as u32, image.height as u32),
    })
    .filter(|(w, h)| *w > 0 && *h > 0)
}

/// The ends of each format, by the path's extension: see
/// [`probe_ends_path`].
fn ends_of(path: &Path, file: &mut std::fs::File, len: u64) -> std::io::Result<Option<(u64, u64)>> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    Ok(match ext.as_deref() {
        Some("cr3") => cr3_head(file, len)?.map(|head| (head, CR3_TAIL)),
        Some("raf") => raf_head(file, len)?.map(|head| (head, 0)),
        _ => None,
    })
}

/// The ends read: see [`read_ends`].
fn read_ends_of(
    file: &mut (impl std::io::Read + std::io::Seek),
    len: u64,
    head: u64,
    tail: u64,
) -> std::io::Result<Option<(Taken, u64)>> {
    use std::io::SeekFrom;
    if head.saturating_add(tail) >= len {
        return Ok(None);
    }
    let Ok(size) = usize::try_from(len) else {
        return Ok(None);
    };
    // From the pool, all zeros: the gap is never written.
    let mut buf = super::buffers::global().take(size)?;
    file.seek(SeekFrom::Start(0))?;
    file.read_exact(buf.write(0..head as usize))?;
    file.seek(SeekFrom::Start(len - tail))?;
    file.read_exact(buf.write((len - tail) as usize..size))?;
    Ok(Some((buf, head + tail)))
}

/// Where a CR3's `mdat` box's header ends: the top-level boxes walked
/// from the start, each header read and its body skipped. rawler's
/// file box is not finished without that header. `None` for a file
/// that does not start with `ftyp`, or whose boxes run out or do not
/// hold together before an `mdat`.
fn cr3_head(
    file: &mut (impl std::io::Read + std::io::Seek),
    len: u64,
) -> std::io::Result<Option<u64>> {
    use std::io::SeekFrom;
    let mut at = 0u64;
    while at.saturating_add(8) <= len {
        let mut header = [0u8; 8];
        file.seek(SeekFrom::Start(at))?;
        file.read_exact(&mut header)?;
        let size = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
        let kind = &header[4..8];
        if at == 0 && kind != b"ftyp" {
            return Ok(None);
        }
        // A size of 1 says a 64-bit size follows; 0, that the box runs
        // to the end of the file.
        let (size, header_len) = match size {
            1 => {
                if at.saturating_add(16) > len {
                    return Ok(None);
                }
                let mut large = [0u8; 8];
                file.read_exact(&mut large)?;
                (u64::from_be_bytes(large), 16)
            }
            0 => (len - at, 8),
            n => (u64::from(n), 8),
        };
        if kind == b"mdat" {
            return Ok(Some(at + header_len));
        }
        if size < header_len {
            return Ok(None);
        }
        at = at.saturating_add(size);
    }
    Ok(None)
}

/// Where a RAF's metadata ends: the embedded JPEG's EXIF segment, which
/// a Fujifilm camera writes first in the JPEG, its length in its own
/// header. rawler takes the camera, the EXIF and the maker note from
/// it; the RAF's own tags and the sensor's directory, past the JPEG,
/// are not in the probe. `None` for a file not laid out so.
fn raf_head(
    file: &mut (impl std::io::Read + std::io::Seek),
    len: u64,
) -> std::io::Result<Option<u64>> {
    use std::io::SeekFrom;
    // Where the header keeps the JPEG's offset, big-endian.
    const JPEG_AT: usize = 84;
    let mut header = [0u8; JPEG_AT + 4];
    if len < header.len() as u64 {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(0))?;
    file.read_exact(&mut header)?;
    if !header.starts_with(RAF_MAGIC) {
        return Ok(None);
    }
    let jpeg = be_u32_at(&header, JPEG_AT);
    // The start of the image, then APP1 and its length, which counts
    // its own two bytes.
    let mut start = [0u8; 6];
    if jpeg.saturating_add(6) > len {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(jpeg))?;
    file.read_exact(&mut start)?;
    if start[..4] != [0xff, 0xd8, 0xff, 0xe1] {
        return Ok(None);
    }
    let segment = u64::from(u16::from_be_bytes([start[4], start[5]]));
    Ok(Some(jpeg + 4 + segment).filter(|&head| head <= len))
}
