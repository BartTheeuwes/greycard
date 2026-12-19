// SPDX-License-Identifier: GPL-3.0-or-later
//! Small pictures as an export of ours writes them, made here: a JPEG,
//! a PNG, and a TIFF of 4 by 4 pixels with the export's EXIF and its
//! XMP packet, `greycard:Source` naming the frame they were made from
//! (`crate::exif::xmp`); and a camera's JPEG, the same picture with no
//! packet at all, as a JPEG under Metadata None is too.

use std::io::Cursor;

use image::ImageEncoder;

use crate::decode::rawler_backend::RawMetadata;
use crate::exif::{self, NO_RIGHTS, Provenance, Tags};

const SIDE: u32 = 4;

fn pixels() -> Vec<u8> {
    (0..SIDE * SIDE * 3).map(|i| (i * 7) as u8).collect()
}

/// What an export made from `source` says of itself.
fn provenance<'a>(metadata: &'a RawMetadata, source: &'a str) -> Provenance<'a> {
    Provenance {
        metadata,
        software: "greycard test",
        width: SIDE,
        height: SIDE,
        srgb: true,
        written: None,
        source_name: Some(source),
        output: Some("JPEG, sRGB"),
        edit: None,
        rights: &NO_RIGHTS,
        focal_length_35mm: None,
    }
}

/// A camera's JPEG: the picture with no EXIF and no packet.
pub fn plain_jpeg() -> Vec<u8> {
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 90)
        .write_image(&pixels(), SIDE, SIDE, image::ExtendedColorType::Rgb8)
        .unwrap();
    bytes
}

/// A JPEG export of ours made from `source`: its EXIF, then its packet.
pub fn marked_jpeg(source: &str) -> Vec<u8> {
    let metadata = RawMetadata::default();
    let p = provenance(&metadata, source);
    let mut bytes = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 90);
    enc.set_exif_metadata(exif::payload(&p).unwrap()).unwrap();
    enc.write_image(&pixels(), SIDE, SIDE, image::ExtendedColorType::Rgb8)
        .unwrap();
    exif::with_xmp(bytes, &p)
}

/// A PNG export of ours made from `source`, its packet an `iTXt` chunk.
pub fn marked_png(source: &str) -> Vec<u8> {
    let metadata = RawMetadata::default();
    let p = provenance(&metadata, source);
    let mut bytes = Vec::new();
    image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(&pixels(), SIDE, SIDE, image::ExtendedColorType::Rgb8)
        .unwrap();
    exif::with_xmp(bytes, &p)
}

/// An 8-bit TIFF export of ours made from `source`, its packet tag 700.
pub fn marked_tiff(source: &str) -> Vec<u8> {
    let metadata = RawMetadata::default();
    let p = provenance(&metadata, source);
    let mut out = Cursor::new(Vec::new());
    exif::write_rgb8_tiff_tagged(&mut out, SIDE, SIDE, &pixels(), None, Tags::Provenance(&p))
        .unwrap();
    out.into_inner()
}

/// Write `bytes` at `path` as an export is written beside its raw: an
/// hour after it, so far from the raw's time that the picture is not
/// taken for the camera's JPEG written with it.
pub fn write_later(path: &std::path::Path, bytes: &[u8]) {
    std::fs::write(path, bytes).unwrap();
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(3600);
    std::fs::File::options()
        .write(true)
        .open(path)
        .and_then(|f| f.set_modified(later))
        .unwrap();
}
