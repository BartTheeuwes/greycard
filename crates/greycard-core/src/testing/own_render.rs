// SPDX-License-Identifier: GPL-3.0-or-later
//! A small DNG that carries its own render, as a phone's does
//! (`RawFrame::own_render`): a 12 by 10 mosaic written through rawler's
//! writer, with a `ProfileToneCurve` on IFD 0 and a 2 by 2 gain table
//! map, gains 1 to 2 by brightness, where the file says. And a linear
//! one, three samples a pixel and white at 65535 as a Galaxy's is,
//! with or without a map, a curve, and a `BaselineExposure`
//! ([`linear_dng`]).

use ::rawler::cfa::{CFA, PlaneColor};
use ::rawler::decoders::Camera;
use ::rawler::dng::writer::DngWriter;
use ::rawler::dng::{
    CompressionParams, CropMode, DNG_VERSION_V1_4, DngCompression, DngPhotometricConversion,
};
use ::rawler::formats::tiff::Value;
use ::rawler::pixarray::PixU16;
use ::rawler::rawimage::{
    BlackLevel, CFAConfig, RawImage, RawPhotometricInterpretation, WhiteLevel,
};
use ::rawler::tags::DngTag;

use crate::dcp::{Encoding, HueSatMap};
use crate::gain_table::{GainTableMap, map_bytes};

/// Where the map is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapAt {
    /// `ProfileGainTableMap` on the raw image's SubIFD, an iPhone's way.
    RawImage,
    /// `ProfileGainTableMap2` on IFD 0, the camera profile's.
    Profile,
}

/// The map the file carries.
pub fn map() -> GainTableMap {
    GainTableMap {
        points_v: 2,
        points_h: 2,
        points_n: 2,
        spacing_v: 1.0,
        spacing_h: 1.0,
        origin_v: 0.0,
        origin_h: 0.0,
        weights: [0.0, 0.0, 0.0, 0.0, 1.0],
        gamma: 1.0,
        gains: vec![1.0, 2.0, 1.0, 2.0, 1.0, 2.0, 1.0, 2.0],
    }
}

/// The DNG's bytes, its map kept at `at`.
pub fn own_render_dng(at: MapAt) -> Vec<u8> {
    let (w, h) = (12usize, 10usize);
    let data: Vec<u16> = (0..w * h).map(|i| 600 + (i as u16 * 37) % 900).collect();
    let cfa = CFA::new("RGGB");
    let mut camera = Camera::new();
    camera.make = "Test".into();
    camera.model = "Phone".into();
    camera.clean_make = camera.make.clone();
    camera.clean_model = camera.model.clone();
    camera.cfa = cfa.clone();
    let raw = RawImage::new(
        camera,
        PixU16::new_with(data, w, h),
        1,
        [1.0, 1.0, 1.0, f32::NAN],
        RawPhotometricInterpretation::Cfa(CFAConfig::new(&cfa, &PlaneColor::default())),
        Some(BlackLevel::new(&[100u16], 1, 1, 1)),
        Some(WhiteLevel::new(vec![4000])),
        false,
    );
    let mut file = std::io::Cursor::new(Vec::new());
    let mut dng = DngWriter::new(&mut file, DNG_VERSION_V1_4).expect("a writer");
    let mut main = match at {
        MapAt::RawImage => dng.subframe(0),
        MapAt::Profile => dng.subframe_on_root(0),
    };
    main.raw_image(
        &raw,
        CropMode::ActiveArea,
        DngCompression::Uncompressed,
        DngPhotometricConversion::Original,
        &CompressionParams::default(),
    )
    .expect("the raw image written");
    if at == MapAt::RawImage {
        main.ifd_mut().add_tag(
            DngTag::ProfileGainTableMap,
            Value::Undefined(map_bytes(&map(), false)),
        );
    }
    main.finalize().expect("the raw image's IFD");
    dng.load_base_tags(&raw).expect("the base tags");
    let root = dng.root_ifd_mut();
    root.add_tag(
        DngTag::ProfileToneCurve,
        Value::Float(vec![0.0, 0.0, 0.3, 0.55, 1.0, 1.0]),
    );
    if at == MapAt::Profile {
        root.add_tag(
            DngTag::ProfileGainTableMap2,
            Value::Undefined(map2_bytes(&map())),
        );
    }
    dng.close().expect("the DNG closed");
    file.into_inner()
}

/// `map` as `ProfileGainTableMap2` keeps it: the first tag's fields,
/// then f32 gains (type 3), a gamma of 1, and a range the f32 gains
/// ignore, then the gains.
fn map2_bytes(map: &GainTableMap) -> Vec<u8> {
    let mut bytes = map_bytes(
        &GainTableMap {
            gains: Vec::new(),
            ..map.clone()
        },
        false,
    );
    bytes.extend(3u32.to_le_bytes());
    for v in [1.0f32, 1.0, 1.0] {
        bytes.extend(v.to_le_bytes());
    }
    for g in &map.gains {
        bytes.extend(g.to_le_bytes());
    }
    bytes
}

/// What a [`linear_dng`] carries.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Linear {
    /// Every sample of the flat grey frame, of 65535.
    pub level: u16,
    /// A gain table map, as `ProfileGainTableMap2` on IFD 0: [`map`]'s
    /// shape with every gain `Some` says.
    pub gain: Option<f32>,
    /// IFD 0's `ProfileToneCurve`, the one [`own_render_dng`] carries.
    pub curve: bool,
    /// IFD 0's `BaselineExposure`, stops.
    pub baseline: Option<f32>,
}

/// A 16 by 12 linear DNG of a flat grey, three samples a pixel, black
/// at zero and white at 65535, written through rawler's writer with
/// what `l` names: a Galaxy's Expert RAW file in small.
pub fn linear_dng(l: Linear) -> Vec<u8> {
    linear_dng_with(l, Vec::new())
}

/// [`linear_dng`] with `tags` on IFD 0 as well.
pub fn linear_dng_with(l: Linear, tags: Vec<(DngTag, Value)>) -> Vec<u8> {
    let raw = linear_raw(l.level);
    let mut file = std::io::Cursor::new(Vec::new());
    let mut dng = DngWriter::new(&mut file, DNG_VERSION_V1_4).expect("a writer");
    let mut main = dng.subframe_on_root(0);
    main.raw_image(
        &raw,
        CropMode::ActiveArea,
        DngCompression::Uncompressed,
        DngPhotometricConversion::Original,
        &CompressionParams::default(),
    )
    .expect("the raw image written");
    main.finalize().expect("the raw image's IFD");
    dng.load_base_tags(&raw).expect("the base tags");
    let root = dng.root_ifd_mut();
    if l.curve {
        root.add_tag(
            DngTag::ProfileToneCurve,
            Value::Float(vec![0.0, 0.0, 0.3, 0.55, 1.0, 1.0]),
        );
    }
    if let Some(stops) = l.baseline {
        root.add_tag(
            DngTag::BaselineExposure,
            ::rawler::formats::tiff::SRational::new((stops * 100.0).round() as i32, 100),
        );
    }
    if let Some(gain) = l.gain {
        let map = GainTableMap {
            gains: vec![gain; 8],
            ..map()
        };
        root.add_tag(
            DngTag::ProfileGainTableMap2,
            Value::Undefined(map2_bytes(&map)),
        );
    }
    for (tag, value) in tags {
        root.add_tag(tag, value);
    }
    dng.close().expect("the DNG closed");
    file.into_inner()
}

/// The tags of a camera profile's own tables, as a Pixel's DNG has them
/// on IFD 0: a hue map per illuminant, each with its illuminant's code
/// (the first beside `ColorMatrix1`, the second with a `ColorMatrix2`
/// like it), and a look table. Every table's encoding is written.
pub fn table_tags(maps: &[(u16, HueSatMap)], look: Option<&HueSatMap>) -> Vec<(DngTag, Value)> {
    use ::rawler::formats::tiff::SRational;
    let dims = |m: &HueSatMap| {
        Value::Long(vec![
            m.hue_divisions as u32,
            m.sat_divisions as u32,
            m.val_divisions as u32,
        ])
    };
    let data = |m: &HueSatMap| Value::Float(m.data.iter().flatten().copied().collect());
    let encoding = |m: &HueSatMap| Value::Long(vec![u32::from(m.encoding == Encoding::Srgb)]);
    let mut tags = Vec::new();
    let numbered = [
        (
            DngTag::CalibrationIlluminant1,
            DngTag::ColorMatrix1,
            DngTag::ProfileHueSatMapData1,
        ),
        (
            DngTag::CalibrationIlluminant2,
            DngTag::ColorMatrix2,
            DngTag::ProfileHueSatMapData2,
        ),
    ];
    let matrix = crate::color::WORKING_SPACE
        .from_xyz_matrix()
        .expect("the working space has a matrix");
    for ((code, map), (illuminant, color, table)) in maps.iter().zip(numbered) {
        tags.push((illuminant, Value::Short(vec![*code])));
        let rows = matrix.rows.iter().flatten();
        tags.push((
            color,
            Value::SRational(
                rows.map(|v| SRational::new((v * 10_000.0).round() as i32, 10_000))
                    .collect(),
            ),
        ));
        tags.push((table, data(map)));
    }
    if let Some((_, map)) = maps.first() {
        tags.push((DngTag::ProfileHueSatMapDims, dims(map)));
        tags.push((DngTag::ProfileHueSatMapEncoding, encoding(map)));
    }
    if let Some(look) = look {
        tags.push((DngTag::ProfileLookTableDims, dims(look)));
        tags.push((DngTag::ProfileLookTableData, data(look)));
        tags.push((DngTag::ProfileLookTableEncoding, encoding(look)));
    }
    tags
}

/// A Galaxy's Expert RAW file's layout in small: the linear raw image
/// in IFD 0 (`NewSubFileType` 0) with its `ProfileGainTableMap`
/// (0xCD2D, gains of `gain`), a `BaselineExposure` of `baseline`, no
/// tone curve, and an `OpcodeList2` of four `GainMap`s of gain one,
/// a plane each and the last over all three; a `DNGPrivateData` of the
/// maker's; and a JPEG preview of the
/// same size, YCbCr, `NewSubFileType` 1, as its SubIFD.
pub fn galaxy_dng(level: u16, gain: f32, baseline: f32) -> Vec<u8> {
    galaxy_dng_with_gain_map(level, gain, baseline, 1.0)
}

/// [`galaxy_dng`] with the last of its `GainMap`s, the one over all
/// three planes, of gain `last`: the frame is `last` times as bright
/// once the maps are applied.
pub fn galaxy_dng_with_gain_map(level: u16, gain: f32, baseline: f32, last: f32) -> Vec<u8> {
    let raw = linear_raw(level);
    let (w, h) = (raw.width as u32, raw.height as u32);
    let mut file = std::io::Cursor::new(Vec::new());
    let mut dng = DngWriter::new(&mut file, DNG_VERSION_V1_4).expect("a writer");
    let mut main = dng.subframe_on_root(0);
    main.raw_image(
        &raw,
        CropMode::ActiveArea,
        DngCompression::Uncompressed,
        DngPhotometricConversion::Original,
        &CompressionParams::default(),
    )
    .expect("the raw image written");
    main.finalize().expect("the raw image's IFD");
    let mut preview = dng.subframe(1);
    let picture = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
        w,
        h,
        image::Rgb([128, 128, 128]),
    ));
    preview
        .preview(&picture, 0.9, None)
        .expect("the preview written");
    preview.finalize().expect("the preview's IFD");
    dng.load_base_tags(&raw).expect("the base tags");
    let root = dng.root_ifd_mut();
    root.add_tag(
        DngTag::BaselineExposure,
        ::rawler::formats::tiff::SRational::new((baseline * 100.0).round() as i32, 100),
    );
    let map = GainTableMap {
        gains: vec![gain; 8],
        ..map()
    };
    root.add_tag(
        DngTag::ProfileGainTableMap,
        Value::Undefined(map_bytes(&map, false)),
    );
    let lists: Vec<(u32, u32, f32)> = vec![(0, 1, 1.0), (1, 1, 1.0), (2, 1, 1.0), (0, 3, last)];
    let mut list = (lists.len() as u32).to_be_bytes().to_vec();
    for (plane, planes, gain) in lists {
        let params = gain_map_bytes(w, h, plane, planes, gain);
        list.extend(9u32.to_be_bytes());
        list.extend([1, 3, 0, 0]);
        list.extend(0u32.to_be_bytes());
        list.extend((params.len() as u32).to_be_bytes());
        list.extend(params);
    }
    root.add_tag(DngTag::OpcodeList2, Value::Undefined(list));
    // The maker's own private data, which is no merge tag of ours.
    root.add_tag(
        DngTag::DNGPrivateData,
        Value::Byte(b"Samsung\0maker data".to_vec()),
    );
    dng.close().expect("the DNG closed");
    file.into_inner()
}

/// A `GainMap` opcode's parameters (DNG 1.7, opcode 9) over a whole
/// `w` by `h` image: two by two points of gain `gain`, on `planes`
/// planes from `plane`.
fn gain_map_bytes(w: u32, h: u32, plane: u32, planes: u32, gain: f32) -> Vec<u8> {
    let mut out = Vec::new();
    for v in [0, 0, h, w, plane, planes, 1, 1, 2, 2] {
        out.extend(v.to_be_bytes());
    }
    for v in [1.0f64, 1.0, 0.0, 0.0] {
        out.extend(v.to_be_bytes());
    }
    out.extend(1u32.to_be_bytes());
    for _ in 0..4 {
        out.extend(gain.to_be_bytes());
    }
    out
}

/// A 16 by 12 linear raw image of a flat grey at `level` of 65535,
/// three samples a pixel, in the working space's primaries.
fn linear_raw(level: u16) -> RawImage {
    let (w, h) = (16usize, 12usize);
    linear_raw_of(w, h, vec![level; w * h * 3])
}

/// A `w` by `h` linear DNG, three samples a pixel, uncompressed, of a
/// ramp left to right: a film scan's shape, for a test of what its
/// decode and develop hold.
pub fn linear_dng_sized(w: usize, h: usize) -> Vec<u8> {
    let mut samples = Vec::with_capacity(w * h * 3);
    for _ in 0..h {
        for x in 0..w {
            let v = (1000 + x * 60000 / w.max(1)) as u16;
            samples.extend([v, v, v]);
        }
    }
    let raw = linear_raw_of(w, h, samples);
    let mut file = std::io::Cursor::new(Vec::new());
    let mut dng = DngWriter::new(&mut file, DNG_VERSION_V1_4).expect("a writer");
    let mut main = dng.subframe_on_root(0);
    main.raw_image(
        &raw,
        CropMode::ActiveArea,
        DngCompression::Uncompressed,
        DngPhotometricConversion::Original,
        &CompressionParams::default(),
    )
    .expect("the raw image written");
    main.finalize().expect("the raw image's IFD");
    dng.load_base_tags(&raw).expect("the base tags");
    dng.close().expect("the DNG closed");
    file.into_inner()
}

fn linear_raw_of(w: usize, h: usize, samples: Vec<u16>) -> RawImage {
    let mut camera = Camera::new();
    camera.make = "Test".into();
    camera.model = "Linear Phone".into();
    camera.clean_make = camera.make.clone();
    camera.clean_model = camera.model.clone();
    // The working space's own primaries under D65, so a grey of equal
    // samples is a neutral of the same level.
    let m = crate::color::WORKING_SPACE
        .from_xyz_matrix()
        .expect("the working space has a matrix");
    camera.color_matrix.insert(
        ::rawler::imgop::xyz::Illuminant::D65,
        m.rows.iter().flatten().map(|v| *v as f32).collect(),
    );
    RawImage::new(
        camera,
        PixU16::new_with(samples, w * 3, h),
        3,
        [1.0, 1.0, 1.0, f32::NAN],
        RawPhotometricInterpretation::LinearRaw,
        Some(BlackLevel::new(&[0u16, 0, 0], 1, 1, 3)),
        Some(WhiteLevel::new(vec![65535; 3])),
        false,
    )
}
