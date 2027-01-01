//! The JPEG XL export: 16-bit samples through jixel, which writes the
//! codestream and the boxes around it (§1053), but for a lossless file
//! without metadata from its fast entry, boxed here ([`in_boxes`]).

use super::{Output, Space};
use anyhow::{Result, anyhow};
use jixel::{
    CodingTransform, ColorEncoding, ColorSpace, EncodeConfig, EncodeError, FlMeta, Primaries,
    Speed, encode_fast_lossless_u16, encode_image_16bit, encode_image_gray_16bit,
};
use std::panic::{AssertUnwindSafe, catch_unwind};

/// The Quality at which nothing is lost.
pub const LOSSLESS_QUALITY: u8 = 100;

/// The distance a Quality asks for: how far from the picture the file
/// may be, in the encoder's own unit, where 1 is a difference just seen
/// and smaller is closer. None is lossless, at [`LOSSLESS_QUALITY`].
///
/// Up to 95 a Quality scores as our JPEG at the same one does, in about
/// half the bytes. Twelve developed frames were scored (SSIMULACRA2) as JPEGs
/// at 75, 85, 92, 95, and 98 and by this encoder at distances 0.5, 1, 2,
/// and 3; the distances that score as the JPEGs do, read between those,
/// are 1.4, 1.0, 0.63, 0.43, and 0.25, the last two past the closest
/// scored. The curve is within 0.04 of the first four; under 75 it is
/// drawn on. Over 95 it falls faster than the scores ask, to the closest
/// the encoder has: the score hardly sees color noise, which the encoder
/// drops at any distance but that one.
pub fn distance(quality: u8) -> Option<f32> {
    let off = f32::from(LOSSLESS_QUALITY.checked_sub(quality)?);
    let curve = |off: f32| 0.145 * off.powf(0.7);
    match off {
        0.0 => None,
        1.0..=2.0 => Some(0.05 * off),
        2.0..5.0 => Some(0.1 + (off - 2.0) / 3.0 * (curve(5.0) - 0.1)),
        _ => Some(curve(off)),
    }
}

/// Whether the encoder can name `space`, and so codes a lossy file in it
/// in XYB. In any other it holds more memory for the same pixels.
pub fn is_named(space: &Output) -> bool {
    named(space).is_some()
}

/// The name the format has for a space, for those it can say without a
/// profile and the encoder can name; none for the rest, which go in
/// under their profile. Every named one here has the sRGB curve, as the
/// file's values do.
fn named(space: &Output) -> Option<ColorEncoding> {
    if *space == Space::Srgb {
        Some(ColorEncoding::srgb())
    } else if *space == Space::DisplayP3 {
        Some(ColorEncoding::display_p3())
    } else if *space == Space::Rec2020 {
        Some(ColorEncoding {
            primaries: Primaries::Bt2020,
            ..ColorEncoding::srgb()
        })
    } else {
        None
    }
}

/// Whether a lossless file in `space` goes through the encoder's fast
/// entry, which holds less than half the memory of the other.
pub fn is_fast_lossless(space: &Output) -> bool {
    named(space).is_some()
}

/// What goes into the file beside the pixels.
pub(super) struct Said {
    pub(super) exif: Option<Vec<u8>>,
    pub(super) xmp: Option<Vec<u8>>,
}

/// A JPEG XL of `pixels`, one channel each where `grey` and three where
/// not, whose values are in `space`.
///
/// A lossy file in a named space is coded in XYB, the format's own and
/// its smallest. In any other the samples are coded as they are, in
/// YCbCr: an XYB file under a profile asks every reader for a color
/// engine, and the encoder would take the values for the named space's.
pub(super) fn encode(
    pixels: &[u16],
    (width, height): (u32, u32),
    grey: bool,
    space: &Output,
    quality: u8,
    said: Said,
) -> Result<Vec<u8>> {
    let size = (width as usize, height as usize);
    if let Some(color) = named(space).filter(|_| !grey && quality >= LOSSLESS_QUALITY) {
        return fast_lossless(pixels, size, color, said);
    }
    // Fast: Medium is four times the wait for a few percent.
    let mut config = EncodeConfig::default()
        .with_speed(Speed::Fast)
        .with_num_threads(rayon::current_num_threads());
    config = match named(space) {
        Some(color) => config.with_color_encoding(color),
        None => config
            .with_icc_profile(space.icc()?)
            .with_coding_transform(CodingTransform::YCbCr),
    };
    config = match distance(quality) {
        Some(d) => config.with_distance(d),
        None => config.with_lossless(true),
    };
    if let Some(exif) = said.exif {
        config = config.with_exif(exif);
    }
    if let Some(xmp) = said.xmp {
        config = config.with_xmp(xmp);
    }
    let (w, h) = size;
    caught(|| {
        if grey {
            encode_image_gray_16bit(pixels, w, h, &config)
        } else {
            encode_image_16bit(pixels, w, h, &config)
        }
    })
}

/// A lossless JPEG XL of three channels in the space `color` names, by the
/// encoder's fast entry: a few percent larger than `with_lossless` writes
/// at `Speed::Fast`, in about a sixth of the time and less than half the
/// memory. Not for a space without a name: in jixel 0.5.17 this entry
/// panics on a small picture with a profile, which its header buffer has
/// no room for.
fn fast_lossless(
    pixels: &[u16],
    (width, height): (usize, usize),
    color: ColorEncoding,
    said: Said,
) -> Result<Vec<u8>> {
    let boxed = said.exif.is_some() || said.xmp.is_some();
    let meta = FlMeta {
        white_point: color.white_point,
        primaries: color.primaries,
        transfer: color.transfer,
        rendering_intent: color.rendering_intent,
        exif: said.exif,
        xmp: said.xmp,
        num_threads: rayon::current_num_threads(),
        ..FlMeta::default()
    };
    let rgb = ColorSpace::Rgb;
    let bytes = caught(|| encode_fast_lossless_u16(pixels, width, height, rgb, false, 16, &meta))?;
    Ok(if boxed { bytes } else { in_boxes(&bytes) })
}

/// `codestream` in the format's boxes, one of them saying level 10. The
/// fast entry writes boxes only around metadata, and a file without them
/// is level 5 to a reader, which 16-bit lossless is past.
fn in_boxes(codestream: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(codestream.len() + 57);
    out.extend_from_slice(b"\0\0\0\x0CJXL \r\n\x87\n");
    out.extend_from_slice(b"\0\0\0\x14ftypjxl \0\0\0\0jxl ");
    out.extend_from_slice(b"\0\0\0\x09jxll\x0A");
    let size = codestream.len() as u64 + 8;
    match u32::try_from(size) {
        Ok(size) => {
            out.extend_from_slice(&size.to_be_bytes());
            out.extend_from_slice(b"jxlc");
        }
        // Past 4 GB the size follows the name, itself counted.
        Err(_) => {
            out.extend_from_slice(b"\0\0\0\x01jxlc");
            out.extend_from_slice(&(size + 8).to_be_bytes());
        }
    }
    out.extend_from_slice(codestream);
    out
}

/// What `encode` makes. A young encoder: a panic in it is an export that
/// failed, said so, and not a worker gone.
fn caught(encode: impl FnOnce() -> Result<Vec<u8>, EncodeError>) -> Result<Vec<u8>> {
    catch_unwind(AssertUnwindSafe(encode))
        .map_err(|_| anyhow!("the JPEG XL encoder panicked"))?
        .map_err(|e| anyhow!("the JPEG XL encoder: {e:?}"))
}
