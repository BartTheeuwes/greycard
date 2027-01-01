use super::super::{decode_picture, orientation_path, probe_path, stance_path};
use super::*;
use crate::decode::rating::Plain;
use crate::error::Error;
use crate::picture::Picture;
use crate::raw::Orientation;
use jixel::{
    ColorEncoding, EncodeConfig, Primaries, TransferFunction, encode_image, encode_image_16bit,
    encode_image_f32, encode_image_gray, encode_image_gray_f32, encode_image_with_alpha,
};
use std::io::Cursor;

/// A two-frame animation of 3 by 2 pixels, the first (200, 10, 20) and
/// the second (10, 20, 200), as `cjxl` writes one, bare.
const ANIMATED: [u8; 53] = [
    0xFF, 0x0A, 0x08, 0x40, 0xC1, 0x00, 0x62, 0x02, 0x08, 0x00, 0x92, 0x09, 0x00, 0x00, 0x3C, 0x00,
    0x4B, 0x18, 0x8B, 0x15, 0xC2, 0x49, 0x42, 0xE5, 0x01, 0xC4, 0x08, 0x44, 0x60, 0x3E, 0x00, 0x08,
    0x00, 0x92, 0x05, 0x00, 0x3C, 0x00, 0x4B, 0x18, 0x8B, 0x15, 0xC2, 0x49, 0x42, 0xE5, 0x01, 0x86,
    0x22, 0xB0, 0x1C, 0x88, 0x00,
];

/// A picture of 3 by 2 pixels as `cjxl` writes one from a PNG with an
/// EXIF (a make, and an orientation of a quarter turn) and an XMP: both
/// under Brotli, and the codestream in two boxes around them.
const PACKED: [u8; 263] = [
    0x00, 0x00, 0x00, 0x0C, 0x4A, 0x58, 0x4C, 0x20, 0x0D, 0x0A, 0x87, 0x0A, 0x00, 0x00, 0x00, 0x14,
    0x66, 0x74, 0x79, 0x70, 0x6A, 0x78, 0x6C, 0x20, 0x00, 0x00, 0x00, 0x00, 0x6A, 0x78, 0x6C, 0x20,
    0x00, 0x00, 0x00, 0x13, 0x6A, 0x78, 0x6C, 0x70, 0x00, 0x00, 0x00, 0x00, 0xFF, 0x0A, 0x08, 0x40,
    0x0B, 0xC4, 0x04, 0x00, 0x00, 0x00, 0x4C, 0x62, 0x72, 0x6F, 0x62, 0x45, 0x78, 0x69, 0x66, 0x1B,
    0x43, 0x00, 0x00, 0x04, 0xC4, 0x6D, 0xFB, 0x05, 0xB1, 0x09, 0x46, 0x93, 0xC9, 0x60, 0x2A, 0xF2,
    0x14, 0x1E, 0x8A, 0x7F, 0xD1, 0x29, 0x27, 0x12, 0x41, 0x20, 0x90, 0x14, 0x05, 0xF8, 0x1D, 0xE8,
    0xDB, 0x91, 0x43, 0xB6, 0x37, 0x45, 0x12, 0x99, 0x90, 0xD9, 0xA1, 0x31, 0x4A, 0x17, 0x9D, 0xF0,
    0x76, 0x86, 0x14, 0x04, 0xA8, 0xEC, 0x7D, 0xFE, 0x4F, 0xBE, 0x95, 0x1E, 0x19, 0xD5, 0x0C, 0x00,
    0x00, 0x00, 0x67, 0x62, 0x72, 0x6F, 0x62, 0x78, 0x6D, 0x6C, 0x20, 0x1B, 0x71, 0x00, 0x00, 0xE4,
    0x6D, 0x5B, 0xDF, 0xB6, 0x18, 0x4E, 0x31, 0x57, 0xC4, 0x6F, 0xBC, 0x20, 0x7A, 0x45, 0x54, 0xC3,
    0x74, 0x72, 0xC8, 0x07, 0xD0, 0xDB, 0x0F, 0x7A, 0xE0, 0x28, 0x90, 0xB6, 0x98, 0xE3, 0xDC, 0xC6,
    0xF8, 0x6E, 0x05, 0x87, 0xD2, 0x89, 0xA0, 0xA6, 0x2E, 0x3E, 0xF7, 0x85, 0xC6, 0xFC, 0x15, 0x35,
    0x9E, 0xA0, 0xAF, 0x12, 0x90, 0xBA, 0x08, 0x4C, 0x4F, 0x1F, 0x52, 0x73, 0x51, 0xD5, 0xE9, 0x23,
    0xC1, 0x14, 0x67, 0x68, 0xDB, 0x22, 0x01, 0x22, 0x13, 0x33, 0xBE, 0x78, 0xFF, 0x7A, 0xCD, 0x71,
    0xDD, 0x00, 0x64, 0x4A, 0x56, 0x36, 0x00, 0x00, 0x00, 0x21, 0x6A, 0x78, 0x6C, 0x70, 0x80, 0x00,
    0x00, 0x01, 0x08, 0x00, 0x01, 0x00, 0x3C, 0x00, 0x4B, 0x18, 0x8B, 0x15, 0xC2, 0x49, 0x42, 0xE5,
    0x01, 0xC4, 0x08, 0x44, 0x60, 0x3E, 0x00,
];

/// A picture with a slope in each channel, `w` by `h`, in 16 bits.
fn slopes(w: usize, h: usize) -> Vec<u16> {
    (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            [
                (x * 65535 / w.max(2)) as u16,
                (y * 65535 / h.max(2)) as u16,
                (20000 + (x * 7 + y * 13) % 9000) as u16,
            ]
        })
        .collect()
}

fn eights(px: &[u16]) -> Vec<u8> {
    px.iter().map(|v| (v >> 8) as u8).collect()
}

fn lossless() -> EncodeConfig {
    EncodeConfig::default().with_lossless(true)
}

fn read(bytes: &[u8]) -> Picture {
    match decode_picture(bytes) {
        Ok(p) => p,
        Err(e) => panic!("{e}"),
    }
}

fn refused(bytes: &[u8]) -> Error {
    match decode_picture(bytes) {
        Ok(_) => panic!("read"),
        Err(e) => e,
    }
}

/// The file's samples before any color, as the image crate gives them.
fn samples(bytes: &[u8]) -> image::DynamicImage {
    image::DynamicImage::from_decoder(Decoder::new(Cursor::new(bytes)).unwrap()).unwrap()
}

/// A lossless file reads back to the bit at 8 and 16 bits, at sizes on
/// and off the format's blocks, down to one pixel.
#[test]
fn a_lossless_file_reads_to_the_bit() {
    for (w, h) in [(1, 1), (1, 9), (7, 3), (8, 8), (65, 33), (300, 257)] {
        let deep = slopes(w, h);
        let file = encode_image_16bit(&deep, w, h, &lossless()).unwrap();
        assert_eq!(samples(&file).into_rgb16().into_raw(), deep, "{w}x{h}");
        assert_eq!(read(&file).bits, 16);
        let flat = eights(&deep);
        let file = encode_image(&flat, w, h, &lossless()).unwrap();
        assert_eq!(samples(&file).into_rgb8().into_raw(), flat, "{w}x{h}");
        assert_eq!(read(&file).bits, 8);
    }
}

/// A lossy file comes in as the same pixels do from a PNG, near enough.
#[test]
fn a_lossy_file_is_the_picture_a_png_is() {
    let (w, h) = (120, 77);
    let flat = eights(&slopes(w, h));
    let file = encode_image(&flat, w, h, &EncodeConfig::default().with_distance(0.5)).unwrap();
    let mut png = Vec::new();
    image::write_buffer_with_format(
        &mut Cursor::new(&mut png),
        &flat,
        w as u32,
        h as u32,
        image::ExtendedColorType::Rgb8,
        image::ImageFormat::Png,
    )
    .unwrap();
    let (a, b) = (read(&file), read(&png));
    assert_eq!((a.image.width, a.image.height), (w, h));
    let off = a.image.data.iter().zip(&b.image.data);
    let mean = off.map(|(a, b)| (a - b).abs()).sum::<f32>() / a.image.data.len() as f32;
    assert!(mean < 0.01, "{mean}");
}

/// A grey file reads as grey.
#[test]
fn a_grey_file_reads_grey() {
    let grey: Vec<u8> = (0..40 * 30).map(|i| (i % 251) as u8).collect();
    let file = encode_image_gray(&grey, 40, 30, &lossless()).unwrap();
    assert_eq!(samples(&file).into_luma8().into_raw(), grey);
    let px = read(&file).image.pixel(20, 3);
    assert!((px[0] - px[1]).abs() < 1e-4 && (px[1] - px[2]).abs() < 1e-4);
}

/// The color a file names is the one it is read in: Display P3's red is
/// not sRGB's, coded in XYB or not.
#[test]
fn a_named_color_is_the_one_read() {
    let red = [255u8, 0, 0].repeat(64 * 64);
    let at = |config: EncodeConfig| {
        let file = encode_image(&red, 64, 64, &config).unwrap();
        read(&file).image.pixel(32, 32)
    };
    let p3 = crate::RgbSpace::DISPLAY_P3;
    let m = super::super::space_matrix(&p3).unwrap();
    let want = super::super::rows(&m).map(|r| r[0]);
    for config in [lossless(), EncodeConfig::default().with_distance(0.1)] {
        let got = at(config.with_color_encoding(ColorEncoding::display_p3()));
        for (g, w) in got.iter().zip(want) {
            assert!((g - w).abs() < 0.02, "{got:?} for {want:?}");
        }
    }
}

/// A named space is said by the name people know it by.
#[test]
fn a_named_space_is_said_as_people_say_it() {
    let px = eights(&slopes(16, 16));
    let wide = ColorEncoding {
        primaries: Primaries::Bt2020,
        ..ColorEncoding::srgb()
    };
    for (color, said) in [
        (ColorEncoding::srgb(), "sRGB"),
        (ColorEncoding::display_p3(), "Display P3"),
        (wide, "Rec.2020"),
    ] {
        let file = encode_image(&px, 16, 16, &lossless().with_color_encoding(color)).unwrap();
        assert_eq!(read(&file).space, said);
    }
}

/// A profile the decoder cannot name, on a file coded in XYB: the
/// samples come in floats, linear, and a color outside sRGB is kept as
/// one. The same pixels under Display P3 named are what it should be.
#[test]
fn an_unnamed_profile_over_xyb_keeps_colors_past_srgb() {
    let (w, h) = (128, 96);
    let greens: Vec<u8> = (0..w * h)
        .flat_map(|i| {
            let n = ((i * 31 + i / w * 17) % 23) as u8;
            [n, 230 + n, (i % w) as u8 / 4]
        })
        .collect();
    let config = EncodeConfig::default()
        .with_distance(0.1)
        .with_color_encoding(ColorEncoding::display_p3());
    let named = encode_image(&greens, w, h, &config).unwrap();
    // Another space's profile: jixel writes one that says what the name
    // does as the name. XYB's colors are what they are under either.
    let srgb = encode_image(&greens, w, h, &lossless()).unwrap();
    let icc = Decoder::new(Cursor::new(&srgb)).unwrap().icc.unwrap();
    let file = encode_image(&greens, w, h, &config.with_icc_profile(icc)).unwrap();
    let (got, want) = (read(&file), read(&named));
    assert_eq!((got.bits, want.bits), (32, 8));
    let off = got.image.data.iter().zip(&want.image.data);
    let mean = off.map(|(a, b)| (a - b).abs()).sum::<f32>() / got.image.data.len() as f32;
    assert!(mean < 0.005, "{mean}");
    // Past sRGB: red under zero there, which the samples keep.
    let linear = samples(&file).into_rgb32f();
    assert!(linear.pixels().all(|p| p.0[0] < -0.05));
}

/// Float samples come in linear: as they are from a linear file, and
/// out of their curve from one under sRGB's.
#[test]
fn float_samples_come_in_linear() {
    let (w, h) = (40, 30);
    let ramp: Vec<f32> = (0..w * h * 3)
        .map(|i| (i / 3) as f32 / (w * h) as f32)
        .collect();
    for (color, encoded) in [
        (ColorEncoding::srgb_linear(), false),
        (ColorEncoding::srgb(), true),
    ] {
        let config = EncodeConfig::default()
            .with_distance(0.05)
            .with_color_encoding(color);
        let file = encode_image_f32(&ramp, w, h, &config).unwrap();
        assert_eq!(read(&file).bits, 32);
        let got = samples(&file).into_rgb32f().into_raw();
        for (g, v) in got.iter().zip(&ramp) {
            let want = if encoded {
                crate::color::srgb_decode(*v)
            } else {
                *v
            };
            assert!((g - want).abs() < 0.02, "{g} for {want}, encoded {encoded}");
        }
    }
}

/// A grey float file reads as three equal channels, linear.
#[test]
fn a_grey_float_file_reads_grey() {
    let ramp: Vec<f32> = (0..40 * 30).map(|i| i as f32 / 1200.0).collect();
    let config = EncodeConfig::default()
        .with_distance(0.05)
        .with_color_encoding(ColorEncoding::srgb_linear());
    let file = encode_image_gray_f32(&ramp, 40, 30, &config).unwrap();
    let got = samples(&file).into_rgb32f();
    for (px, v) in got.pixels().zip(&ramp) {
        assert!(px.0.iter().all(|c| (c - v).abs() < 0.02), "{px:?} for {v}");
    }
}

/// A grey float file under a grey profile opens as the profile's light:
/// its own values out of the curve, and one in XYB, which comes as light
/// already, not through the curve again. Under gamma 1.8, far enough
/// from sRGB's curve to tell the two apart in a lossy file.
#[test]
fn a_grey_float_file_is_under_its_profiles_curve() {
    use super::super::tests::grey_profile;
    const GAMMA: f32 = 461.0 / 256.0;
    let curve = b"curv\0\0\0\0\0\0\0\x01\x01\xcd";
    let (w, h) = (40, 30);
    let light: Vec<f32> = (0..w * h).map(|i| i as f32 / (w * h) as f32).collect();
    let own: Vec<f32> = light.iter().map(|v| v.powf(1.0 / GAMMA)).collect();
    let config = EncodeConfig::default()
        .with_distance(0.05)
        .with_icc_profile(grey_profile(curve, b"XYZ ", "Grey here"));
    let in_ycbcr = config
        .clone()
        .with_coding_transform(jixel::CodingTransform::YCbCr);
    let in_xyb = config.with_color_encoding(ColorEncoding::srgb_linear());
    for (what, samples, config) in [("YCbCr", &own, in_ycbcr), ("XYB", &light, in_xyb)] {
        let file = encode_image_gray_f32(samples, w, h, &config).unwrap();
        let got = read(&file);
        for (px, want) in got.image.data.as_chunks::<3>().0.iter().zip(&light) {
            assert!(
                px.iter().all(|c| (c - want).abs() < 0.01),
                "{what}: {px:?} for {want}"
            );
        }
    }
}

/// A grey under another curve than sRGB's opens as the light it is, and
/// one under sRGB's says so.
#[test]
fn a_greys_curve_is_the_files() {
    let half = vec![128u8; 40 * 30];
    let shown = |color| {
        let config = lossless().with_color_encoding(color);
        let pic = read(&encode_image_gray(&half, 40, 30, &config).unwrap());
        (pic.image.pixel(20, 15)[1], pic.space)
    };
    let (linear, _) = shown(ColorEncoding::srgb_linear());
    assert!((linear - 128.0 / 255.0).abs() < 1e-3, "{linear}");
    let (srgb, space) = shown(ColorEncoding::srgb());
    let want = crate::color::srgb_decode(128.0 / 255.0);
    assert!((srgb - want).abs() < 1e-3, "{srgb}");
    assert_eq!(space, "sRGB");
}

/// A picture past its allowance is refused, by the short time once it is
/// past its rounds and by the long one whatever they are.
#[test]
fn a_picture_past_its_allowance_is_refused() {
    let read = |file: &[u8], allowed| {
        let mut decoder = Decoder::new(Cursor::new(file)).unwrap();
        decoder.allowed = allowed;
        image::DynamicImage::from_decoder(decoder)
    };
    let never = Allowance {
        time: Duration::ZERO,
        ..Allowance::of(1)
    };
    let none = Allowance { rounds: 0, ..never };
    let late = Allowance {
        most: Duration::ZERO,
        ..Allowance::of(1)
    };
    let (w, h) = (600, 300);
    let px = slopes(w, h);
    let whole = encode_image_16bit(&px, w, h, &lossless()).unwrap();
    let lossy = encode_image_16bit(&px, w, h, &EncodeConfig::default()).unwrap();
    for file in [&whole[..], &lossy, &ANIMATED, &PACKED] {
        assert!(read(file, never).is_ok());
        for spent in [none, late] {
            let said = read(file, spent).unwrap_err().to_string();
            assert!(said.contains("too long"), "{said}");
        }
    }
}

/// What a decode is counted at follows the picture's samples, its alpha
/// among them, and the threads there is work for.
#[test]
fn a_decode_is_counted_by_its_samples() {
    let working = |file: &[u8]| Decoder::new(Cursor::new(file)).unwrap().working();
    let threads = rayon::current_num_threads() as u64;
    let counted = |samples: usize| {
        let samples = samples as u64;
        samples * MAKING + threads.min(1 + samples / PART) * THREAD
    };
    let (w, h) = (1000, 700);
    let rgb = encode_image(&vec![90; w * h * 3], w, h, &lossless()).unwrap();
    assert_eq!(working(&rgb), counted(w * h * 3));
    let rgba = encode_image_with_alpha(&vec![90; w * h * 4], w, h, &lossless()).unwrap();
    assert_eq!(working(&rgba), counted(w * h * 4));
    assert_eq!(working(&ANIMATED), counted(3 * 2 * 3));
}

/// A page of one mark many times over, `side` square, in 8 bits: what
/// an encoder writes as a small picture of the mark and a patch for each.
fn marks(side: usize) -> Vec<u8> {
    let mut px = vec![255; side * side * 3];
    let rows = [
        0b0111_0010,
        0b1000_1010,
        0b1011_1110,
        0b1000_1001,
        0b0111_0111,
    ];
    for (y, x) in (0..side * side).map(|i| (i / side, i % side)) {
        // Each a little off the grid, by where it is in it.
        let (row, column) = (y % 13, (x + y / 13 * 5 + x / 11 % 3) % 11);
        if row < rows.len() && column < 8 && rows[row] >> column & 1 == 1 {
            px[(y * side + x) * 3..][..3].fill(0);
        }
    }
    px
}

/// The frames a picture is built on are counted before it is decoded: a
/// patch for each mark of a page, and the small frame they are cut from.
#[test]
fn the_patches_of_a_page_are_counted() {
    let side = 600;
    let px = marks(side);
    for lossless in [true, false] {
        let mut config = EncodeConfig::default().with_lossless(lossless);
        config.patches = true;
        config.progressive = true;
        let file = encode_image(&px, side, side, &config).unwrap();
        let walk = |file: &[u8]| frames::walk(&mut Cursor::new(file), file.len() as u64, 0);
        let frames = walk(&file).unwrap();
        // jxl-oxide's own reading of the same list.
        let image = jxl_oxide::JxlImage::builder().read(&file[..]).unwrap();
        let listed: usize = (0..image.num_loaded_frames())
            .filter_map(|i| image.frame(i)?.try_parse_lf_global::<i32>()?.ok()?.patches)
            .flat_map(|p| p.patches)
            .map(|p| p.patch_targets.len())
            .sum();
        assert!(listed > 500, "{lossless}: {listed}");
        assert_eq!(frames.patches, listed as u64);
        assert_eq!(frames.largest, (side * side * 3) as u64);
        assert!(frames.kept > 0 && frames.kept < frames.largest / 10);
        let decoder = Decoder::new(Cursor::new(&file[..])).unwrap();
        assert_eq!(
            decoder.working(),
            held(&frames, rayon::current_num_threads())
        );
        assert!(held(&frames, 1) > frames.largest * MAKING + frames.patches * PATCH);
        if lossless {
            assert_eq!(samples(&file).to_rgb8().into_raw(), px);
        }
        // The list again, under a limit of one fewer.
        let section = (0..image.num_loaded_frames())
            .filter_map(|i| image.frame(i))
            .find(|f| f.header().flags.patches())
            .and_then(|f| {
                let first = f.toc().iter_bitstream_order().min_by_key(|g| g.kind)?;
                f.data(first.kind)
            })
            .unwrap();
        let most = listed as u64;
        assert_eq!(patches::count(section, 0, most), Some(most));
        assert_eq!(patches::count(section, 0, most - 1), None);
        // And cut short, wherever it is.
        for n in 0..section.len().min(200) {
            let _ = patches::count(&section[..n], 0, most);
        }
    }
}

/// A picture's decode is counted at the picture and what the decoder has
/// beside it, which is what it is judged by.
#[test]
fn a_decode_is_counted_with_what_the_decoder_holds() {
    let (w, h) = (300, 200);
    let file = encode_image(&vec![90; w * h * 3], w, h, &lossless()).unwrap();
    let decoder = Decoder::new(Cursor::new(&file[..])).unwrap();
    let counted = decoder.total_bytes() + decoder.working();
    let reader = image::ImageReader::new(Cursor::new(&file[..]));
    let decoder = crate::picture::picture_decoder(reader).unwrap();
    assert_eq!(decoder.decoding(), counted);
}

/// A codestream in parts is read in the order they are numbered in; one
/// with a part missing or twice is refused.
#[test]
fn a_codestreams_parts_are_put_in_order() {
    let (w, h) = (300, 200);
    let bare = encode_image(&vec![90; w * h * 3], w, h, &lossless()).unwrap();
    let part = |n: u32, body: &[u8]| {
        let size = (12 + body.len() as u32).to_be_bytes();
        [&size[..], b"jxlp", &n.to_be_bytes(), body].concat()
    };
    let last = 1 << 31;
    let (a, b) = bare.split_at(bare.len() / 2);
    let walk = |parts: &[Vec<u8>]| {
        let file = [CONTAINER, &parts.concat()].concat();
        frames::walk(&mut Cursor::new(&file), file.len() as u64, 0).ok()
    };
    let whole = frames::walk(&mut Cursor::new(&bare), bare.len() as u64, 0).unwrap();
    for parts in [
        [part(0, a), part(last | 1, b)],
        [part(last | 1, b), part(0, a)],
    ] {
        assert_eq!(walk(&parts).as_ref(), Some(&whole));
    }
    for parts in [
        [part(0, a), part(1, b)],
        [part(0, a), part(last | 2, b)],
        [part(0, a), part(last, b)],
    ] {
        assert_eq!(walk(&parts), None);
    }
}

/// An alpha is dropped and the colors under it left alone, as a PNG's.
#[test]
fn an_alpha_is_dropped() {
    let px: Vec<u8> = (0..64 * 64)
        .flat_map(|i| [(i % 64) as u8 * 4, (i / 64) as u8 * 4, 90, (i % 256) as u8])
        .collect();
    let file = encode_image_with_alpha(&px, 64, 64, &lossless()).unwrap();
    let want: Vec<u8> = px.chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    assert_eq!(samples(&file).into_rgb8().into_raw(), want);
}

/// PQ and HLG are refused as HDR, and told by the head alone; a file in
/// neither is not.
#[test]
fn pq_and_hlg_are_refused() {
    let dir = crate::testing::Scratch::new("jxl-hdr");
    let px = eights(&slopes(16, 16));
    for (name, color, hdr) in [
        ("pq.jxl", ColorEncoding::bt2020_pq(), true),
        ("hlg.jxl", ColorEncoding::bt2020_hlg(), true),
        (
            "wide.jxl",
            ColorEncoding {
                primaries: Primaries::Bt2020,
                transfer: TransferFunction::Srgb,
                ..ColorEncoding::srgb()
            },
            false,
        ),
    ] {
        let config = EncodeConfig::default().with_color_encoding(color);
        let file = encode_image(&px, 16, 16, &config).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, &file).unwrap();
        assert_eq!(super::super::is_hdr_file(&path), hdr, "{name}");
        if hdr {
            assert!(matches!(refused(&file), Error::Unsupported(_)), "{name}");
        } else {
            read(&file);
        }
    }
}

/// Of an animation, the first frame.
#[test]
fn an_animation_reads_its_first_frame() {
    let decoded = samples(&ANIMATED).into_rgb8();
    assert_eq!(decoded.dimensions(), (3, 2));
    assert!(decoded.pixels().all(|p| p.0 == [200, 10, 20]));
}

/// Metadata under Brotli is read, and the picture is turned once: by the
/// codestream's orientation, where `cjxl` copied the EXIF's, and not by
/// the EXIF's again.
#[test]
fn packed_metadata_is_read_and_turns_nothing_twice() {
    let pic = read(&PACKED);
    assert_eq!(pic.make, "Greycard tests test tests");
    assert_eq!((pic.image.width, pic.image.height), (2, 3));
    let dir = crate::testing::Scratch::new("jxl-packed");
    let path = dir.join("a.jxl");
    std::fs::write(&path, PACKED).unwrap();
    assert_eq!(orientation_path(&path).unwrap(), Orientation::Normal);
    assert_eq!(
        stance_path(&path).unwrap(),
        (Orientation::Normal, Some((2, 3)))
    );
    let probe = probe_path(&path).unwrap();
    assert_eq!(probe.make, "Greycard tests test tests");
    let packet = crate::decode::camera_rating_read(&path).unwrap().packet;
    assert!(packet.unwrap().starts_with(b"<x:xmpmeta"));
}

/// The codestream's orientation turns the picture, once.
#[test]
fn the_codestreams_orientation_turns_the_picture() {
    // Red over blue, one pixel each, in blocks big enough to be sure of.
    let px: Vec<u8> = [[250u8, 0, 0].repeat(16 * 8), [0, 0, 250].repeat(16 * 8)].concat();
    let config = lossless().with_orientation(jixel::Orientation::Rotate90);
    let file = encode_image(&px, 16, 16, &config).unwrap();
    let turned = samples(&file).into_rgb8();
    // A quarter turn clockwise puts the top on the right.
    assert_eq!(turned.get_pixel(15, 8).0, [250, 0, 0]);
    assert_eq!(turned.get_pixel(0, 8).0, [0, 0, 250]);
}

/// A file cut anywhere is an error, and never a panic.
#[test]
fn a_file_cut_short_is_an_error() {
    let (w, h) = (70, 50);
    let px = slopes(w, h);
    for config in [lossless(), EncodeConfig::default()] {
        let file = encode_image_16bit(&px, w, h, &config).unwrap();
        for n in (0..file.len()).step_by(file.len() / 97 + 1) {
            assert!(decode_picture(&file[..n]).is_err(), "{n} of {}", file.len());
        }
    }
}

/// A file with a byte changed is an error or a picture, never a panic.
#[test]
fn a_file_gone_bad_does_not_panic() {
    let (w, h) = (70, 50);
    let mut file = encode_image(&eights(&slopes(w, h)), w, h, &EncodeConfig::default()).unwrap();
    for at in (2..file.len()).step_by(file.len() / 150 + 1) {
        let was = file[at];
        for v in [0, 0xFF, was ^ 0x10] {
            file[at] = v;
            // Its size may be what changed, to one we would not hold.
            if super::super::jxl_size(&file).is_some_and(|(w, h)| w as u64 * h as u64 <= 1 << 22) {
                let _ = decode_picture(&file);
            }
        }
        file[at] = was;
    }
}

/// A header naming more pixels than a picture may have is refused before
/// one is held.
#[test]
fn an_absurd_size_is_refused() {
    // The size header: not a multiple of eight (0), a height's selector
    // (3, 30 bits), the height less one, a ratio of one to one (1).
    let mut bits: Vec<bool> = Vec::new();
    let mut put = |v: u64, n: u32| bits.extend((0..n).map(|i| v >> i & 1 == 1));
    put(0, 1);
    put(3, 2);
    put(65000 - 1, 30);
    put(1, 3);
    put(1, 1); // Every other field at its default.
    let mut file = CODESTREAM.to_vec();
    file.extend(bits.chunks(8).map(|b| {
        b.iter()
            .enumerate()
            .fold(0u8, |v, (i, &on)| v | u8::from(on) << i)
    }));
    file.resize(64, 0);
    let said = refused(&file).to_string();
    assert!(
        said.contains("too large") || said.contains("megapixels"),
        "{said}"
    );
}

/// A box that lies about its length, a walk without end, and Brotli that
/// is not: no metadata, and no more read than there is.
#[test]
fn boxes_that_lie_are_no_metadata() {
    let boxed =
        |kind: &[u8; 4], size: u32, body: &[u8]| [&size.to_be_bytes()[..], kind, body].concat();
    let found = |boxes: &[u8], kind: &[u8; 4]| {
        let file = [CONTAINER, boxes].concat();
        metadata(&mut Plain::new(Cursor::new(&file), file.len() as u64), kind)
    };
    assert_eq!(
        found(&boxed(b"xml ", 11, b"abc"), b"xml "),
        Some(b"abc".to_vec())
    );
    // To the file's end.
    assert_eq!(
        found(&boxed(b"xml ", 0, b"abc"), b"xml "),
        Some(b"abc".to_vec())
    );
    for size in [1, 4, 7, 4000, u32::MAX] {
        assert_eq!(
            found(&boxed(b"xml ", size, b"abc"), b"xml "),
            None,
            "{size}"
        );
    }
    assert_eq!(
        found(&boxed(b"free", 8, b"").repeat(MAX_BOXES + 1), b"xml "),
        None
    );
    assert_eq!(
        found(&boxed(b"brob", 16, b"xml \xff\xff\xff\xff"), b"xml "),
        None
    );
    // Brotli with nothing in it, under the format's window, and under one
    // wider than the format has.
    assert_eq!(
        found(&boxed(b"brob", 13, b"xml \x06"), b"xml "),
        Some(Vec::new())
    );
    assert_eq!(found(&boxed(b"brob", 14, b"xml \x11\xDE"), b"xml "), None);
    // An EXIF whose offset is past it.
    let file = [CONTAINER, &boxed(b"Exif", 14, b"\0\0\0\x09II")].concat();
    assert_eq!(
        exif(&mut Plain::new(Cursor::new(&file), file.len() as u64)),
        None
    );
}
