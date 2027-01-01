//! Frames for tests: small TIFFs carrying real EXIF, written through
//! the engine's export writer, so the probe reads them the way it
//! reads any JPEG's. This crate's own tests use them, and so do the
//! editor's, through the `fixtures` feature; nothing else should.

use std::path::Path;

use greycard_core::exif::{Position, Provenance, gps_directory, write_rgb16_tiff};
use rawler::decoders::RawMetadata;
use rawler::exif::Exif as RawExif;
use rawler::formats::tiff::Rational;

/// A frame's worth of EXIF.
pub struct Frame<'a> {
    pub make: &'a str,
    pub model: &'a str,
    pub lens: &'a str,
    pub iso: u16,
    /// Millimeters, as a fraction: (239, 10) is 23.9 mm.
    pub focal: (u32, u32),
    pub aperture: (u32, u32),
    pub shutter: (u32, u32),
    pub taken: &'a str,
}

/// A small TIFF carrying real EXIF, as an export writes one:
/// a picture the probe reads the way it reads any JPEG's.
pub fn write_frame(path: &Path, frame: &Frame<'_>, seed: u16) {
    write_frame_with_subseconds(path, frame, seed, None);
}

/// A frame with the fractional capture second the camera recorded.
pub fn write_frame_with_subseconds(
    path: &Path,
    frame: &Frame<'_>,
    seed: u16,
    subseconds: Option<&str>,
) {
    let (w, h) = (4u32, 3u32);
    let data: Vec<u16> = (0..w * h * 3)
        .map(|i| (i as u16).wrapping_mul(2654).wrapping_add(seed))
        .collect();
    write_frame_of_with_subseconds(path, frame, w, h, &data, subseconds);
}

/// [`write_frame`] with pixels of the caller's: `w` by `h`, sixteen
/// bits a channel, row by row.
pub fn write_frame_of(path: &Path, frame: &Frame<'_>, w: u32, h: u32, data: &[u16]) {
    write_frame_of_with_subseconds(path, frame, w, h, data, None);
}

/// [`write_frame`] whose camera's GPS put it at `gps`.
pub fn write_frame_at(path: &Path, frame: &Frame<'_>, seed: u16, gps: Position) {
    let data: Vec<u16> = (0..36).map(|i| (i as u16).wrapping_add(seed)).collect();
    let camera = Camera {
        gps: Some(gps_directory(gps)),
        ..Camera::default()
    };
    write_frame_with(path, frame, 4, 3, &data, camera);
}

/// [`write_frame`] whose EXIF names `artist` and `copyright`.
pub fn write_frame_by(path: &Path, frame: &Frame<'_>, seed: u16, artist: &str, copyright: &str) {
    let data: Vec<u16> = (0..36).map(|i| (i as u16).wrapping_add(seed)).collect();
    let camera = Camera {
        artist: Some(artist),
        copyright: Some(copyright),
        ..Camera::default()
    };
    write_frame_with(path, frame, 4, 3, &data, camera);
}

/// [`write_frame`] whose camera was set to aperture priority, pattern
/// metering, -0.7 EV, and a daylight white balance, its flash off.
pub fn write_frame_set(path: &Path, frame: &Frame<'_>, seed: u16) {
    let data: Vec<u16> = (0..36).map(|i| (i as u16).wrapping_add(seed)).collect();
    let camera = Camera {
        set: RawExif {
            exposure_bias: Some(rawler::formats::tiff::SRational::new(-67, 100)),
            exposure_program: Some(3),
            metering_mode: Some(5),
            flash: Some(16),
            white_balance: Some(1),
            light_source: Some(1),
            ..RawExif::default()
        },
        ..Camera::default()
    };
    write_frame_with(path, frame, 4, 3, &data, camera);
}

/// [`write_frame`] of an exposure bracket, as a camera set to bracket in
/// manual exposure writes one: `ExposureMode` 2, the capture's fraction
/// of a second.
pub fn write_frame_of_a_bracket(path: &Path, frame: &Frame<'_>, seed: u16, subseconds: &str) {
    let data: Vec<u16> = (0..36).map(|i| (i as u16).wrapping_add(seed)).collect();
    let camera = Camera {
        subseconds: Some(subseconds),
        set: RawExif {
            exposure_mode: Some(2),
            exposure_program: Some(1),
            ..RawExif::default()
        },
        ..Camera::default()
    };
    write_frame_with(path, frame, 4, 3, &data, camera);
}

fn write_frame_of_with_subseconds(
    path: &Path,
    frame: &Frame<'_>,
    w: u32,
    h: u32,
    data: &[u16],
    subseconds: Option<&str>,
) {
    let camera = Camera {
        subseconds,
        ..Camera::default()
    };
    write_frame_with(path, frame, w, h, data, camera);
}

/// What else a frame's camera recorded, beside its [`Frame`].
#[derive(Default)]
struct Camera<'a> {
    /// The fractional capture second.
    subseconds: Option<&'a str>,
    /// Where its GPS put it.
    gps: Option<rawler::exif::ExifGPS>,
    /// The name and the notice set in it.
    artist: Option<&'a str>,
    copyright: Option<&'a str>,
    /// How it was set, the other tags of its EXIF.
    set: RawExif,
}

fn write_frame_with(
    path: &Path,
    frame: &Frame<'_>,
    w: u32,
    h: u32,
    data: &[u16],
    camera: Camera<'_>,
) {
    let Camera {
        subseconds,
        gps,
        artist,
        copyright,
        set,
    } = camera;
    let metadata = RawMetadata {
        exif: RawExif {
            exposure_time: Some(Rational::new(frame.shutter.0, frame.shutter.1)),
            fnumber: Some(Rational::new(frame.aperture.0, frame.aperture.1)),
            iso_speed_ratings: Some(frame.iso),
            date_time_original: Some(frame.taken.into()),
            sub_sec_time_original: subseconds.map(str::to_string),
            focal_length: Some(Rational::new(frame.focal.0, frame.focal.1)),
            lens_model: Some(frame.lens.into()),
            gps,
            artist: artist.map(str::to_string),
            copyright: copyright.map(str::to_string),
            ..set
        },
        model: frame.model.into(),
        make: frame.make.into(),
        lens: None,
        unique_image_id: None,
        rating: None,
    };
    let mut file = std::io::Cursor::new(Vec::new());
    write_rgb16_tiff(
        &mut file,
        w,
        h,
        data,
        None,
        Some(&Provenance {
            metadata: &metadata,
            software: "greycard-library test",
            width: w,
            height: h,
            srgb: true,
            written: None,
            source_name: None,
            output: None,
            edit: None,
            rights: &greycard_core::exif::NO_RIGHTS,
            focal_length_35mm: None,
        }),
    )
    .unwrap();
    std::fs::write(path, file.into_inner()).unwrap();
}

pub const R5: Frame<'static> = Frame {
    make: "Canon",
    model: "Canon EOS R5",
    lens: "RF35mm F1.4 L VCM",
    iso: 100,
    focal: (35, 1),
    aperture: (2, 1),
    shutter: (1, 2500),
    taken: "2024:08:24 15:32:39",
};
pub const R6: Frame<'static> = Frame {
    make: "Canon",
    model: "Canon EOS R6m2",
    lens: "RF50mm F1.8 STM",
    iso: 6400,
    focal: (50, 1),
    aperture: (18, 10),
    shutter: (1, 60),
    taken: "2026:09:21 20:05:00",
};
pub const A7: Frame<'static> = Frame {
    make: "SONY",
    model: "ILCE-7M4",
    lens: "FE 24-70mm F2.8 GM II",
    iso: 3200,
    focal: (24, 1),
    aperture: (28, 10),
    shutter: (1, 320),
    taken: "2026:09:02 08:00:00",
};

/// A small synthetic mosaic DNG whose filters are `pattern`, rawler's
/// spelling: four letters for a 2x2 Bayer cell (`RGGB`), thirty-six for
/// a 6x6 X-Trans one. Samples are made up, not a camera's: what the
/// index reads a raw's kind of mosaic from without any real raw in the
/// tree.
pub fn write_mosaic_dng(path: &Path, pattern: &str) {
    write_mosaic_dng_for(path, pattern, "Synthetic", "Mosaic");
}

/// [`write_mosaic_dng`] naming `make` and `model` as its body, for
/// what reads a body off a raw (the Lightroom mapper's offset).
pub fn write_mosaic_dng_for(path: &Path, pattern: &str, make: &str, model: &str) {
    write_mosaic_dng_of(path, pattern, make, model, (24, 18));
}

/// [`write_mosaic_dng_for`] `size` samples wide and high: one of a few
/// hundred KB is larger than the head a metadata read starts with, so
/// the read brings in its pieces rather than all of it.
pub fn write_mosaic_dng_of(
    path: &Path,
    pattern: &str,
    make: &str,
    model: &str,
    size: (usize, usize),
) {
    write_dng(path, pattern, make, model, size, &Rated::default(), None);
}

/// A synthetic raw with its capture time and fractional second.
pub fn write_mosaic_dng_with_subseconds(path: &Path, taken: &str, subseconds: &str) {
    write_dng(
        path,
        "RGGB",
        "Synthetic",
        "Mosaic",
        (24, 18),
        &Rated::default(),
        Some((taken, subseconds)),
    );
}

/// What a camera says of a frame's rating in a raw it writes: an XMP
/// packet in IFD0 (tag 700), and IFD0's EXIF `Rating` tag (0x4746).
#[derive(Default)]
pub struct Rated<'a> {
    pub packet: Option<&'a [u8]>,
    pub tag: Option<u16>,
}

/// The XMP packet a camera writes into a raw for a rating of `rating`,
/// as Canon spells one: the property as an element, and nothing else.
pub fn camera_packet(rating: &str) -> Vec<u8> {
    format!(
        "<?xpacket begin='\u{feff}' id='W5M0MpCehiHzreSzNTczkc9d'?><x:xmpmeta \
         xmlns:x=\"adobe:ns:meta/\"><rdf:RDF \
         xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description \
         rdf:about=\"\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"><xmp:Rating>{rating}\
         </xmp:Rating></rdf:Description></rdf:RDF></x:xmpmeta>"
    )
    .into_bytes()
}

/// The XMP packet Lightroom writes into a JPEG or a DNG when it saves
/// its metadata to the file: `title`, `caption`, the keywords in
/// `dc:subject`, `rating` stars, and the label `label` as Lightroom
/// spells one, each left out when empty.
pub fn words_packet(
    title: &str,
    caption: &str,
    keywords: &[&str],
    rating: u8,
    label: &str,
) -> Vec<u8> {
    let alt = |tag: &str, text: &str| {
        if text.is_empty() {
            String::new()
        } else {
            format!(
                "<{tag}><rdf:Alt><rdf:li xml:lang=\"x-default\">{text}</rdf:li></rdf:Alt></{tag}>"
            )
        }
    };
    let subject = if keywords.is_empty() {
        String::new()
    } else {
        let lis: String = keywords
            .iter()
            .map(|k| format!("<rdf:li>{k}</rdf:li>"))
            .collect();
        format!("<dc:subject><rdf:Bag>{lis}</rdf:Bag></dc:subject>")
    };
    let rated = if rating > 0 {
        format!(" xmp:Rating=\"{rating}\"")
    } else {
        String::new()
    };
    let labeled = if label.is_empty() {
        String::new()
    } else {
        format!(" xmp:Label=\"{label}\"")
    };
    format!(
        "<?xpacket begin='\u{feff}' id='W5M0MpCehiHzreSzNTczkc9d'?>\n<x:xmpmeta \
         xmlns:x=\"adobe:ns:meta/\"><rdf:RDF \
         xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description \
         rdf:about=\"\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\"{rated}{labeled}>{}{}{subject}\
         </rdf:Description></rdf:RDF></x:xmpmeta>\n{}<?xpacket end='w'?>",
        alt("dc:title", title),
        alt("dc:description", caption),
        " ".repeat(256),
    )
    .into_bytes()
}

/// A small JPEG with `packet` in its XMP segment (APP1, Adobe's
/// header), the first segment after its start, as Lightroom writes one;
/// none with no packet.
pub fn write_jpeg_with_packet(path: &Path, packet: Option<&[u8]>) {
    let picture = image::RgbImage::from_fn(48, 32, |x, y| {
        image::Rgb([(x * 5) as u8, (y * 7) as u8, ((x + y) * 3) as u8])
    });
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90)
        .encode_image(&picture)
        .unwrap();
    let mut file = jpeg[..2].to_vec();
    if let Some(packet) = packet {
        let header = b"http://ns.adobe.com/xap/1.0/\0";
        file.extend([0xff, 0xe1]);
        file.extend(((2 + header.len() + packet.len()) as u16).to_be_bytes());
        file.extend(header);
        file.extend(packet);
    }
    file.extend(&jpeg[2..]);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(path, file).unwrap();
}

/// A small synthetic mosaic DNG of `size` samples, as
/// [`write_mosaic_dng_of`] writes one, carrying `rated`: a raw whose
/// camera rated it, every byte of it made up here.
pub fn write_rated_dng(path: &Path, size: (usize, usize), rated: &Rated<'_>) {
    write_dng(path, "RGGB", "Canon", "Canon EOS R5", size, rated, None);
}

/// The head of a CR3 made up here, as far as its samples' box and a few
/// samples: `ftyp`, a `moov` of zeros, the XMP box Canon writes after
/// it holding `packet` padded to 64 KB as Canon pads it, and the
/// `mdat`. The decoder reads no picture from it; the rating reads.
pub fn write_cr3_head(path: &Path, packet: Option<&[u8]>) {
    let boxed = |kind: &[u8], body: &[u8]| {
        let mut b = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        b.extend_from_slice(kind);
        b.extend_from_slice(body);
        b
    };
    let mut file = boxed(b"ftyp", b"crx \0\0\0\x01crx isom");
    file.extend(boxed(b"moov", &vec![0; 60_000]));
    if let Some(packet) = packet {
        let mut body = vec![
            0xbe, 0x7a, 0xcf, 0xcb, 0x97, 0xa9, 0x42, 0xe8, 0x9c, 0x71, 0x99, 0x94, 0x91, 0xe3,
            0xaf, 0xac,
        ];
        body.extend_from_slice(packet);
        body.resize(16 + 65_536, b' ');
        file.extend(boxed(b"uuid", &body));
    }
    file.extend(boxed(b"mdat", &[9; 4096]));
    std::fs::write(path, file).unwrap();
}

fn write_dng(
    path: &Path,
    pattern: &str,
    make: &str,
    model: &str,
    (w, h): (usize, usize),
    rated: &Rated<'_>,
    capture: Option<(&str, &str)>,
) {
    use rawler::RawImage;
    use rawler::cfa::{CFA, PlaneColor};
    use rawler::decoders::Camera;
    use rawler::dng::writer::DngWriter;
    use rawler::dng::{
        CompressionParams, CropMode, DNG_VERSION_V1_4, DngCompression, DngPhotometricConversion,
    };
    use rawler::pixarray::PixU16;
    use rawler::rawimage::{BlackLevel, CFAConfig, RawPhotometricInterpretation, WhiteLevel};

    let data: Vec<u16> = (0..w * h).map(|i| (i as u16).wrapping_mul(97)).collect();
    let cfa = CFA::new(pattern);
    let mut camera = Camera::new();
    camera.make = make.into();
    camera.model = model.into();
    camera.clean_make = camera.make.clone();
    camera.clean_model = camera.model.clone();
    camera.cfa = cfa.clone();
    let raw = RawImage::new(
        camera,
        PixU16::new_with(data, w, h),
        1,
        [1.0, 1.0, 1.0, f32::NAN],
        RawPhotometricInterpretation::Cfa(CFAConfig::new(&cfa, &PlaneColor::default())),
        Some(BlackLevel::new(&[0u16], 1, 1, 1)),
        Some(WhiteLevel::new_bits(16, 1)),
        false,
    );
    let mut file = std::io::Cursor::new(Vec::new());
    let mut dng = DngWriter::new(&mut file, DNG_VERSION_V1_4).unwrap();
    let mut main = dng.subframe_on_root(0);
    main.raw_image(
        &raw,
        CropMode::None,
        DngCompression::Uncompressed,
        DngPhotometricConversion::Original,
        &CompressionParams::default(),
    )
    .unwrap();
    main.finalize().unwrap();
    dng.load_base_tags(&raw).unwrap();
    if let Some((taken, subseconds)) = capture {
        dng.exif_ifd_mut()
            .add_tag(rawler::tags::ExifTag::DateTimeOriginal, taken);
        dng.exif_ifd_mut()
            .add_tag(rawler::tags::ExifTag::SubSecTimeOriginal, subseconds);
    }
    if let Some(packet) = rated.packet {
        dng.xpacket(packet).unwrap();
    }
    if let Some(tag) = rated.tag {
        dng.root_ifd_mut()
            .add_tag(rawler::tags::ExifTag::Rating, tag);
    }
    dng.close().unwrap();
    std::fs::write(path, file.into_inner()).unwrap();
}

/// Overwrite the inline SHORT values of every entry for `tag` in a
/// TIFF's IFDs (the root chain and its SubIFDs): how a test damages a
/// DNG [`write_mosaic_dng`] wrote, a CFA repeat of 65535 a side, a raw
/// image compressed as nothing reads. Only entries of type SHORT whose
/// values fit inline (two at most) are touched; answers how many.
pub fn patch_short_tag(path: &Path, tag: u16, values: &[u16]) -> usize {
    let mut b = std::fs::read(path).unwrap();
    let little = &b[..2] == b"II";
    let u16_at = |b: &[u8], o: usize| {
        let x = [b[o], b[o + 1]];
        if little {
            u16::from_le_bytes(x)
        } else {
            u16::from_be_bytes(x)
        }
    };
    let u32_at = |b: &[u8], o: usize| {
        let x = [b[o], b[o + 1], b[o + 2], b[o + 3]];
        if little {
            u32::from_le_bytes(x)
        } else {
            u32::from_be_bytes(x)
        }
    };
    let put16 = |b: &mut Vec<u8>, o: usize, v: u16| {
        let x = if little {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        };
        b[o..o + 2].copy_from_slice(&x);
    };
    let mut patched = 0;
    let mut queue = vec![u32_at(&b, 4) as usize];
    let mut seen = std::collections::HashSet::new();
    while let Some(mut off) = queue.pop() {
        while off != 0 && off + 2 <= b.len() && seen.insert(off) {
            let n = u16_at(&b, off) as usize;
            for i in 0..n {
                let p = off + 2 + 12 * i;
                let (t, typ, count) = (u16_at(&b, p), u16_at(&b, p + 2), u32_at(&b, p + 4));
                if t == tag && typ == 3 && count as usize == values.len() && values.len() <= 2 {
                    for (k, v) in values.iter().enumerate() {
                        put16(&mut b, p + 8 + 2 * k, *v);
                    }
                    patched += 1;
                }
                if t == 0x14A {
                    if count == 1 {
                        queue.push(u32_at(&b, p + 8) as usize);
                    } else {
                        let at = u32_at(&b, p + 8) as usize;
                        for k in 0..count as usize {
                            queue.push(u32_at(&b, at + 4 * k) as usize);
                        }
                    }
                }
            }
            off = u32_at(&b, off + 2 + 12 * n) as usize;
        }
    }
    std::fs::write(path, b).unwrap();
    patched
}

/// A hand in a pass's reads over a network mount, for a test: called on
/// the read's own thread before it asks the disk anything about a file
/// (its read ahead, a move's carry, or a Lightroom take, in that order
/// for a file that has them), for a path under the folder it
/// was given. What it does there (sleep, wait on a flag) is how a test
/// makes a share slow or asleep.
pub type ReadHold = std::sync::Arc<dyn Fn(&Path) + Send + Sync>;

/// The holds, by the folder they are for: tests run side by side, each
/// in its own folder.
static HOLDS: std::sync::Mutex<Vec<(std::path::PathBuf, ReadHold)>> =
    std::sync::Mutex::new(Vec::new());

/// The hold for `path`, if a test has one on a folder above it, called.
pub(crate) fn held_read(path: &Path) {
    let hold = HOLDS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|(dir, _)| path.starts_with(dir))
        .map(|(_, h)| h.clone());
    if let Some(hold) = hold {
        hold(path);
    }
}

/// `hold` on every read under `dir`, made canonical, until the result is
/// dropped.
pub fn hold_reads(dir: &Path, hold: ReadHold) -> HeldReads {
    let dir = crate::canonical(dir).unwrap_or_else(|_| dir.to_path_buf());
    HOLDS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push((dir.clone(), hold));
    HeldReads(dir)
}

/// A hold on the reads under a folder, taken off when dropped.
pub struct HeldReads(std::path::PathBuf);

impl Drop for HeldReads {
    fn drop(&mut self) {
        HOLDS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|(d, _)| *d != self.0);
    }
}

/// A test's devices: the device id a path under the folder it was given
/// is on, as `st_dev` would say, for a test to mount and unmount a share
/// that is only a folder.
pub type Devices = std::sync::Arc<dyn Fn(&Path) -> u64 + Send + Sync>;

/// The faked devices, by the folder they are for.
static DEVICES: std::sync::Mutex<Vec<(std::path::PathBuf, Devices)>> =
    std::sync::Mutex::new(Vec::new());

/// The device of `path`, if a test fakes them under a folder above it:
/// not there, an error, as the disk says.
pub(crate) fn faked_device(path: &Path) -> Option<std::io::Result<Option<u64>>> {
    let devices = DEVICES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|(dir, _)| path.starts_with(dir))
        .map(|(_, d)| d.clone())?;
    Some(std::fs::metadata(path).map(|_| Some(devices(path))))
}

/// `devices` for every path under `dir`, made canonical, until the result
/// is dropped.
pub fn fake_devices(dir: &Path, devices: Devices) -> FakedDevices {
    let dir = crate::canonical(dir).unwrap_or_else(|_| dir.to_path_buf());
    DEVICES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push((dir.clone(), devices));
    FakedDevices(dir)
}

/// Devices faked under a folder, taken off when dropped.
pub struct FakedDevices(std::path::PathBuf);

impl Drop for FakedDevices {
    fn drop(&mut self) {
        DEVICES
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|(d, _)| *d != self.0);
    }
}

/// A library at `db` of `rows` made-up rows, for a measurement: nothing
/// is on the disk but the index. Under `at`, `roots` roots, one holding
/// four rows in five, one a single row, and the rest an even share, in
/// folders of 200. Of each ten rows, eight are four raws with the
/// camera's JPEG beside each, one a raw alone, and one a JPEG alone.
/// The roots, the largest first.
pub fn write_index(
    db: &Path,
    at: &Path,
    roots: usize,
    rows: usize,
) -> crate::Result<Vec<std::path::PathBuf>> {
    assert!(roots > 2, "a large root, one of a single row, and others");
    let lib = crate::Library::open(db)?;
    let list: Vec<_> = (0..roots).map(|r| at.join(format!("root{r:02}"))).collect();
    let large = rows * 4 / 5;
    let each = (rows - large - 1) / (roots - 2);
    let mut left = rows;
    let tx = lib.conn.unchecked_transaction()?;
    {
        let mut stmt = tx.prepare(
            "INSERT INTO files (path, folder, folder_text, name, size, mtime, hash) \
             VALUES (?, ?, ?, ?, 0, 0, ?)",
        )?;
        for (r, root) in list.iter().enumerate() {
            let of = match r {
                0 => large,
                1 => 1,
                _ if r + 1 == roots => left,
                _ => each,
            };
            left -= of;
            for i in 0..of {
                let folder = root.join(format!("shoot{:04}", i / 200));
                let name = match i % 10 {
                    n @ 0..8 => format!("IMG_{:06}.{}", i / 2, ["CR3", "JPG"][n % 2]),
                    8 => format!("RAW_{i:06}.CR3"),
                    _ => format!("JPEG_{i:06}.JPG"),
                };
                stmt.execute(rusqlite::params![
                    crate::path_bytes(&folder.join(&name)),
                    crate::path_bytes(&folder),
                    folder.to_string_lossy(),
                    name,
                    format!("{r}-{i}"),
                ])?;
            }
        }
    }
    tx.commit()?;
    lib.conn.execute_batch("ANALYZE")?;
    Ok(list)
}
