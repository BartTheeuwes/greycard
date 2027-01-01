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
        [0, 1, 2]
            .map(|i| crate::image::admit(m[i][0] * rgb[0] + m[i][1] * rgb[1] + m[i][2] * rgb[2]))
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
    crate::exif::write_grey8_tiff_tagged(&mut files[1], 64, 64, &eight, Some(&icc), tags).unwrap();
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
        let p =
            MatrixTrc::parse(&profile_with(SRGB_RED, SRGB_GREEN, SRGB_BLUE, "w", extra)).unwrap();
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
fn tiff_head_with(w: u32, h: u32, spp: u16, bits: u16, compression: u32, strip: u32) -> Vec<u8> {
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
    let reader = image::ImageReader::with_format(Cursor::new(&head[..]), image::ImageFormat::Tiff);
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
    let reader = image::ImageReader::with_format(Cursor::new(&file[..]), image::ImageFormat::Tiff);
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
