//! A JPEG XL read as a picture, by jxl-rs (the `jxl` crate): the JPEG
//! XL project's own decoder in Rust. The one rawler takes, jxl-oxide,
//! draws some good files wrong (§1053), and stays for a
//! DNG's tiles alone.
//!
//! [`Decoder`] stands beside the image crate's own decoders, behind
//! [`super::picture_decoder`], so a JPEG XL takes the path every other
//! picture takes. What is its own:
//!
//! - The file's color may be named rather than given as a profile; a
//!   profile is made of the name. A lossy file is coded in XYB, which
//!   the decoder takes to a space it can name; under a profile it cannot
//!   name, it gives linear sRGB, which we ask for in floats, so a color
//!   outside sRGB is a value outside 0 to 1 and none is lost.
//! - Float samples are handed over linear, as everything here takes
//!   floats to be, whatever curve the file has them under.
//! - The orientation in the codestream's header is the picture's and the
//!   decoder turns by it; the EXIF's says nothing (the format's own
//!   rule), and turning by both would turn twice.
//! - PQ and HLG are refused, as a HEIF's are; of an animation the first
//!   frame is read; an alpha is dropped, as a PNG's is.
//! - The EXIF and the XMP are boxes beside the codestream, plain or
//!   under Brotli (`cjxl` writes them so), found by [`metadata`].

use std::io::{BufReader, Read, Seek, SeekFrom};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use image::error::{DecodingError, ImageFormatHint, LimitError, LimitErrorKind};
use image::{ColorType, ImageDecoder, ImageError, ImageResult, LimitSupport, Limits};
use jxl::api::{
    AlphaMode, Endianness, Event, ExtraChannel, JxlBitDepth, JxlColorEncoding, JxlColorProfile,
    JxlColorType, JxlDataFormat, JxlDecoder, JxlDecoderOptions, JxlOutputBuffer, JxlParallelRunner,
    JxlParallelRunnerFun, JxlPixelFormat, JxlTransferFunction, ProfileLevel,
};
use rayon::prelude::*;

mod frames;
mod patches;

use super::{GreyTrc, MAX_PICTURE_PIXELS, MatrixTrc, Trc};
use crate::decode::rating::Pieces;

/// What a bare codestream opens with.
const CODESTREAM: &[u8] = &[0xFF, 0x0A];

/// What a file of boxes opens with: a signature box.
const CONTAINER: &[u8] = b"\0\0\0\x0cJXL \r\n\x87\n";

/// How much of a file's head [`is_jxl`] wants.
pub(crate) const SIGNATURE: usize = CONTAINER.len();

/// Whether a file's head is a JPEG XL's, bare or in boxes.
pub(crate) fn is_jxl(head: &[u8]) -> bool {
    head.starts_with(CODESTREAM) || head.starts_with(CONTAINER)
}

/// The longest EXIF or XMP taken from a box, after its Brotli: Brotli
/// says nothing of how far a few bytes expand.
const MOST_METADATA: u64 = 16 << 20;

/// The most boxes a walk visits. A codestream may be written in many
/// (`jxlp`), and what is wanted may come after them.
const MAX_BOXES: usize = 4096;

/// The first box of `kind` (`Exif`, `xml `) in the JPEG XL `file`,
/// unpacked when it is under Brotli (a `brob` box); none in a bare
/// codestream, for a box that runs past the file, or one past
/// [`MOST_METADATA`].
pub(crate) fn metadata<P: Pieces>(file: &mut P, kind: &[u8; 4]) -> Option<Vec<u8>> {
    let len = file.size();
    if file.piece(0, SIGNATURE as u64).ok()? != CONTAINER {
        return None;
    }
    let mut at = SIGNATURE as u64;
    for _ in 0..MAX_BOXES {
        let header = file.piece(at, 8).ok()?;
        let size = u64::from(u32::from_be_bytes(header[..4].try_into().ok()?));
        let found: [u8; 4] = header[4..8].try_into().ok()?;
        let (size, head) = match size {
            0 => (len - at, 8),
            1 => (
                u64::from_be_bytes(file.piece(at + 8, 8).ok()?.try_into().ok()?),
                16,
            ),
            n => (n, 8),
        };
        let end = at.checked_add(size).filter(|&end| end <= len)?;
        let body = at + head;
        let n = end.checked_sub(body)?;
        if &found == kind {
            return (n <= MOST_METADATA)
                .then(|| file.piece(body, n).ok().map(<[u8]>::to_vec))
                .flatten();
        }
        if &found == b"brob" && n >= 4 && file.piece(body, 4).ok()? == kind {
            if n > MOST_METADATA {
                return None;
            }
            return unpacked(file.piece(body + 4, n - 4).ok()?);
        }
        at = end;
    }
    None
}

/// The first seven bits of a stream of "large window" Brotli, an
/// extension whose window may be a gigabyte. RFC 7932, which a `brob` box
/// is held to, calls them invalid, and its own windows end at 16 MB.
const LARGE_WINDOW: u8 = 0b001_0001;

/// A `brob` box's bytes out of their Brotli; none when they are not
/// Brotli or run past [`MOST_METADATA`]. The decoder holds a window
/// beside them, 16 MB at most.
fn unpacked(packed: &[u8]) -> Option<Vec<u8>> {
    if packed.first()? & 0x7F == LARGE_WINDOW {
        log::warn!("a JPEG XL's packed metadata is not in the format's Brotli");
        return None;
    }
    let mut out = Vec::new();
    brotli_decompressor::Decompressor::new(packed, 4096)
        .take(MOST_METADATA + 1)
        .read_to_end(&mut out)
        .map_err(|e| log::warn!("a JPEG XL's packed metadata could not be read: {e}"))
        .ok()?;
    (out.len() as u64 <= MOST_METADATA).then_some(out)
}

/// The EXIF of the JPEG XL `file` as a bare TIFF structure, as a PNG's
/// chunk is: the box says first how far into it the structure begins.
pub(crate) fn exif<P: Pieces>(file: &mut P) -> Option<Vec<u8>> {
    let mut found = metadata(file, b"Exif")?;
    let skip = u32::from_be_bytes(found.get(..4)?.try_into().ok()?);
    let at = usize::try_from(skip).ok()?.checked_add(4)?;
    (at < found.len()).then(|| found.split_off(at))
}

/// The samples (pixels times channels) a frame of any picture may have.
/// Past them a frame may be no larger than its picture.
const LEAST_ROOM: u64 = 1 << 20;

/// What we count the decoder to hold beside the picture it hands over, in
/// bytes: a sample of its largest frame, in the making; a sample of a
/// frame kept for later ones to build on, in planes of floats; a patch,
/// in its table of them; and a thread at work, one for
/// every [`PART`] samples at the most.
const MAKING: u64 = 8;
const KEPT: u64 = 4;
const PATCH: u64 = 512;
const THREAD: u64 = 2 << 20;
const PART: u64 = 1 << 16;

/// The bytes the decoder is counted to hold for `frames`, on `threads`.
fn held(frames: &frames::Frames, threads: usize) -> u64 {
    let threads = (threads as u64).min(1 + frames.largest / PART);
    frames.largest * MAKING + frames.kept * KEPT + frames.patches * PATCH + threads * THREAD
}

/// What the decoder is asked for, holding no picture or frame of
/// `samples` (pixels times channels) or more.
fn options(samples: u64) -> JxlDecoderOptions {
    let mut o = JxlDecoderOptions::default();
    o.sample_limit = Some(usize::try_from(samples).unwrap_or(usize::MAX));
    // A PNG's colors are not multiplied by the alpha we drop.
    o.alpha_mode = AlphaMode::Unpremultiplied;
    // Level 5, the default, has no 16-bit lossless.
    o.max_profile_level = ProfileLevel::Main10;
    o
}

/// The work one picture may take: `time` from the start, once it is past
/// `rounds` of it, and `most` whatever the rounds. The decoder makes a few
/// rounds a frame, so a picture of a frame or of several has `most`, which
/// is far more than any needs on a slow machine.
#[derive(Clone, Copy)]
struct Allowance {
    rounds: usize,
    time: Duration,
    most: Duration,
}

impl Allowance {
    /// For a picture of `pixels`: half a minute, and a quarter of a second
    /// a megapixel, where eight threads take a hundredth.
    fn of(pixels: u64) -> Self {
        Self {
            rounds: 24,
            time: Duration::from_secs(5),
            most: Duration::from_secs(30) + Duration::from_micros(pixels / 4),
        }
    }
}

/// rayon's threads for the decoder's, held to an [`Allowance`].
struct Rayon {
    allowed: Allowance,
    rounds: usize,
    began: Instant,
}

impl Rayon {
    fn new(allowed: Allowance) -> Self {
        Self {
            allowed,
            rounds: 0,
            began: Instant::now(),
        }
    }

    /// Whether the picture has had its allowance.
    fn spent(&self) -> bool {
        let took = self.began.elapsed();
        took >= self.allowed.most || self.rounds > self.allowed.rounds && took >= self.allowed.time
    }
}

impl JxlParallelRunner for Rayon {
    fn run(&mut self, num: usize, fun: &JxlParallelRunnerFun<'_>) -> jxl::error::Result<()> {
        (0..num).into_par_iter().try_for_each(fun)
    }

    /// Every round of a frame's work comes through here.
    fn run_ordered(
        &mut self,
        num: usize,
        max_threads: Option<usize>,
        fun: &JxlParallelRunnerFun<'_>,
    ) -> jxl::error::Result<()> {
        self.rounds += 1;
        let threads = max_threads
            .unwrap_or(usize::MAX)
            .min(self.num_threads())
            .min(num);
        let next = AtomicUsize::new(0);
        let this = &*self;
        let work = |_| {
            loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= num {
                    return Ok(());
                }
                if this.spent() {
                    return Err(std::io::Error::other("it takes too long to decode").into());
                }
                fun(i)?;
            }
        };
        if threads <= 1 {
            work(0)
        } else {
            (0..threads).into_par_iter().try_for_each(work)
        }
    }

    fn num_threads(&self) -> usize {
        rayon::current_num_threads()
    }
}

/// A JPEG XL's header read, its picture to be.
pub(super) struct Decoder<R: Read + Seek> {
    input: BufReader<R>,
    decoder: JxlDecoder,
    size: (u32, u32),
    color: ColorType,
    icc: Option<Vec<u8>>,
    exif: Option<Vec<u8>>,
    /// The curves a float file's samples are under; none for one whose
    /// samples come linear, and for one that is not floats.
    curves: Option<[Trc; 3]>,
    allowed: Allowance,
    /// The bytes the decode is counted to hold beside the picture.
    working: u64,
}

impl<R: Read + Seek> Decoder<R> {
    /// The bytes the decode is counted to hold beside the picture.
    pub(super) fn working(&self) -> u64 {
        self.working
    }

    /// The header of the JPEG XL in `reader`, from its start. No pixel is
    /// read; refused past [`MAX_PICTURE_PIXELS`], as HDR, or as CMYK.
    pub(super) fn new(mut reader: R) -> crate::error::Result<Self> {
        use crate::error::Error;
        let len = reader.seek(SeekFrom::End(0))?;
        let exif = exif(&mut crate::decode::rating::Plain::new(&mut reader, len));
        reader.seek(SeekFrom::Start(0))?;
        let mut input = BufReader::new(reader);
        // The header under the cap alone, and then again under what the
        // picture it names may want: the limit is given before the read.
        let (_, first) = header(&mut input, MAX_PICTURE_PIXELS * 4 + 1)?;
        let samples = first.size.0 as u64 * first.size.1 as u64 * (3 + first.extra as u64);
        input.seek(SeekFrom::Start(0))?;
        let room = samples.max(LEAST_ROOM);
        let (mut decoder, head) = header(&mut input, room + 1)?;
        let read_to = input.stream_position()?;

        let side = |n: usize| {
            u32::try_from(n).map_err(|_| Error::Decode("a JPEG XL side too long".into()))
        };
        let size = (side(head.size.0)?, side(head.size.1)?);
        super::within_cap(size.0, size.1)?;
        let embedded = decoder
            .embedded_color_profile()
            .ok_or_else(|| Error::Decode("a JPEG XL with no color".into()))?;
        if hdr(embedded) {
            log::warn!("a JPEG XL in PQ or HLG: no tone map here, so not read");
            return Err(Error::Unsupported(
                "a JPEG XL in PQ or HLG is not a picture read here".into(),
            ));
        }
        if head.black || embedded.is_cmyk() {
            return Err(Error::Unsupported(
                "a CMYK JPEG XL is not a picture read here".into(),
            ));
        }
        // Coded in XYB under a space the decoder has no way to: linear
        // sRGB, in floats for the colors outside it.
        let unnamed = !head.own_space && !embedded.can_output_to();
        let walked = catch_unwind(AssertUnwindSafe(|| {
            frames::walk(&mut input, len, head.extra)
        }));
        let walked = walked
            .unwrap_or_else(|_| Err("its frames cannot be read".into()))
            .map_err(|e| Error::Decode(format!("a JPEG XL: {e}")))?;
        log::debug!("a JPEG XL of {walked:?}");
        let working = held(&walked, rayon::current_num_threads());
        let grey = embedded.channels() == 1;
        // A grey under a curve that is not sRGB's comes in floats, out of
        // it: past here a grey's integers are taken for sRGB's, unless an
        // ICC profile goes with them.
        let grey_curve = grey
            && embedded
                .transfer_function()
                .is_some_and(|t| !matches!(t, JxlTransferFunction::SRGB));
        let (color, format) = match head.depth {
            JxlBitDepth::Float { .. } => (ColorType::Rgb32F, JxlDataFormat::f32()),
            _ if unnamed || grey_curve => (ColorType::Rgb32F, JxlDataFormat::f32()),
            JxlBitDepth::Int { bits_per_sample } if bits_per_sample <= 8 => (
                if grey { ColorType::L8 } else { ColorType::Rgb8 },
                JxlDataFormat::U8 { bit_depth: 8 },
            ),
            JxlBitDepth::Int { .. } => (
                if grey {
                    ColorType::L16
                } else {
                    ColorType::Rgb16
                },
                JxlDataFormat::U16 {
                    endianness: Endianness::native(),
                    bit_depth: 16,
                },
            ),
        };
        decoder
            .set_pixel_format(JxlPixelFormat {
                color_type: if matches!(color, ColorType::L8 | ColorType::L16) {
                    JxlColorType::Grayscale
                } else {
                    JxlColorType::Rgb
                },
                color_data_format: Some(format),
                extra_channel_format: vec![None; head.extra],
            })
            .map_err(said)?;
        let output = decoder.output_color_profile();
        let named = output.and_then(|p| p.transfer_function());
        let mut icc = output
            .and_then(|p| p.try_as_icc())
            .map(|icc| icc.into_owned());
        let curves = (color == ColorType::Rgb32F)
            .then(|| curves(named, icc.as_deref()))
            .flatten();
        if grey && named.is_some() {
            // sRGB's by now, curve and all.
            icc = JxlColorProfile::Simple(JxlColorEncoding::srgb(false))
                .try_as_icc()
                .map(|icc| icc.into_owned());
        }
        // Back to where the decoder left off.
        input.seek(SeekFrom::Start(read_to))?;
        Ok(Self {
            input,
            decoder,
            size,
            color,
            icc,
            exif,
            curves,
            allowed: Allowance::of(u64::from(size.0) * u64::from(size.1)),
            working,
        })
    }

    /// The first frame's samples into `buf`, whose start is aligned to a
    /// sample.
    fn decode(&mut self, buf: &mut [u8]) -> ImageResult<()> {
        let rows = self.size.1 as usize;
        let stride = buf.len() / rows.max(1);
        let mut out = JxlOutputBuffer::new(buf, rows, stride);
        let mut threads = Rayon::new(self.allowed);
        loop {
            // The decoder is the project's own and fuzzed there; a panic
            // left in it is a file that does not open, not the editor gone.
            let event = catch_unwind(AssertUnwindSafe(|| {
                self.decoder.process(
                    &mut self.input,
                    Some(std::slice::from_mut(&mut out)),
                    Some(&mut threads),
                )
            }))
            .map_err(|_| failed("the decoder panicked"))?
            .map_err(failed)?;
            match event {
                Event::FrameHeader => {}
                Event::FrameComplete { .. } => return Ok(()),
                _ => return Err(failed("the file ends before its picture does")),
            }
        }
    }
}

/// The curves float samples are under: the named one, or the profile's
/// own; sRGB's for a profile no curve can be read of, as [`super`] takes
/// its integers. None when the samples are linear.
fn curves(named: Option<&JxlTransferFunction>, icc: Option<&[u8]>) -> Option<[Trc; 3]> {
    let one = match named {
        Some(JxlTransferFunction::Linear) => return None,
        Some(JxlTransferFunction::DCI) => Trc::Gamma(2.6),
        // Named by the exponent that encodes.
        Some(JxlTransferFunction::Gamma(g)) => Trc::Gamma(g.recip()),
        Some(JxlTransferFunction::BT709) => Trc::Para {
            g: 1.0 / 0.45,
            a: 1.0 / 1.099,
            b: 0.099 / 1.099,
            c: 1.0 / 4.5,
            d: 0.081,
            e: 0.0,
            f: 0.0,
        },
        Some(_) => Trc::Srgb,
        None => {
            return Some(
                icc.and_then(|icc| {
                    MatrixTrc::parse(icc)
                        .map(|p| p.trc)
                        .or_else(|| GreyTrc::parse(icc).map(GreyTrc::curves))
                })
                .unwrap_or([Trc::Srgb, Trc::Srgb, Trc::Srgb]),
            );
        }
    };
    Some([one.clone(), one.clone(), one])
}

/// What a header says.
struct Head {
    size: (usize, usize),
    depth: JxlBitDepth,
    /// Extra channels: alpha, spot colors, depth.
    extra: usize,
    /// Whether one of them is CMYK's black.
    black: bool,
    /// Whether the samples are coded in the file's own space, not XYB.
    own_space: bool,
}

/// The header read from `input`'s start, under a limit of `samples`.
fn header<R: Read + Seek>(
    input: &mut BufReader<R>,
    samples: u64,
) -> crate::error::Result<(JxlDecoder, Head)> {
    use crate::error::Error;
    let mut decoder = JxlDecoder::new(options(samples));
    let event = catch_unwind(AssertUnwindSafe(|| decoder.process(input, None, None)))
        .map_err(|_| Error::Decode("a JPEG XL header the decoder panicked on".into()))?
        .map_err(said)?;
    let info = match (event, decoder.basic_info()) {
        (Event::BasicInfo, Some(info)) => info,
        _ => return Err(Error::Decode("a JPEG XL cut off in its header".into())),
    };
    let head = Head {
        size: info.size,
        depth: info.bit_depth.clone(),
        extra: info.extra_channels.len(),
        black: info
            .extra_channels
            .iter()
            .any(|c| c.ec_type == ExtraChannel::Black),
        own_space: info.uses_original_profile,
    };
    Ok((decoder, head))
}

/// The decoder's error as ours.
fn said(e: jxl::error::Error) -> crate::error::Error {
    crate::error::Error::Decode(format!("a JPEG XL: {e}"))
}

/// The decoder's error as the image crate's.
fn failed(e: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> ImageError {
    ImageError::Decoding(DecodingError::new(
        ImageFormatHint::Name("JPEG XL".into()),
        e,
    ))
}

impl<R: Read + Seek> ImageDecoder for Decoder<R> {
    fn dimensions(&self) -> (u32, u32) {
        self.size
    }

    fn color_type(&self) -> ColorType {
        self.color
    }

    fn icc_profile(&mut self) -> ImageResult<Option<Vec<u8>>> {
        Ok(self.icc.clone())
    }

    fn exif_metadata(&mut self) -> ImageResult<Option<Vec<u8>>> {
        Ok(self.exif.clone())
    }

    fn set_limits(&mut self, limits: Limits) -> ImageResult<()> {
        limits.check_support(&LimitSupport::default())?;
        limits.check_dimensions(self.size.0, self.size.1)?;
        match limits.max_alloc {
            Some(most) if self.total_bytes() > most => Err(ImageError::Limits(
                LimitError::from_kind(LimitErrorKind::InsufficientMemory),
            )),
            _ => Ok(()),
        }
    }

    fn read_image(mut self, buf: &mut [u8]) -> ImageResult<()> {
        assert_eq!(buf.len() as u64, self.total_bytes());
        let sample =
            usize::from(self.color.bytes_per_pixel()) / usize::from(self.color.channel_count());
        if buf.as_ptr().align_offset(sample) == 0 {
            self.decode(buf)?;
        } else {
            // The image crate promises no alignment, and the decoder
            // wants a sample's.
            let mut own = vec![0u8; buf.len() + sample];
            let at = own.as_ptr().align_offset(sample);
            let own = &mut own[at..at + buf.len()];
            self.decode(own)?;
            buf.copy_from_slice(own);
        }
        if let Some(curves) = &self.curves {
            buf.par_chunks_mut(12).for_each(|px| {
                for (v, curve) in px.as_chunks_mut::<4>().0.iter_mut().zip(curves) {
                    *v = curve.linear(f32::from_ne_bytes(*v)).to_ne_bytes();
                }
            });
        }
        Ok(())
    }

    fn read_image_boxed(self: Box<Self>, buf: &mut [u8]) -> ImageResult<()> {
        (*self).read_image(buf)
    }
}

/// Whether the file at `path` is a JPEG XL in PQ or HLG, by its header.
pub(super) fn is_hdr(path: &std::path::Path) -> bool {
    std::fs::File::open(path).is_ok_and(|f| {
        header(&mut BufReader::new(f), MAX_PICTURE_PIXELS * 4 + 1)
            .is_ok_and(|(d, _)| d.embedded_color_profile().is_some_and(hdr))
    })
}

/// The space a profile the decoder made of a name is of, by the
/// description it gave it (`RGB_D65_DCI_Rel_SRG`, whichever the intent),
/// as everyone calls it; none for a space without such a name, and for
/// any other profile.
pub(super) fn space_said(description: &str) -> Option<&'static str> {
    let parts: Vec<&str> = description.split('_').collect();
    match parts[..] {
        ["RGB", "D65", "SRG", _, "SRG"] => Some("sRGB"),
        ["RGB", "D65", "DCI", _, "SRG"] => Some("Display P3"),
        ["RGB", "D65", "202", _, "SRG"] => Some("Rec.2020"),
        _ => None,
    }
}

/// Whether a color is one the picture path has no tone map for.
fn hdr(profile: &JxlColorProfile) -> bool {
    matches!(
        profile.transfer_function(),
        Some(JxlTransferFunction::PQ | JxlTransferFunction::HLG)
    )
}

#[cfg(test)]
mod tests;
