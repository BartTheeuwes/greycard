use super::*;
use ::rawler::exif::Exif;
use ::rawler::formats::tiff::reader::TiffReader;
use ::rawler::formats::tiff::{GenericTiffReader, IFD, Rational};

fn metadata() -> RawMetadata {
    RawMetadata {
        exif: Exif {
            orientation: Some(8),
            artist: Some(String::new()),
            copyright: None,
            owner_name: Some(String::new()),
            exposure_time: Some(Rational::new(1, 250)),
            fnumber: Some(Rational::new(28, 10)),
            iso_speed_ratings: Some(800),
            date_time_original: Some("2026:09:01 10:20:30".into()),
            modify_date: Some("2026:09:01 10:20:30".into()),
            focal_length: Some(Rational::new(50, 1)),
            lens_model: Some("RF50mm F1.8 STM".into()),
            color_space: Some(1),
            ..Exif::default()
        },
        model: "EOS R6m2".into(),
        make: "Canon".into(),
        lens: None,
        unique_image_id: None,
        rating: None,
    }
}

fn read(bytes: &[u8]) -> (IFD, IFD) {
    let reader = GenericTiffReader::new_with_buffer(bytes, 0, 0, None).unwrap();
    let root = reader.root_ifd().clone();
    let exif = root
        .get_sub_ifd(TiffCommonTag::ExifIFDPointer)
        .expect("an EXIF directory")
        .clone();
    (root, exif)
}

fn text(ifd: &IFD, tag: impl Into<u16>) -> Option<String> {
    ifd.get_entry(tag.into())
        .and_then(|e| e.value.as_string().cloned())
}

/// The body's own names go over the tidied ones, less their padding
/// and nothing else; one the file lacks leaves the tidied one, and a
/// source with neither is as it was.
#[test]
fn an_export_s_make_and_model_are_the_camera_s_own() {
    use crate::raw::CameraTags;
    let named = |make: &str, model: &str| {
        let mut m = metadata();
        name_camera(&mut m, CameraTags::new(make, model).as_ref());
        let (root, _) = read(&payload(&provenance(&m, None)).unwrap());
        let text = |tag| text(&root, tag).unwrap();
        (text(ExifTag::Make), text(ExifTag::Model))
    };
    let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(
        named("RICOH IMAGING COMPANY, LTD.  ", "PENTAX KP\0\0"),
        pair("RICOH IMAGING COMPANY, LTD.", "PENTAX KP")
    );
    assert_eq!(
        named("NIKON CORPORATION", "NIKON ZR"),
        pair("NIKON CORPORATION", "NIKON ZR")
    );
    assert_eq!(named("", "Canon EOS R6m2"), pair("Canon", "Canon EOS R6m2"));
    assert_eq!(named(" ", "\0"), pair("Canon", "EOS R6m2"));
}

#[test]
fn the_source_is_copied_and_the_export_says_what_it_is() {
    let m = metadata();
    let bytes = payload(&Provenance {
        metadata: &m,
        software: "greycard test",
        width: 640,
        height: 480,
        srgb: false,
        written: Some(UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_000)),
        source_name: Some("IMG_0001.CR3"),
        output: None,
        edit: None,
        rights: &NO_RIGHTS,
        focal_length_35mm: None,
    })
    .unwrap();
    let (root, exif) = read(&bytes);
    assert_eq!(
        text(&root, ORIGINAL_RAW_FILE_NAME).as_deref(),
        Some("IMG_0001.CR3")
    );
    // The export's own.
    assert_eq!(
        root.get_entry(ExifTag::Orientation).unwrap().force_u16(0),
        1
    );
    assert_eq!(
        text(&root, ExifTag::Software).as_deref(),
        Some("greycard test")
    );
    assert_eq!(text(&root, ExifTag::Make).as_deref(), Some("Canon"));
    assert_eq!(text(&root, ExifTag::Model).as_deref(), Some("EOS R6m2"));
    assert_eq!(
        text(&root, ExifTag::ModifyDate).as_deref(),
        Some("2027:01:15 08:00:00")
    );
    assert!(
        root.get_entry(ExifTag::Artist).is_none(),
        "a blank artist is left out"
    );
    assert!(root.get_entry(ExifTag::Copyright).is_none());
    assert!(exif.get_entry(ExifTag::OwnerName).is_none());
    assert_eq!(exif.get_entry(PIXEL_X_DIMENSION).unwrap().force_u32(0), 640);
    assert_eq!(exif.get_entry(PIXEL_Y_DIMENSION).unwrap().force_u32(0), 480);
    assert_eq!(
        exif.get_entry(ExifTag::ColorSpace).unwrap().force_u16(0),
        0xFFFF
    );
    assert_eq!(text(&exif, ExifTag::OffsetTime).as_deref(), Some("+00:00"));
    // The source's.
    assert_eq!(
        text(&exif, ExifTag::DateTimeOriginal).as_deref(),
        Some("2026:09:01 10:20:30")
    );
    assert_eq!(
        text(&exif, ExifTag::LensModel).as_deref(),
        Some("RF50mm F1.8 STM")
    );
    assert_eq!(
        exif.get_entry(ExifTag::ISOSpeedRatings)
            .unwrap()
            .force_u16(0),
        800
    );
    match &exif.get_entry(ExifTag::FNumber).unwrap().value {
        Value::Rational(r) => assert_eq!((r[0].n, r[0].d), (28, 10)),
        other => panic!("{other:?}"),
    }
    match &exif.get_entry(ExifTag::ExposureTime).unwrap().value {
        Value::Rational(r) => assert_eq!((r[0].n, r[0].d), (1, 250)),
        other => panic!("{other:?}"),
    }
}

/// A source that names no lens is given the lens named: in the
/// payload (a JPEG's, a PNG's, a WebP's) and in a TIFF, `LensModel`
/// and `LensMake`. A source's own is never written over.
#[test]
fn the_lens_named_goes_where_the_source_names_none() {
    let fa = LensName {
        make: Some("Pentax".into()),
        model: "smc PENTAX-FA 35mm F2 AL".into(),
    };
    let provenance = |m| Provenance {
        metadata: m,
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
    let lens_of = |exif: &IFD| {
        (
            text(exif, ExifTag::LensMake),
            text(exif, ExifTag::LensModel),
        )
    };
    let mut none = metadata();
    none.exif.lens_model = None;
    name_lens(&mut none, &fa);
    let named = (
        Some("Pentax".into()),
        Some("smc PENTAX-FA 35mm F2 AL".into()),
    );
    let (_, exif) = read(&payload(&provenance(&none)).unwrap());
    assert_eq!(lens_of(&exif), named);
    let mut tiff = Cursor::new(Vec::new());
    write_rgb16_tiff(&mut tiff, 2, 1, &[0; 6], None, Some(&provenance(&none))).unwrap();
    let (_, exif) = read(&tiff.into_inner());
    assert_eq!(lens_of(&exif), named);

    // The source's lens stands, and its blank maker is not filled
    // from another lens's.
    let mut own = metadata();
    name_lens(&mut own, &fa);
    let (_, exif) = read(&payload(&provenance(&own)).unwrap());
    assert_eq!(lens_of(&exif), (None, Some("RF50mm F1.8 STM".into())));
    // A blank tag is no lens, and a blank name names none.
    let mut blank = metadata();
    blank.exif.lens_model = Some("  ".into());
    blank.exif.lens_make = Some("Sigma".into());
    name_lens(&mut blank, &fa);
    assert_eq!(
        (
            blank.exif.lens_make.as_deref(),
            blank.exif.lens_model.as_deref()
        ),
        (Some("Sigma"), Some("smc PENTAX-FA 35mm F2 AL"))
    );
    let mut unnamed = metadata();
    unnamed.exif.lens_model = None;
    name_lens(
        &mut unnamed,
        &LensName {
            make: Some("Pentax".into()),
            model: " ".into(),
        },
    );
    assert_eq!(
        (unnamed.exif.lens_make, unnamed.exif.lens_model),
        (None, None)
    );
}

/// The lens specification a file carries names its lens as exiftool
/// prints `LensInfo`, in a zoom's range or a prime's one length, and
/// goes into an export as `LensModel` where the source has none.
#[test]
fn the_lens_specification_names_a_lens_the_source_does_not() {
    let spec = |v: [(u32, u32); 4]| v.map(|(n, d)| Rational::new(n, d));
    let zoom = spec([(94, 10), (257, 10), (18, 10), (28, 10)]);
    let prime = spec([(183, 10), (183, 10), (28, 10), (28, 10)]);
    assert_eq!(
        lens_from_spec(&zoom).as_deref(),
        Some("9.4-25.7mm f/1.8-2.8")
    );
    assert_eq!(lens_from_spec(&prime).as_deref(), Some("18.3mm f/2.8"));
    let whole = spec([(24, 1), (70, 1), (28, 10), (28, 10)]);
    assert_eq!(lens_from_spec(&whole).as_deref(), Some("24-70mm f/2.8"));

    let mut m = metadata();
    m.exif.lens_model = None;
    m.exif.lens_spec = Some(zoom);
    name_lens_from_spec(&mut m);
    let (_, exif) = read(
        &payload(&Provenance {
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
        })
        .unwrap(),
    );
    assert_eq!(
        text(&exif, ExifTag::LensModel).as_deref(),
        Some("9.4-25.7mm f/1.8-2.8")
    );
    assert_eq!(text(&exif, ExifTag::LensMake), None, "no maker is made up");
}

/// A name the file states, or one named before, stands over the
/// specification; a blank one does not.
#[test]
fn a_lens_the_source_names_wins_over_its_specification() {
    let zoom = [(94, 10), (257, 10), (18, 10), (28, 10)].map(|(n, d)| Rational::new(n, d));
    let mut own = metadata();
    own.exif.lens_spec = Some(zoom);
    name_lens_from_spec(&mut own);
    assert_eq!(own.exif.lens_model.as_deref(), Some("RF50mm F1.8 STM"));

    let mut blank = metadata();
    blank.exif.lens_model = Some("  ".into());
    blank.exif.lens_spec = Some(zoom);
    name_lens_from_spec(&mut blank);
    assert_eq!(
        blank.exif.lens_model.as_deref(),
        Some("9.4-25.7mm f/1.8-2.8")
    );

    let mut named = metadata();
    named.exif.lens_model = None;
    named.exif.lens_spec = Some(zoom);
    name_lens(
        &mut named,
        &LensName {
            make: None,
            model: "Found 35mm".into(),
        },
    );
    name_lens_from_spec(&mut named);
    assert_eq!(named.exif.lens_model.as_deref(), Some("Found 35mm"));
}

/// A zero or unknown (0/0) value, which an adapted manual lens
/// writes, names nothing, nor does one that would print as 0, nor
/// no specification.
#[test]
fn a_specification_with_a_zero_or_unknown_value_names_nothing() {
    let good = [(94, 10), (257, 10), (18, 10), (28, 10)];
    for at in 0..4 {
        for bad in [(0, 1), (0, 0), (5, 0), (1, 100_000), (4, 100_000)] {
            let mut v = good;
            v[at] = bad;
            let mut m = metadata();
            m.exif.lens_model = None;
            m.exif.lens_spec = Some(v.map(|(n, d)| Rational::new(n, d)));
            name_lens_from_spec(&mut m);
            assert_eq!(m.exif.lens_model, None, "value {at} is {bad:?}");
        }
    }
    let mut none = metadata();
    none.exif.lens_model = None;
    none.exif.lens_spec = None;
    name_lens_from_spec(&mut none);
    assert_eq!(none.exif.lens_model, None);
}

#[test]
fn srgb_is_said_and_no_time_leaves_the_date_out() {
    let m = metadata();
    let bytes = payload(&Provenance {
        metadata: &m,
        software: "greycard test",
        width: 1,
        height: 1,
        srgb: true,
        written: None,
        source_name: None,
        output: None,
        edit: None,
        rights: &NO_RIGHTS,
        focal_length_35mm: None,
    })
    .unwrap();
    let (root, exif) = read(&bytes);
    assert!(root.get_entry(ORIGINAL_RAW_FILE_NAME).is_none());
    assert_eq!(exif.get_entry(ExifTag::ColorSpace).unwrap().force_u16(0), 1);
    assert!(root.get_entry(ExifTag::ModifyDate).is_none());
    assert!(exif.get_entry(ExifTag::OffsetTime).is_none());
}

#[test]
fn a_tiff_keeps_its_bits_and_its_tags() {
    let (w, h) = (37u32, 300u32);
    let data: Vec<u16> = (0..w * h * 3)
        .map(|i| (i.wrapping_mul(2654435761) >> 8) as u16)
        .collect();
    let m = metadata();
    let icc = b"not really a profile".to_vec();
    let mut file = Cursor::new(Vec::new());
    write_rgb16_tiff(
        &mut file,
        w,
        h,
        &data,
        Some(&icc),
        Some(&Provenance {
            metadata: &m,
            software: "greycard test",
            width: w,
            height: h,
            srgb: true,
            written: None,
            source_name: Some("a.dng"),
            output: Some("TIFF 16-bit, Rec.2020"),
            edit: Some("{\"version\": 2}"),
            rights: &NO_RIGHTS,
            focal_length_35mm: None,
        }),
    )
    .unwrap();
    let bytes = file.into_inner();
    // The XMP is in, and the image crate reads it back.
    use image::ImageDecoder;
    let xmp = image::ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .unwrap()
        .into_decoder()
        .unwrap()
        .xmp_metadata()
        .unwrap()
        .expect("an XMP packet");
    let xmp = String::from_utf8(xmp).unwrap();
    assert!(
        xmp.contains("<greycard:Source>a.dng</greycard:Source>"),
        "{xmp}"
    );
    assert!(xmp.contains("<greycard:Edit>{\"version\": 2}</greycard:Edit>"));
    // The image crate reads it back, sample for sample.
    let back = image::load_from_memory(&bytes).unwrap().into_rgb16();
    assert_eq!((back.width(), back.height()), (w, h));
    assert_eq!(back.as_raw(), &data);
    let (root, exif) = read(&bytes);
    match &root.get_entry(ExifTag::IccProfile).unwrap().value {
        Value::Undefined(v) => assert_eq!(v, &icc),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        root.get_entry(ExifTag::Orientation).unwrap().force_u16(0),
        1
    );
    assert_eq!(
        text(&exif, ExifTag::LensModel).as_deref(),
        Some("RF50mm F1.8 STM")
    );
    // More than one strip, since the height asks for it.
    assert!(root.get_entry(TiffCommonTag::StripOffsets).unwrap().count() > 1);
    // The wrong number of samples is refused.
    assert!(write_rgb16_tiff(Cursor::new(Vec::new()), w, h, &data[1..], None, None).is_err());
}

/// An 8-bit TIFF is the 16-bit one's file, tag for tag and value for
/// value, but for its BitsPerSample and its strips' places and
/// sizes; its samples read back as written, in RGB and in grey.
#[test]
fn an_8_bit_tiff_is_the_16_bit_one_but_for_its_samples() {
    let (w, h) = (37u32, 300u32);
    let m = metadata();
    let icc = b"not really a profile".to_vec();
    let rights = Rights {
        author: Some("A. Author".into()),
        copyright: Some("(c) A. Author".into()),
        caption: Some("A caption".into()),
        city: Some("A city".into()),
        ..Rights::default()
    };
    let provenance = Provenance {
        metadata: &m,
        software: "greycard test",
        width: w,
        height: h,
        srgb: false,
        written: None,
        source_name: Some("a.dng"),
        output: Some("TIFF, ProPhoto RGB"),
        edit: Some("{\"version\": 2}"),
        rights: &rights,
        focal_length_35mm: None,
    };
    let tags = Tags::Provenance(&provenance);
    // Offsets differ with the strips' sizes, and so where each value
    // lies; the tags and their values must not.
    let placed = [
        u16::from(TiffCommonTag::BitsPerSample),
        TiffCommonTag::StripOffsets.into(),
        TiffCommonTag::StripByteCounts.into(),
        TiffCommonTag::ExifIFDPointer.into(),
        ExifTag::GPSInfo.into(),
    ];
    let kept = |ifd: &IFD| -> Vec<(u16, Value)> {
        ifd.entries()
            .values()
            .filter(|e| !placed.contains(&e.tag))
            .map(|e| (e.tag, e.value.clone()))
            .collect()
    };
    for channels in [3usize, 1] {
        let n = (w * h) as usize * channels;
        let eight: Vec<u8> = (0..n)
            .map(|i| (i.wrapping_mul(2654435761) >> 8) as u8)
            .collect();
        let sixteen: Vec<u16> = eight.iter().map(|&v| u16::from(v) * 257).collect();
        let (mut a, mut b) = (Cursor::new(Vec::new()), Cursor::new(Vec::new()));
        if channels == 3 {
            write_rgb8_tiff_tagged(&mut a, w, h, &eight, Some(&icc), tags).unwrap();
            write_rgb16_tiff_tagged(&mut b, w, h, &sixteen, Some(&icc), tags).unwrap();
        } else {
            write_grey8_tiff_tagged(&mut a, w, h, &eight, Some(&icc), tags).unwrap();
            write_grey16_tiff_tagged(&mut b, w, h, &sixteen, Some(&icc), tags).unwrap();
        }
        let (a, b) = (a.into_inner(), b.into_inner());
        let back = image::load_from_memory(&a).unwrap();
        assert_eq!(back.color().bits_per_pixel(), 8 * channels as u16);
        assert_eq!(back.as_bytes(), &eight[..], "{channels} channels");
        let ((root8, exif8), (root16, exif16)) = (read(&a), read(&b));
        assert_eq!(kept(&root8), kept(&root16), "{channels} channels");
        assert_eq!(kept(&exif8), kept(&exif16), "{channels} channels");
        let bits = root8.get_entry(TiffCommonTag::BitsPerSample).unwrap();
        assert_eq!(bits.count() as usize, channels);
        assert!((0..channels).all(|i| bits.force_u16(i) == 8));
        for tag in [TiffCommonTag::Compression, TiffCommonTag::Predictor] {
            assert!(root8.get_entry(tag).is_some(), "{tag:?}");
        }
        // As many strips as the 16-bit file's, so as many rows to one.
        let strips = |root: &IFD| root.get_entry(TiffCommonTag::StripOffsets).unwrap().count();
        assert_eq!(strips(&root8), strips(&root16));
        assert!(strips(&root8) > 1);
    }
    assert!(write_rgb8_tiff_tagged(Cursor::new(Vec::new()), w, h, &[0; 3], None, tags).is_err());
}

/// A grey TIFF is one channel, read back sample for sample with its
/// profile and its tags.
#[test]
fn a_grey_tiff_is_one_channel() {
    let (w, h) = (37u32, 300u32);
    let data: Vec<u16> = (0..w * h)
        .map(|i| (i.wrapping_mul(2654435761) >> 8) as u16)
        .collect();
    let m = metadata();
    let icc = b"not really a profile".to_vec();
    let mut file = Cursor::new(Vec::new());
    let provenance = Provenance {
        metadata: &m,
        software: "greycard test",
        width: w,
        height: h,
        srgb: false,
        written: None,
        source_name: Some("a.dng"),
        output: None,
        edit: None,
        rights: &NO_RIGHTS,
        focal_length_35mm: None,
    };
    let tags = Tags::Provenance(&provenance);
    write_grey16_tiff_tagged(&mut file, w, h, &data, Some(&icc), tags).unwrap();
    let bytes = file.into_inner();
    match image::load_from_memory(&bytes).unwrap() {
        image::DynamicImage::ImageLuma16(back) => {
            assert_eq!((back.width(), back.height()), (w, h));
            assert_eq!(back.as_raw(), &data);
        }
        other => panic!("{:?}", other.color()),
    }
    let (root, exif) = read(&bytes);
    let bits = root.get_entry(TiffCommonTag::BitsPerSample).unwrap();
    assert_eq!((bits.count(), bits.force_u16(0)), (1, 16));
    let kind = root.get_entry(TiffCommonTag::PhotometricInt).unwrap();
    assert_eq!(kind.force_u16(0), 1);
    match &root.get_entry(ExifTag::IccProfile).unwrap().value {
        Value::Undefined(v) => assert_eq!(v, &icc),
        other => panic!("{other:?}"),
    }
    assert!(text(&exif, ExifTag::LensModel).is_some());
    let short = Cursor::new(Vec::new());
    assert!(write_grey16_tiff_tagged(short, w, h, &data[1..], None, Tags::Nothing).is_err());
}

#[test]
fn the_predictor_differences_along_the_row_by_channel() {
    let row = [10u16, 20, 30, 11, 25, 28, 9, 26, 65535];
    let two_rows: Vec<u16> = row.iter().chain(row.iter()).copied().collect();
    let d = horizontal_differences(&two_rows, row.len(), 3);
    let want = [10u16, 20, 30, 1, 5, 65534, 65534, 1, 65507];
    assert_eq!(&d[..9], &want);
    assert_eq!(&d[9..], &want, "each row starts afresh");
}

fn provenance<'a>(m: &'a RawMetadata, edit: Option<&'a str>) -> Provenance<'a> {
    Provenance {
        metadata: m,
        software: "greycard test",
        width: 4,
        height: 3,
        srgb: true,
        written: Some(UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_000)),
        source_name: Some("Tom & Jerry <1>.CR3"),
        output: Some("JPEG quality 88"),
        edit,
        rights: &NO_RIGHTS,
        focal_length_35mm: None,
    }
}

#[test]
fn the_packet_says_what_it_should_and_escapes_what_it_must() {
    let m = metadata();
    let p = xmp(&provenance(&m, Some("{\"a\": \"<b>\"}")), None);
    assert!(p.starts_with("<?xpacket begin=\"\u{feff}\""));
    assert!(p.contains("<xmp:CreatorTool>greycard test</xmp:CreatorTool>"));
    assert!(
        p.contains("<xmp:ModifyDate>2027-01-15T08:00:00Z</xmp:ModifyDate>"),
        "{p}"
    );
    assert!(p.contains("<greycard:Source>Tom &amp; Jerry &lt;1&gt;.CR3</greycard:Source>"));
    assert!(p.contains("<greycard:Edit>{\"a\": \"&lt;b&gt;\"}</greycard:Edit>"));
    assert!(p.contains(&format!("xmlns:greycard=\"{NAMESPACE}\"")));
    // Too long for the limit: the edit goes, and the packet says so.
    let long = "x".repeat(1000);
    let short = xmp(&provenance(&m, Some(&long)), Some(800));
    assert!(!short.contains("<greycard:Edit>") && short.contains("<greycard:Note>"));
    assert!(short.len() <= 800, "{}", short.len());
    assert!(xmp(&provenance(&m, Some(&long)), Some(4000)).contains("<greycard:Edit>"));
}

/// A packet as long as a JPEG's segment holds is written, the
/// segment's length at its largest; one a byte longer is left out,
/// and the picture comes back as it went in.
#[test]
fn a_packet_too_long_for_a_jpeg_is_left_out() {
    use image::codecs::jpeg::JpegEncoder;
    use image::{ExtendedColorType, ImageEncoder};
    let mut jpeg = Vec::new();
    JpegEncoder::new(&mut jpeg)
        .write_image(&[128; 4 * 3 * 3], 4, 3, ExtendedColorType::Rgb8)
        .unwrap();
    let full = with_packet(jpeg.clone(), |_| "x".repeat(JPEG_PACKET_LIMIT));
    assert_eq!(full.len(), jpeg.len() + 2 + 65_535);
    let header = full
        .windows(XMP_HEADER.len())
        .position(|w| w == XMP_HEADER)
        .expect("the packet is in");
    assert_eq!(full[header - 4..header], [0xFF, 0xE1, 0xFF, 0xFF]);
    let over = with_packet(jpeg.clone(), |_| "x".repeat(JPEG_PACKET_LIMIT + 1));
    assert!(over == jpeg, "{} bytes, not {}", over.len(), jpeg.len());
}

/// The packet goes into a JPEG and a PNG the image crate wrote, and
/// the image crate reads it back with the EXIF and the pixels intact.
#[test]
fn a_jpeg_and_a_png_take_the_packet() {
    use image::codecs::{jpeg::JpegEncoder, png::PngEncoder};
    use image::{ExtendedColorType, ImageDecoder, ImageEncoder};
    let m = metadata();
    let pv = provenance(&m, Some("{\"version\": 2}"));
    let exif = payload(&pv).unwrap();
    let px: Vec<u8> = (0..4 * 3 * 3).map(|i| (i * 7) as u8).collect();
    let mut jpeg = Vec::new();
    {
        let mut enc = JpegEncoder::new_with_quality(&mut jpeg, 95);
        enc.set_icc_profile(vec![1, 2, 3, 4]).unwrap();
        enc.set_exif_metadata(exif.clone()).unwrap();
        enc.write_image(&px, 4, 3, ExtendedColorType::Rgb8).unwrap();
    }
    let mut png = Vec::new();
    {
        let mut enc = PngEncoder::new(&mut png);
        enc.set_exif_metadata(exif).unwrap();
        enc.write_image(&px, 4, 3, ExtendedColorType::Rgb8).unwrap();
    }
    for (name, bytes) in [("jpeg", with_xmp(jpeg, &pv)), ("png", with_xmp(png, &pv))] {
        let mut dec = image::ImageReader::new(Cursor::new(&bytes))
            .with_guessed_format()
            .unwrap()
            .into_decoder()
            .unwrap();
        let xmp = String::from_utf8(dec.xmp_metadata().unwrap().expect(name)).unwrap();
        assert!(
            xmp.contains("<greycard:Edit>{\"version\": 2}</greycard:Edit>"),
            "{name}"
        );
        let exif = dec.exif_metadata().unwrap().expect("the EXIF stays");
        let (root, _) = read(&exif);
        assert_eq!(text(&root, ExifTag::Make).as_deref(), Some("Canon"));
        let back = image::DynamicImage::from_decoder(dec).unwrap().to_rgb8();
        assert_eq!((back.width(), back.height()), (4, 3), "{name}");
        if name == "png" {
            assert_eq!(back.as_raw(), &px);
        }
    }
    // Something else is left alone.
    assert_eq!(with_xmp(vec![1, 2, 3], &pv), vec![1, 2, 3]);
    assert_eq!(crc32(b"IEND"), 0xAE42_6082);
}

#[test]
fn dates() {
    assert_eq!(date_time(0), "1970:01:01 00:00:00");
    assert_eq!(date_time(951_782_400), "2000:02:29 00:00:00");
    assert_eq!(date_time(951_782_400 + 86_399), "2000:02:29 23:59:59");
    assert_eq!(date_time(1_757_808_000), "2025:09:14 00:00:00");
    assert_eq!(civil_from_days(-1), (1969, 12, 31));
}

#[test]
fn a_capture_time_reads_in_every_spelling_and_moves_by_seconds() {
    // EXIF's, the index's and ISO 8601's spellings are one time.
    let exif = seconds_of("2026:09:01 10:20:30").unwrap();
    assert_eq!(seconds_of("2026-09-01 10:20:30"), Some(exif));
    assert_eq!(seconds_of("2026-09-01T10:20:30"), Some(exif));
    assert_eq!(seconds_of("2026-09-01T10:20:30.45+02:00"), Some(exif));
    assert_eq!(date_time_at(exif), "2026:09:01 10:20:30");
    assert_eq!(
        seconds_of("2026-09-01"),
        Some(exif - 10 * 3600 - 20 * 60 - 30)
    );
    // Round trips across the calendar, either side of the epoch.
    for secs in [0, -1, 951_782_400, 4_102_444_799, -2_208_988_800] {
        assert_eq!(seconds_of(&date_time_at(secs)), Some(secs), "{secs}");
    }
    // Five minutes on, across midnight and a leap day, and back
    // across a new year.
    assert_eq!(
        shifted("2024:02:28 23:58:00", 300).as_deref(),
        Some("2024:02:29 00:03:00")
    );
    assert_eq!(
        shifted("2026-01-01 00:02:00", -300).as_deref(),
        Some("2025:12:31 23:57:00")
    );
    // A clock that wrote nothing, or nonsense, is no date.
    for bad in [
        "",
        "    :  :     :  :  ",
        "0000:00:00 00:00:00",
        "2026:13:01 00:00:00",
        "2026:09:01 25:00:00",
        "2026:09:01 10:20",
        "2026/09/01 10:20:30",
        // No such day, and one of each separator.
        "2026-02-30 10:00:00",
        "2026-02-29",
        "2026-04-31",
        "2026:09-01 10:20:30",
        "2026-09:01",
    ] {
        assert_eq!(seconds_of(bad), None, "{bad:?}");
    }
    // A leap year's last of February is a day.
    assert!(seconds_of("2024-02-29 12:00:00").is_some());
    assert!(seconds_of("2000:02:29 12:00:00").is_some());
    assert_eq!(seconds_of("1900:02:29 12:00:00"), None);
    assert_eq!(iso_8601("2026:09:01 10:20:30"), "2026-09-01T10:20:30");
    assert_eq!(iso_8601("2026-09-01"), "2026-09-01");
}

#[test]
fn a_shifted_export_carries_the_corrected_capture_time() {
    let mut m = metadata();
    m.exif.create_date = Some("2026:09:01 10:20:30".into());
    let moved = with_capture_shifted(&m, 5 * 60);
    let bytes = payload(&Provenance {
        metadata: &moved,
        software: "greycard test",
        width: 1,
        height: 1,
        srgb: true,
        written: None,
        source_name: None,
        output: None,
        edit: None,
        rights: &NO_RIGHTS,
        focal_length_35mm: None,
    })
    .unwrap();
    let (_, exif) = read(&bytes);
    assert_eq!(
        text(&exif, ExifTag::DateTimeOriginal).as_deref(),
        Some("2026:09:01 10:25:30")
    );
    assert_eq!(
        text(&exif, ExifTag::CreateDate).as_deref(),
        Some("2026:09:01 10:25:30")
    );
    // No shift is the source as it was, and a missing date stays
    // missing.
    assert_eq!(with_capture_shifted(&m, 0), m);
    m.exif.create_date = None;
    assert_eq!(with_capture_shifted(&m, 60).exif.create_date, None);
}

/// A place written as a GPS directory reads back as itself to well
/// under a millionth of a degree, on every side of the globe, with
/// and without an altitude.
#[test]
fn a_place_reads_back_from_its_gps_directory() {
    for place in [
        at(50.829612, -0.857104, Some(3.2)),
        at(-33.856784, 151.215297, Some(-12.5)),
        at(90.0, -180.0, None),
        at(-0.000001, 0.000001, Some(0.0)),
    ] {
        let dir = gps_directory(place);
        assert_eq!(dir.gps_map_datum.as_deref(), Some("WGS-84"));
        let back = super::gps_of(&dir).unwrap();
        assert!(
            (back.latitude() - place.latitude()).abs() < 2e-7,
            "{place:?} {back:?}"
        );
        assert!(
            (back.longitude() - place.longitude()).abs() < 2e-7,
            "{place:?} {back:?}"
        );
        assert_eq!(back.altitude(), place.altitude(), "{place:?}");
    }
    let dir = gps_directory(at(-33.5, -70.25, Some(-1.0)));
    assert_eq!(dir.gps_latitude_ref.as_deref(), Some("S"));
    assert_eq!(dir.gps_longitude_ref.as_deref(), Some("W"));
    assert_eq!(dir.gps_altitude_ref, Some(1));
}

/// What a camera writes with no fix is no place: a void status, a
/// latitude with no longitude, 0,0 exactly, or an angle off the
/// globe. A ref in lower case is read, and none is north or east.
#[test]
fn a_gps_directory_without_a_fix_is_no_place() {
    let fix = gps_directory(at(10.0, 20.0, None));
    let void = ::rawler::exif::ExifGPS {
        gps_status: Some("V".into()),
        ..fix.clone()
    };
    assert_eq!(super::gps_of(&void), None);
    assert!(
        super::gps_of(&::rawler::exif::ExifGPS {
            gps_status: Some("A".into()),
            ..fix.clone()
        })
        .is_some()
    );
    let half = ::rawler::exif::ExifGPS {
        gps_longitude: None,
        ..fix.clone()
    };
    assert_eq!(super::gps_of(&half), None);
    assert_eq!(super::gps_of(&gps_directory(at(0.0, 0.0, Some(5.0)))), None);
    assert_eq!(super::gps_of(&::rawler::exif::ExifGPS::default()), None);
    let off = ::rawler::exif::ExifGPS {
        gps_longitude: Some([
            Rational::new(200, 1),
            Rational::new(0, 1),
            Rational::new(0, 1),
        ]),
        ..fix.clone()
    };
    assert_eq!(super::gps_of(&off), None);
    let unsided = ::rawler::exif::ExifGPS {
        gps_latitude_ref: None,
        gps_longitude_ref: Some("w".into()),
        ..fix
    };
    let p = super::gps_of(&unsided).unwrap();
    assert_eq!((p.latitude(), p.longitude()), (10.0, -20.0));
}

/// Text given for a right: trimmed, its control characters spaces,
/// cut on a character at the cap, and nothing for blank.
#[test]
fn a_statement_is_read_as_written_text() {
    assert_eq!(statement("  Jo Doe \n").as_deref(), Some("Jo Doe"));
    assert_eq!(statement("a\tb\0c").as_deref(), Some("a b c"));
    assert_eq!(
        statement("© Jo\u{FFFE}Doe\u{FFFF}\u{1}").as_deref(),
        Some("© Jo Doe")
    );
    assert_eq!(statement(""), None);
    assert_eq!(statement(" \n\t "), None);
    // Two-byte characters across the cap: cut before the one that
    // would straddle it.
    let long = "é".repeat(STATEMENT_MAX);
    let cut = statement(&long).unwrap();
    assert_eq!(cut.len(), STATEMENT_MAX);
    assert!(cut.chars().all(|c| c == 'é'));
    let odd = format!("x{long}");
    assert_eq!(statement(&odd).unwrap().len(), STATEMENT_MAX - 1);
    // A list of no names is no author; a notice is a notice.
    assert_eq!(Rights::new(" ; ;", ";").author, None);
    assert_eq!(Rights::new(" ; ;", ";").copyright.as_deref(), Some(";"));
    assert!(Rights::new("", " ").is_empty());
}

/// Text with characters XML 1.0 has no place for, in the rights and
/// in the source's name, still makes a packet a strict reader parses,
/// each of them a space; ordinary text is escaped as it always was.
#[test]
fn a_packet_of_text_xml_refuses_still_parses() {
    let m = metadata();
    let odd = "Jo\u{FFFE}Doe\u{FFFF} & <co>\u{1}\u{1F}";
    let r = Rights::new(odd, odd);
    let p = Provenance {
        source_name: Some("IMG\u{FFFF}\u{2}_0001.CR3"),
        rights: &r,
        ..provenance(&m, Some("{\"a\": \"\u{FFFE}\"}"))
    };
    for packet in [xmp(&p, None), rights_xmp(&r).unwrap()] {
        let doc = roxmltree::Document::parse(&packet).unwrap_or_else(|e| panic!("{e}: {packet}"));
        let text: Vec<&str> = doc
            .descendants()
            .filter(|n| n.has_tag_name("li"))
            .filter_map(|n| n.text())
            .collect();
        assert!(text.contains(&"Jo Doe  & <co>"), "{text:?}");
    }
    let packet = xmp(&p, None);
    assert!(packet.contains("<greycard:Source>IMG  _0001.CR3</greycard:Source>"));
    assert_eq!(escape("Tom & Jerry\té\n"), "Tom &amp; Jerry\té\n");
}

fn rights() -> Rights {
    Rights::new(
        "Zoë Ångström; Jo Doe",
        "© 2026 Zoë Ångström & co <all rights>",
    )
}

/// Said, the user's author and copyright replace the camera's in the
/// EXIF and are the XMP's `dc:creator` and `dc:rights`; unsaid, the
/// camera's stand and the packet is as it was.
#[test]
fn the_users_rights_go_over_the_cameras() {
    let mut m = metadata();
    m.exif.artist = Some("Camera Owner".into());
    m.exif.copyright = Some("camera notice".into());
    let r = rights();
    let mine = Provenance {
        rights: &r,
        ..provenance(&m, None)
    };
    let (root, _) = read(&payload(&mine).unwrap());
    assert_eq!(
        text(&root, ExifTag::Artist).as_deref(),
        Some("Zoë Ångström; Jo Doe")
    );
    assert_eq!(
        text(&root, ExifTag::Copyright).as_deref(),
        Some("© 2026 Zoë Ångström & co <all rights>")
    );
    let p = xmp(&mine, None);
    assert!(p.contains(&format!("xmlns:dc=\"{DC}\"")), "{p}");
    assert!(p.contains(
        "<dc:creator>\n    <rdf:Seq>\n     <rdf:li>Zoë Ångström</rdf:li>\n     <rdf:li>Jo Doe</rdf:li>\n    </rdf:Seq>\n   </dc:creator>"
    ));
    assert!(p.contains(
        "<rdf:li xml:lang=\"x-default\">© 2026 Zoë Ångström &amp; co &lt;all rights&gt;</rdf:li>"
    ));

    // The author alone: the camera's notice stands in the EXIF, and
    // the XMP says only what the user did.
    let author = Rights::new("Jo Doe", "");
    let (root, _) = read(
        &payload(&Provenance {
            rights: &author,
            ..provenance(&m, None)
        })
        .unwrap(),
    );
    assert_eq!(text(&root, ExifTag::Artist).as_deref(), Some("Jo Doe"));
    assert_eq!(
        text(&root, ExifTag::Copyright).as_deref(),
        Some("camera notice")
    );

    // Nothing said: the camera's, and no `dc:` in the packet.
    let theirs = provenance(&m, None);
    let (root, _) = read(&payload(&theirs).unwrap());
    assert_eq!(
        text(&root, ExifTag::Artist).as_deref(),
        Some("Camera Owner")
    );
    assert_eq!(
        text(&root, ExifTag::Copyright).as_deref(),
        Some("camera notice")
    );
    assert!(!xmp(&theirs, None).contains("dc"));
}

/// The place an export's GPS directory gives, read as an index reads
/// a file's.
fn gps_in(root: &IFD) -> Option<Position> {
    ::rawler::exif::Exif::new(root)
        .ok()?
        .gps
        .as_ref()
        .and_then(super::gps_of)
}

fn near(a: Option<Position>, b: Position) -> bool {
    a.is_some_and(|a| {
        (a.latitude() - b.latitude()).abs() < 2e-7
            && (a.longitude() - b.longitude()).abs() < 2e-7
            && a.altitude() == b.altitude()
    })
}

/// A position the tests know is on the globe.
fn at(lat: f64, lon: f64, alt: Option<f64>) -> Position {
    Position::new(lat, lon, alt).unwrap()
}

/// The test metadata with a camera's GPS directory at `camera`.
fn metadata_at(camera: Position) -> RawMetadata {
    let mut m = metadata();
    m.exif.gps = Some(gps_directory(camera));
    m
}

/// A position the user set goes into the export's GPS directory over
/// the camera's, from the source's tags and from the rights alone;
/// unset, the camera's stands. It is the EXIF's alone: no packet is
/// made for it.
#[test]
fn a_position_set_is_written_over_the_cameras_gps() {
    let camera = at(10.0, 20.0, None);
    let ours = at(50.829612, -0.857104, Some(3.2));
    let m = metadata_at(camera);
    let placed = Rights::default().with_position(Some(ours));
    let (root, _) = read(
        &payload(&Provenance {
            rights: &placed,
            ..provenance(&m, None)
        })
        .unwrap(),
    );
    assert!(near(gps_in(&root), ours), "{:?}", gps_in(&root));
    let (root, _) = read(&payload(&provenance(&m, None)).unwrap());
    assert!(near(gps_in(&root), camera), "the camera's stands");

    let bytes = rights_payload(&placed).unwrap().expect("a payload");
    let reader = GenericTiffReader::new_with_buffer(&bytes, 0, 0, None).unwrap();
    assert!(near(gps_in(reader.root_ifd()), ours));
    assert!(rights_xmp(&placed).is_none());
    let mut file = Cursor::new(Vec::new());
    write_rgb16_tiff_tagged(&mut file, 2, 2, &[0u16; 12], None, Tags::Rights(&placed)).unwrap();
    let bytes = file.into_inner();
    let reader = GenericTiffReader::new_with_buffer(&bytes, 0, 0, None).unwrap();
    assert!(near(gps_in(reader.root_ifd()), ours));
    // The settings' rights under a frame's position keep it.
    let over = placed.clone().over(&Rights::new("Jo", ""));
    assert_eq!(over.position, Some(ours));
    assert_eq!(Rights::new("Jo", "").over(&placed).position, Some(ours));
}

/// A position withheld leaves the camera's GPS directory out of the
/// export, and with nothing else said it is nothing to write; a
/// frame's withheld word stands over rights beneath it.
#[test]
fn a_position_withheld_leaves_the_cameras_gps_out() {
    let camera = at(10.0, 20.0, None);
    let m = metadata_at(camera);
    let withheld = Rights::default().with_position_withheld();
    let (root, _) = read(
        &payload(&Provenance {
            rights: &withheld,
            ..provenance(&m, None)
        })
        .unwrap(),
    );
    assert_eq!(gps_in(&root), None);
    assert!(withheld.is_empty(), "nothing of its own to write");
    assert!(rights_payload(&withheld).unwrap().is_none());
    assert!(rights_xmp(&withheld).is_none());
    // Over the settings' rights it stands; a place set takes it off.
    let over = withheld.clone().over(&Rights::new("Jo", ""));
    assert!(over.position_withheld && over.position.is_none());
    let ours = at(1.0, 2.0, None);
    let set = withheld.with_position(Some(ours));
    assert!(!set.position_withheld);
    assert_eq!(set.position, Some(ours));
}

/// With nothing else to carry, the rights alone: the two tags in
/// the root beside the resolution, no EXIF directory, a packet of `dc:` alone; nothing
/// at all when none is said.
#[test]
fn the_rights_alone() {
    let r = rights();
    let bytes = rights_payload(&r).unwrap().expect("a payload");
    let reader = GenericTiffReader::new_with_buffer(&bytes, 0, 0, None).unwrap();
    let root = reader.root_ifd();
    assert_eq!(
        text(root, ExifTag::Artist).as_deref(),
        Some("Zoë Ångström; Jo Doe")
    );
    assert!(root.get_entry(ExifTag::Copyright).is_some());
    // And the export's resolution, which every EXIF says.
    for tag in [
        ExifTag::XResolution,
        ExifTag::YResolution,
        ExifTag::ResolutionUnit,
    ] {
        assert!(root.get_entry(tag).is_some(), "{tag:?}");
    }
    assert_eq!(root.entries().len(), 5, "{root:?}");
    let p = rights_xmp(&r).unwrap();
    assert!(p.contains("<rdf:li>Jo Doe</rdf:li>") && !p.contains("greycard"));
    assert!(rights_payload(&NO_RIGHTS).unwrap().is_none());
    assert!(rights_xmp(&NO_RIGHTS).is_none());

    // A TIFF of them.
    let mut file = Cursor::new(Vec::new());
    write_rgb16_tiff_tagged(&mut file, 2, 2, &[0u16; 12], None, Tags::Rights(&r)).unwrap();
    let bytes = file.into_inner();
    let root = GenericTiffReader::new_with_buffer(&bytes, 0, 0, None)
        .unwrap()
        .root_ifd()
        .clone();
    assert_eq!(
        text(&root, ExifTag::Copyright).as_deref(),
        Some("© 2026 Zoë Ångström & co <all rights>")
    );
    assert!(root.get_entry(TiffCommonTag::ExifIFDPointer).is_none());
    // The packet as tag 700 (the image crate sizes its buffers by
    // the pixels and refuses a packet this long on a 2 by 2).
    match &root.get_entry(XMP_TAG).expect("a packet").value {
        Value::Byte(b) => assert_eq!(b, &rights_xmp(&r).unwrap().into_bytes()),
        other => panic!("{other:?}"),
    }
}

/// A frame's words: hard text, in every script, and a long caption
/// of several lines.
fn framed() -> Rights {
    let caption = format!(
        "Boats & nets at <dusk>, \"the\" last 'one';\r\nline two: 港の夕暮れ, Ελλάδα\n{}",
        "and the long tail of it. ".repeat(40)
    );
    Rights::new("Jo Doe", "").with_frame(
        " Fish & <chips> \"to go\" ",
        &caption,
        ["Bryggen & quay", "Bergen", "Vestland", "Norge \"NO\""],
    )
}

/// The text of the one property named `name` in `packet`, which a
/// strict reader parses; for an `rdf:Alt` its `x-default`.
fn property(packet: &str, ns: &str, name: &str) -> Option<String> {
    let doc = roxmltree::Document::parse(packet).unwrap_or_else(|e| panic!("{e}: {packet}"));
    let node = doc
        .descendants()
        .find(|n| n.tag_name().namespace() == Some(ns) && n.tag_name().name() == name)?;
    let li = node.descendants().find(|n| n.has_tag_name("li"));
    if let Some(li) = li.filter(|li| li.parent().is_some_and(|p| p.has_tag_name("Alt"))) {
        assert_eq!(
            li.attribute(("http://www.w3.org/XML/1998/namespace", "lang")),
            Some("x-default")
        );
    }
    li.unwrap_or(node).text().map(str::to_string)
}

/// A frame's title, caption, and location go into the XMP in the
/// standard places, escaped, the caption's lines kept, and the title
/// and the caption into the EXIF too; in the packet that carries
/// the source's tags and in the one that carries nothing else.
#[test]
fn a_frames_words_go_where_every_reader_looks() {
    let m = metadata();
    let r = framed();
    assert_eq!(r.title.as_deref(), Some("Fish & <chips> \"to go\""));
    let caption = r.caption.clone().unwrap();
    assert!(caption.starts_with("Boats & nets at <dusk>, \"the\" last 'one';\nline two:"));
    assert!(!caption.contains('\r'));
    assert!(caption.len() > STATEMENT_MAX && caption.len() <= PASSAGE_MAX);
    let p = Provenance {
        rights: &r,
        ..provenance(&m, None)
    };
    for packet in [xmp(&p, None), rights_xmp(&r).unwrap()] {
        assert_eq!(property(&packet, DC, "title"), r.title, "{packet}");
        assert_eq!(property(&packet, DC, "description"), r.caption);
        assert_eq!(property(&packet, PHOTOSHOP, "City"), r.city);
        assert_eq!(property(&packet, PHOTOSHOP, "State"), r.state);
        assert_eq!(
            property(&packet, PHOTOSHOP, "Country").as_deref(),
            Some("Norge \"NO\"")
        );
        assert_eq!(
            property(&packet, IPTC_CORE, "Location").as_deref(),
            Some("Bryggen & quay")
        );
        assert_eq!(property(&packet, DC, "creator").as_deref(), Some("Jo Doe"));
    }
    for bytes in [payload(&p).unwrap(), rights_payload(&r).unwrap().unwrap()] {
        let reader = GenericTiffReader::new_with_buffer(&bytes, 0, 0, None).unwrap();
        let root = reader.root_ifd();
        assert_eq!(text(root, ExifTag::ImageDescription), r.caption);
        match &root.get_entry(ExifTag::XPTitle).expect("a title").value {
            Value::Byte(b) => {
                let units: Vec<u16> = b
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_le_bytes(*c))
                    .collect();
                assert_eq!(units.last(), Some(&0));
                assert_eq!(String::from_utf16(&units[..units.len() - 1]).ok(), r.title);
            }
            other => panic!("{other:?}"),
        }
    }
    // A location alone: no EXIF, and a packet of it alone.
    let place = Rights::default().with_frame("", " ", ["", "Oslo", "", ""]);
    assert!(rights_payload(&place).unwrap().is_none());
    let packet = rights_xmp(&place).unwrap();
    assert_eq!(
        property(&packet, PHOTOSHOP, "City").as_deref(),
        Some("Oslo")
    );
    assert!(!packet.contains("xmlns:dc") && !packet.contains("Iptc4xmpCore"));
}

/// The frame's words over the settings': each field the frame says
/// is its own, and the rest are the settings'.
#[test]
fn a_frames_words_go_over_the_settings() {
    let settings = Rights::new("Jo Doe", "© Jo");
    let frame = Rights::default().with_frame("Dusk", "", ["", "", "", "Norway"]);
    let both = frame.over(&settings);
    assert_eq!(both.author.as_deref(), Some("Jo Doe"));
    assert_eq!(both.copyright.as_deref(), Some("© Jo"));
    assert_eq!(both.title.as_deref(), Some("Dusk"));
    assert_eq!(both.country.as_deref(), Some("Norway"));
    assert_eq!(both.caption, None);
    assert!(Rights::default().over(&NO_RIGHTS).is_empty());
    assert_eq!(passage(" \r\n "), None);
    assert_eq!(passage("a\r\nb\u{1}").as_deref(), Some("a\nb"));
}

/// The two packets of `r`: the one beside a source's tags and the
/// one that carries nothing else, each parsed by a strict reader.
fn packets(r: &Rights) -> Vec<String> {
    let m = metadata();
    let p = Provenance {
        rights: r,
        ..provenance(&m, None)
    };
    let mut out = vec![xmp(&p, None)];
    out.extend(rights_xmp(r));
    out
}

/// A rated frame's stars are `xmp:Rating`, and its label nothing.
#[test]
fn a_rated_frame_writes_its_stars() {
    let r = Rights::default().with_marks(4, "");
    assert_eq!((r.rating, r.label.as_deref()), (Some(4), None));
    let all = packets(&r);
    assert_eq!(all.len(), 2);
    for packet in all {
        assert_eq!(
            property(&packet, XMP_NS, "Rating").as_deref(),
            Some("4"),
            "{packet}"
        );
        assert_eq!(property(&packet, XMP_NS, "Label"), None, "{packet}");
        assert_eq!(packet.matches("xmlns:xmp=").count(), 1, "{packet}");
    }
    // The stars are the XMP's alone: no EXIF for them.
    assert!(rights_payload(&r).unwrap().is_none());
    for stars in 1..=5 {
        assert_eq!(Rights::default().with_marks(stars, "").rating, Some(stars));
    }
}

/// An unrated frame, or one whose stars are past five, writes no
/// `xmp:Rating`; with nothing else said, no packet at all.
#[test]
fn an_unrated_frame_writes_no_rating() {
    for stars in [0, 6, u8::MAX] {
        let r = Rights::default().with_marks(stars, " ");
        assert!(r.is_empty(), "{stars}");
        assert!(rights_xmp(&r).is_none(), "{stars}");
        for packet in packets(&r) {
            assert!(!packet.contains("Rating") && !packet.contains("Label"));
        }
    }
}

/// A rejected frame comes in as its stars alone (the consumer says no
/// reject): unrated, nothing, and never Bridge's `-1`.
#[test]
fn a_rejected_frame_writes_no_minus_one() {
    let r = Rights::new("Jo Doe", "").with_marks(0, "");
    for packet in packets(&r) {
        assert_eq!(property(&packet, XMP_NS, "Rating"), None, "{packet}");
        assert!(!packet.contains("Rating"), "{packet}");
    }
}

/// A label's name is `xmp:Label`, escaped, in both packets; alone it
/// makes no EXIF, and a packet of it declares `xmp:` once.
#[test]
fn a_labeled_frame_writes_its_label() {
    let r = Rights::default().with_marks(0, " Purple ");
    assert_eq!((r.rating, r.label.as_deref()), (None, Some("Purple")));
    for packet in packets(&r) {
        assert_eq!(
            property(&packet, XMP_NS, "Label").as_deref(),
            Some("Purple"),
            "{packet}"
        );
        assert_eq!(property(&packet, XMP_NS, "Rating"), None, "{packet}");
        assert_eq!(packet.matches("xmlns:xmp=").count(), 1, "{packet}");
    }
    assert!(rights_payload(&r).unwrap().is_none());
    let odd = Rights::default().with_marks(0, "Red & <Blue>");
    for packet in packets(&odd) {
        assert_eq!(
            property(&packet, XMP_NS, "Label").as_deref(),
            Some("Red & <Blue>")
        );
    }
}

/// Stars and a label together, beside a frame's words and the
/// settings' author; the settings never say either, so the frame's
/// stand over them.
#[test]
fn a_rated_and_labeled_frame_writes_both() {
    let r = framed()
        .with_marks(5, "Green")
        .over(&Rights::new("Someone Else", "© Them"));
    for packet in packets(&r) {
        assert_eq!(property(&packet, XMP_NS, "Rating").as_deref(), Some("5"));
        assert_eq!(property(&packet, XMP_NS, "Label").as_deref(), Some("Green"));
        assert_eq!(property(&packet, DC, "creator").as_deref(), Some("Jo Doe"));
        assert_eq!(property(&packet, DC, "title"), r.title);
    }
    let under = Rights::default().with_marks(2, "Red");
    let over = Rights::default().with_marks(0, "").over(&under);
    assert_eq!((over.rating, over.label.as_deref()), (Some(2), Some("Red")));
}

/// `FocalLengthIn35mmFormat` rides on `Provenance` into both the
/// EXIF payload and the 16-bit TIFF, and `0` or `None` is omitted.
#[test]
fn focal_length_35mm_is_written_when_nonzero() {
    let m = metadata();
    let make = |focal| Provenance {
        metadata: &m,
        software: "greycard test",
        width: 4,
        height: 3,
        srgb: true,
        written: None,
        source_name: None,
        output: None,
        edit: None,
        rights: &NO_RIGHTS,
        focal_length_35mm: focal,
    };

    let (_, exif) = read(&payload(&make(Some(70))).unwrap());
    assert_eq!(
        exif.get_entry(ExifTag::FocalLengthIn35mmFormat)
            .unwrap()
            .force_u16(0),
        70
    );

    let mut tiff = Cursor::new(Vec::new());
    write_rgb16_tiff(&mut tiff, 4, 3, &[0; 36], None, Some(&make(Some(70)))).unwrap();
    let (_, exif) = read(&tiff.into_inner());
    assert_eq!(
        exif.get_entry(ExifTag::FocalLengthIn35mmFormat)
            .unwrap()
            .force_u16(0),
        70
    );

    for omitted in [None, Some(0)] {
        let (_, exif) = read(&payload(&make(omitted)).unwrap());
        assert!(exif.get_entry(ExifTag::FocalLengthIn35mmFormat).is_none());
    }
}

/// The keywords of `packet`'s `dc:subject`, each `rdf:li` of its
/// bag in order, as a strict reader parses them.
fn subjects(packet: &str) -> Vec<String> {
    let doc = roxmltree::Document::parse(packet).unwrap_or_else(|e| panic!("{e}: {packet}"));
    let Some(subject) = doc
        .descendants()
        .find(|n| n.tag_name().namespace() == Some(DC) && n.tag_name().name() == "subject")
    else {
        return Vec::new();
    };
    let bag = subject
        .children()
        .find(|n| n.has_tag_name("Bag"))
        .expect("a bag");
    bag.children()
        .filter(|n| n.has_tag_name("li"))
        .map(|n| n.text().unwrap_or_default().to_string())
        .collect()
}

/// `XPKeywords` in `root`, as UTF-16 read back, without its NUL.
fn xp_keywords(root: &IFD) -> Option<String> {
    match &root.get_entry(ExifTag::XPKeywords)?.value {
        Value::Byte(b) => {
            let units: Vec<u16> = b
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .collect();
            assert_eq!(units.last(), Some(&0));
            String::from_utf16(&units[..units.len() - 1]).ok()
        }
        other => panic!("{other:?}"),
    }
}

/// A frame's keywords go into `dc:subject` as a bag, escaped, in
/// every script, and into `XPKeywords` split by `;`; in both packets,
/// both payloads, and a TIFF.
#[test]
fn a_frames_keywords_go_into_the_subject_and_xp_keywords() {
    let m = metadata();
    let words = [
        "Fish & <chips>",
        "\"quoted\" 'one'",
        "港の夕暮れ",
        "Ελλάδα",
        "a\u{1}b",
    ];
    let r = framed().with_keywords(words);
    let want = [
        "Fish & <chips>",
        "\"quoted\" 'one'",
        "港の夕暮れ",
        "Ελλάδα",
        "a b",
    ];
    assert_eq!(r.keywords, want);
    for packet in packets(&r) {
        assert!(packet.contains("<rdf:li>Fish &amp; &lt;chips&gt;</rdf:li>"));
        assert_eq!(subjects(&packet), want, "{packet}");
        assert_eq!(packet.matches("xmlns:dc=").count(), 1, "{packet}");
    }
    let p = Provenance {
        rights: &r,
        ..provenance(&m, None)
    };
    let mut tiff = Cursor::new(Vec::new());
    write_rgb16_tiff_tagged(&mut tiff, 2, 2, &[0u16; 12], None, Tags::Rights(&r)).unwrap();
    for bytes in [
        payload(&p).unwrap(),
        rights_payload(&r).unwrap().unwrap(),
        tiff.into_inner(),
    ] {
        let reader = GenericTiffReader::new_with_buffer(&bytes, 0, 0, None).unwrap();
        assert_eq!(xp_keywords(reader.root_ifd()), Some(want.join(";")));
    }
    // Keywords alone make an EXIF and a packet of `dc:` alone.
    let alone = Rights::default().with_keywords(["harbor"]);
    assert!(rights_payload(&alone).unwrap().is_some());
    let packet = rights_xmp(&alone).unwrap();
    assert_eq!(subjects(&packet), ["harbor"]);
    assert!(!packet.contains("photoshop") && !packet.contains("xmlns:xmp="));
}

/// Keyword paths go into the XMP as Lightroom's
/// `lr:hierarchicalSubject`, escaped, its namespace bound once, in
/// both packets; never into the EXIF; and with no paths, none.
#[test]
fn keyword_paths_go_into_the_xmp_alone() {
    let r = framed()
        .with_keywords(["Places", "Fish & <chips>"])
        .with_hierarchy(["Places|Fish & <chips>", " ", "places|fish & <chips>"]);
    assert_eq!(r.hierarchy, ["Places|Fish & <chips>"]);
    for packet in packets(&r) {
        let doc = roxmltree::Document::parse(&packet).unwrap();
        let paths: Vec<&str> = doc
            .descendants()
            .filter(|n| {
                n.tag_name().namespace() == Some(LIGHTROOM)
                    && n.tag_name().name() == "hierarchicalSubject"
            })
            .flat_map(|n| n.descendants().filter(|l| l.has_tag_name("li")))
            .filter_map(|l| l.text())
            .collect();
        assert_eq!(paths, ["Places|Fish & <chips>"], "{packet}");
        assert_eq!(packet.matches("xmlns:lr=").count(), 1, "{packet}");
    }
    assert_eq!(r.in_exif().hierarchy, Vec::<String>::new());
    // A path whose word the caps cut, or left off, goes too: the
    // paths never say a word `dc:subject` does not.
    let long = "x".repeat(KEYWORD_MAX + 10);
    let path = format!("Places|{long}");
    let capped = Rights::default()
        .with_keywords(["Places", long.as_str(), "Sea"])
        .with_hierarchy([path.as_str(), "Places|Skye", "PLACES|sea"]);
    assert_eq!(capped.keywords.len(), 3);
    assert_eq!(capped.hierarchy, ["PLACES|sea"]);
    // The paths go with the keywords they belong to.
    let under = Rights::default()
        .with_keywords(["A", "B"])
        .with_hierarchy(["A|B"]);
    assert_eq!(Rights::default().over(&under).hierarchy, ["A|B"]);
    // A part with a `|` of its own is the word whole, spaced or not.
    let bars = Rights::default()
        .with_keywords(["Music", "A|B", "X | Y"])
        .with_hierarchy(["Music|A|B", "Music|X | Y", "Music|A|C"]);
    assert_eq!(bars.hierarchy, ["Music|A|B", "Music|X | Y"]);
    let own = Rights::default().with_keywords(["Sea"]);
    assert!(own.over(&under).hierarchy.is_empty());
    for packet in packets(&framed().with_keywords(["Sea"])) {
        assert!(!packet.contains("hierarchicalSubject"), "{packet}");
        assert!(!packet.contains("xmlns:lr"), "{packet}");
    }
}

/// No keywords, or only blank ones, write exactly what was written
/// before exports carried keywords: no `dc:subject`, no
/// `XPKeywords`, and every byte the same.
#[test]
fn no_keywords_write_what_was_written_before() {
    let m = metadata();
    for none in [Vec::new(), vec!["", "  ", "\u{1}"]] {
        let before = framed();
        let after = framed().with_keywords(none.iter().copied());
        assert_eq!(after, before);
        assert!(after.keywords.is_empty());
        let p = |r| Provenance {
            rights: r,
            ..provenance(&m, Some("edit"))
        };
        assert_eq!(xmp(&p(&after), None), xmp(&p(&before), None));
        assert_eq!(rights_xmp(&after), rights_xmp(&before));
        assert_eq!(payload(&p(&after)).unwrap(), payload(&p(&before)).unwrap());
        assert_eq!(
            rights_payload(&after).unwrap(),
            rights_payload(&before).unwrap()
        );
        for packet in packets(&after) {
            assert!(!packet.contains("subject"), "{packet}");
        }
        let (root, _) = read(&payload(&p(&after)).unwrap());
        assert!(root.get_entry(ExifTag::XPKeywords).is_none());
    }
    assert!(Rights::default().with_keywords([" "]).is_empty());
}

/// A keyword is cut at IPTC's 64 bytes on a character's boundary,
/// each is kept once whatever its case, and the list stops at the
/// count and the bytes allowed, so a hand-edited sidecar cannot
/// bloat an export.
#[test]
fn keywords_are_bounded() {
    let long = "é".repeat(40);
    assert_eq!(keywords([long.as_str()]), ["é".repeat(32)]);
    assert_eq!(
        keywords(["Sea", "sea", " SEA ", "Ελλάδα", "ΕΛΛΆΔΑ"]),
        ["Sea", "Ελλάδα"]
    );

    let many: Vec<String> = (0..1000).map(|i| format!("k{i}")).collect();
    let kept = keywords(many.iter().map(String::as_str));
    assert_eq!(kept.len(), KEYWORDS_MAX);
    assert_eq!(kept[..3], ["k0", "k1", "k2"]);

    let big: Vec<String> = (0..1000)
        .map(|i| format!("{i:03}{}", "x".repeat(61)))
        .collect();
    let kept = keywords(big.iter().map(String::as_str));
    let bytes: usize = kept.iter().map(String::len).sum();
    assert!(bytes <= KEYWORDS_BYTES && bytes + KEYWORD_MAX > KEYWORDS_BYTES);
    assert!(kept.iter().all(|k| k.len() == KEYWORD_MAX));

    // What is written stays small whatever the sidecar held.
    let r = Rights::default().with_keywords(big.iter().map(String::as_str));
    assert!(rights_xmp(&r).unwrap().len() < 2 * KEYWORDS_BYTES);
    assert!(rights_payload(&r).unwrap().unwrap().len() < 3 * KEYWORDS_BYTES);
}

/// A frame's keywords are its own; with none, the ones under it
/// stand.
#[test]
fn a_frames_keywords_go_over_the_settings() {
    let under = Rights::default().with_keywords(["under"]);
    let frame = Rights::default().with_keywords(["frame"]);
    assert_eq!(frame.over(&under).keywords, ["frame"]);
    assert_eq!(Rights::default().over(&under).keywords, ["under"]);
}

/// The bytes a keyword counts against [`KEYWORDS_BYTES`] are the
/// packet's, escaped: keywords of `&` alone stay as small in the XMP
/// as plain ones, and every field said at its most still makes a
/// JPEG whose packet's segment fits.
#[test]
fn keywords_are_bounded_as_the_packet_writes_them() {
    let words: Vec<String> = (0..300).map(|i| format!("{i}{}", "&".repeat(60))).collect();
    let r = Rights::default().with_keywords(words.iter().map(String::as_str));
    let escaped: usize = r.keywords.iter().map(|k| escape(k).len()).sum();
    assert!(escaped <= KEYWORDS_BYTES, "{escaped}");
    let alone = rights_xmp(&r).unwrap().len();
    assert!(alone < 3 * KEYWORDS_BYTES, "{alone}");

    let most = "&".repeat(2000);
    let names = "&;".repeat(512);
    // Together just within TERMS_BYTES, an `&` being five bytes there.
    let address = "&".repeat(TERMS_BYTES / 5 / 11);
    let a = address.as_str();
    let most_terms = Terms {
        usage_terms: a,
        web_statement: a,
        email: a,
        website: a,
        phone: a,
        address: a,
        contact_city: a,
        contact_region: a,
        contact_postcode: a,
        contact_country: a,
        data_mining: a,
    };
    let full = Rights::default()
        .with_credit(&[names], &most, Some(true), most_terms)
        .with_frame(&most, &most, [&most, &most, &most, &most])
        .with_keywords(words.iter().map(String::as_str));
    assert!(full.data_mining.is_some() && full.contact_country.is_some());
    assert!(full.usage_terms.is_some(), "every field is in");
    let m = metadata();
    let name = "&".repeat(255);
    let p = Provenance {
        rights: &full,
        source_name: Some(&name),
        ..provenance(&m, Some("edit"))
    };
    let packet = xmp(&p, Some(JPEG_PACKET_LIMIT));
    assert!(packet.len() <= JPEG_PACKET_LIMIT, "{}", packet.len());
}

/// A frame's own creators, notice, status, terms, and contact, and
/// the settings' under them: the frame's go over the settings', which
/// go over the camera's; what the EXIF has a tag for is in it, and
/// the rest is in the packet alone, well formed whatever it holds.
#[test]
fn a_frames_credit_goes_over_the_settings_and_the_cameras() {
    let mut m = metadata();
    m.exif.artist = Some("Camera Owner".into());
    m.exif.copyright = Some("camera notice".into());
    let credit = Rights::default().with_credit(
        &["Zoë <Z>".into(), "Jo Doe".into()],
        "© Zoë & Jo",
        Some(true),
        Terms {
            usage_terms: "Editorial use only.\nNo <resale>.",
            web_statement: "https://example.com/terms?a=1&b=2",
            email: "zoe@example.com",
            website: "https://example.com",
            phone: "+47 55 00 00 00",
            address: "Quay & Co\nBryggen 1",
            contact_city: "Bergen",
            contact_region: "Vestland",
            contact_postcode: "5003",
            contact_country: "Norway",
            data_mining: "http://ns.useplus.org/ldf/vocab/DMI-PROHIBITED",
        },
    );
    let r = credit.over(&Rights::new("Settings", "settings notice"));
    let p = Provenance {
        rights: &r,
        ..provenance(&m, None)
    };
    for bytes in [payload(&p).unwrap(), rights_payload(&r).unwrap().unwrap()] {
        let reader = GenericTiffReader::new_with_buffer(&bytes, 0, 0, None).unwrap();
        let root = reader.root_ifd();
        assert_eq!(
            text(root, ExifTag::Artist).as_deref(),
            Some("Zoë <Z>; Jo Doe")
        );
        assert_eq!(
            text(root, ExifTag::Copyright).as_deref(),
            Some("© Zoë & Jo")
        );
    }
    for packet in [xmp(&p, None), rights_xmp(&r).unwrap()] {
        let doc = roxmltree::Document::parse(&packet).unwrap();
        let said = |ns: &str, name: &str| -> Vec<String> {
            let n = doc.descendants().find(|n| n.has_tag_name((ns, name)));
            let n = n.unwrap_or_else(|| panic!("no {name}: {packet}"));
            n.descendants()
                .filter(|n| n.is_text())
                .map(|n| n.text().unwrap_or_default().trim().to_string())
                .filter(|t| !t.is_empty())
                .collect()
        };
        assert_eq!(said(DC, "creator"), ["Zoë <Z>", "Jo Doe"]);
        assert_eq!(said(DC, "rights"), ["© Zoë & Jo"]);
        assert_eq!(said(XMP_RIGHTS, "Marked"), ["True"]);
        assert_eq!(
            said(XMP_RIGHTS, "UsageTerms"),
            ["Editorial use only.\nNo <resale>."]
        );
        assert_eq!(
            said(XMP_RIGHTS, "WebStatement"),
            ["https://example.com/terms?a=1&b=2"]
        );
        assert_eq!(
            said(IPTC_CORE, "CreatorContactInfo"),
            [
                "zoe@example.com",
                "https://example.com",
                "+47 55 00 00 00",
                "Quay & Co\nBryggen 1",
                "Bergen",
                "Vestland",
                "5003",
                "Norway"
            ]
        );
        assert_eq!(
            said(PLUS, "DataMining"),
            ["http://ns.useplus.org/ldf/vocab/DMI-PROHIBITED"]
        );
        assert!(!packet.contains("ettings"), "{packet}");
    }

    // A frame that says only its terms leaves the settings' author.
    let terms = Rights::default().with_credit(
        &[],
        "",
        None,
        Terms {
            usage_terms: "No resale",
            ..Terms::default()
        },
    );
    let r = terms.over(&Rights::new("Settings", ""));
    assert_eq!(r.author.as_deref(), Some("Settings"));
    let packet = rights_xmp(&r).unwrap();
    assert!(packet.contains("No resale") && !packet.contains("Marked"));
    // Its terms alone have no EXIF tag.
    let alone = Rights::default().with_credit(&[], "", Some(false), Terms::default());
    assert!(rights_payload(&alone).unwrap().is_none());
    assert!(rights_xmp(&alone).unwrap().contains(">False<"));
}

/// Terms or an address too long for the packet is left out whole,
/// never cut, and does not take the others with it.
#[test]
fn terms_too_long_for_the_packet_are_left_out_whole() {
    let long = "x".repeat(TERMS_BYTES + 1);
    let terms = Terms {
        usage_terms: &long,
        web_statement: "https://example.com/t",
        email: &long,
        website: "w",
        phone: "1",
        address: "Bryggen 1",
        contact_city: &long,
        ..Terms::default()
    };
    let r = Rights::default().with_credit(&[], "", None, terms);
    assert_eq!(r.usage_terms, None);
    assert_eq!(r.web_statement.as_deref(), Some("https://example.com/t"));
    assert_eq!(r.email, None);
    assert_eq!(r.website.as_deref(), Some("w"));
    assert_eq!(r.phone.as_deref(), Some("1"));
    assert_eq!((r.address, r.contact_city), (None, None), "as one");

    // An address left out leaves its room to the terms.
    let (street, usage) = ("s".repeat(1000), "u".repeat(1800));
    let r = Rights::default().with_credit(
        &[],
        "",
        None,
        Terms {
            usage_terms: &usage,
            address: &street,
            contact_city: &street,
            contact_region: &street,
            ..Terms::default()
        },
    );
    assert_eq!(r.address, None);
    assert_eq!(r.usage_terms.as_ref(), Some(&usage));

    // One that is kept takes its room from them.
    let r = Rights::default().with_credit(
        &[],
        "",
        None,
        Terms {
            usage_terms: &usage,
            address: &street,
            ..Terms::default()
        },
    );
    assert_eq!(r.address, Some(street));
    assert_eq!(r.usage_terms, None);
}

/// Degrees from EXIF's three rationals and a hemisphere.
fn degrees(dms: &[Rational; 3], negative: bool) -> f64 {
    let v: f64 = dms
        .iter()
        .zip([1.0, 60.0, 3600.0])
        .map(|(r, per)| f64::from(r.n) / f64::from(r.d) / per)
        .sum();
    if negative { -v } else { v }
}

/// The GPS directory a payload carries, read back as rawler reads
/// a raw's.
fn gps_of(bytes: &[u8]) -> Option<::rawler::exif::ExifGPS> {
    let reader = GenericTiffReader::new_with_buffer(bytes, 0, 0, None).unwrap();
    Exif::new(reader.root_ifd()).unwrap().gps
}

/// XMP's two coordinate forms, every hemisphere, the altitude as a
/// rational above and below sea level, read to the centimeter.
#[test]
fn a_sidecar_position_reads_in_both_forms_and_every_hemisphere() {
    let near = |a: f64, b: f64| (a - b).abs() < 1e-7;
    let p = Position::from_xmp(Some("48,51.5N"), Some("2,17,40.2E"), None, None).unwrap();
    assert!(near(p.latitude(), 48.0 + 51.5 / 60.0), "{p:?}");
    assert!(near(p.longitude(), 2.0 + 17.0 / 60.0 + 40.2 / 3600.0));
    assert_eq!(p.altitude(), None);
    let p = Position::from_xmp(
        Some(" 33,52.1234S "),
        Some("151,12,30W"),
        Some("1234/10"),
        Some("1"),
    )
    .unwrap();
    assert!(near(p.latitude(), -(33.0 + 52.1234 / 60.0)));
    assert!(near(p.longitude(), -(151.0 + 12.5 / 60.0)));
    assert_eq!(p.altitude(), Some(-123.4));
    let p = Position::from_xmp(Some("0,0n"), Some("180,0e"), Some("8848"), Some("0")).unwrap();
    assert_eq!(
        (p.latitude(), p.longitude(), p.altitude()),
        (0.0, 180.0, Some(8848.0))
    );
    // No ref is above sea level.
    let p = Position::from_xmp(Some("1,0N"), Some("1,0E"), Some("5/2"), None).unwrap();
    assert_eq!(p.altitude(), Some(2.5));
}

/// What will not read is no position: a coordinate missing, out of
/// range, malformed, or in the other axis' hemisphere. A bad
/// altitude is left off and the rest kept.
#[test]
fn a_bad_sidecar_position_is_none() {
    let of = |lat: Option<&str>, lon: Option<&str>| Position::from_xmp(lat, lon, None, None);
    assert_eq!(of(Some("48,51.5N"), None), None, "no longitude");
    assert_eq!(of(None, Some("2,17E")), None, "no latitude");
    for bad in [
        "",
        "N",
        "48N",
        "48,51.5",
        "48,51.5X",
        "48,51.5E",
        "91,0N",
        "90,0.1N",
        "48,60N",
        "48,30,60N",
        "48,30.5,10N",
        "48.5,30N",
        "-48,30N",
        "48,-30N",
        "48,3e1N",
        "48,inf N",
        "48,NaNN",
        "48, 30N",
        "48,,30N",
        "48,30,N",
        "48,1.2.3N",
        "48,30,10,5N",
        "４８,30N",
    ] {
        assert_eq!(of(Some(bad), Some("2,17E")), None, "latitude {bad:?}");
    }
    for bad in ["181,0E", "180,0.5W", "2,17N", "2,17S", "2,17"] {
        assert_eq!(of(Some("48,51.5N"), Some(bad)), None, "longitude {bad:?}");
    }
    for (alt, alt_ref) in [
        ("1/0", None),
        ("-5", None),
        ("1.5/2", None),
        ("abc", None),
        ("100001", None),
        ("12001", Some("1")),
        ("10", Some("2")),
        ("NaN", None),
        ("inf", None),
    ] {
        let p = Position::from_xmp(Some("48,51.5N"), Some("2,17E"), Some(alt), alt_ref)
            .unwrap_or_else(|| panic!("{alt:?} costs the position"));
        assert_eq!(p.altitude(), None, "{alt:?} {alt_ref:?}");
    }
    assert_eq!(Position::new(f64::NAN, 0.0, None), None);
    assert_eq!(Position::new(0.0, f64::INFINITY, None), None);
}

/// The sidecar's position over the camera's: the whole GPS
/// directory is the sidecar's, the camera's time and heading gone
/// with its fix; with none, the camera's as it was.
#[test]
fn a_sidecar_position_stands_in_for_the_cameras() {
    let mut m = metadata();
    m.exif.gps = Some(::rawler::exif::ExifGPS {
        gps_latitude_ref: Some("N".into()),
        gps_latitude: Some([
            Rational::new(10, 1),
            Rational::new(0, 1),
            Rational::new(0, 1),
        ]),
        gps_longitude_ref: Some("E".into()),
        gps_longitude: Some([
            Rational::new(20, 1),
            Rational::new(0, 1),
            Rational::new(0, 1),
        ]),
        gps_timestamp: Some([
            Rational::new(12, 1),
            Rational::new(0, 1),
            Rational::new(0, 1),
        ]),
        gps_img_direction: Some(Rational::new(90, 1)),
        ..Default::default()
    });
    let camera = gps_of(&payload(&provenance(&m, None)).unwrap()).expect("the camera's");
    assert_eq!(camera.gps_latitude.unwrap()[0].n, 10);
    assert!(camera.gps_timestamp.is_some());

    let rights = Rights::default().with_position(Position::new(-33.8568, 151.2153, Some(-3.25)));
    let p = Provenance {
        rights: &rights,
        ..provenance(&m, None)
    };
    let gps = gps_of(&payload(&p).unwrap()).expect("a GPS directory");
    let south = gps.gps_latitude_ref.as_deref() == Some("S");
    let west = gps.gps_longitude_ref.as_deref() == Some("W");
    assert!((degrees(&gps.gps_latitude.unwrap(), south) + 33.8568).abs() < 1e-6);
    assert!((degrees(&gps.gps_longitude.unwrap(), west) - 151.2153).abs() < 1e-6);
    assert!(south && !west, "{gps:?}");
    assert_eq!(gps.gps_altitude_ref, Some(1));
    let alt = gps.gps_altitude.unwrap();
    assert_eq!(f64::from(alt.n) / f64::from(alt.d), 3.25);
    assert_eq!(gps.gps_version_id, Some([2, 3, 0, 0]));
    assert_eq!(
        gps.gps_timestamp, None,
        "the camera's time went with its fix"
    );
    assert_eq!(gps.gps_img_direction, None);

    // The 16-bit TIFF the same.
    let mut file = Cursor::new(Vec::new());
    write_rgb16_tiff(&mut file, 2, 2, &[0u16; 12], None, Some(&p)).unwrap();
    let gps = gps_of(&file.into_inner()).expect("a GPS directory in the TIFF");
    assert!((degrees(&gps.gps_latitude.unwrap(), true) + 33.8568).abs() < 1e-6);
}

/// With no source's tags, a position alone still makes an EXIF, and
/// a TIFF of the rights carries it.
#[test]
fn a_sidecar_position_alone_makes_an_exif() {
    let rights = Rights::default().with_position(Position::new(60.3913, 5.3221, None));
    let bytes = rights_payload(&rights).unwrap().expect("a payload");
    let gps = gps_of(&bytes).expect("a GPS directory");
    assert!((degrees(&gps.gps_latitude.unwrap(), false) - 60.3913).abs() < 1e-6);
    assert!((degrees(&gps.gps_longitude.unwrap(), false) - 5.3221).abs() < 1e-6);
    assert_eq!(gps.gps_altitude, None);
    let mut file = Cursor::new(Vec::new());
    write_rgb8_tiff_tagged(&mut file, 2, 2, &[0u8; 12], None, Tags::Rights(&rights)).unwrap();
    assert!(gps_of(&file.into_inner()).is_some());
    // The position is the EXIF's alone: no packet of it by itself.
    assert_eq!(rights_xmp(&rights), None);
    let titled = Rights {
        title: Some("Dusk".into()),
        ..rights.clone()
    };
    assert!(rights_xmp(&titled).is_some_and(|p| p.contains("Dusk")));
    // Seconds never reach 60, however close the degree.
    let [_, _, s] = dms(9_999_999);
    assert!(f64::from(s.n) / f64::from(s.d) < 60.0);
}

/// A sidecar position that copies the camera's, as Lightroom's and
/// darktable's writers do, keeps the camera's directory whole: its
/// time, heading, datum, and altitude. A millionth of a degree off
/// is the same place; a thousandth is not.
#[test]
fn a_sidecar_position_that_is_the_cameras_keeps_the_cameras_directory() {
    let mut m = metadata();
    let dms = |d: u32, m: u32, s100: u32| {
        [
            Rational::new(d, 1),
            Rational::new(m, 1),
            Rational::new(s100, 100),
        ]
    };
    let camera = ::rawler::exif::ExifGPS {
        gps_latitude_ref: Some("S".into()),
        gps_latitude: Some(dms(33, 51, 2448)),
        gps_longitude_ref: Some("E".into()),
        gps_longitude: Some(dms(151, 12, 5508)),
        gps_altitude_ref: Some(0),
        gps_altitude: Some(Rational::new(42, 1)),
        gps_timestamp: Some(dms(12, 0, 0)),
        gps_img_direction: Some(Rational::new(90, 1)),
        gps_map_datum: Some("WGS-84".into()),
        gps_date_stamp: Some("2026:09:01".into()),
        ..Default::default()
    };
    m.exif.gps = Some(camera.clone());
    let lat = -(33.0 + 51.0 / 60.0 + 24.48 / 3600.0);
    let lon = 151.0 + 12.0 / 60.0 + 55.08 / 3600.0;
    let written = |p: Option<Position>| {
        let rights = Rights::default().with_position(p);
        let bytes = payload(&Provenance {
            rights: &rights,
            ..provenance(&m, None)
        })
        .unwrap();
        gps_of(&bytes).expect("a GPS directory")
    };
    let kept = written(Position::new(lat + 4e-7, lon - 4e-7, Some(-1.0)));
    assert_eq!(kept.gps_timestamp, camera.gps_timestamp);
    assert_eq!(kept.gps_img_direction, camera.gps_img_direction);
    assert_eq!(kept.gps_map_datum, camera.gps_map_datum);
    assert_eq!(kept.gps_date_stamp, camera.gps_date_stamp);
    assert_eq!(kept.gps_latitude, camera.gps_latitude);
    assert_eq!(
        kept.gps_altitude, camera.gps_altitude,
        "the camera's altitude"
    );
    assert_eq!(kept.gps_altitude_ref, Some(0));

    let moved = written(Position::new(lat + 1e-3, lon, None));
    assert_eq!(moved.gps_timestamp, None);
    assert_eq!(moved.gps_map_datum, None);
    assert_eq!(moved.gps_altitude, None);
    assert!((degrees(&moved.gps_latitude.unwrap(), true) - (lat + 1e-3)).abs() < 1e-6);
}

/// A coordinate longer than any real one is refused before it is
/// split: a sidecar's attribute of a million commas costs nothing.
#[test]
fn a_long_coordinate_is_refused_unread() {
    let commas = format!("{}N", ",".repeat(1_000_000));
    assert_eq!(coordinate(&commas, ['N', 'S'], 90.0), None);
    let padded = format!("48,{}1N", "0".repeat(COORDINATE_MAX));
    assert_eq!(coordinate(&padded, ['N', 'S'], 90.0), None);
    // A long but real one still reads.
    assert!(coordinate("48,30,10.123456789012345N", ['N', 'S'], 90.0).is_some());
}
