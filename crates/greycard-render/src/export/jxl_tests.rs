//! The JPEG XL export read back by the decoder pictures open with:
//! another project's than the encoder's.

use super::grey_tests::scratch;
use super::jxl::distance;
use super::*;
use greycard_core::picture::{ToSrgb, decode_picture, picture_decoder};
use image::ImageDecoder;

/// A file's samples and the profile it says its color by.
pub(super) fn open(bytes: &[u8]) -> (image::DynamicImage, Option<Vec<u8>>) {
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .unwrap();
    let mut decoder = picture_decoder(reader).unwrap();
    let icc = decoder.icc_profile().unwrap();
    (image::DynamicImage::from_decoder(decoder).unwrap(), icc)
}

fn every_space() -> impl Iterator<Item = Space> {
    Space::ALL.into_iter().chain(Space::GREY)
}

/// Smooth slopes with a little texture: a photograph's kind of picture.
fn slopes(w: u32, h: u32, channels: usize) -> Vec<u16> {
    (0..w * h)
        .flat_map(|i| {
            let (x, y) = ((i % w) as f32 / w as f32, (i / w) as f32 / h as f32);
            // A hash's bits, no two pixels' alike.
            let mut n = (i ^ (i >> 15)).wrapping_mul(0x2C1B_3C6D);
            n = (n ^ (n >> 12)).wrapping_mul(0x297A_2D39);
            let grain = |k: u32| ((n >> (8 * k)) & 0xFF) as f32 / 255.0 * 0.03;
            [
                x * 0.9 + grain(0),
                y * 0.9 + grain(1),
                0.3 + 0.4 * x * y + grain(2),
            ]
            .map(|v| (v * 65535.0) as u16)
            .into_iter()
            .take(channels)
        })
        .collect()
}

fn picture(w: u32, h: u32, channels: usize) -> Rendered {
    Rendered {
        width: w,
        height: h,
        pixels: if channels == 1 {
            Pixels::Sixteen(slopes(w, h, 1))
        } else {
            Pixels::Sixteen(slopes(w, h, 3))
        },
        picture: None,
    }
}

fn sixteen(r: &Rendered) -> &[u16] {
    match &r.pixels {
        Pixels::Sixteen(p) => p,
        Pixels::Eight(_) => panic!("eight bits"),
    }
}

fn settings(space: Space, quality: u8) -> Settings {
    Settings {
        format: Format::JpegXl,
        space: space.into(),
        quality,
        ..Settings::default()
    }
}

fn camera() -> RawMetadata {
    RawMetadata {
        exif: Default::default(),
        model: "EOS R6m2".into(),
        make: "Canon".into(),
        lens: None,
        unique_image_id: None,
        rating: None,
    }
}

fn psnr(a: &[u16], b: &[u16]) -> f64 {
    assert_eq!(a.len(), b.len());
    let sum: f64 = a
        .iter()
        .zip(b)
        .map(|(a, b)| (f64::from(*a) - f64::from(*b)).powi(2))
        .sum();
    10.0 * (65535f64.powi(2) / (sum / a.len() as f64).max(1e-9)).log10()
}

/// Quality to distance: up to 95 the distance that scored as the JPEG's
/// did, over it down to the closest the encoder has, every step up
/// closer, and the top lossless.
#[test]
fn quality_maps_to_distance() {
    assert_eq!(distance(100), None);
    for (q, d) in [
        (99, 0.05),
        (98, 0.1),
        (95, 0.43),
        (92, 0.63),
        (85, 1.0),
        (75, 1.4),
    ] {
        assert!((distance(q).unwrap() - d).abs() < 0.04, "{q}");
    }
    let all: Vec<f32> = (0..100).map(|q| distance(q).unwrap()).collect();
    assert!(all.windows(2).all(|w| w[0] > w[1]));
    // What the encoder takes without clamping.
    assert!(all.iter().all(|d| (0.05..=25.0).contains(d)));
}

/// At 100 the file is the render to the bit, in every space, at sizes
/// on and off the format's blocks, down to one pixel.
#[test]
fn quality_100_is_the_render_to_the_bit() {
    for space in every_space() {
        let channels = if space.is_grey() { 1 } else { 3 };
        for (w, h) in [(1, 1), (3, 17), (64, 64), (301, 259)] {
            let r = picture(w, h, channels);
            let bytes = encode(&r, &settings(space, 100), None, &Origin::default()).unwrap();
            let (back, _) = open(&bytes);
            let what = format!("{} {w}x{h}", space.name());
            let got = if channels == 1 {
                back.as_luma16().expect(&what).as_raw()
            } else {
                back.as_rgb16().expect(&what).as_raw()
            };
            assert!(got == sixteen(&r), "{what}");
        }
    }
}

/// A lossless file says it is level 10, with metadata and without: its
/// 16 bits are past level 5, which a file that says nothing is read as.
/// The boxes are the ones `with_lossless` writes.
#[test]
fn a_lossless_file_says_its_level() {
    let r = picture(301, 259, 3);
    for metadata in [Metadata::None, Metadata::All] {
        let s = Settings {
            metadata,
            ..settings(Space::Srgb, 100)
        };
        let bytes = encode(&r, &s, Some(&camera()), &Origin::default()).unwrap();
        assert_eq!(bytes[..12], *b"\0\0\0\x0CJXL \r\n\x87\n");
        assert_eq!(bytes[12..32], *b"\0\0\0\x14ftypjxl \0\0\0\0jxl ");
        assert_eq!(bytes[32..41], *b"\0\0\0\x09jxll\x0A");
        assert_eq!(bytes[45..49], *b"jxlc");
        let size = u32::from_be_bytes(bytes[41..45].try_into().unwrap()) as usize;
        let alone = metadata == Metadata::None;
        assert_eq!(41 + size == bytes.len(), alone);
    }
}

/// Under 100 the file is about as near the render as our JPEG of the same
/// Quality, noise in every channel and all, in every space, and smaller
/// than the lossless one.
#[test]
fn a_lossy_file_is_near_the_render() {
    let (w, h) = (301, 259);
    for space in every_space() {
        let channels = if space.is_grey() { 1 } else { 3 };
        let r = picture(w, h, channels);
        let whole = encode(&r, &settings(space, 100), None, &Origin::default())
            .unwrap()
            .len();
        let mut last = usize::MAX;
        let near = |r: &Rendered, s: &Settings| {
            let bytes = encode(r, s, None, &Origin::default()).unwrap();
            let (back, _) = open(&bytes);
            let got = if channels == 1 {
                back.into_luma16().into_raw()
            } else {
                back.into_rgb16().into_raw()
            };
            (psnr(&got, sixteen(&picture(w, h, channels))), bytes)
        };
        let eight = Rendered {
            pixels: Pixels::Eight(sixteen(&r).iter().map(|v| (v >> 8) as u8).collect()),
            ..picture(w, h, channels)
        };
        for quality in [99, 92, 75, 50] {
            let (db, bytes) = near(&r, &settings(space, quality));
            let jpeg = Settings {
                format: Format::Jpeg,
                ..settings(space, quality)
            };
            let (floor, _) = near(&eight, &jpeg);
            let what = format!(
                "{} at {quality}: {db:.1} dB, a JPEG {floor:.1}, {} bytes",
                space.name(),
                bytes.len()
            );
            assert!(db > floor - 3.0, "{what}");
            assert!(bytes.len() < last && bytes.len() < whole, "{what}");
            last = bytes.len();
        }
    }
}

/// A black and white picture opens as the same picture under a space with
/// a name.
#[test]
fn a_black_and_white_picture_keeps_its_color() {
    let (w, h) = (90, 60);
    let grey = slopes(w, h, 1);
    let r = Rendered {
        width: w,
        height: h,
        pixels: Pixels::Sixteen(grey.iter().flat_map(|v| [*v; 3]).collect()),
        picture: None,
    };
    for space in [Space::Srgb, Space::DisplayP3, Space::Rec2020] {
        let read = |format| {
            let s = Settings {
                format,
                ..settings(space, 100)
            };
            decode_picture(&encode(&r, &s, None, &Origin::default()).unwrap()).unwrap()
        };
        let (jxl, tiff) = (read(Format::JpegXl), read(Format::Tiff));
        assert_eq!(jxl.space, tiff.space, "{}", space.name());
        for (a, b) in jxl.image.data.iter().zip(&tiff.image.data) {
            assert!((a - b).abs() < 1e-3, "{}: {a} for {b}", space.name());
        }
    }
}

/// The file says its color: the space's name where the format has one,
/// its profile where not, with the switch off as with it on. A reader
/// shows the same color for the same light whatever the space.
#[test]
fn the_file_says_its_color() {
    let (w, h) = (48, 40);
    for quality in [100, 95] {
        for space in every_space() {
            let channels = if space.is_grey() { 1 } else { 3 };
            // One flat color in the middle of every space's gamut.
            let srgb = [0.55f32, 0.45, 0.35].map(greycard_core::color::srgb_decode);
            let own = {
                let m = Output::from(space).srgb_to_this();
                let lin = m.map_or(srgb, |m| {
                    m.map(|r| r[0] * srgb[0] + r[1] * srgb[1] + r[2] * srgb[2])
                });
                [0, 1, 2].map(|k| {
                    let v = greycard_core::color::srgb_encode(lin[k]);
                    (Output::from(space).recode(k, v) * 65535.0).round() as u16
                })
            };
            let r = Rendered {
                width: w,
                height: h,
                pixels: Pixels::Sixteen(own[..channels].repeat((w * h) as usize)),
                picture: None,
            };
            let mut s = settings(space, quality);
            s.embed_profile = false;
            assert!(s.embeds_profile());
            let bytes = encode(&r, &s, None, &Origin::default()).unwrap();
            let (back, icc) = open(&bytes);
            let what = format!("{} at {quality}", space.name());
            let icc = icc.expect(&what);
            if matches!(space, Space::Srgb | Space::DisplayP3 | Space::Rec2020) {
                assert_ne!(icc, space.icc().unwrap(), "{what}: named, not carried");
            } else {
                assert_eq!(icc, space.icc().unwrap(), "{what}");
            }
            let shown = ToSrgb::of_profile(Some(&icc)).unwrap().rgb8(&back);
            let want = if space.is_grey() {
                [0.55; 3]
            } else {
                [0.55, 0.45, 0.35]
            };
            for (got, want) in shown.get_pixel(24, 20).0.iter().zip(want) {
                let off = f32::from(*got) / 255.0 - want;
                assert!(off.abs() < 0.012, "{what}: {off}");
            }
        }
    }
}

/// The EXIF, the export's own account, and the rights go in as a PNG's
/// do, are read back by the reader an opened file has, and are left out
/// with the metadata.
#[test]
fn the_metadata_survives() {
    let dir = scratch("jxl-metadata");
    let r = picture(40, 30, 3);
    let origin = Origin {
        source_name: Some("IMG_0001.CR3".into()),
        edit: Some(greycard_edit::Edit::default().to_json()),
        ..Default::default()
    };
    for quality in [100, 90] {
        let mut s = settings(Space::Srgb, quality);
        s.rights = Rights {
            author: Some("A. Author".into()),
            ..Default::default()
        };
        let path = dir.join("m.jxl");
        write(&r, &s, &path, Some(&camera()), &origin).unwrap();
        let back = decode_picture(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(back.model, "EOS R6m2");
        let packet = greycard_core::decode::camera_rating_read(&path)
            .unwrap()
            .packet
            .expect("a packet");
        let packet = String::from_utf8(packet).unwrap();
        for said in [s.describe().as_str(), "A. Author", "IMG_0001.CR3"] {
            assert!(packet.contains(said), "{said}");
        }
        s.metadata = Metadata::None;
        write(&r, &s, &path, Some(&camera()), &origin).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let carries = |what: &[u8]| bytes.windows(what.len()).any(|w| w == what);
        assert!(!carries(b"Exif") && !carries(b"xml ") && !carries(b"A. Author"));
    }
    crate::testing::remove_dir_retry(&dir);
}

/// Encode times and sizes at release build, by hand:
/// `GREYCARD_JXL_MP=45 GREYCARD_JXL_AS=q92 cargo test --release -p
/// greycard-render --lib jxl_speed -- --ignored --nocapture`, under
/// `/usr/bin/time -v` for the peak. `AS` is `jpeg`, `tiff`, or `q` and a
/// quality; `GREYCARD_JXL_OUT` names a file to keep, which `AS` as
/// `read` reads back.
#[test]
#[ignore = "a measurement"]
fn jxl_speed() {
    let mp: f64 = std::env::var("GREYCARD_JXL_MP").map_or(24.0, |v| v.parse().unwrap());
    let as_ = std::env::var("GREYCARD_JXL_AS").unwrap_or("q92".into());
    if as_ == "read" {
        let bytes = std::fs::read(std::env::var_os("GREYCARD_JXL_OUT").unwrap()).unwrap();
        let started = std::time::Instant::now();
        let (picture, _) = open(&bytes);
        eprintln!(
            "{}x{} read: {:.2} s, {} MB",
            picture.width(),
            picture.height(),
            started.elapsed().as_secs_f64(),
            bytes.len() / 1_000_000
        );
        return;
    }
    let h = (mp * 1e6 / 1.5).sqrt() as u32;
    let w = h * 3 / 2;
    let mut r = picture(w, h, 3);
    let mut s = settings(Space::Srgb, 92);
    match as_.as_str() {
        "jpeg" => {
            s.format = Format::Jpeg;
            r.pixels = Pixels::Eight(sixteen(&r).iter().map(|v| (v >> 8) as u8).collect());
        }
        "tiff" => s.format = Format::Tiff,
        q => s.quality = q[1..].parse().unwrap(),
    }
    let started = std::time::Instant::now();
    let bytes = encode(&r, &s, Some(&camera()), &Origin::default()).unwrap();
    eprintln!(
        "{w}x{h} {as_}: {:.2} s, {} MB",
        started.elapsed().as_secs_f64(),
        bytes.len() / 1_000_000
    );
    if let Some(out) = std::env::var_os("GREYCARD_JXL_OUT") {
        std::fs::write(out, &bytes).unwrap();
    }
}
