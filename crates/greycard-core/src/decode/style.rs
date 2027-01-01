//! The maker's rendering settings on a raw: the picture style or film
//! simulation the camera's own JPEG was rendered with, the
//! scene-adaptive settings that bend it frame by frame, and whether the
//! camera corrected the lens's vignetting.
//!
//! The camera match groups frames by these and fits only the frames a
//! fixed style rendered, so each value here is read from the maker note
//! as exiv2 reads it, and checked against exiv2 on real files. rawler
//! decodes the file but does not expose the maker note's contents, so
//! a CR3's boxes and a RAF's JPEG are walked here with rawler's own
//! `formats::bmff` and `formats::tiff` parsers, and the TIFF-based raws
//! (NEF, ARW, RW2, ORF) with a small IFD reader of our own that holds
//! every count and offset to the file before it reads or allocates.
//!
//! Canon CR3, Fujifilm RAF, Nikon NEF, Sony ARW, Panasonic RW2, and
//! Olympus and OM System ORF are read: the style, the scene-adaptive
//! settings and the vignetting flag. A Hasselblad 3FR has no style to
//! choose: its JPEG is rendered one way, the camera's own, so it is
//! named by no style and only its EXIF color space is read
//! ([`hasselblad`]). A Leica M11's own DNG is read for its film style
//! ([`leica`]), and a Ricoh GR's DNG for its Image Control
//! ([`ricoh`]). Any other TIFF raw of those
//! makers (a Canon CR2, or a DNG, whose preview is its converter's
//! rendering rather than the camera's) is recognized and named, with
//! no style.
//!
//! A setting the reader expects and cannot find or cannot name counts
//! as on, marked `known: false`, so a frame is never called fixed on a
//! guess. What the reader does not see yet: the per-style tweaks that
//! change the rendering without adapting to the scene, Canon's
//! Contrast, Saturation and Color tone for the style, Fujifilm's
//! Clarity, a Nikon Picture Control's fixed
//! sharpening, contrast, brightness, saturation and hue steps, Sony's
//! contrast, saturation, sharpness and Creative Look fade, shadows and
//! highlights, a Panasonic Photo Style's contrast, saturation and
//! the like, and an Olympus Picture Mode's saturation, contrast,
//! sharpness, hue and effect steps (and the Custom Saturation,
//! Contrast and Sharpness that go with them), and a Leica film style's
//! Contrast and Saturation. A group may mix frames that differ in
//! them.
//!
//! The tag numbers, array indexes and the names of their values follow
//! exiv2's maker note tables, `src/canonmn_int.cpp`, `src/fujimn_int.cpp`,
//! `src/nikonmn_int.cpp`, `src/sonymn_int.cpp`,
//! `src/panasonicmn_int.cpp` and `src/olympusmn_int.cpp` at
//! <https://github.com/Exiv2/exiv2>, GPL-2.0-or-later, copyright the
//! Exiv2 authors. The names were taken from exiv2's own output on real
//! and exiv2-written files. The layout
//! of the second and third versions of Nikon's Picture Control record,
//! which exiv2 reads with the first version's offsets, follows
//! ExifTool's `lib/Image/ExifTool/Nikon.pm` (PictureControl2 and
//! PictureControl3), Panasonic's Filter Settings tag, which exiv2
//! does not list, follows `lib/Image/ExifTool/Panasonic.pm`
//! (FilterEffect), and Olympus's Tone Level and Stacked Image tags,
//! which exiv2 does not name, follow `lib/Image/ExifTool/Olympus.pm`
//! (ToneLevel, StackedImage), Fujifilm's grain size and the scale of
//! its white balance shift follow `lib/Image/ExifTool/FujiFilm.pm`
//! (GrainEffectSize, WhiteBalanceFineTune), and a Ricoh GR's maker note, which
//! exiv2 does not read in a DNG, follows `lib/Image/ExifTool/Pentax.pm`
//! (ImageTone, DynamicRangeExpansion, ShadowCorrection, LensCorr,
//! ColorInfo) and `lib/Image/ExifTool/MakerNotes.pm`
//! (MakerNoteRicohPentax), copyright Phil Harvey, distributed under
//! the same terms as Perl (the GPL or the Artistic License); each was
//! checked on the bytes of real files. Leica's film style tag and the
//! GR's Image Control parameters (0x0247) are named by neither, and
//! are ours. The reading code is ours.
//!
//! A setting on that renders in place of the style (a scene mode, a
//! picture effect, an in-camera HDR) takes the frame out of its
//! style's group, as a setting not known does; one that bends the
//! style's tone per scene leaves it in, not fixed
//! ([`AdaptiveKind`]).

use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek, SeekFrom};
use std::path::Path;

use ::rawler::bits::Endian;
use ::rawler::formats::bmff::{BmffError, FileBox};
use ::rawler::formats::tiff::reader::TiffReader;
use ::rawler::formats::tiff::{IFD, Value};

use super::focus::{RAF_HEAD, raf_cropped_size};
use super::rawler_backend::{RAF_MAGIC, be_u32_at, guarded, half_copy_at};
use crate::error::{Error, Result};
use crate::raw::{CameraFrame, Rect};

/// Who made the camera, as far as the reader tells makers apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Maker {
    Canon,
    Fujifilm,
    Nikon,
    Sony,
    Panasonic,
    /// Olympus, whose Make is "OLYMPUS IMAGING CORP.", "OLYMPUS
    /// CORPORATION" or "OLYMPUS OPTICAL CO.,LTD".
    Olympus,
    /// OM Digital Solutions, Olympus's camera business since 2021 and
    /// the OM System bodies' Make. The same maker note as Olympus's.
    OmDigital,
    /// Hasselblad, whose bodies render their JPEG one way
    /// ([`hasselblad`]).
    Hasselblad,
    /// Leica, whose Make is "Leica Camera AG" ([`leica`]).
    Leica,
    /// Ricoh, whose Make is "RICOH IMAGING COMPANY, LTD." ([`ricoh`]).
    /// The Pentax bodies Ricoh made carry the same Make; only a GR is
    /// read, and [`CameraStyle::read`] returns `None` for the others,
    /// as for a maker not read.
    Ricoh,
    /// Any other maker. [`CameraStyle::read`] returns `None` for one.
    Other,
}

impl Maker {
    /// The maker named by an EXIF `Make` string.
    pub fn from_make(make: &str) -> Maker {
        let make = make.trim().to_ascii_lowercase();
        if make.starts_with("canon") {
            Maker::Canon
        } else if make.starts_with("fujifilm") {
            Maker::Fujifilm
        } else if make.starts_with("nikon") {
            Maker::Nikon
        } else if make.starts_with("sony") {
            Maker::Sony
        } else if make.starts_with("panasonic") {
            Maker::Panasonic
        } else if make.starts_with("olympus") {
            Maker::Olympus
        } else if make.starts_with("om digital") {
            Maker::OmDigital
        } else if make.starts_with("hasselblad") {
            Maker::Hasselblad
        } else if make.starts_with("leica") {
            Maker::Leica
        } else if make.starts_with("ricoh") {
            Maker::Ricoh
        } else {
            Maker::Other
        }
    }

    /// The maker's name as a group key begins with it: the start of
    /// the Make the camera writes, as a look's name strips it after the
    /// body's.
    pub fn name(self) -> &'static str {
        match self {
            Maker::Canon => "Canon",
            Maker::Fujifilm => "Fujifilm",
            Maker::Nikon => "Nikon",
            Maker::Sony => "Sony",
            Maker::Panasonic => "Panasonic",
            Maker::Olympus => "Olympus",
            Maker::OmDigital => "OM Digital Solutions",
            Maker::Hasselblad => "Hasselblad",
            Maker::Leica => "Leica",
            Maker::Ricoh => "Ricoh",
            Maker::Other => "Other",
        }
    }
}

/// What an adaptive setting does to the camera's rendering when it is
/// on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdaptiveKind {
    /// Bends the style's tone per scene and leaves the style in charge:
    /// Canon's Auto Lighting Optimizer and Highlight Tone Priority,
    /// Fujifilm's Dynamic Range, Nikon's Active D-Lighting, Sony's DRO,
    /// Panasonic's Intelligent D-Range, Olympus's Gradation. A frame
    /// with one on is still of its style's group, and fills a group
    /// short of fixed frames.
    Tone,
    /// Renders in place of the style, or draws over it: a scene or
    /// intelligent auto mode, a picture effect or filter, an in-camera
    /// HDR. A frame with one on is of no group.
    Replaces,
}

/// How far, or to what, a setting that is on was set, where the
/// reader says: what `greycard info` prints after its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdaptiveValue {
    /// A step off the style's default: Contrast +4.
    Step(i32),
    /// A named level: Auto, Low.
    Level(&'static str),
}

impl std::fmt::Display for AdaptiveValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AdaptiveValue::Step(v) => write!(f, "{v:+}"),
            AdaptiveValue::Level(l) => f.write_str(l),
        }
    }
}

/// One of the maker's scene-adaptive settings and whether it was on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Adaptive {
    pub name: &'static str,
    pub on: bool,
    /// False when the file did not carry the setting or carried a value
    /// the reader cannot name; `on` is then true, and the frame is of
    /// no group.
    pub known: bool,
    pub kind: AdaptiveKind,
    /// What it was set to, where the reader says; `None` for most.
    pub value: Option<AdaptiveValue>,
}

impl Adaptive {
    fn known(name: &'static str, on: bool) -> Adaptive {
        Adaptive {
            name,
            on,
            known: true,
            kind: AdaptiveKind::Tone,
            value: None,
        }
    }

    fn unknown(name: &'static str) -> Adaptive {
        Adaptive {
            name,
            on: true,
            known: false,
            kind: AdaptiveKind::Tone,
            value: None,
        }
    }

    /// A tone setting on at `value`.
    fn set(name: &'static str, value: AdaptiveValue) -> Adaptive {
        Adaptive {
            value: Some(value),
            ..Adaptive::known(name, true)
        }
    }

    /// The same setting, one that replaces the style.
    fn replacing(self) -> Adaptive {
        Adaptive {
            kind: AdaptiveKind::Replaces,
            ..self
        }
    }

    /// Whether this setting takes the frame out of its style's group:
    /// one that replaces the style and is on, or one not known.
    fn ungroups(&self) -> bool {
        !self.known || (self.on && self.kind == AdaptiveKind::Replaces)
    }
}

/// The rendering settings a raw carries for its camera JPEG.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraStyle {
    pub maker: Maker,
    /// The picture style or film simulation as the maker names it:
    /// "Faithful", "Standard", "Auto", "Reala Ace", "Provia". A code
    /// the reader has no name for is `Unknown (code)`. `None` when the
    /// file does not say or the maker's tags are not read.
    pub style: Option<String>,
    /// Whether [`CameraStyle::style`] renders every frame the same
    /// way: false for a style that adapts to the scene itself (Canon's
    /// Auto, or a user style built on it) and for one the reader cannot
    /// name. True with no style for a maker whose bodies render one way
    /// and name it no style: Hasselblad.
    pub style_fixed: bool,
    /// The preset a user-defined style was built on, where the maker
    /// says: Canon's User Def. 1 to 3.
    pub base: Option<String>,
    /// Each scene-adaptive setting the maker has and whether it was on,
    /// in the maker's order. One the file leaves out or gives a value
    /// the reader cannot name is listed on and not known. Fujifilm's
    /// highlight and shadow tone, and Olympus's highlight, shadow and
    /// midtone, are listed only when they were moved off zero.
    pub adaptive: Vec<Adaptive>,
    /// The camera's own vignetting correction, where the file says.
    pub peripheral_correction: Option<bool>,
    /// Deterministic non-neutral settings on top of a fixed style at
    /// DR100, DR200, or DR400 (Manual or DR Auto): Fujifilm's Color,
    /// Color Chrome Effect, Color Chrome FX Blue, Highlight Tone,
    /// Shadow Tone, and look-side white balance shift, formatted in
    /// canonical order for naming a recipe group. `None` for neutral
    /// frames, Wide modes, D-Range Priority, unknown tag values, and
    /// other makers.
    pub recipe: Option<String>,
    /// What was set on top of the style, in words to show: "DR400,
    /// Color +2, Highlight -1, WB R+2 B-5". Unlike
    /// [`CameraStyle::recipe`], which names a group to fit, it is there
    /// at any dynamic range, says the white balance shift and the grain
    /// too, and leaves out a value not known. `None` with everything
    /// neutral, and for makers other than Fujifilm.
    pub settings: Option<String>,
}

impl CameraStyle {
    fn bare(maker: Maker) -> CameraStyle {
        CameraStyle {
            maker,
            style: None,
            style_fixed: false,
            base: None,
            adaptive: Vec::new(),
            peripheral_correction: None,
            recipe: None,
            settings: None,
        }
    }

    /// The rendering settings of the raw at `path`. `None` for a TIFF
    /// raw whose maker is not one of [`Maker`]'s named ones or is a Ricoh
    /// that is not a GR, and for a file that is neither a CR3, a RAF nor
    /// TIFF-based (a Canon CRW among them). An error is a
    /// file that could not be read, a CR3, RAF, NEF, ARW, RW2, ORF, M11
    /// DNG, or Ricoh GR DNG whose boxes or maker note are damaged, or a
    /// file that
    /// begins like a TIFF (`II`/`MM`) and is not a valid one.
    pub fn read(path: &Path) -> Result<Option<CameraStyle>> {
        guarded(
            || half_copy_at(path),
            || read_stream(BufReader::new(File::open(path)?)),
        )
    }

    /// A fixed style with every adaptive setting off: frames with this
    /// can be fitted.
    pub fn is_fixed(&self) -> bool {
        self.group_key().is_some() && self.adaptive.iter().all(|a| !a.on)
    }

    /// One line of what was read, as `greycard info` prints it: the
    /// group and "(fixed)" for a frame the match fits on; else the
    /// maker and style, "not fixed" (of its group) or "no group", and
    /// why: each setting on, with its value where the reader has one,
    /// and each not read. The camera's vignetting correction follows
    /// where the file says.
    pub fn summary(&self) -> String {
        let head = match (&self.style, self.style_fixed) {
            (Some(style), _) => format!("{} {style}", self.maker.name()),
            (None, true) => self.maker.name().to_string(),
            (None, false) => format!("{}, no style", self.maker.name()),
        };
        let mut out = if self.is_fixed() {
            format!("{head} (fixed)")
        } else {
            let mut why = Vec::new();
            if self.style.is_some() && !self.style_fixed {
                why.push("style not fixed".to_string());
            }
            for a in self.adaptive.iter().filter(|a| a.on) {
                why.push(match (a.known, a.value) {
                    (false, _) => format!("{} not read", a.name),
                    (true, Some(v)) => format!("{} {v}", a.name),
                    (true, None) => a.name.to_string(),
                });
            }
            let verdict = match self.group_key() {
                Some(_) => "not fixed",
                None => "no group",
            };
            match why.is_empty() {
                true if self.style.is_none() && !self.style_fixed => head,
                true => format!("{head}, {verdict}"),
                false => format!("{head}, {verdict}: {}", why.join(", ")),
            }
        };
        if let Some(on) = self.peripheral_correction {
            let on = if on { "on" } else { "off" };
            out.push_str(&format!("; peripheral correction {on}"));
        }
        out
    }

    /// The name frames are grouped under for a fit, the maker and the
    /// style: "Canon Faithful", "Fujifilm Reala Ace"; the maker alone,
    /// "Hasselblad", for one rendering that names no style. `None` when
    /// there is no style and the rendering is not fixed, when the style
    /// is itself adaptive, when a setting
    /// that replaces the style is on ([`AdaptiveKind::Replaces`]), and
    /// when a setting is not known: such a frame was not rendered by
    /// its style, or may not have been, and is never sampled for the
    /// style's fit. A tone setting on leaves the key: the frame is of
    /// the group, not fixed, and fills a group short of fixed frames.
    /// The key does not name the body; a caller fitting per body adds
    /// the model.
    pub fn group_key(&self) -> Option<String> {
        if self.adaptive.iter().any(Adaptive::ungroups) {
            return None;
        }
        match &self.style {
            _ if !self.style_fixed => None,
            Some(style) => Some(format!("{} {style}", self.maker.name())),
            None => Some(self.maker.name().to_string()),
        }
    }
}

/// [`CameraStyle::read`] on any seekable source, unguarded.
pub(crate) fn read_stream(mut file: impl Read + Seek) -> Result<Option<CameraStyle>> {
    let mut head = [0u8; 16];
    let n = read_up_to(&mut file, &mut head)?;
    let head = &head[..n];
    file.seek(SeekFrom::Start(0))?;

    if head.len() >= 12 && &head[4..8] == b"ftyp" && &head[8..12] == b"crx " {
        return canon_cr3(file).map(Some);
    }
    if head.starts_with(RAF_MAGIC) {
        return fujifilm_raf(file).map(Some);
    }
    // A Canon CRW is a CIFF heap behind an `II` head, no TIFF: a maker
    // not read, never a damaged one.
    if head.get(6..14) == Some(&b"HEAPCCDR"[..]) {
        return Ok(None);
    }
    if head.starts_with(b"II") || head.starts_with(b"MM") {
        let mut tiff = Tiff::new(file)?;
        let (ifd0, endian) = tiff_ifd0(&mut tiff)?;
        let make = find(&ifd0, TAG_MAKE)
            .and_then(|f| tiff.ascii(&f))
            .unwrap_or_default();
        let maker = Maker::from_make(&make);
        let note = |tiff: &mut Tiff<_>| maker_note(tiff, &ifd0, endian);
        return Ok(Some(match maker {
            Maker::Other => return Ok(None),
            // Before the DNG's arm: a Hasselblad DNG is no body's own.
            Maker::Hasselblad => match hasselblad(&mut tiff, &ifd0, endian)? {
                Some(style) => style,
                None => return Ok(None),
            },
            // Before the DNG's arm too: an M11's DNG is the camera's own.
            Maker::Leica => leica(&mut tiff, &ifd0, endian)?,
            // And a GR's: it writes no other raw.
            Maker::Ricoh => match ricoh(&mut tiff, &ifd0, endian)? {
                Some(style) => style,
                None => return Ok(None),
            },
            // A DNG's preview is its converter's rendering, not the
            // camera's, so it has no style to fit even where the
            // maker note came along.
            _ if find(&ifd0, TAG_DNG_VERSION).is_some() => CameraStyle::bare(maker),
            Maker::Nikon => match note(&mut tiff)? {
                Some(note) => nikon_from_note(&mut tiff, &note)?,
                None => CameraStyle::bare(maker),
            },
            Maker::Sony => match note(&mut tiff)? {
                Some(note) => sony_from_note(&mut tiff, &note)?,
                None => CameraStyle::bare(maker),
            },
            Maker::Panasonic => match note(&mut tiff)? {
                Some(note) => panasonic_from_note(&mut tiff, &note)?,
                None => panasonic_from_jpeg(&mut tiff, &ifd0)?,
            },
            Maker::Olympus | Maker::OmDigital => match note(&mut tiff)? {
                Some(note) => olympus_from_note(&mut tiff, &note, maker)?,
                None => CameraStyle::bare(maker),
            },
            Maker::Canon | Maker::Fujifilm => CameraStyle::bare(maker),
        }));
    }
    Ok(None)
}

/// A merge's tag from a DNG's IFD0, read as the style is, with no
/// decode: `None` for a file that is not TIFF-based, or whose
/// `DNGPrivateData` is missing or another maker's. A damaged file's
/// error says "merge tag", not the style reader's "maker note", so
/// the log tells this read from the style read that follows it.
pub(crate) fn merge_tag_stream(file: impl Read + Seek) -> Result<Option<crate::merge::Tag>> {
    read_merge_tag(file).map_err(|e| match e {
        Error::Decode(m) => Error::Decode(m.replacen("maker note: ", "merge tag: ", 1)),
        e => e,
    })
}

/// What a DNG's IFD 0 says toward a new edit's start, read with no
/// decode: whether it carries its own render,
/// its maker's `BaselineExposure` by the rule the decode's frame
/// follows ([`crate::raw::makers_baseline`]), and the body it names
/// (`Make` and `Model`, trimmed), which that baseline is weighed
/// against. Nothing for a file that is not TIFF-based.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DngStart {
    /// Whether the file carries its own render (`RawFrame::own_render`),
    /// by the rule the decode's frame follows
    /// ([`crate::raw::offers_own_render`]) on the tags where the decoder
    /// reads them: `ProfileGainTableMap2` on IFD 0, or
    /// `ProfileGainTableMap` on the raw image's IFD (the first of IFD 0
    /// and its SubIFDs that is a full image, `NewSubFileType` 0, with a
    /// compression rawler reads, as rawler finds it: IFD 0 in a linear
    /// DNG, a SubIFD in an iPhone's); `DNGPrivateData` on IFD 0 that is
    /// a merge tag of ours; and a `BaselineExposure` under a `Software`
    /// of ours.
    pub own_render: bool,
    pub makers_baseline: Option<f32>,
    pub make: String,
    pub model: String,
}

/// [`DngStart`] read from `file`.
pub(crate) fn dng_start_stream(file: impl Read + Seek) -> Result<DngStart> {
    const GAIN_TABLE: u16 = 52525;
    const GAIN_TABLE_2: u16 = 52544;
    const SUB_IFDS: u16 = 330;
    const SOFTWARE: u16 = 305;
    const BASELINE_EXPOSURE: u16 = 50730;
    let mut tiff = Tiff::new(file)?;
    let head = tiff.read_at(0, 2.min(tiff.len))?;
    if head != b"II" && head != b"MM" {
        return Ok(DngStart::default());
    }
    let (ifd0, endian) = tiff_ifd0(&mut tiff)?;
    let merged = find(&ifd0, TAG_DNG_PRIVATE_DATA)
        .filter(|f| matches!(f.typ, 1 | 7))
        .and_then(|f| tiff.bytes(&f))
        .and_then(|b| crate::merge::Tag::parse(&b))
        .is_some();
    // A signed or unsigned rational, as the decoder reads the tag on
    // IFD 0, and past sixteen stops either way a damaged tag.
    let baseline = find(&ifd0, BASELINE_EXPOSURE)
        .filter(|f| matches!(f.typ, 5 | 10) && f.count >= 1)
        .and_then(|f| {
            let b = tiff.read_at(f.at, 8).ok()?;
            let (n, d) = (u32_of(endian, &b[0..4]), u32_of(endian, &b[4..8]));
            let v = if f.typ == 10 {
                f64::from(n as i32) / f64::from(d as i32)
            } else {
                f64::from(n) / f64::from(d)
            };
            (d != 0).then_some(v as f32)
        })
        .filter(|v| v.is_finite() && v.abs() <= 16.0);
    let text = |tiff: &mut Tiff<_>, tag: u16| {
        find(&ifd0, tag)
            .and_then(|f| tiff.ascii(&f))
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    };
    let (make, model) = (text(&mut tiff, 271), text(&mut tiff, 272));
    let ours = find(&ifd0, BASELINE_EXPOSURE).is_some()
        && find(&ifd0, SOFTWARE)
            .and_then(|f| tiff.ascii(&f))
            .is_some_and(|s| crate::raw::is_ours(&s));
    let raw_image = |tiff: &mut Tiff<_>, ifd: &[Field]| {
        let compression = find(ifd, 259).and_then(|f| tiff.int(&f));
        let subfile = find(ifd, 254).and_then(|f| tiff.int(&f)).unwrap_or(0);
        subfile == 0 && matches!(compression, Some(1 | 7 | 8 | 0x884c | 52546))
    };
    let mut map = find(&ifd0, GAIN_TABLE_2).is_some();
    if !map {
        let mut ifds = vec![ifd0.clone()];
        let subs = find(&ifd0, SUB_IFDS)
            .and_then(|f| tiff.ints(&f))
            .unwrap_or_default();
        for at in subs.into_iter().take(8) {
            if let Ok(ifd) = tiff.ifd(at as u64, 0, endian) {
                ifds.push(ifd);
            }
        }
        if let Some(raw) = ifds.iter().find(|ifd| raw_image(&mut tiff, ifd)) {
            map = find(raw, GAIN_TABLE).is_some();
        }
    }
    Ok(DngStart {
        own_render: crate::raw::offers_own_render(map, ours, merged),
        makers_baseline: crate::raw::makers_baseline(baseline, ours, merged),
        make,
        model,
    })
}

/// A gain table map's tag as one IFD holds it ([`IfdFacts`]).
#[derive(Debug, Clone, PartialEq)]
pub struct MapFacts {
    /// Its count of bytes.
    pub bytes: u32,
    /// Points down, across, and of brightness, and the count of gains;
    /// or why it would not read.
    pub read: std::result::Result<(u32, u32, u32, usize), String>,
}

/// The tags of one IFD of a DNG that decide its own render, read from
/// the file with no decode: what `greycard info` prints.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct IfdFacts {
    /// Where it is: "IFD 0", "IFD 1", "IFD 0 SubIFD 2".
    pub name: String,
    pub new_subfile_type: Option<i64>,
    pub photometric: Option<i64>,
    pub size: Option<(i64, i64)>,
    pub baseline_exposure: Option<f64>,
    pub baseline_exposure_offset: Option<f64>,
    pub default_black_render: Option<i64>,
    /// `ProfileGainTableMap` (52525, 0xCD2D).
    pub gain_table: Option<MapFacts>,
    /// `ProfileGainTableMap2` (52544, 0xCD40).
    pub gain_table_2: Option<MapFacts>,
    /// `ProfileToneCurve`'s count of points.
    pub tone_curve_points: Option<u32>,
    /// `OpcodeList1` to `3`: each list's opcode ids, in order.
    pub opcode_lists: [Option<Vec<u32>>; 3],
    /// `DNGPrivateData`'s count of bytes, and whether it is a merge tag
    /// of ours.
    pub private_data: Option<(u32, bool)>,
}

/// Every IFD of a TIFF-based file that [`IfdFacts`] reads: IFD 0 and
/// its chain, and each one's SubIFDs, eight at most of each.
pub fn dng_facts_stream(file: impl Read + Seek) -> Result<Vec<IfdFacts>> {
    const MAX_READ: u64 = 256 << 20;
    let mut tiff = Tiff::new(file)?;
    let header = tiff.read_at(0, 8).map_err(|_| note_error("not a TIFF"))?;
    let endian = match &header[..2] {
        b"II" => Endian::Little,
        b"MM" => Endian::Big,
        _ => return Err(note_error("not a TIFF")),
    };
    let big = endian == Endian::Big;
    let whole = |tiff: &mut Tiff<_>, f: &Field| -> Option<Vec<u8>> {
        let size = type_size(f.typ)?.checked_mul(f.count as u64)?;
        (size <= MAX_READ).then(|| tiff.read_at(f.at, size).ok())?
    };
    let srational = |tiff: &mut Tiff<_>, f: &Field| -> Option<f64> {
        let b = tiff.read_at(f.at, 8).ok()?;
        let (n, d) = (
            u32_of(endian, &b[0..4]) as i32,
            u32_of(endian, &b[4..8]) as i32,
        );
        (d != 0).then(|| f64::from(n) / f64::from(d))
    };
    let mut seen = std::collections::HashSet::new();
    let mut todo: Vec<(String, u64)> = Vec::new();
    let mut next = u32_of(endian, &header[4..8]) as u64;
    for i in 0..8 {
        if next == 0 || !seen.insert(next) {
            break;
        }
        todo.push((format!("IFD {i}"), next));
        let n = u16_of(endian, &tiff.read_at(next, 2)?) as u64;
        next = u32_of(endian, &tiff.read_at(next + 2 + 12 * n, 4)?) as u64;
    }
    let mut out = Vec::new();
    let mut k = 0;
    while k < todo.len() {
        let (name, at) = todo[k].clone();
        k += 1;
        let ifd = tiff.ifd(at, 0, endian)?;
        let mut facts = IfdFacts {
            name: name.clone(),
            ..IfdFacts::default()
        };
        let int = |tiff: &mut Tiff<_>, tag| find(&ifd, tag).and_then(|f| tiff.int(&f));
        facts.new_subfile_type = int(&mut tiff, 254);
        facts.photometric = int(&mut tiff, 262);
        facts.size = int(&mut tiff, 256).zip(int(&mut tiff, 257));
        facts.default_black_render = int(&mut tiff, 51110);
        facts.baseline_exposure = find(&ifd, 50730).and_then(|f| srational(&mut tiff, &f));
        facts.baseline_exposure_offset = find(&ifd, 51109).and_then(|f| srational(&mut tiff, &f));
        for (tag, second) in [(52525u16, false), (52544, true)] {
            let Some(f) = find(&ifd, tag) else { continue };
            let read = match whole(&mut tiff, &f) {
                Some(b) => crate::gain_table::GainTableMap::parse(&b, big, second)
                    .map(|m| (m.points_v, m.points_h, m.points_n, m.gains.len())),
                None => Err("its bytes would not read".into()),
            };
            let map = Some(MapFacts {
                bytes: f.count,
                read,
            });
            if second {
                facts.gain_table_2 = map;
            } else {
                facts.gain_table = map;
            }
        }
        facts.tone_curve_points = find(&ifd, 50940).map(|f| f.count / 2);
        facts.private_data = find(&ifd, TAG_DNG_PRIVATE_DATA).map(|f| {
            let merge = matches!(f.typ, 1 | 7)
                && tiff
                    .bytes(&f)
                    .and_then(|b| crate::merge::Tag::parse(&b))
                    .is_some();
            (f.count, merge)
        });
        for (i, tag) in [51008u16, 51009, 51022].into_iter().enumerate() {
            facts.opcode_lists[i] = find(&ifd, tag).and_then(|f| whole(&mut tiff, &f)).map(|b| {
                crate::opcodes::parse_list(&b)
                    .iter()
                    .map(|o| o.id)
                    .collect()
            });
        }
        if let Some(subs) = find(&ifd, 330).and_then(|f| tiff.ints(&f)) {
            for (j, s) in subs.into_iter().take(8).enumerate() {
                if s > 0 && seen.insert(s as u64) {
                    todo.push((format!("{name} SubIFD {j}"), s as u64));
                }
            }
        }
        out.push(facts);
    }
    Ok(out)
}

fn read_merge_tag(file: impl Read + Seek) -> Result<Option<crate::merge::Tag>> {
    let mut tiff = Tiff::new(file)?;
    let head = tiff.read_at(0, 2.min(tiff.len))?;
    if head != b"II" && head != b"MM" {
        return Ok(None);
    }
    let (ifd0, _) = tiff_ifd0(&mut tiff)?;
    Ok(find(&ifd0, TAG_DNG_PRIVATE_DATA)
        .filter(|f| matches!(f.typ, 1 | 7))
        .and_then(|f| tiff.bytes(&f))
        .and_then(|b| crate::merge::Tag::parse(&b)))
}

pub(super) fn read_up_to(r: &mut impl Read, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match r.read(&mut buf[filled..])? {
            0 => break,
            n => filled += n,
        }
    }
    Ok(filled)
}

fn note_error(e: impl std::fmt::Display) -> Error {
    Error::Decode(format!("maker note: {e}"))
}

/// rawler's BMFF error prints its I/O case as a DNG write failure, so
/// say what was being read and what the I/O error was.
pub(super) fn boxes_error(e: BmffError) -> Error {
    Error::Decode(match e {
        BmffError::Io(io) => format!("reading the CR3 boxes: {io}"),
        BmffError::Parse(what) => format!("reading the CR3 boxes: {what}"),
    })
}

/// A TIFF's first IFD and its byte order, and nothing else: no chained
/// IFDs, no sub-IFDs. rawler's `GenericTiffReader` follows the
/// next-IFD chain with no cycle check when it is given no limit, so a
/// file whose IFD0 points back at itself grows the chain until memory
/// runs out, a hang the panic guard cannot catch. IFD0's Make and the
/// pointer to the Exif IFD are all that is wanted here.
pub(super) fn tiff_ifd0<R: Read + Seek>(tiff: &mut Tiff<R>) -> Result<(Vec<Field>, Endian)> {
    let header = tiff.read_at(0, 8).map_err(|_| note_error("not a TIFF"))?;
    let endian = match &header[..2] {
        b"II" => Endian::Little,
        b"MM" => Endian::Big,
        _ => return Err(note_error("not a TIFF")),
    };
    // 42, or Panasonic's 0x55 and Olympus's two, as rawler takes them.
    if !matches!(u16_of(endian, &header[2..4]), 42 | 0x55 | 0x4f52 | 0x5352) {
        return Err(note_error("not a TIFF"));
    }
    let offset = u32_of(endian, &header[4..8]) as u64;
    Ok((tiff.ifd(offset, 0, endian)?, endian))
}

/// A Hasselblad raw's style: none named, since its own bodies have one
/// rendering, the camera's, and fixed, with no setting that adapts to
/// the scene ([`CameraStyle::style_fixed`] with no style). The maker
/// note, in which no reader we know of names a rendering setting, is
/// not read past its first bytes. The JPEG's color space is the one
/// choice that changes its colors, so a frame is fixed only where its
/// Exif `ColorSpace` says sRGB (1); any other, or none, leaves it no
/// group.
///
/// `None`, as for a maker not read, for a file that is not one of
/// Hasselblad's own bodies: a DNG, and a body Sony made under the name
/// (the Lunar, Stellar, and HV write an ARW, with Sony's private data in
/// IFD0 and Sony's maker note, whose Creative Style and DRO are theirs).
fn hasselblad<R: Read + Seek>(
    tiff: &mut Tiff<R>,
    ifd0: &[Field],
    endian: Endian,
) -> Result<Option<CameraStyle>> {
    if find(ifd0, TAG_DNG_VERSION).is_some() || find(ifd0, TAG_DNG_PRIVATE_DATA).is_some() {
        return Ok(None);
    }
    if let Some(note) = maker_note(tiff, ifd0, endian)? {
        let n = type_size(note.typ).map_or(0, |s| s.saturating_mul(note.count as u64));
        if tiff.read_at(note.at, n.min(4))?.starts_with(b"SONY") {
            return Ok(None);
        }
    }
    let mut style = CameraStyle::bare(Maker::Hasselblad);
    let Some(at) = find(ifd0, TAG_EXIF_IFD).and_then(|f| tiff.int(&f)) else {
        return Ok(Some(style));
    };
    let exif = tiff.ifd(at as u64, 0, endian)?;
    style.style_fixed = find(&exif, TAG_COLOR_SPACE).and_then(|f| tiff.int(&f)) == Some(1);
    Ok(Some(style))
}

// Leica. An M11 writes a DNG of its own, and its full-size preview is
// the camera's rendering in its film style. The maker note is
// "LEICA\0\x02\0" and an IFD in the file's byte order, offsets from the
// file's start. Neither exiv2 nor any reader we know of names the M11's
// tags; the film style's tag and values are ours, named on an M11's
// frames in each of its five styles, where 0x0411 alone among the
// note's values followed the style and held still for everything else.

/// The bodies whose maker note we know the layout of. Another Leica's
/// note may begin the same way and mean other things by the tag.
const LEICA_STYLED_MODELS: [&str; 1] = ["LEICA M11"];
const LEICA_NOTE_HEAD: &[u8; 8] = b"LEICA\0\x02\0";
/// Four bytes; the style is the first.
const LEICA_FILM_STYLE: u16 = 0x0411;
/// TIFF's BYTE, the film style entry's type.
const TYPE_BYTE: u16 = 1;
const TAG_MODEL: u16 = 0x0110;
const TAG_PHOTOMETRIC: u16 = 0x0106;
/// The Photometric of a mosaic: the M11 stores its raw in IFD0.
const PHOTOMETRIC_CFA: i64 = 32803;
const TAG_ORIGINAL_RAW_FILE_NAME: u16 = 0xc68b;

/// A film style code as the camera's menu names it, and whether it
/// renders every frame the same way.
fn leica_style_name(code: i64) -> (String, bool) {
    let name = match code {
        1 => "Standard",
        2 => "Vivid",
        3 => "Natural",
        4 => "Monochrom",
        5 => "Monochrom High Contrast",
        _ => return (format!("Unknown ({code})"), false),
    };
    (name.to_string(), true)
}

/// A Leica raw's style: the film style of a body in
/// [`LEICA_STYLED_MODELS`] whose own DNG carries a note of the M11's
/// layout, with no setting that adapts to the scene; the maker and no
/// style for any other, a converter's DNG among them (one whose first
/// IFD is not the mosaic, as a linear DNG's or a preview's is not, or
/// that names the raw it was made from, or carries private data, as a
/// merge of ours does). A film style entry that is not BYTE, or holds
/// no byte, is no style. The in-camera Contrast and Saturation are not
/// read: the Exif tags of those names say only which way a setting
/// moved, not how far, and the note says neither, so a style's group
/// may mix them.
fn leica<R: Read + Seek>(
    tiff: &mut Tiff<R>,
    ifd0: &[Field],
    endian: Endian,
) -> Result<CameraStyle> {
    let mut style = CameraStyle::bare(Maker::Leica);
    let model = find(ifd0, TAG_MODEL).and_then(|f| tiff.ascii(&f));
    if !model.is_some_and(|m| LEICA_STYLED_MODELS.contains(&m.as_str()))
        || find(ifd0, TAG_DNG_VERSION).is_none()
        || int_tag(tiff, ifd0, TAG_PHOTOMETRIC) != Some(PHOTOMETRIC_CFA)
        || find(ifd0, TAG_DNG_PRIVATE_DATA).is_some()
        || find(ifd0, TAG_ORIGINAL_RAW_FILE_NAME).is_some()
    {
        return Ok(style);
    }
    let Some(note) = maker_note(tiff, ifd0, endian)? else {
        return Ok(style);
    };
    let len = type_size(note.typ).map_or(0, |s| s.saturating_mul(note.count as u64));
    if len < LEICA_NOTE_HEAD.len() as u64 || tiff.read_at(note.at, 8)? != LEICA_NOTE_HEAD {
        return Ok(style);
    }
    let ifd = tiff.ifd(note.at + 8, 0, note.endian)?;
    let entry = find(&ifd, LEICA_FILM_STYLE).filter(|f| f.typ == TYPE_BYTE && f.count >= 1);
    if let Some(code) = entry.and_then(|f| tiff.int(&f)) {
        let (name, fixed) = leica_style_name(code);
        style.style = Some(name);
        style.style_fixed = fixed;
    }
    Ok(style)
}

// Ricoh. A GR III, GR IIIx, GR III HDF, or GR IV writes a DNG of its
// own, and its preview is the camera's rendering in its Image Control.
// Its maker note is Pentax's: "RICOH\0", the byte order, and an IFD
// whose offsets count from the header's start (ExifTool's
// MakerNoteRicohPentax, `lib/Image/ExifTool/MakerNotes.pm`), or a
// Pentax body's "PENTAX \0" and the byte order before the same IFD.
// The DNG may keep it in IFD0's DNGPrivateData, as a Pentax DNG does,
// or as the Exif IFD's MakerNote; both are looked for, in that order.
// rawler reads neither header in a DNG, so the note is read here.
//
// The tags are Pentax's, after ExifTool (credited in the module's
// header): ImageTone (0x004f), whose values from 256 up name the GR's
// Image Control; DynamicRangeExpansion (0x0069), the GR's Highlight
// Correction; ShadowCorrection (0x0079); LensCorr (0x007d), whose third
// byte is the peripheral illumination correction; and ColorInfo
// (0x0222), whose bytes 16 and 17 are the white balance shift. The
// Image Control's parameters (0x0247), which neither ExifTool nor exiv2
// names, are ours.
//
// Each was settled on a GR III HDF's frames (firmware 2.00) shot with
// one setting moved at a time: Standard, Positive Film, and Negative
// Film's codes; Highlight Correction's bytes, the first whether the
// camera applied it and the second the setting (0 Off, 1 On, 2 Auto);
// Shadow Correction's two bytes, (0, 0) Off, (1, 1) Low, (1, 2) Medium,
// (1, 3) High, (2, 4) Auto; the peripheral correction; and 0x0247 as 22
// signed 16-bit words in the note's byte order, nine of them the
// parameters [`RICOH_PARAMS`] names at their menu's -4 to +4 and 0 at
// the style's default, two that read 0x8000 (does not apply) on those
// three styles, and the rest the same on every frame.
//
// A GR IIIx HDF's frames, one per Image Control in the menu's order,
// twice, confirm all twelve codes. Vivid and Retro write 0x0247 in the
// layout above, their parameters in range; the four monotone styles,
// Bleach Bypass, HDR Tone, and Cross Processing write another we do not
// read, so they are named and never fixed ([`ricoh_style_name`]). No
// frame of that set was at a style's defaults, so that each parameter
// reads 0 at Vivid's and Retro's default is taken from the other three
// styles, not seen. Retro holds a value in word 8, which reads 0x8000
// on the other color styles; what it sets is not known, so it is named
// by its word, and any value but 0 or 0x8000 keeps the frame from
// fixed. `greycard info` with
// `GREYCARD_STYLE_DEBUG=1` prints the bytes all of this is read from
// ([`style_debug_path`]).

/// The models read: every GR from the GR III on. A GR II and older
/// write another maker note, and Ricoh's Pentax bodies are not read.
const RICOH_MODEL_PREFIX: &str = "RICOH GR";
/// The most bytes of a maker note read: a GR III's is tens of KB.
const RICOH_NOTE_MAX: u64 = 1 << 20;
const RICOH_IMAGE_CONTROL: u16 = 0x004f;
const RICOH_HIGHLIGHT_CORRECTION: u16 = 0x0069;
const RICOH_SHADOW_CORRECTION: u16 = 0x0079;
const RICOH_LENS_CORR: u16 = 0x007d;
const RICOH_LENS_CORR_PERIPHERAL: usize = 2;
const RICOH_COLOR_INFO: u16 = 0x0222;
const RICOH_WB_SHIFT_AB: usize = 16;
const RICOH_WB_SHIFT_GM: usize = 17;
const RICOH_IMAGE_CONTROL_PARAMS: u16 = 0x0247;
/// Tags printed beside those read, for a layout to be checked: the
/// Pentax tags that hold a style's parameters on its other bodies
/// (Saturation, Contrast, Sharpness, Hue, High/Low Key, Contrast
/// Highlight and Shadow, Fine Sharpness, the monochrome Filter Effect
/// and Toning, Cross Process, Bleach Bypass Toning, HDR, Clarity).
const RICOH_DEBUG_ALSO: [u16; 15] = [
    0x001f, 0x0020, 0x0021, 0x0067, 0x006c, 0x006d, 0x006e, 0x006f, 0x0070, 0x0073, 0x0074, 0x007b,
    0x007f, 0x0085, 0x0096,
];

/// The Image Control's parameters (0x0247): each one's word, its name
/// as the camera's menu gives it, and whether it may read 0x8000 (does
/// not apply). Words 7 and 8 read 0x8000 on Standard, Positive Film,
/// Negative Film, and Vivid; Retro holds a value in word 8. What either
/// sets is not known, so each is named by its word, and a value in it
/// keeps the frame from fixed as any parameter's does. In any other
/// word 0x8000 has not been seen, and is not read.
const RICOH_PARAMS: [(usize, &str, bool); 11] = [
    (0, "Saturation", false),
    (1, "Hue", false),
    (2, "High/Low Key", false),
    (3, "Contrast", false),
    (4, "Contrast (Highlight)", false),
    (5, "Contrast (Shadow)", false),
    (6, "Sharpness", false),
    (7, "Image Control word 7", true),
    (8, "Image Control word 8", true),
    (9, "Shading", false),
    (10, "Clarity", false),
];
/// A parameter's word when it does not apply to the style.
const RICOH_PARAM_NONE: i64 = -0x8000;
/// The farthest a parameter moves, either way.
const RICOH_PARAM_MAX: i64 = 4;
/// Words 11 to 21 of 0x0247, the same on every frame seen whatever was
/// set: one that differs is something we do not read (a monotone
/// style's Grain, perhaps), so the parameters are not known.
const RICOH_PARAMS_REST: [i64; 11] = [-1, -1, -1, -1, -1, -1, 8, 0, 8, 0, -1];
/// The words of 0x0247.
const RICOH_PARAM_WORDS: usize = RICOH_PARAMS.len() + RICOH_PARAMS_REST.len();

/// An Image Control code as the camera's menu names it, and whether we
/// take it as rendering every frame the same way. Every code is
/// confirmed on a GR's own files. Those whose parameters we read are:
/// Standard (256), Vivid (257), Positive Film (262), Retro (264), and
/// Negative Film (267). The others write their parameters in a layout
/// we do not read, so they are not fixed and form no group: the four
/// monotone styles, Bleach Bypass, and Cross Processing. HDR Tone is
/// never fixed either: it maps each scene's tones its own way. A Custom slot writes its base style's
/// code and parameters, so its frames group with the base's. `None` for
/// a code we have no name for.
fn ricoh_style_name(code: i64) -> Option<(&'static str, bool)> {
    Some(match code {
        256 => ("Standard", true),
        257 => ("Vivid", true),
        258 => ("Monotone", false),
        259 => ("Soft Monotone", false),
        260 => ("Hard Monotone", false),
        261 => ("Hi-Contrast B&W", false),
        262 => ("Positive Film", true),
        263 => ("Bleach Bypass", false),
        264 => ("Retro", true),
        265 => ("HDR Tone", false),
        266 => ("Cross Processing", false),
        267 => ("Negative Film", true),
        _ => return None,
    })
}

/// A GR's maker note, read whole into memory.
struct RicohNote {
    /// Where it was: "DNGPrivateData" or "MakerNote".
    source: &'static str,
    /// The header: "RICOH" or "PENTAX".
    head: &'static str,
    bytes: Vec<u8>,
    endian: Endian,
    /// Where the IFD begins in `bytes`; its offsets count from 0.
    ifd_at: u64,
}

/// The header of a Ricoh or Pentax maker note: its name, byte order,
/// and where its IFD begins.
fn ricoh_note_head(b: &[u8]) -> Option<(&'static str, Endian, u64)> {
    let order = |o: Option<&[u8]>| match o? {
        b"II" => Some(Endian::Little),
        b"MM" => Some(Endian::Big),
        _ => None,
    };
    if b.starts_with(b"RICOH\0") {
        return Some(("RICOH", order(b.get(6..8))?, 8));
    }
    if b.starts_with(b"PENTAX \0") {
        return Some(("PENTAX", order(b.get(8..10))?, 10));
    }
    None
}

/// The first of IFD0's DNGPrivateData and the Exif MakerNote that holds
/// a Ricoh or Pentax maker note, as much of it as [`RICOH_NOTE_MAX`].
fn ricoh_note<R: Read + Seek>(
    tiff: &mut Tiff<R>,
    ifd0: &[Field],
    endian: Endian,
) -> Result<Option<RicohNote>> {
    for source in ["DNGPrivateData", "MakerNote"] {
        let field = match source {
            "DNGPrivateData" => find(ifd0, TAG_DNG_PRIVATE_DATA),
            _ => maker_note(tiff, ifd0, endian)?,
        };
        let Some(f) = field.filter(|f| matches!(f.typ, 1 | 7)) else {
            continue;
        };
        let len = (f.count as u64)
            .min(RICOH_NOTE_MAX)
            .min(tiff.len.saturating_sub(f.at));
        let Ok(head) = tiff.read_at(f.at, len.min(10)) else {
            continue;
        };
        let Some((name, note_endian, ifd_at)) = ricoh_note_head(&head) else {
            continue;
        };
        return Ok(Some(RicohNote {
            source,
            head: name,
            bytes: tiff.read_at(f.at, len)?,
            endian: note_endian,
            ifd_at,
        }));
    }
    Ok(None)
}

/// A 16-bit value: a SHORT's first, or the first two bytes of a BYTE or
/// UNDEFINED value in the note's byte order.
fn ricoh_u16<R: Read + Seek>(note: &mut Tiff<R>, f: &Field) -> Option<i64> {
    match f.typ {
        3 => note.int(f),
        1 | 7 if f.count >= 2 => note.bytes(f).map(|b| i64::from(u16_of(f.endian, &b))),
        _ => None,
    }
}

/// A value's bytes as signed 16-bit words in the note's byte order,
/// whether it is typed UNDEFINED, as the GR writes 0x0247, or SHORT.
fn ricoh_words<R: Read + Seek>(note: &mut Tiff<R>, f: &Field) -> Option<Vec<i64>> {
    let b = note.bytes(f)?;
    Some(match f.typ {
        1 | 3 | 6 | 7 | 8 => b
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| i64::from(u16_of(f.endian, c) as i16))
            .collect(),
        _ => return None,
    })
}

/// A GR's style ([`ricoh_from_note`]); `None`, as for a maker not read,
/// for any other body of Ricoh's make (the Pentax ones). The maker and
/// no style for a DNG a converter wrote, one that names the raw it was
/// made from or keeps Adobe's private data, and for a GR's DNG with no
/// maker note we read.
fn ricoh<R: Read + Seek>(
    tiff: &mut Tiff<R>,
    ifd0: &[Field],
    endian: Endian,
) -> Result<Option<CameraStyle>> {
    let model = find(ifd0, TAG_MODEL).and_then(|f| tiff.ascii(&f));
    if !model.is_some_and(|m| m.to_ascii_uppercase().starts_with(RICOH_MODEL_PREFIX)) {
        return Ok(None);
    }
    let mut style = CameraStyle::bare(Maker::Ricoh);
    let adobe = find(ifd0, TAG_DNG_PRIVATE_DATA)
        .filter(|f| matches!(f.typ, 1 | 7) && f.count >= 6)
        .and_then(|f| tiff.read_at(f.at, 6).ok())
        .is_some_and(|b| b == b"Adobe\0");
    if adobe
        || find(ifd0, TAG_DNG_VERSION).is_none()
        || find(ifd0, TAG_ORIGINAL_RAW_FILE_NAME).is_some()
    {
        return Ok(Some(style));
    }
    let Some(note) = ricoh_note(tiff, ifd0, endian)? else {
        return Ok(Some(style));
    };
    let mut note_tiff = Tiff::new(Cursor::new(note.bytes))?;
    let ifd = note_tiff.ifd(note.ifd_at, 0, note.endian)?;
    ricoh_from_note(&mut note_tiff, &ifd, &mut style);
    Ok(Some(style))
}

/// A GR's style from its maker note's bytes alone, header and all, as
/// [`ricoh`] reads it from the DNG: `None` for bytes that do not begin
/// as a Ricoh or Pentax note. For the fuzzer, which reaches the note's
/// reading here without building a DNG around it.
pub fn ricoh_style_of_note(note: &[u8]) -> Result<Option<CameraStyle>> {
    let Some((_, endian, ifd_at)) = ricoh_note_head(note) else {
        return Ok(None);
    };
    let mut style = CameraStyle::bare(Maker::Ricoh);
    let mut note_tiff = Tiff::new(Cursor::new(note))?;
    let ifd = note_tiff.ifd(ifd_at, 0, endian)?;
    ricoh_from_note(&mut note_tiff, &ifd, &mut style);
    Ok(Some(style))
}

/// [`CameraStyle::read`] on bytes in memory, unguarded: for the fuzzer.
pub fn camera_style_bytes(bytes: &[u8]) -> Result<Option<CameraStyle>> {
    read_stream(Cursor::new(bytes))
}

/// The Image Control and what bends it, from a GR's maker note IFD.
/// The style is fixed only with its parameters at their defaults, the
/// white balance unshifted, and Highlight and Shadow Correction off;
/// each moved is a tone setting on, which keeps the frame in its
/// style's group, not fixed. A tag missing or a value we cannot name is
/// a setting not known, and the frame is of no group. A code we have no
/// name for is `Unknown (code)`, not fixed.
fn ricoh_from_note<R: Read + Seek>(note: &mut Tiff<R>, ifd: &[Field], style: &mut CameraStyle) {
    if let Some(code) = find(ifd, RICOH_IMAGE_CONTROL).and_then(|f| ricoh_u16(note, &f)) {
        match ricoh_style_name(code) {
            Some((name, fixed)) => {
                style.style = Some(name.to_string());
                style.style_fixed = fixed;
            }
            None => style.style = Some(format!("Unknown ({code})")),
        }
    }
    let ints = |note: &mut Tiff<R>, tag| find(ifd, tag).and_then(|f| note.ints(&f));

    const HC: &str = "Highlight Correction";
    style
        .adaptive
        .push(match ints(note, RICOH_HIGHLIGHT_CORRECTION) {
            // Off; and Auto the camera did not apply, which renders as
            // Off does, as Fujifilm's DR Auto that chose 100% is taken.
            Some(v) if v.starts_with(&[0, 0]) || v.starts_with(&[0, 2]) => {
                Adaptive::known(HC, false)
            }
            Some(v) if v.starts_with(&[1, 1]) => Adaptive::set(HC, AdaptiveValue::Level("On")),
            Some(v) if v.starts_with(&[1, 2]) => Adaptive::set(HC, AdaptiveValue::Level("Auto")),
            _ => Adaptive::unknown(HC),
        });

    const SC: &str = "Shadow Correction";
    let level = |l| Adaptive::set(SC, AdaptiveValue::Level(l));
    style
        .adaptive
        .push(match ints(note, RICOH_SHADOW_CORRECTION).as_deref() {
            Some([0, 0, ..]) => Adaptive::known(SC, false),
            Some([2, 4, ..]) => level("Auto"),
            Some([1, 1, ..]) => level("Low"),
            Some([1, 2, ..]) => level("Medium"),
            Some([1, 3, ..]) => level("High"),
            _ => Adaptive::unknown(SC),
        });

    let words = find(ifd, RICOH_IMAGE_CONTROL_PARAMS).and_then(|f| ricoh_words(note, &f));
    match words {
        Some(w)
            if w.len() >= RICOH_PARAM_WORDS
                && w[RICOH_PARAMS.len()..RICOH_PARAM_WORDS] == RICOH_PARAMS_REST =>
        {
            for (i, name, may_not_apply) in RICOH_PARAMS {
                match w[i] {
                    0 => {}
                    RICOH_PARAM_NONE if may_not_apply => {}
                    v if v.abs() <= RICOH_PARAM_MAX => {
                        let step = AdaptiveValue::Step(v as i32);
                        style.adaptive.push(Adaptive::set(name, step));
                    }
                    _ => style.adaptive.push(Adaptive::unknown(name)),
                }
            }
        }
        _ => style
            .adaptive
            .push(Adaptive::unknown("Image Control parameters")),
    }

    let color = find(ifd, RICOH_COLOR_INFO)
        .filter(|f| matches!(f.typ, 1 | 6 | 7))
        .and_then(|f| note.bytes(&f))
        .filter(|b| b.len() > RICOH_WB_SHIFT_GM);
    match color {
        Some(b) => {
            for (at, name) in [
                (RICOH_WB_SHIFT_AB, "White Balance Shift A-B"),
                (RICOH_WB_SHIFT_GM, "White Balance Shift G-M"),
            ] {
                let v = b[at] as i8;
                if v != 0 {
                    let step = AdaptiveValue::Step(i32::from(v));
                    style.adaptive.push(Adaptive::set(name, step));
                }
            }
        }
        None => style
            .adaptive
            .push(Adaptive::unknown("White Balance Shift")),
    }

    style.peripheral_correction = match ints(note, RICOH_LENS_CORR) {
        Some(v) => match v.get(RICOH_LENS_CORR_PERIPHERAL) {
            Some(0) => Some(false),
            Some(1) => Some(true),
            _ => None,
        },
        None => None,
    };
}

/// The lines `greycard info` prints under `GREYCARD_STYLE_DEBUG=1` for a
/// GR's DNG: where its maker note was and the bytes of each tag the
/// reader takes or may, then every entry of the note in short. Empty
/// for a file that is not a GR's; an error is said in a line.
pub fn style_debug_path(path: &Path) -> Vec<String> {
    let read = guarded(
        || half_copy_at(path),
        || style_debug_stream(BufReader::new(File::open(path)?)),
    );
    match read {
        Ok(lines) => lines,
        Err(e) => vec![format!("style debug   unreadable ({e})")],
    }
}

/// [`style_debug_path`] on any seekable source.
pub fn style_debug_stream(file: impl Read + Seek) -> Result<Vec<String>> {
    fn hex(b: &[u8]) -> String {
        b.iter().map(|v| format!("{v:02x}")).collect()
    }
    let mut tiff = Tiff::new(file)?;
    let head = tiff.read_at(0, 2.min(tiff.len))?;
    if head != b"II" && head != b"MM" {
        return Ok(Vec::new());
    }
    let (ifd0, endian) = tiff_ifd0(&mut tiff)?;
    let make = find(&ifd0, TAG_MAKE).and_then(|f| tiff.ascii(&f));
    if Maker::from_make(make.as_deref().unwrap_or_default()) != Maker::Ricoh {
        return Ok(Vec::new());
    }
    let model = find(&ifd0, TAG_MODEL)
        .and_then(|f| tiff.ascii(&f))
        .unwrap_or_default();
    let Some(note) = ricoh_note(&mut tiff, &ifd0, endian)? else {
        let private = find(&ifd0, TAG_DNG_PRIVATE_DATA)
            .and_then(|f| tiff.read_at(f.at, (f.count as u64).min(16)).ok());
        return Ok(vec![format!(
            "style debug   {model}: no Ricoh or Pentax maker note; DNGPrivateData {}",
            private.map_or("absent".into(), |b| hex(&b)),
        )]);
    };
    let len = note.bytes.len();
    let mut nt = Tiff::new(Cursor::new(note.bytes))?;
    let ifd = nt.ifd(note.ifd_at, 0, note.endian)?;
    let order = if note.endian == Endian::Little {
        "II"
    } else {
        "MM"
    };
    let mut read = format!(
        "style debug   {model}: {} {} {order}, {len} bytes, {} entries;",
        note.source,
        note.head,
        ifd.len()
    );
    let value = |nt: &mut Tiff<_>, f: &Field, max: u64| -> String {
        let size = type_size(f.typ).map_or(0, |s| s.saturating_mul(f.count as u64));
        let b = nt.read_at(f.at, size.min(max)).ok();
        b.map_or("out of the note".into(), |b| hex(&b))
    };
    let read_tags = [
        RICOH_IMAGE_CONTROL,
        RICOH_IMAGE_CONTROL_PARAMS,
        RICOH_COLOR_INFO,
        RICOH_HIGHLIGHT_CORRECTION,
        RICOH_SHADOW_CORRECTION,
        RICOH_LENS_CORR,
    ];
    for (i, tag) in read_tags.into_iter().chain(RICOH_DEBUG_ALSO).enumerate() {
        if i == read_tags.len() {
            read.push_str(" also");
        }
        match find(&ifd, tag) {
            Some(f) => read.push_str(&format!(
                " {tag:04x} t{} n{} {}",
                f.typ,
                f.count,
                value(&mut nt, &f, 64)
            )),
            None => read.push_str(&format!(" {tag:04x} absent")),
        }
    }
    let mut all = String::from("style tags   ");
    for f in &ifd {
        all.push_str(&format!(
            " {:04x}:{}:{}={}",
            f.tag,
            f.typ,
            f.count,
            value(&mut nt, f, 16)
        ));
    }
    Ok(vec![read, all])
}

/// The Exif IFD's maker note entry, if the file has both.
pub(super) fn maker_note<R: Read + Seek>(
    tiff: &mut Tiff<R>,
    ifd0: &[Field],
    endian: Endian,
) -> Result<Option<Field>> {
    let Some(at) = find(ifd0, TAG_EXIF_IFD).and_then(|f| tiff.int(&f)) else {
        return Ok(None);
    };
    let exif = tiff.ifd(at as u64, 0, endian)?;
    Ok(find(&exif, TAG_MAKER_NOTE))
}

pub(super) const TAG_MAKE: u16 = 0x010f;
const TAG_ORIENTATION: u16 = 0x0112;
pub(super) const TAG_IMAGE_WIDTH: u16 = 0x0100;
pub(super) const TAG_IMAGE_LENGTH: u16 = 0x0101;
pub(super) const TAG_EXIF_IFD: u16 = 0x8769;
pub(super) const TAG_MAKER_NOTE: u16 = 0x927c;
const TAG_COLOR_SPACE: u16 = 0xa001;
pub(super) const TAG_DNG_VERSION: u16 = 0xc612;
const TAG_DNG_PRIVATE_DATA: u16 = 0xc634;

/// More entries than any maker's IFD holds: an IFD that says more is
/// damaged, not read.
const MAX_ENTRIES: usize = 1024;
/// The largest value read: every tag the reader wants is a few bytes
/// to a few hundred, so a count that asks for more is not believed.
const MAX_VALUE: u64 = 64 * 1024;

/// One IFD entry: where its value sits and how to read it, nothing
/// read yet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Field {
    tag: u16,
    pub(super) typ: u16,
    pub(super) count: u32,
    /// The value's position in the source.
    pub(super) at: u64,
    pub(super) endian: Endian,
}

/// The size of one element of a TIFF type; `None` for a type the
/// reader does not know.
fn type_size(typ: u16) -> Option<u64> {
    match typ {
        1 | 2 | 6 | 7 => Some(1),
        3 | 8 => Some(2),
        4 | 9 | 11 | 13 => Some(4),
        5 | 10 | 12 => Some(8),
        _ => None,
    }
}

pub(super) fn u16_of(endian: Endian, b: &[u8]) -> u16 {
    let b = [b[0], b[1]];
    match endian {
        Endian::Little => u16::from_le_bytes(b),
        Endian::Big => u16::from_be_bytes(b),
    }
}

pub(super) fn u32_of(endian: Endian, b: &[u8]) -> u32 {
    let b = [b[0], b[1], b[2], b[3]];
    match endian {
        Endian::Little => u32::from_le_bytes(b),
        Endian::Big => u32::from_be_bytes(b),
    }
}

pub(super) fn find(fields: &[Field], tag: u16) -> Option<Field> {
    fields.iter().find(|f| f.tag == tag).copied()
}

/// A TIFF-based file read an IFD at a time, every read held to the
/// file's length before anything is allocated. rawler's IFD reader
/// allocates what an entry's count asks before it reads, so a damaged
/// count could ask for gigabytes, an abort the panic guard cannot
/// catch.
pub(super) struct Tiff<R> {
    pub(super) r: R,
    pub(super) len: u64,
}

impl<R: Read + Seek> Tiff<R> {
    pub(super) fn new(mut r: R) -> Result<Tiff<R>> {
        let len = r.seek(SeekFrom::End(0))?;
        Ok(Tiff { r, len })
    }

    /// `n` bytes at `at`, an error when they run past the end.
    pub(super) fn read_at(&mut self, at: u64, n: u64) -> Result<Vec<u8>> {
        if at.checked_add(n).is_none_or(|end| end > self.len) {
            return Err(note_error(format!(
                "{n} bytes at {at} run past the end of the file"
            )));
        }
        self.r.seek(SeekFrom::Start(at))?;
        let n = usize::try_from(n).map_err(std::io::Error::other)?;
        let mut buf = crate::fs::zeroed(n)?;
        self.r.read_exact(&mut buf)?;
        Ok(buf)
    }

    /// The entries of the IFD at `at`, whose value offsets count from
    /// `base`. The chain to the next IFD is not followed.
    pub(super) fn ifd(&mut self, at: u64, base: u64, endian: Endian) -> Result<Vec<Field>> {
        let n = u16_of(endian, &self.read_at(at, 2)?) as usize;
        if n > MAX_ENTRIES {
            return Err(note_error(format!("an IFD of {n} entries at {at}")));
        }
        let table = self.read_at(at + 2, 12 * n as u64)?;
        Ok(table
            .as_chunks::<12>()
            .0
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let typ = u16_of(endian, &e[2..4]);
                let count = u32_of(endian, &e[4..8]);
                let inline = type_size(typ).is_some_and(|s| s * count as u64 <= 4);
                let at = match inline {
                    true => at + 2 + 12 * i as u64 + 8,
                    false => base + u32_of(endian, &e[8..12]) as u64,
                };
                Field {
                    tag: u16_of(endian, &e[0..2]),
                    typ,
                    count,
                    at,
                    endian,
                }
            })
            .collect())
    }

    /// A value's bytes; `None` for a type the reader does not know, a
    /// value over [`MAX_VALUE`] or one that runs past the end.
    pub(super) fn bytes(&mut self, f: &Field) -> Option<Vec<u8>> {
        let size = type_size(f.typ)?.checked_mul(f.count as u64)?;
        if size > MAX_VALUE {
            return None;
        }
        self.read_at(f.at, size).ok()
    }

    /// An integer value's elements, signed or unsigned as stored.
    pub(super) fn ints(&mut self, f: &Field) -> Option<Vec<i64>> {
        let b = self.bytes(f)?;
        let e = f.endian;
        Some(match f.typ {
            1 | 7 => b.iter().map(|&v| v as i64).collect(),
            6 => b.iter().map(|&v| v as i8 as i64).collect(),
            3 => b
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16_of(e, c) as i64)
                .collect(),
            8 => b
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16_of(e, c) as i16 as i64)
                .collect(),
            4 | 13 => b
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| u32_of(e, c) as i64)
                .collect(),
            9 => b
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| u32_of(e, c) as i32 as i64)
                .collect(),
            _ => return None,
        })
    }

    /// An integer value's first element.
    pub(super) fn int(&mut self, f: &Field) -> Option<i64> {
        self.ints(f)?.first().copied()
    }

    /// An ASCII value up to its first NUL, spaces trimmed.
    pub(super) fn ascii(&mut self, f: &Field) -> Option<String> {
        let b = self.bytes(f)?;
        Some(c_string(&b))
    }
}

/// Bytes up to the first NUL as text, spaces trimmed.
fn c_string(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).trim().to_string()
}

/// The value at `index` of an integer array, read the way exiv2 types
/// it: a 16-bit signed array (`SShort`) whatever the file declares.
fn i16_at(value: &Value, index: usize) -> Option<i64> {
    match value {
        Value::Short(v) => v.get(index).map(|&n| n as i16 as i64),
        Value::SShort(v) => v.get(index).map(|&n| n as i64),
        _ => None,
    }
}

/// As [`i16_at`], for a 32-bit signed array (`SLong`).
fn i32_at(value: &Value, index: usize) -> Option<i64> {
    match value {
        Value::Long(v) => v.get(index).map(|&n| n as i32 as i64),
        Value::SLong(v) => v.get(index).map(|&n| n as i64),
        _ => None,
    }
}

/// Any integer value's first element, unsigned or signed as stored.
fn int_first(value: &Value) -> Option<i64> {
    match value {
        Value::Byte(v) => v.first().map(|&n| n as i64),
        Value::Short(v) => v.first().map(|&n| n as i64),
        Value::Long(v) => v.first().map(|&n| n as i64),
        Value::SByte(v) => v.first().map(|&n| n as i64),
        Value::SShort(v) => v.first().map(|&n| n as i64),
        Value::SLong(v) => v.first().map(|&n| n as i64),
        _ => None,
    }
}

// Canon. The maker note tags and array indexes are exiv2's (its
// CanonPr, CanonLiOp and CanonVigCor2 groups), each checked against
// exiv2's output on CR3s from the R5, R5 II, R6, R6 II, R6 III, R7 and R8.

/// ProcessingInfo, an int16s array; PictureStyle is element 10.
const CANON_PROCESSING_INFO: u16 = 0x00a0;
const CANON_PICTURE_STYLE: usize = 10;
/// PictureStyleUserDef: the base preset of User Def. 1, 2 and 3.
const CANON_PICTURE_STYLE_USER_DEF: u16 = 0x4008;
/// VignettingCorr2, an int32s array; PeripheralLightingSetting is
/// element 5.
const CANON_VIGNETTING_CORR2: u16 = 0x4016;
const CANON_PERIPHERAL_LIGHTING: usize = 5;
/// LightingOpt, an int32s array.
const CANON_LIGHTING_OPT: u16 = 0x4018;
const CANON_PERIPHERAL_ILLUMINATION: usize = 1;
const CANON_AUTO_LIGHTING_OPTIMIZER: usize = 2;
const CANON_HIGHLIGHT_TONE_PRIORITY: usize = 3;

/// A Canon Picture Style code as exiv2 names it, and whether the style
/// renders every frame the same way.
fn canon_style_name(code: i64) -> (String, bool) {
    let name = match code {
        0x00 => "None",
        0x01 => "Standard",
        0x02 => "Portrait",
        0x03 => "High Saturation",
        0x04 => "Adobe RGB",
        0x05 => "Low Saturation",
        0x06 => "CM Set 1",
        0x07 => "CM Set 2",
        0x21 => "User Def. 1",
        0x22 => "User Def. 2",
        0x23 => "User Def. 3",
        0x41 => "PC 1",
        0x42 => "PC 2",
        0x43 => "PC 3",
        0x81 => "Standard",
        0x82 => "Portrait",
        0x83 => "Landscape",
        0x84 => "Neutral",
        0x85 => "Faithful",
        0x86 => "Monochrome",
        0x87 => "Auto",
        0x88 => "Fine Detail",
        _ => return (format!("Unknown ({code})"), false),
    };
    (name.to_string(), code != 0x87)
}

/// FileInfo, an int16s array; BracketMode is element 3 (0 off, 1 AEB,
/// 2 FEB, 3 ISO, 4 WB) and ShutterMode element 23 (0 mechanical,
/// 1 electronic first curtain, 2 electronic).
const CANON_FILE_INFO: u16 = 0x0093;
const CANON_BRACKET_MODE: usize = 3;
const CANON_SHUTTER_MODE: usize = 23;
/// LightingOpt's LongExposureNoiseReduction (0 off, 1 auto, 2 on) and
/// DualPixelRaw (0 off, 1 on).
const CANON_LONG_EXPOSURE_NR: usize = 4;
const CANON_DUAL_PIXEL_RAW: usize = 11;
/// HDRInfo, an int32s array; HDR is element 1 (0 off).
const CANON_HDR_INFO: u16 = 0x4025;
const CANON_HDR: usize = 1;
/// AspectInfo, an int32u array: the aspect, then the frame's width
/// and height.
const CANON_ASPECT_INFO: u16 = 0x009a;

/// The capture modes a CR3's maker note records that can change where
/// its sensor clips, and the bracket it was set to, each `None` when
/// the note does not say. Indexes as exiv2's CanonFi, CanonLiOp, and
/// CanonHdr groups and its AspectInfo, checked against exiv2 on R6 II and R5 II files. Public
/// only as what [`canon_modes_of_note`] answers, for the fuzz target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CanonModes {
    pub(crate) shutter: Option<i64>,
    pub(crate) highlight_tone_priority: Option<i64>,
    pub(crate) long_exposure_nr: Option<i64>,
    pub(crate) dual_pixel_raw: Option<i64>,
    pub(crate) hdr: Option<i64>,
    pub(crate) bracket: Option<i64>,
    /// The aspect code, the width, and the height.
    pub(crate) aspect: Option<(i64, i64, i64)>,
}

/// [`CanonModes`] of a CR3 in `file`; `None` when it has no maker
/// note or one [`canon_modes_of_note`] refuses. The note's bytes are
/// read again through that checked reader, the path the fuzz target
/// takes, not through the TIFF rawler made of them on its walk.
pub(crate) fn canon_modes(mut file: impl Read + Seek) -> Option<CanonModes> {
    let filebox = FileBox::parse(&mut file).ok()?;
    canon_modes_of_note(&filebox.moov.cr3desc?.cmt3.data)
}

/// [`CanonModes`] of a CMT3 box's contents, a TIFF, checked
/// ([`note_fits`]) and then read as rawler reads the box: what
/// [`canon_modes`] reads a CR3's note by, and what the fuzz target
/// reaches.
pub fn canon_modes_of_note(bytes: &[u8]) -> Option<CanonModes> {
    if !note_fits(bytes) {
        return None;
    }
    let note =
        ::rawler::formats::tiff::GenericTiffReader::new_with_buffer(bytes, 0, 0, None).ok()?;
    Some(modes_of(&note))
}

/// Whether a TIFF's first directory and every value it points to lie
/// inside `bytes`, and it points to no other directory: rawler's
/// reader sizes a value by the count it is given, so a count past the
/// buffer asks it for gigabytes before it reads a byte. Offsets are
/// summed in u64, so none wraps on a 32-bit target.
fn note_fits(bytes: &[u8]) -> bool {
    let range = |at: u64, len: u64| {
        let start = usize::try_from(at).ok()?;
        let end = usize::try_from(at.checked_add(len)?).ok()?;
        bytes.get(start..end)
    };
    let u16_at = |at: u64, le: bool| {
        let b: [u8; 2] = range(at, 2)?.try_into().ok()?;
        Some(if le {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    };
    let u32_at = |at: u64, le: bool| {
        let b: [u8; 4] = range(at, 4)?.try_into().ok()?;
        Some(if le {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    };
    let le = match bytes.get(..2) {
        Some(b"II") => true,
        Some(b"MM") => false,
        _ => return false,
    };
    let fits = || -> Option<bool> {
        let ifd = u64::from(u32_at(4, le)?);
        let n = u64::from(u16_at(ifd, le)?);
        for k in 0..n {
            let e = ifd + 2 + 12 * k;
            let size: u64 = match u16_at(e + 2, le)? {
                1 | 2 | 6 | 7 => 1,
                3 | 8 => 2,
                4 | 9 | 11 | 13 => 4,
                5 | 10 | 12 => 8,
                _ => return Some(false),
            };
            let len = size * u64::from(u32_at(e + 4, le)?);
            if len > 4 {
                let at = u64::from(u32_at(e + 8, le)?);
                if at + len > bytes.len() as u64 {
                    return Some(false);
                }
            }
            // A directory (type 13, or a tag rawler follows: SubIFDs,
            // the Exif pointer) points to another: none in a note we
            // read, so no walk of offsets it was not given.
            if u16_at(e + 2, le)? == 13 || matches!(u16_at(e, le)?, 0x014a | 0x8769) {
                return Some(false);
            }
        }
        Some(u32_at(ifd + 2 + 12 * n, le)? == 0)
    };
    fits().unwrap_or(false)
}

/// Whether a CR3's camera was set to bracket its exposures, by the
/// shutter and the aperture or by the ISO; `None` where its note does
/// not say.
pub(crate) fn canon_brackets(file: impl Read + Seek) -> Option<bool> {
    brackets_of(&canon_modes(file)?)
}

fn brackets_of(modes: &CanonModes) -> Option<bool> {
    match modes.bracket? {
        1 | 3 => Some(true),
        0 | 2 | 4 => Some(false),
        _ => None,
    }
}

/// The modes read off a Canon maker note.
fn modes_of(note: &::rawler::formats::tiff::GenericTiffReader) -> CanonModes {
    let at = |tag, index, read: fn(&Value, usize) -> Option<i64>| {
        note.get_entry(tag).and_then(|e| read(&e.value, index))
    };
    let long = |index| {
        note.get_entry(CANON_ASPECT_INFO)
            .and_then(|e| i32_at(&e.value, index))
    };
    CanonModes {
        shutter: at(CANON_FILE_INFO, CANON_SHUTTER_MODE, i16_at),
        highlight_tone_priority: at(CANON_LIGHTING_OPT, CANON_HIGHLIGHT_TONE_PRIORITY, i32_at),
        long_exposure_nr: at(CANON_LIGHTING_OPT, CANON_LONG_EXPOSURE_NR, i32_at),
        dual_pixel_raw: at(CANON_LIGHTING_OPT, CANON_DUAL_PIXEL_RAW, i32_at),
        hdr: at(CANON_HDR_INFO, CANON_HDR, i32_at),
        bracket: at(CANON_FILE_INFO, CANON_BRACKET_MODE, i16_at),
        aspect: long(0)
            .zip(long(1))
            .zip(long(2))
            .map(|((a, w), h)| (a, w, h)),
    }
}

fn canon_cr3(mut file: impl Read + Seek) -> Result<CameraStyle> {
    let filebox = FileBox::parse(&mut file).map_err(boxes_error)?;
    let Some(desc) = filebox.moov.cr3desc else {
        return Ok(CameraStyle::bare(Maker::Canon));
    };
    Ok(canon_from_note(&desc.cmt3.tiff))
}

/// The settings in a Canon maker note, a CR3's CMT3 box.
fn canon_from_note(note: &impl TiffReader) -> CameraStyle {
    let mut style = CameraStyle::bare(Maker::Canon);

    let code = note
        .get_entry(CANON_PROCESSING_INFO)
        .and_then(|e| i16_at(&e.value, CANON_PICTURE_STYLE));
    if let Some(code) = code {
        let (name, mut fixed) = canon_style_name(code);
        if (0x21..=0x23).contains(&code) {
            let base = note
                .get_entry(CANON_PICTURE_STYLE_USER_DEF)
                .and_then(|e| i16_at(&e.value, (code - 0x21) as usize))
                .map(canon_style_name);
            // A user style is as fixed as the preset it was built on.
            fixed = base.as_ref().is_some_and(|(_, f)| *f);
            style.base = base.map(|(n, _)| n);
        }
        if code != 0 {
            style.style = Some(name);
            style.style_fixed = fixed;
        }
    }

    let opt = |index| {
        note.get_entry(CANON_LIGHTING_OPT)
            .and_then(|e| i32_at(&e.value, index))
    };
    // 0 Standard, 1 Low, 2 Strong, 3 Off.
    const ALO: &str = "Auto Lighting Optimizer";
    style
        .adaptive
        .push(match opt(CANON_AUTO_LIGHTING_OPTIMIZER) {
            Some(0..=2) => Adaptive::known(ALO, true),
            Some(3) => Adaptive::known(ALO, false),
            _ => Adaptive::unknown(ALO),
        });
    // 0 Off, 1 On.
    const HTP: &str = "Highlight Tone Priority";
    style
        .adaptive
        .push(match opt(CANON_HIGHLIGHT_TONE_PRIORITY) {
            Some(0) => Adaptive::known(HTP, false),
            Some(1) => Adaptive::known(HTP, true),
            _ => Adaptive::unknown(HTP),
        });

    // The R-series bodies write the lens correction they applied in
    // VignettingCorr2 and leave LightingOpt's older flag at Off; that
    // flag is the answer only where VignettingCorr2 is missing.
    let vig2 = note
        .get_entry(CANON_VIGNETTING_CORR2)
        .and_then(|e| i32_at(&e.value, CANON_PERIPHERAL_LIGHTING));
    let lio = note
        .get_entry(CANON_LIGHTING_OPT)
        .and_then(|e| i32_at(&e.value, CANON_PERIPHERAL_ILLUMINATION));
    style.peripheral_correction = match vig2.or(lio) {
        Some(0) => Some(false),
        Some(1) => Some(true),
        _ => None,
    };

    style
}

// Fujifilm. The maker note sits in the EXIF of the JPEG the RAF embeds;
// its IFD is little-endian with offsets from the note's own start. Tag
// numbers and values are exiv2's (its Fujifilm group), checked against
// exiv2's output on GFX 100S II files.

const FUJI_WHITE_BALANCE: u16 = 0x1002;
const FUJI_COLOR: u16 = 0x1003;
const FUJI_COLOR_TEMPERATURE: u16 = 0x1005;
const FUJI_WHITE_BALANCE_SHIFT: u16 = 0x100a;
const FUJI_SHADOW_TONE: u16 = 0x1040;
const FUJI_HIGHLIGHT_TONE: u16 = 0x1041;
const FUJI_GRAIN_ROUGHNESS: u16 = 0x1047;
const FUJI_COLOR_CHROME_EFFECT: u16 = 0x1048;
const FUJI_GRAIN_SIZE: u16 = 0x104c;
const FUJI_COLOR_CHROME_FX_BLUE: u16 = 0x104e;
const FUJI_FILM_MODE: u16 = 0x1401;
const FUJI_DYNAMIC_RANGE_SETTING: u16 = 0x1402;
const FUJI_DEVELOPMENT_DYNAMIC_RANGE: u16 = 0x1403;
const FUJI_AUTO_DYNAMIC_RANGE: u16 = 0x140b;
const FUJI_D_RANGE_PRIORITY: u16 = 0x1443;
const FUJI_D_RANGE_PRIORITY_FIXED: u16 = 0x1444;
const FUJI_D_RANGE_PRIORITY_AUTO: u16 = 0x1445;

const TAG_DATE_TIME_ORIGINAL: u16 = 0x9003;

/// A FilmMode code by the film's name, after exiv2's table.
fn fujifilm_film_name(code: i64) -> Option<&'static str> {
    Some(match code {
        0x000 => "Provia",
        0x100 => "Studio Portrait",
        0x110 => "Studio Portrait Enhanced Saturation",
        0x120 => "Astia",
        0x130 => "Studio Portrait Increased Sharpness",
        0x200 => "Velvia",
        0x300 => "Studio Portrait Ex",
        0x400 => "Velvia (F4)",
        0x500 => "Pro Neg. Std",
        0x501 => "Pro Neg. Hi",
        0x600 => "Classic Chrome",
        0x700 => "Eterna",
        0x800 => "Classic Neg.",
        0x900 => "Eterna Bleach Bypass",
        0xa00 => "Nostalgic Neg.",
        0xb00 => "Reala Ace",
        _ => return None,
    })
}

/// The monochrome simulations, which the Color tag names in place of a
/// FilmMode, after exiv2's table.
fn fujifilm_mono_name(code: i64) -> Option<&'static str> {
    Some(match code {
        0x300 => "Monochrome",
        0x301 => "Monochrome + R Filter",
        0x302 => "Monochrome + Ye Filter",
        0x303 => "Monochrome + G Filter",
        0x310 => "Sepia",
        0x500 => "Acros",
        0x501 => "Acros + R Filter",
        0x502 => "Acros + Ye Filter",
        0x503 => "Acros + G Filter",
        _ => return None,
    })
}

fn fujifilm_raf(mut file: impl Read + Seek) -> Result<CameraStyle> {
    let mut header = [0u8; 92];
    file.read_exact(&mut header)?;
    let model = header[RAF_MODEL].split(|&b| b == 0).next().unwrap_or(&[]);
    let shift_in_look = !FUJI_SHIFT_IN_RAW.iter().any(|m| m.as_bytes() == model);
    let offset = be_u32_at(&header, 84);
    let len = be_u32_at(&header, 88);
    fujifilm_from_jpeg(&jpeg_head(&mut file, offset, len)?, shift_in_look)
}

/// The body's name in a RAF's header, NUL-padded.
const RAF_MODEL: std::ops::Range<usize> = 28..60;

/// The bodies measured to carry the white balance shift in the raw's
/// as-shot gains (`WB_GRBLevels`), by the name in the RAF's header: on
/// these the default develop has the shift already, and it is no
/// setting of the look. On every other body the shift counts (issue
/// 944): a GFX 50R's gains are the same at every shift, and equal
/// `WB_GRBLevelsAuto` on a shifted Auto frame, while its JPEG has the
/// shift (3,160 frames), and the gains users posted for an X-T1 and an
/// X-T20 say the same (pixls 17137). A body nobody has measured so gets
/// at most a few groups more than it needs, and never two looks in one.
/// A body goes on the list when its gains are seen to move with the
/// shift: the X-H2 (§879), and the GFX100RF, whose 118 shifted frames
/// all hold gains off the unshifted ones the RAF keeps beside them.
const FUJI_SHIFT_IN_RAW: [&str; 2] = ["X-H2", "GFX100RF"];

/// The rendering settings and capture lift of an external Fujifilm
/// JPEG (such as an X RAW Studio export) validated against its paired
/// `.RAF` file's embedded JPEG.
#[derive(Debug, Clone, PartialEq)]
pub struct ExternalJpegStyle {
    pub style: CameraStyle,
    /// Capture lift from the external JPEG's own maker notes (`0.0` for
    /// DR100, `1.0` for DR200 / D-Range Priority Weak, `2.0` for DR400
    /// / D-Range Priority Strong), so lowered-DR exports (e.g. a DR200
    /// raw exported at DR100) match the target JPEG's highlight shoulder.
    pub lift: Option<f32>,
}

/// EXIF, ICC color-space check, and pixel dimensions scanned from a
/// JPEG's marker headers without decoding scan data.
#[derive(Debug, Clone, Default)]
struct JpegMeta {
    /// Raw TIFF bytes inside `APP1 Exif\0\0`.
    exif: Option<Vec<u8>>,
    /// True when an `APP2 ICC_PROFILE` chunk names a non-sRGB space
    /// (Adobe RGB, Display P3, ProPhoto / ROMM).
    non_srgb_icc: bool,
    /// Pixel `(width, height)` from the first SOF marker.
    dims: Option<(u32, u32)>,
}

fn is_sof_marker(marker: u8) -> bool {
    matches!(
        marker,
        0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf
    )
}

fn scan_marker_body(marker: u8, body: &[u8], meta: &mut JpegMeta) {
    if marker == 0xe1
        && meta.exif.is_none()
        && (6..=JPEG_HEAD as usize).contains(&body.len())
        && body.starts_with(b"Exif\0\0")
    {
        meta.exif = Some(body[6..].to_vec());
    } else if marker == 0xe2
        && !meta.non_srgb_icc
        && body.len() >= 14
        && body.starts_with(b"ICC_PROFILE\0")
    {
        let take = body.len().min(4096);
        // Strip NUL bytes so both ICC v2 ASCII and ICC v4 UTF-16BE
        // `mluc` descriptions (such as Apple Display P3) match.
        let lower: Vec<u8> = body[14..take]
            .iter()
            .filter(|&&b| b != 0)
            .map(u8::to_ascii_lowercase)
            .collect();
        for needle in [
            &b"adobe rgb"[..],
            &b"display p3"[..],
            &b"prophoto"[..],
            &b"romm"[..],
        ] {
            if lower.windows(needle.len()).any(|w| w == needle) {
                meta.non_srgb_icc = true;
                break;
            }
        }
    } else if is_sof_marker(marker) && meta.dims.is_none() && body.len() >= 5 {
        let h = u16::from_be_bytes([body[1], body[2]]) as u32;
        let w = u16::from_be_bytes([body[3], body[4]]) as u32;
        if w > 0 && h > 0 {
            meta.dims = Some((w, h));
        }
    }
}

/// Scan JPEG markers in `[at, at + len)` for EXIF, non-sRGB ICC, and
/// SOF dimensions. Reads up to [`JPEG_HEAD`] in a single read so
/// typical camera/X RAW Studio JPEGs incur one read syscall and zero
/// per-marker seeks, falling back to seeking only if markers extend
/// past [`JPEG_HEAD`].
fn jpeg_scan_meta(file: &mut (impl Read + Seek), at: u64, len: u64) -> std::io::Result<JpegMeta> {
    let mut meta = JpegMeta::default();
    let end = at.saturating_add(len);
    let head_len = len.min(JPEG_HEAD) as usize;
    if head_len < 2 {
        return Ok(meta);
    }
    file.seek(SeekFrom::Start(at))?;
    let mut buf = vec![0u8; head_len];
    let n = read_up_to(file, &mut buf)?;
    buf.truncate(n);
    if buf.len() < 2 || buf[..2] != [0xff, 0xd8] {
        return Ok(meta);
    }

    // Fast path: scan segments inside the buffered prefix.
    let mut rel = 2usize;
    let mut hit_end_marker = false;
    while rel + 4 <= buf.len() {
        if buf[rel] != 0xff {
            hit_end_marker = true;
            break;
        }
        let marker = buf[rel + 1];
        if marker == 0xda || marker == 0xd9 {
            hit_end_marker = true;
            break;
        }
        if marker == 0x01 || (0xd0..=0xd7).contains(&marker) {
            rel += 2;
            continue;
        }
        let seg_len = u16::from_be_bytes([buf[rel + 2], buf[rel + 3]]) as usize;
        if seg_len < 2 || at + (rel + 2 + seg_len) as u64 > end {
            hit_end_marker = true;
            break;
        }
        if rel + 2 + seg_len > buf.len() {
            // Segment extends past the buffered head; continue with seek loop.
            break;
        }
        scan_marker_body(marker, &buf[rel + 4..rel + 2 + seg_len], &mut meta);
        rel += 2 + seg_len;
        if meta.exif.is_some() && meta.dims.is_some() && meta.non_srgb_icc {
            return Ok(meta);
        }
    }
    if hit_end_marker || at + (rel as u64) + 4 > end {
        return Ok(meta);
    }

    // Fallback: seek past segments that extend beyond `JPEG_HEAD`.
    let mut pos = at + rel as u64;
    while pos + 4 <= end {
        file.seek(SeekFrom::Start(pos))?;
        let mut hdr = [0u8; 4];
        if file.read_exact(&mut hdr).is_err() || hdr[0] != 0xff {
            break;
        }
        let marker = hdr[1];
        if marker == 0xda || marker == 0xd9 {
            break;
        }
        if marker == 0x01 || (0xd0..=0xd7).contains(&marker) {
            pos += 2;
            continue;
        }
        let seg_len = u16::from_be_bytes([hdr[2], hdr[3]]) as u64;
        if seg_len < 2 || pos + 2 + seg_len > end {
            break;
        }
        let body_len = seg_len - 2;
        if marker == 0xe1 && meta.exif.is_none() && (6..=JPEG_HEAD).contains(&body_len) {
            let mut body = vec![0u8; body_len as usize];
            if file.read_exact(&mut body).is_ok() {
                scan_marker_body(marker, &body, &mut meta);
            }
        } else if marker == 0xe2 && !meta.non_srgb_icc && body_len >= 14 {
            let mut body = vec![0u8; body_len.min(4096) as usize];
            if file.read_exact(&mut body).is_ok() {
                scan_marker_body(marker, &body, &mut meta);
            }
        } else if is_sof_marker(marker) && meta.dims.is_none() && body_len >= 5 {
            let mut sof = [0u8; 5];
            if file.read_exact(&mut sof).is_ok() {
                scan_marker_body(marker, &sof, &mut meta);
            }
        }
        pos += 2 + seg_len;
        if meta.exif.is_some() && meta.dims.is_some() && meta.non_srgb_icc {
            break;
        }
    }
    Ok(meta)
}

/// EXIF `Orientation` of a standalone JPEG, defaulting to `Normal`.
pub(super) fn jpeg_orientation_path(path: &Path) -> crate::raw::Orientation {
    let read = || -> std::io::Result<crate::raw::Orientation> {
        let mut f = BufReader::new(File::open(path)?);
        let len = f.seek(SeekFrom::End(0))?;
        let head = jpeg_head(&mut f, 0, len)?;
        let Some(tiff) = jpeg_exif(&head) else {
            return Ok(crate::raw::Orientation::Normal);
        };
        let Ok(root) = IFD::new_root(&mut Cursor::new(tiff), 0) else {
            return Ok(crate::raw::Orientation::Normal);
        };
        let code = root
            .get_entry(TAG_ORIENTATION)
            .and_then(|e| int_first(&e.value))
            .and_then(|v| u16::try_from(v).ok());
        Ok(code
            .and_then(crate::raw::Orientation::from_exif)
            .unwrap_or(crate::raw::Orientation::Normal))
    };
    read().unwrap_or(crate::raw::Orientation::Normal)
}

/// Whether `software` is what a Fujifilm body signs its JPEGs with:
/// "Digital Camera", the model as EXIF names it, and the firmware's
/// version ("Digital Camera X-T4 Ver2.12"). The same on the X-T2, X-T3,
/// X-T4, X-T5, X-E4, X100VI, and GFX100S II, and X RAW Studio, which has
/// the camera make the JPEG, leaves the camera's. An editor writes its
/// own name there, so no list of editors is needed.
fn is_camera_software(software: &str, model: &str) -> bool {
    software
        .strip_prefix("Digital Camera ")
        .and_then(|s| s.strip_prefix(model))
        .is_some_and(|s| s.starts_with(" Ver"))
}

fn ifd_ascii(ifd: &IFD, tag: u16) -> Option<String> {
    let s = match &ifd.get_entry(tag)?.value {
        Value::Ascii(v) => v.strings().first()?.trim().to_string(),
        _ => return None,
    };
    (!s.is_empty()).then_some(s)
}

/// The smallest external JPEG taken, as a share of the embedded JPEG's
/// pixels: a quarter, half its size each way. The camera's smallest
/// size is half of them (an X-T4's S, 3120 by 2080, against 4416 by
/// 2944) or more.
const EXTERNAL_LEAST: u64 = 4;

fn pixels((w, h): (u32, u32)) -> u64 {
    u64::from(w) * u64::from(h)
}

fn oriented_dims(dims: (u32, u32), orientation: u16) -> (u32, u32) {
    if (5..=8).contains(&orientation) {
        (dims.1, dims.0)
    } else {
        dims
    }
}

fn fujifilm_note_shift(ifd: &IFD) -> Option<(i32, i32)> {
    let Some(e) = ifd.get_entry(FUJI_WHITE_BALANCE_SHIFT) else {
        return Some((0, 0));
    };
    let r = fujifilm_shift_step(i32_at(&e.value, 0)?)?;
    let b = fujifilm_shift_step(i32_at(&e.value, 1)?)?;
    Some((r as i32, b as i32))
}

/// Parsed reference metadata from one `.RAF` file's embedded JPEG,
/// reused across all external JPEGs paired with that `.RAF` so the raw
/// is only opened and scanned once per survey.
#[derive(Debug, Clone)]
pub struct FujifilmRawRef {
    exif_model: String,
    date_time_original: String,
    oriented_dims: Option<(u32, u32)>,
    /// The raw's own pixels, cropped as the camera crops them; `None`
    /// where the RAF does not say.
    raw_pixels: Option<u64>,
    white_balance: Option<i64>,
    color_temperature: Option<i64>,
    raw_shift: (i32, i32),
    raw_shift_baked: bool,
}

fn note_bytes(exif: &IFD) -> Option<&[u8]> {
    match &exif.get_entry(TAG_MAKER_NOTE)?.value {
        Value::Undefined(data) => Some(data.as_slice()),
        _ => None,
    }
}

fn fujifilm_raw_ref_from_meta(
    raw_model: &str,
    raw_meta: &JpegMeta,
    raw_pixels: Option<u64>,
) -> Result<Option<FujifilmRawRef>> {
    let Some(raw_tiff) = &raw_meta.exif else {
        return Ok(None);
    };
    let raw_root = IFD::new_root(&mut Cursor::new(raw_tiff), 0).map_err(note_error)?;
    let Some(raw_exif) = raw_root.get_sub_ifd(TAG_EXIF_IFD) else {
        return Ok(None);
    };
    let Some(date_time_original) = ifd_ascii(raw_exif, TAG_DATE_TIME_ORIGINAL) else {
        return Ok(None);
    };
    let Some(raw_note) = note_bytes(raw_exif) else {
        return Ok(None);
    };
    let Some(raw_ifd) = fujifilm_note_ifd(raw_note)? else {
        return Ok(None);
    };
    let Some(raw_shift) = fujifilm_note_shift(&raw_ifd) else {
        return Ok(None);
    };
    let exif_model = ifd_ascii(&raw_root, TAG_MODEL).unwrap_or_default();
    let oriented_dims = raw_meta.dims.map(|rd| {
        let ro = raw_root
            .get_entry(TAG_ORIENTATION)
            .and_then(|e| int_first(&e.value))
            .and_then(|v| u16::try_from(v).ok())
            .unwrap_or(1);
        oriented_dims(rd, ro)
    });
    let tag_int = |tag: u16| raw_ifd.get_entry(tag).and_then(|e| int_first(&e.value));
    Ok(Some(FujifilmRawRef {
        exif_model,
        date_time_original,
        oriented_dims,
        raw_pixels,
        white_balance: tag_int(FUJI_WHITE_BALANCE),
        color_temperature: tag_int(FUJI_COLOR_TEMPERATURE),
        raw_shift,
        raw_shift_baked: FUJI_SHIFT_IN_RAW
            .iter()
            .any(|m| m.eq_ignore_ascii_case(raw_model)),
    }))
}

/// Read the reference metadata from a Fujifilm `.RAF` file once, for
/// validating one or more sibling external JPEGs via
/// [`read_fujifilm_external_jpeg_with_ref`].
pub fn read_fujifilm_raw_ref(raw_path: &Path) -> Result<Option<FujifilmRawRef>> {
    guarded(
        || half_copy_at(raw_path),
        || {
            let mut rf = BufReader::new(File::open(raw_path)?);
            let mut header = [0u8; RAF_HEAD];
            if rf.read_exact(&mut header).is_err() || !header.starts_with(RAF_MAGIC) {
                return Ok(None);
            }
            let model_bytes = header[RAF_MODEL].split(|&b| b == 0).next().unwrap_or(&[]);
            let raw_model = std::str::from_utf8(model_bytes).unwrap_or("").trim();
            let offset = be_u32_at(&header, 84);
            let len = be_u32_at(&header, 88);
            let raw_meta = jpeg_scan_meta(&mut rf, offset, len)?;
            let raw_pixels = raf_cropped_size(&mut rf, &header)?.map(|(w, h)| (w * h) as u64);
            fujifilm_raw_ref_from_meta(raw_model, &raw_meta, raw_pixels)
        },
    )
}

/// Validate an external Fujifilm JPEG against a pre-parsed
/// [`FujifilmRawRef`] from its paired `.RAF` file.
pub fn read_fujifilm_external_jpeg_with_ref(
    raw_ref: &FujifilmRawRef,
    jpeg_path: &Path,
) -> Result<Option<ExternalJpegStyle>> {
    guarded(
        || half_copy_at(jpeg_path),
        || {
            let mut ef = BufReader::new(File::open(jpeg_path)?);
            let ext_len = ef.seek(SeekFrom::End(0))?;
            let ext_meta = jpeg_scan_meta(&mut ef, 0, ext_len)?;
            fujifilm_external_jpeg_from_ref_and_meta(raw_ref, &ext_meta)
        },
    )
}

/// Validate an external Fujifilm JPEG (such as an X RAW Studio export)
/// against its paired `.RAF` file's embedded JPEG and return its
/// [`CameraStyle`] and capture lift; `Ok(None)` when the JPEG is not a
/// matching, uncropped, sRGB, WB-compatible Fujifilm maker render.
pub fn read_fujifilm_external_jpeg(
    raw_path: &Path,
    jpeg_path: &Path,
) -> Result<Option<ExternalJpegStyle>> {
    let Some(raw_ref) = read_fujifilm_raw_ref(raw_path)? else {
        return Ok(None);
    };
    read_fujifilm_external_jpeg_with_ref(&raw_ref, jpeg_path)
}

#[cfg(test)]
fn fujifilm_external_jpeg_from_meta(
    raw_model: &str,
    raw_meta: &JpegMeta,
    ext_meta: &JpegMeta,
) -> Result<Option<ExternalJpegStyle>> {
    let raw_pixels = raw_meta.dims.map(pixels);
    let Some(raw_ref) = fujifilm_raw_ref_from_meta(raw_model, raw_meta, raw_pixels)? else {
        return Ok(None);
    };
    fujifilm_external_jpeg_from_ref_and_meta(&raw_ref, ext_meta)
}

fn fujifilm_external_jpeg_from_ref_and_meta(
    raw_ref: &FujifilmRawRef,
    ext_meta: &JpegMeta,
) -> Result<Option<ExternalJpegStyle>> {
    if ext_meta.non_srgb_icc {
        return Ok(None);
    }
    let Some(ext_tiff) = &ext_meta.exif else {
        return Ok(None);
    };
    let ext_root = IFD::new_root(&mut Cursor::new(ext_tiff), 0).map_err(note_error)?;

    // Provenance: Fujifilm make, matching model, and the camera's own
    // signature, which an editor replaces.
    let ext_make = ifd_ascii(&ext_root, TAG_MAKE).unwrap_or_default();
    if Maker::from_make(&ext_make) != Maker::Fujifilm {
        return Ok(None);
    }
    let ext_exif_model = ifd_ascii(&ext_root, TAG_MODEL).unwrap_or_default();
    if ext_exif_model.is_empty()
        || (!raw_ref.exif_model.is_empty()
            && !ext_exif_model.eq_ignore_ascii_case(&raw_ref.exif_model))
    {
        return Ok(None);
    }
    if !ifd_ascii(&ext_root, TAG_SOFTWARE).is_some_and(|s| is_camera_software(&s, &ext_exif_model))
    {
        return Ok(None);
    }

    let Some(ext_exif) = ext_root.get_sub_ifd(TAG_EXIF_IFD) else {
        return Ok(None);
    };

    // Matching DateTimeOriginal confirms both come from the same shot.
    let Some(ext_dt) = ifd_ascii(ext_exif, TAG_DATE_TIME_ORIGINAL) else {
        return Ok(None);
    };
    if raw_ref.date_time_original != ext_dt {
        return Ok(None);
    }

    // Require sRGB (1) or absent EXIF ColorSpace (reject 2/65535 AdobeRGB).
    if let Some(cs) = ext_exif
        .get_entry(TAG_COLOR_SPACE)
        .and_then(|e| int_first(&e.value))
        && cs != 1
    {
        return Ok(None);
    }

    let (Some((rw, rh)), Some(ed)) = (raw_ref.oriented_dims, ext_meta.dims) else {
        return Ok(None);
    };

    // Size: no more pixels than the raw has, and no fewer than a share
    // of the embedded JPEG's, which the match is made for.
    if raw_ref.raw_pixels.is_some_and(|most| pixels(ed) > most)
        || pixels(ed) < pixels((rw, rh)) / EXTERNAL_LEAST
    {
        return Ok(None);
    }

    // Geometry: oriented aspect ratio must match the embedded JPEG within 1%.
    let eo = ext_root
        .get_entry(TAG_ORIENTATION)
        .and_then(|e| int_first(&e.value))
        .and_then(|v| u16::try_from(v).ok())
        .unwrap_or(1);
    let (ew, eh) = oriented_dims(ed, eo);
    let r_ratio = rw as f64 / rh as f64;
    let e_ratio = ew as f64 / eh as f64;
    if (e_ratio / r_ratio - 1.0).abs() > 0.01 {
        return Ok(None);
    }

    let Some(ext_note) = note_bytes(ext_exif) else {
        return Ok(None);
    };
    let Some(ext_ifd) = fujifilm_note_ifd(ext_note)? else {
        return Ok(None);
    };

    // Base white balance must match the raw's embedded JPEG so we do
    // not pair a different WB mode/Kelvin against the raw's as-shot gains.
    let tag_int = |tag: u16| ext_ifd.get_entry(tag).and_then(|e| int_first(&e.value));
    if raw_ref.white_balance != tag_int(FUJI_WHITE_BALANCE)
        || raw_ref.color_temperature != tag_int(FUJI_COLOR_TEMPERATURE)
    {
        return Ok(None);
    }

    // White balance shift (§1063): X RAW Studio never rewrites the raw's
    // WB_GRBLevels. On FUJI_SHIFT_IN_RAW bodies, if the raw itself was
    // shifted, only accept an external JPEG with the same shift (with
    // shift_in_look = false); if the raw was unshifted (or the body
    // leaves shift out of the raw), any external shift is of the look.
    let Some(ext_shift) = fujifilm_note_shift(&ext_ifd) else {
        return Ok(None);
    };
    let shift_in_look = if raw_ref.raw_shift_baked && raw_ref.raw_shift != (0, 0) {
        if ext_shift != raw_ref.raw_shift {
            return Ok(None);
        }
        false
    } else {
        true
    };

    let style = fujifilm_from_note(ext_note, shift_in_look)?;
    if style.group_key().is_none() {
        return Ok(None);
    }
    let lift = fujifilm_lift_of_note(ext_note)?;
    Ok(Some(ExternalJpegStyle { style, lift }))
}

/// The head of the JPEG a RAF embeds, as [`jpeg_head`] reads it.
fn raf_jpeg_head(mut file: impl Read + Seek) -> Result<Vec<u8>> {
    let mut header = [0u8; 92];
    file.read_exact(&mut header)?;
    let offset = be_u32_at(&header, 84);
    let len = be_u32_at(&header, 88);
    Ok(jpeg_head(&mut file, offset, len)?)
}

/// What a TIFF-based file says of itself in its first IFD: whether it
/// is a DNG (`DNGVersion`), and the `Software` that wrote it. Read
/// through the guarded reader, every read held to the file's length,
/// and nothing past IFD0, of a TIFF or a BigTIFF: what Edit in checks of
/// a file a raw tool wrote before it takes it for the tool's (issue
/// 208).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TiffIdentity {
    pub dng: bool,
    pub software: Option<String>,
}

/// The `Software` tag.
const TAG_SOFTWARE: u16 = 0x0131;

/// A BigTIFF's first IFD, its values within the file as any other's;
/// none for what is not one. An entry whose count or place passes a
/// 32-bit count or the file reads as a value of nothing.
fn big_ifd0<R: Read + Seek>(tiff: &mut Tiff<R>) -> Result<Option<Vec<Field>>> {
    let Ok(header) = tiff.read_at(0, 16) else {
        return Ok(None);
    };
    let endian = match &header[..2] {
        b"II" => Endian::Little,
        b"MM" => Endian::Big,
        _ => return Ok(None),
    };
    // 43, offsets of eight bytes, and a pad of none.
    if u16_of(endian, &header[2..4]) != 43
        || u16_of(endian, &header[4..6]) != 8
        || u16_of(endian, &header[6..8]) != 0
    {
        return Ok(None);
    }
    let u64_at = |b: &[u8]| {
        let b: [u8; 8] = b.try_into().expect("eight bytes");
        match endian {
            Endian::Little => u64::from_le_bytes(b),
            Endian::Big => u64::from_be_bytes(b),
        }
    };
    let at = u64_at(&header[8..16]);
    let n = u64_at(&tiff.read_at(at, 8)?);
    if n > MAX_ENTRIES as u64 {
        return Err(note_error(format!("an IFD of {n} entries at {at}")));
    }
    let table = tiff.read_at(at + 8, 20 * n)?;
    let fields = table.as_chunks::<20>().0.iter().enumerate();
    Ok(Some(
        fields
            .filter_map(|(i, e)| {
                let typ = u16_of(endian, &e[2..4]);
                let count = u32::try_from(u64_at(&e[4..12])).ok()?;
                let inline = type_size(typ).is_some_and(|s| s * count as u64 <= 8);
                let at = match inline {
                    true => at + 8 + 20 * i as u64 + 12,
                    false => u64_at(&e[12..20]),
                };
                Some(Field {
                    tag: u16_of(endian, &e[0..2]),
                    typ,
                    count,
                    at,
                    endian,
                })
            })
            .collect(),
    ))
}

/// [`TiffIdentity`] of a stream; an error for one that is not a TIFF.
pub fn tiff_identity_stream(file: impl Read + Seek) -> Result<TiffIdentity> {
    let mut tiff = Tiff::new(file)?;
    let ifd0 = match big_ifd0(&mut tiff)? {
        Some(ifd0) => ifd0,
        None => tiff_ifd0(&mut tiff)?.0,
    };
    let dng = find(&ifd0, TAG_DNG_VERSION).is_some();
    let software = find(&ifd0, TAG_SOFTWARE).and_then(|f| tiff.ascii(&f));
    Ok(TiffIdentity { dng, software })
}

/// The stops a raw was exposed under the brightness its camera's own
/// rendering is meant at, by a dynamic-range setting whose amount the
/// file states: a Fujifilm frame's DR200 one stop, DR400 two, DR100
/// none (`Some(0.0)`). `None` for a file that is not a RAF, and for a
/// RAF that does not say by how much (no maker note, a setting or a
/// value the reader cannot name). Read from the RAF's head alone: its
/// header and its JPEG's EXIF.
pub fn exposure_lift_stream(mut file: impl Read + Seek) -> Result<Option<f32>> {
    exposure_lift_unguarded(&mut file)
}

/// [`exposure_lift_stream`] of the file at `path`, reading its head
/// alone, and only a RAF's: any other file is not opened. A RAF whose
/// head will not read says so in the log and has no lift.
pub fn exposure_lift_path(path: &Path) -> Option<f32> {
    let raf = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("raf"));
    if !raf {
        return None;
    }
    #[cfg(any(test, feature = "testing"))]
    LIFT_HEAD_READS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(path.to_path_buf());
    let read = guarded(
        || half_copy_at(path),
        || exposure_lift_unguarded(&mut BufReader::new(File::open(path)?)),
    );
    read.unwrap_or_else(|e| {
        log::debug!("{}: the dynamic range's lift: {e}", path.display());
        None
    })
}

/// `FocalLengthIn35mmFormat` (`0xA405`), in millimeters.
const TAG_FOCAL_LENGTH_IN_35MM: u16 = 0xa405;

/// The 35 mm equivalent focal length (`FocalLengthIn35mmFormat`,
/// `0xA405`) from `path`'s EXIF IFD, guarded against a file on a
/// vanishing volume: `None` when the tag is missing, zero ("unknown"
/// in EXIF), or the file cannot be read or is not one whose EXIF this
/// reader walks.
pub fn focal_length_35mm_path(path: &Path) -> Option<u16> {
    let read = guarded(
        || half_copy_at(path),
        || focal_length_35mm_stream(&mut BufReader::new(File::open(path)?)),
    );
    read.unwrap_or_else(|e| {
        log::debug!("{}: 35 mm focal length: {e}", path.display());
        None
    })
}

/// [`focal_length_35mm_path`] on any seekable source, unguarded.
pub(crate) fn focal_length_35mm_stream(mut file: impl Read + Seek) -> Result<Option<u16>> {
    let mut head = [0u8; 16];
    let n = read_up_to(&mut file, &mut head)?;
    let head = &head[..n];
    file.seek(SeekFrom::Start(0))?;

    if head.len() >= 12 && &head[4..8] == b"ftyp" && &head[8..12] == b"crx " {
        let filebox = FileBox::parse(&mut file).map_err(boxes_error)?;
        let Some(desc) = filebox.moov.cr3desc else {
            return Ok(None);
        };
        return Ok(desc
            .cmt2
            .tiff
            .get_entry(TAG_FOCAL_LENGTH_IN_35MM)
            .map(|e| e.force_u16(0))
            .filter(|&v| v > 0));
    }
    if head.starts_with(RAF_MAGIC) {
        let jpeg = raf_jpeg_head(file)?;
        let Some(exif) = jpeg_exif(&jpeg) else {
            return Ok(None);
        };
        return tiff_focal_length_35mm(std::io::Cursor::new(exif));
    }
    if head.starts_with(&[0xff, 0xd8]) {
        let len = file.seek(SeekFrom::End(0))?;
        file.seek(SeekFrom::Start(0))?;
        let jpeg = jpeg_head(&mut file, 0, len)?;
        let Some(exif) = jpeg_exif(&jpeg) else {
            return Ok(None);
        };
        return tiff_focal_length_35mm(std::io::Cursor::new(exif));
    }
    if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        let Some(exif) = crate::picture::png_exif_of(&mut file)? else {
            return Ok(None);
        };
        return tiff_focal_length_35mm(std::io::Cursor::new(exif));
    }
    if head.starts_with(b"II") || head.starts_with(b"MM") {
        return tiff_focal_length_35mm(file);
    }
    Ok(None)
}

fn tiff_focal_length_35mm(file: impl Read + Seek) -> Result<Option<u16>> {
    let mut tiff = Tiff::new(file)?;
    let (ifd0, endian) = tiff_ifd0(&mut tiff)?;
    let Some(at) = find(&ifd0, TAG_EXIF_IFD)
        .and_then(|f| tiff.int(&f))
        .and_then(|v| u64::try_from(v).ok())
    else {
        return Ok(None);
    };
    let exif = tiff.ifd(at, 0, endian)?;
    let Some(field) = find(&exif, TAG_FOCAL_LENGTH_IN_35MM) else {
        return Ok(None);
    };
    Ok(tiff
        .int(&field)
        .and_then(|v| u16::try_from(v).ok())
        .filter(|&v| v > 0))
}

/// The RAF heads [`exposure_lift_path`] opened, on any thread, for the
/// tests that say a path reads none ([`lift_heads_read_under`]).
#[cfg(any(test, feature = "testing"))]
pub static LIFT_HEAD_READS: std::sync::Mutex<Vec<std::path::PathBuf>> =
    std::sync::Mutex::new(Vec::new());

/// How many RAF heads under `dir` [`exposure_lift_path`] has opened: a
/// test's own folder, whatever other tests read meanwhile.
#[cfg(any(test, feature = "testing"))]
pub fn lift_heads_read_under(dir: &Path) -> usize {
    LIFT_HEAD_READS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|p| p.starts_with(dir))
        .count()
}

fn exposure_lift_unguarded(mut file: impl Read + Seek) -> Result<Option<f32>> {
    let mut head = [0u8; 16];
    let n = read_up_to(&mut file, &mut head)?;
    if !head[..n].starts_with(RAF_MAGIC) {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(0))?;
    let jpeg = raf_jpeg_head(file)?;
    Ok(fujifilm_note(&jpeg, fujifilm_lift_of_note)?.flatten())
}

/// How much of a JPEG's head its EXIF is looked for in: the EXIF
/// segment is the JPEG's first or second, and a segment is at most
/// 64 KiB.
pub(super) const JPEG_HEAD: u64 = 160 * 1024;

/// The head of the JPEG at `at`, `len` bytes long, as far as
/// [`jpeg_exif`] looks into it: its markers and lengths and its APP1
/// segments, read from the file, the other segments' bodies left as
/// zeros, up to the EXIF segment's end or [`JPEG_HEAD`] bytes, or the
/// file's end. `jpeg_exif` finds in it what it finds in the head read
/// whole; a camera JPEG's thumbnail segment, the most of that head, is
/// never read.
pub(super) fn jpeg_head(
    file: &mut (impl Read + Seek),
    at: u64,
    len: u64,
) -> std::io::Result<Vec<u8>> {
    let end = len.min(JPEG_HEAD) as usize;
    let mut head = vec![0u8; end];
    // Bytes `from..to` of the head read into place; false where the
    // file ends first, the head cut there.
    let mut fill = |head: &mut Vec<u8>, from: usize, to: usize| -> std::io::Result<bool> {
        let to = to.min(head.len());
        if from >= to {
            return Ok(true);
        }
        file.seek(SeekFrom::Start(at + from as u64))?;
        let n = read_up_to(file, &mut head[from..to])?;
        if from + n < to {
            head.truncate(from + n);
            return Ok(false);
        }
        Ok(true)
    };
    if !fill(&mut head, 0, 2)? || head.len() < 2 || head[..2] != [0xff, 0xd8] {
        return Ok(head);
    }
    let mut pos = 2;
    while pos + 4 <= head.len() {
        if !fill(&mut head, pos, pos + 4)? {
            break;
        }
        let marker = head[pos + 1];
        if head[pos] != 0xff || marker == 0xda || marker == 0xd9 {
            break;
        }
        let next = pos + 2 + u16::from_be_bytes([head[pos + 2], head[pos + 3]]) as usize;
        if marker == 0xe1 {
            if !fill(&mut head, pos + 4, next)? {
                break;
            }
            if next <= head.len() && head[pos + 4..].starts_with(b"Exif\0\0") {
                head.truncate(next);
                break;
            }
        }
        pos = next;
    }
    Ok(head)
}

/// The settings from the head of a Fujifilm camera JPEG.
fn fujifilm_from_jpeg(jpeg: &[u8], shift_in_look: bool) -> Result<CameraStyle> {
    Ok(
        fujifilm_note(jpeg, |note| fujifilm_from_note(note, shift_in_look))?
            .unwrap_or_else(|| CameraStyle::bare(Maker::Fujifilm)),
    )
}

/// `read` of the maker note in the head of a Fujifilm camera JPEG;
/// `None` for a head with no EXIF or no note in it.
fn fujifilm_note<T>(jpeg: &[u8], read: impl FnOnce(&[u8]) -> Result<T>) -> Result<Option<T>> {
    let Some(tiff) = jpeg_exif(jpeg) else {
        return Ok(None);
    };
    let root = IFD::new_root(&mut Cursor::new(tiff), 0).map_err(note_error)?;
    let note = root
        .get_sub_ifd(TAG_EXIF_IFD)
        .and_then(|exif| exif.get_entry(TAG_MAKER_NOTE))
        .and_then(|e| match &e.value {
            Value::Undefined(data) => Some(data.as_slice()),
            _ => None,
        });
    note.map(read).transpose()
}

/// A Fujifilm maker note's IFD, `FUJIFILM` header and all; `None` for
/// a note without the header.
fn fujifilm_note_ifd(note: &[u8]) -> Result<Option<IFD>> {
    if note.len() < 12 || !note.starts_with(b"FUJIFILM") {
        return Ok(None);
    }
    let start = u32::from_le_bytes(note[8..12].try_into().unwrap());
    IFD::new(&mut Cursor::new(note), start, 0, 0, Endian::Little, &[])
        .map(Some)
        .map_err(note_error)
}

/// [`exposure_lift_stream`] of a Fujifilm maker note.
fn fujifilm_lift_of_note(note: &[u8]) -> Result<Option<f32>> {
    let Some(ifd) = fujifilm_note_ifd(note)? else {
        return Ok(None);
    };
    Ok(fujifilm_lift(|tag| {
        ifd.get_entry(tag).and_then(|e| int_first(&e.value))
    }))
}

/// D-Range Priority level when `FUJI_D_RANGE_PRIORITY` (`0x1443`) is
/// present: `0` (Auto) reads `0x1445` (`DRangePriorityAuto`), `1`
/// (Fixed) reads `0x1444` (`DRangePriorityFixed`), each giving `1`
/// (Weak, +1 stop) or `2` (Strong, +2 stops). `None` when `0x1443` is
/// absent, and when it, or the level tag it points at, holds a value
/// we do not know: we log that and the caller reads the plain Dynamic
/// Range tags, as it did before this reader.
fn fujifilm_dr_priority(get: impl Fn(u16) -> Option<i64>) -> Option<(&'static str, f32)> {
    let drp = get(FUJI_D_RANGE_PRIORITY)?;
    let level = match drp {
        0 => get(FUJI_D_RANGE_PRIORITY_AUTO),
        1 => get(FUJI_D_RANGE_PRIORITY_FIXED),
        _ => None,
    };
    match level {
        Some(1) => Some(("Weak", 1.0)),
        Some(2) => Some(("Strong", 2.0)),
        _ => {
            log::debug!(
                "fujifilm: D-Range Priority {drp} with level {level:?} is not known; \
                 reading the Dynamic Range tags"
            );
            None
        }
    }
}

/// The stops a Fujifilm body exposed its raw under its rendering for
/// its Dynamic Range or D-Range Priority setting. At DR200 / D-Range
/// Priority Weak and DR400 / D-Range Priority Strong the camera meters
/// as at DR100, exposes the raw one or two stops under to keep that
/// much more highlight, and lifts the rest back in its own rendering.
/// Which tag says the amount depends on the setting (exiv2's Fujifilm
/// tags, verified on X-H2, X-Pro2, and X-Pro1 RAFs):
/// `DRangePriority` (`0x1443`) wins when present (`0` Auto reads
/// `0x1445`, `1` Fixed reads `0x1444`: `1` Weak = +1 stop, `2` Strong
/// = +2 stops; the camera omits `0x1402`/`0x1403`/`0x140b` here).
/// Otherwise, `DynamicRangeSetting` Manual (`1`), or none on a body
/// that writes only the result, is `DevelopmentDynamicRange` (`0x1403`);
/// Auto (`0`) is what the camera chose, `AutoDynamicRange` (`0x140b`);
/// Standard (`256`) is DR100. The wide modes (`512` and `513`), the
/// film simulation mode (`32768`), or any unrecognized value give `None`.
fn fujifilm_lift(get: impl Fn(u16) -> Option<i64>) -> Option<f32> {
    if let Some((_, stops)) = fujifilm_dr_priority(&get) {
        return Some(stops);
    }
    let percent = match get(FUJI_DYNAMIC_RANGE_SETTING) {
        Some(1) | None => get(FUJI_DEVELOPMENT_DYNAMIC_RANGE)?,
        Some(0) => get(FUJI_AUTO_DYNAMIC_RANGE)?,
        Some(256) => 100,
        _ => return None,
    };
    match percent {
        100 => Some(0.0),
        200 => Some(1.0),
        400 => Some(2.0),
        _ => None,
    }
}

/// The TIFF body of a JPEG's EXIF segment, if the head holds one.
pub(super) fn jpeg_exif(jpeg: &[u8]) -> Option<&[u8]> {
    if !jpeg.starts_with(&[0xff, 0xd8]) {
        return None;
    }
    let mut at = 2;
    while at + 4 <= jpeg.len() {
        if jpeg[at] != 0xff {
            return None;
        }
        let marker = jpeg[at + 1];
        if marker == 0xda || marker == 0xd9 {
            return None;
        }
        let len = u16::from_be_bytes([jpeg[at + 2], jpeg[at + 3]]) as usize;
        let body = jpeg.get(at + 4..at + 2 + len)?;
        if marker == 0xe1 && body.starts_with(b"Exif\0\0") {
            return Some(&body[6..]);
        }
        at += 2 + len;
    }
    None
}

/// Fujifilm `Color` (`0x1003`) saturation label on a color simulation
/// (after exiv2's table); `None` for `0` (normal) or an unrecognized code.
fn fujifilm_color_label(code: i64) -> Option<&'static str> {
    Some(match code {
        0x0080 => "+1",
        0x0100 => "+2",
        0x00c0 => "+3",
        0x00e0 => "+4",
        0x0180 => "-1",
        0x0400 => "-2",
        0x04c0 => "-3",
        0x04e0 => "-4",
        _ => return None,
    })
}

/// Fujifilm `ColorChromeEffect` (`0x1048`) / `ColorChromeFXBlue` (`0x104e`)
/// level label; `None` for `0` (Off) or an unrecognized code.
fn fujifilm_chrome_label(code: i64) -> Option<&'static str> {
    Some(match code {
        32 => "Weak",
        64 => "Strong",
        _ => return None,
    })
}

/// Fujifilm signed `HighlightTone` (`0x1041`) / `ShadowTone` (`0x1040`)
/// label (steps of 8 = 0.5, negated: `-16` is `+1`, `8` is `-0.5`);
/// `None` for `0` or an out-of-range / non-half-step value.
fn fujifilm_tone_label(raw: i64) -> Option<String> {
    if raw == 0 || raw % 8 != 0 || raw.abs() > 64 {
        return None;
    }
    let halves = -raw / 8;
    if halves % 2 == 0 {
        Some(format!("{:+}", halves / 2))
    } else {
        let sign = if halves > 0 { '+' } else { '-' };
        Some(format!("{sign}{}.5", halves.abs() / 2))
    }
}

/// `WhiteBalanceFineTune` counts 20 to a step of the camera's menu.
const FUJI_WB_STEP: i64 = 20;

/// The settings moved off neutral on top of a simulation, in the order
/// a recipe names them: `None` for one whose value is not known.
fn fujifilm_tweaks(
    is_color_sim: bool,
    color: Option<i64>,
    chrome: Option<i64>,
    chrome_blue: Option<i64>,
    highlight: Option<i64>,
    shadow: Option<i64>,
) -> Vec<Option<String>> {
    let moved = |v: Option<i64>| v.filter(|&v| v != 0);
    let named = |name: &str, label: Option<String>| label.map(|l| format!("{name} {l}"));
    let chrome_label = |v| fujifilm_chrome_label(v).map(str::to_string);
    [
        moved(color)
            .filter(|_| is_color_sim)
            .map(|v| named("Color", fujifilm_color_label(v).map(str::to_string))),
        moved(chrome).map(|v| named("Chrome", chrome_label(v))),
        moved(chrome_blue).map(|v| named("Chrome Blue", chrome_label(v))),
        moved(highlight).map(|v| named("Highlight", fujifilm_tone_label(v))),
        moved(shadow).map(|v| named("Shadow", fujifilm_tone_label(v))),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Canonical Fujifilm recipe suffix for a DR100, DR200, or DR400 frame
/// with deterministic non-neutral tweaks ([`fujifilm_tweaks`]), a white
/// balance shift that is of the look (`wb_shift`, red then blue in
/// steps) after them, said as Info says it ([`fujifilm_shift_label`]);
/// `None` when neutral or any nonzero value is unknown.
fn fujifilm_recipe(tweaks: &[Option<String>], wb_shift: (i32, i32)) -> Option<String> {
    let mut parts: Vec<String> = tweaks.iter().cloned().collect::<Option<_>>()?;
    let (red, blue) = (i64::from(wb_shift.0), i64::from(wb_shift.1));
    if let Some(shift) = fujifilm_shift_label(red * FUJI_WB_STEP, blue * FUJI_WB_STEP) {
        parts.push(format!("WB {shift}"));
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// The dynamic range above 100% the camera applied, "DR400", chosen by
/// hand or by its Auto; `None` at 100% or for a value not known.
fn fujifilm_dr_label(get: impl Fn(u16) -> Option<i64>) -> Option<&'static str> {
    let applied = match get(FUJI_DYNAMIC_RANGE_SETTING) {
        Some(0) => get(FUJI_AUTO_DYNAMIC_RANGE),
        Some(1) | None => get(FUJI_DEVELOPMENT_DYNAMIC_RANGE),
        Some(512) => Some(230),
        Some(513) => Some(400),
        _ => None,
    };
    match applied {
        Some(200) => Some("DR200"),
        Some(230) => Some("DR230"),
        Some(400) => Some("DR400"),
        _ => None,
    }
}

/// Fujifilm `GrainEffectRoughness` (`0x1047`) and `GrainEffectSize`
/// (`0x104c`, absent on older bodies): "Weak Small", "Strong"; `None`
/// for off or a roughness not known.
fn fujifilm_grain_label(roughness: Option<i64>, size: Option<i64>) -> Option<String> {
    let roughness = fujifilm_chrome_label(roughness?)?;
    Some(match size {
        Some(16) => format!("{roughness} Small"),
        Some(32) => format!("{roughness} Large"),
        _ => roughness.to_string(),
    })
}

/// Fujifilm `WhiteBalanceFineTune` (`0x100a`), red then blue, in steps
/// of the camera's own menu, which the file keeps times 20: "R+2 B-5",
/// a side at 0 left out. `None` for no shift, and for a value that is
/// not whole steps within the menu's 9 either way.
fn fujifilm_shift_label(red: i64, blue: i64) -> Option<String> {
    let parts: Vec<String> = [
        ("R", fujifilm_shift_step(red)?),
        ("B", fujifilm_shift_step(blue)?),
    ]
    .into_iter()
    .filter(|&(_, v)| v != 0)
    .map(|(side, v)| format!("{side}{v:+}"))
    .collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// One side of `WhiteBalanceFineTune` in steps of the camera's menu,
/// which runs to nine either way; `None` for a value that is no step.
fn fujifilm_shift_step(raw: i64) -> Option<i64> {
    (raw % FUJI_WB_STEP == 0 && raw.abs() <= 9 * FUJI_WB_STEP).then_some(raw / FUJI_WB_STEP)
}

/// The settings in a Fujifilm maker note, `FUJIFILM` header and all.
/// `shift_in_look` is for every body but those of [`FUJI_SHIFT_IN_RAW`]:
/// there the white balance shift is a setting of the look.
fn fujifilm_from_note(note: &[u8], shift_in_look: bool) -> Result<CameraStyle> {
    let mut style = CameraStyle::bare(Maker::Fujifilm);
    let Some(ifd) = fujifilm_note_ifd(note)? else {
        return Ok(style);
    };
    let get = |tag: u16| ifd.get_entry(tag).and_then(|e| int_first(&e.value));

    let is_color_sim = get(FUJI_FILM_MODE).is_some();
    if let Some(code) = get(FUJI_FILM_MODE) {
        match fujifilm_film_name(code) {
            Some(name) => {
                style.style = Some(name.to_string());
                style.style_fixed = true;
            }
            None => style.style = Some(format!("Unknown ({code})")),
        }
    } else if let Some(name) = get(FUJI_COLOR).and_then(fujifilm_mono_name) {
        style.style = Some(name.to_string());
        style.style_fixed = true;
    }

    // D-Range Priority (0x1443) wins when present: the camera omits
    // DynamicRangeSetting (0x1402), DevelopmentDynamicRange (0x1403),
    // and AutoDynamicRange (0x140b), forces Highlight/Shadow Tone to 0,
    // and applies its own curve on top of the simulation. Each known
    // level (Weak or Strong) gets a group of its own rather than mixing
    // into the plain film simulation's group. A value we do not know
    // falls back to the Dynamic Range tags, as before.
    const DR: &str = "Dynamic Range";
    const DRP: &str = "D-Range Priority";
    let mut dr_is_recipe = false;
    if let Some((level, _)) = fujifilm_dr_priority(get) {
        if style.style_fixed
            && let Some(name) = style.style.take()
        {
            style.style = Some(format!("{name} D-Range Priority {level}"));
        }
        style.adaptive.push(Adaptive::known(DRP, false));
    } else {
        // DynamicRangeSetting: 0 Auto (AutoDynamicRange then says what
        // the camera chose: 100, 200 or 400), 1 Manual
        // (DevelopmentDynamicRange says 100, 200 or 400), 256 Standard
        // (100%), 512 Wide mode 1 (230%), 513 Wide mode 2 (400%), 32768
        // Film simulation mode. Anything above 100 lifts the shadows;
        // Auto that picked 100% applied no DR expansion and renders like
        // Manual DR100.
        let setting = get(FUJI_DYNAMIC_RANGE_SETTING);
        let development = get(FUJI_DEVELOPMENT_DYNAMIC_RANGE);
        let auto = get(FUJI_AUTO_DYNAMIC_RANGE);
        let dr = match (setting, development, auto) {
            (Some(0), _, Some(100)) => Adaptive::known(DR, false),
            (Some(0), _, _) => Adaptive::known(DR, true),
            (Some(1) | None, Some(100), _) => Adaptive::known(DR, false),
            (Some(1) | None, Some(200 | 400), _) => Adaptive::known(DR, true),
            (Some(256), _, _) => Adaptive::known(DR, false),
            (Some(512 | 513), _, _) => Adaptive::known(DR, true),
            _ => Adaptive::unknown(DR),
        };
        let drp = match get(FUJI_D_RANGE_PRIORITY) {
            None => Adaptive::known(DRP, false),
            Some(0 | 1) => Adaptive::known(DRP, true),
            Some(_) => Adaptive::unknown(DRP),
        };
        dr_is_recipe = !drp.on
            && (!dr.on
                || matches!(
                    (setting, development, auto),
                    (Some(0), _, Some(200 | 400)) | (Some(1) | None, Some(200 | 400), _)
                ));
        style.adaptive.push(dr);
        style.adaptive.push(drp);
    }

    // Signed, in steps of 16 (or 8 on half-step bodies); nonzero is a
    // tone tweak on top of the simulation.
    let tone = |tag| {
        ifd.get_entry(tag)
            .and_then(|e| i32_at(&e.value, 0))
            .filter(|&v| v != 0)
    };
    let hl = tone(FUJI_HIGHLIGHT_TONE);
    let sh = tone(FUJI_SHADOW_TONE);
    if hl.is_some() {
        style.adaptive.push(Adaptive::known("Highlight Tone", true));
    }
    if sh.is_some() {
        style.adaptive.push(Adaptive::known("Shadow Tone", true));
    }

    // Color (0x1003) names the monochrome simulation when FilmMode is
    // absent, and saturation (0 normal, nonzero tweaked) when FilmMode
    // is present. Color Chrome Effect (0x1048) and Color Chrome FX Blue
    // (0x104e) are 0 Off, 32 Weak, 64 Strong (absent on older bodies);
    // any nonzero value alters the simulation's colors.
    let color = get(FUJI_COLOR);
    let chrome = get(FUJI_COLOR_CHROME_EFFECT);
    let chrome_blue = get(FUJI_COLOR_CHROME_FX_BLUE);
    if is_color_sim && color.is_some_and(|v| v != 0) {
        style.adaptive.push(Adaptive::known("Color", true));
    }
    if chrome.is_some_and(|v| v != 0) {
        style
            .adaptive
            .push(Adaptive::known("Color Chrome Effect", true));
    }
    if chrome_blue.is_some_and(|v| v != 0) {
        style
            .adaptive
            .push(Adaptive::known("Color Chrome FX Blue", true));
    }

    let tweaks = fujifilm_tweaks(is_color_sim, color, chrome, chrome_blue, hl, sh);

    // The white balance shift (0x100a): red then blue, 20 to a step of
    // the camera's menu. The camera renders its JPEG with the shift.
    // Unless the body is one measured to carry it in the raw's as-shot
    // gains, it is a setting of the look: the frame is not fixed, and a
    // recipe is named with it. A value that is no whole step is not
    // known. On a measured body the raw carries the shift, and it is
    // not read.
    let wb_shift = match ifd.get_entry(FUJI_WHITE_BALANCE_SHIFT) {
        Some(e) if shift_in_look => (|| {
            let red = fujifilm_shift_step(i32_at(&e.value, 0)?)?;
            let blue = fujifilm_shift_step(i32_at(&e.value, 1)?)?;
            Some((red as i32, blue as i32))
        })(),
        _ => Some((0, 0)),
    };
    match wb_shift {
        Some((r, b)) => {
            for (name, steps) in [
                ("White Balance Shift Red", r),
                ("White Balance Shift Blue", b),
            ] {
                if steps != 0 {
                    let step = AdaptiveValue::Step(steps);
                    style.adaptive.push(Adaptive::set(name, step));
                }
            }
        }
        None => style
            .adaptive
            .push(Adaptive::unknown("White Balance Shift")),
    }

    if dr_is_recipe
        && style.group_key().is_some()
        && let Some(wb_shift) = wb_shift
    {
        style.recipe = fujifilm_recipe(&tweaks, wb_shift);
    }

    let dr = fujifilm_dr_priority(get)
        .is_none()
        .then(|| fujifilm_dr_label(get))
        .flatten();
    let grain = fujifilm_grain_label(get(FUJI_GRAIN_ROUGHNESS), get(FUJI_GRAIN_SIZE));
    let shift = ifd
        .get_entry(FUJI_WHITE_BALANCE_SHIFT)
        .and_then(|e| fujifilm_shift_label(i32_at(&e.value, 0)?, i32_at(&e.value, 1)?));
    let settings: Vec<String> = dr
        .map(str::to_string)
        .into_iter()
        .chain(tweaks.into_iter().flatten())
        .chain(grain.map(|g| format!("Grain {g}")))
        .chain(shift.map(|s| format!("WB {s}")))
        .collect();
    style.settings = (!settings.is_empty()).then(|| settings.join(", "));

    Ok(style)
}

/// A maker note IFD's integer tag, first element.
pub(super) fn int_tag<R: Read + Seek>(tiff: &mut Tiff<R>, ifd: &[Field], tag: u16) -> Option<i64> {
    find(ifd, tag).and_then(|f| tiff.int(&f))
}

// Nikon. The maker note is "Nikon\0", a version, two spare bytes and a
// TIFF of its own, whose offsets count from that TIFF's header. Tag
// numbers and values are exiv2's (its Nikon3 and NikonPc groups).

const NIKON_ACTIVE_D_LIGHTING: u16 = 0x0022;
const NIKON_PICTURE_CONTROL: u16 = 0x0023;
const NIKON_VIGNETTE_CONTROL: u16 = 0x002a;
const NIKON_SCENE_MODE: u16 = 0x008f;
const NIKON_VARI_PROGRAM: u16 = 0x00ab;

/// What the reader takes from a Picture Control record.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PictureControl {
    /// The control's name as the camera writes it: "STANDARD",
    /// "NEUTRAL", "AUTO", or a custom control's own name.
    name: String,
    /// The preset a custom control was built on; the name again for a
    /// preset.
    base: String,
    /// Whether the control's contrast or saturation is set to Auto,
    /// which the camera then picks per scene; `None` for a record too
    /// short to say.
    auto_adjust: Option<bool>,
}

/// The Picture Control record, maker note tag 0x0023. Three layouts:
/// version 1 ("0100") as exiv2's NikonPc table reads it, the name at 4,
/// the base at 24, contrast at 51 and saturation at 53; version 2
/// ("0200") with the name and base where version 1 has them and the
/// adjustments two bytes apart, contrast at 55 and saturation at 59;
/// version 3 ("0300", "0310") with the version written twice, the name
/// at 8, the base at 28, contrast at 63 and saturation at 67. An
/// adjustment's byte is its step plus 0x80, with 0x00 for Auto, 0x01 a
/// custom curve and 0xff not applicable. `None` for a version the
/// reader does not know or a record too short to hold the names.
fn nikon_picture_control(pc: &[u8]) -> Option<PictureControl> {
    let (name, base, contrast, saturation) = match pc.get(..2)? {
        b"01" => (4, 24, 51, 53),
        b"02" => (4, 24, 55, 59),
        b"03" => (8, 28, 63, 67),
        _ => return None,
    };
    let text = |at: usize| pc.get(at..at + 20).map(c_string);
    let auto_adjust = match (pc.get(contrast), pc.get(saturation)) {
        (Some(&c), Some(&s)) => Some(c == 0 || s == 0),
        _ => None,
    };
    Some(PictureControl {
        name: text(name)?,
        base: text(base)?,
        auto_adjust,
    })
}

/// A Picture Control name in the case the other makers' styles are
/// written in: "STANDARD" to "Standard", "RICH TONE PORTRAIT" to "Rich
/// Tone Portrait".
fn nikon_title(name: &str) -> String {
    name.split(' ')
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => first
                    .to_uppercase()
                    .chain(chars.flat_map(char::to_lowercase))
                    .collect(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The IFD of a Nikon type 3 note: "Nikon\0", a version, two spare
/// bytes, and a TIFF header whose offsets count from itself. `None` for
/// any other note, the older bodies' type 1 among them ("Nikon\0\x01\0"
/// and an IFD with no TIFF header, the first Coolpix raws), which holds
/// none of the tags read here. An error is a note whose IFD runs past
/// the file.
pub(super) fn nikon_note_ifd<R: Read + Seek>(
    tiff: &mut Tiff<R>,
    note: &Field,
) -> Result<Option<Vec<Field>>> {
    if note.count < 18 {
        return Ok(None);
    }
    let head = tiff.read_at(note.at, 18)?;
    let endian = match (&head[..6], &head[10..12]) {
        (b"Nikon\0", b"II") => Endian::Little,
        (b"Nikon\0", b"MM") => Endian::Big,
        _ => return Ok(None),
    };
    let base = note.at + 10;
    let first = u64::from(u32_of(endian, &head[14..18]));
    Ok(Some(tiff.ifd(base + first, base, endian)?))
}

/// Nikon's World Time, maker note tag 0x0024: the time zone in minutes
/// east of UTC, a signed 16-bit word in the note's byte order, at 0;
/// daylight saving at 2 (1 adds an hour); the date's display format at
/// 3, not read. Layout as exiv2's NikonWt group and ExifTool's
/// WorldTime, checked against Z6III files whose standard
/// `OffsetTimeOriginal` says the same zone.
const NIKON_WORLD_TIME: u16 = 0x0024;

/// The capture's zone, in minutes east of UTC, from a World Time
/// record ([`NIKON_WORLD_TIME`]) read in `endian`. `None` for a record
/// under three bytes, a daylight saving byte that is neither 0 nor 1,
/// and a zone, the daylight hour added, that no place keeps: not a
/// multiple of 15 minutes, or outside -12:00 to +14:00.
pub(crate) fn nikon_world_time(record: &[u8], endian: Endian) -> Option<i32> {
    let zone = i32::from(u16_of(endian, record.get(..2)?) as i16);
    let daylight = match record.get(2)? {
        0 => 0,
        1 => 60,
        _ => return None,
    };
    let offset = zone + daylight;
    (offset % 15 == 0 && (-12 * 60..=14 * 60).contains(&offset)).then_some(offset)
}

/// The capture's zone a NEF's maker note keeps in its World Time
/// ([`nikon_world_time`]), in minutes east of UTC; `None` for a file
/// that is not TIFF-based, is not a Nikon's, or whose note has no
/// record of a zone a place keeps. Read with the style's bounded walk,
/// no decode. An error is a TIFF or a note that is damaged.
pub(crate) fn nikon_zone_stream(file: impl Read + Seek) -> Result<Option<i32>> {
    let mut tiff = Tiff::new(file)?;
    let head = tiff.read_at(0, 2.min(tiff.len))?;
    if head != b"II" && head != b"MM" {
        return Ok(None);
    }
    let (ifd0, endian) = tiff_ifd0(&mut tiff)?;
    let make = find(&ifd0, TAG_MAKE)
        .and_then(|f| tiff.ascii(&f))
        .unwrap_or_default();
    if Maker::from_make(&make) != Maker::Nikon {
        return Ok(None);
    }
    let Some(note) = maker_note(&mut tiff, &ifd0, endian)? else {
        return Ok(None);
    };
    let Some(ifd) = nikon_note_ifd(&mut tiff, &note)? else {
        return Ok(None);
    };
    // BYTE or UNDEFINED, as the cameras write it: a record of another
    // type is not one whose bytes we know the order of.
    let Some(record) = find(&ifd, NIKON_WORLD_TIME).filter(|f| matches!(f.typ, 1 | 7)) else {
        return Ok(None);
    };
    Ok(tiff
        .bytes(&record)
        .and_then(|b| nikon_world_time(&b, record.endian)))
}

fn nikon_from_note<R: Read + Seek>(tiff: &mut Tiff<R>, note: &Field) -> Result<CameraStyle> {
    let mut style = CameraStyle::bare(Maker::Nikon);
    let Some(ifd) = nikon_note_ifd(tiff, note)? else {
        return Ok(style);
    };

    let pc = find(&ifd, NIKON_PICTURE_CONTROL)
        .and_then(|f| tiff.bytes(&f))
        .and_then(|b| nikon_picture_control(&b));
    if let Some(pc) = pc.as_ref().filter(|pc| !pc.name.is_empty()) {
        // Auto adapts the hue and tone to the scene, so it and a
        // custom control built on it are not fixed. A custom control
        // is as fixed as the preset it was built on, and one whose
        // base is not written cannot be told.
        let auto = |s: &str| s.eq_ignore_ascii_case("AUTO");
        if pc.name == pc.base {
            style.style = Some(nikon_title(&pc.name));
            style.style_fixed = !auto(&pc.name);
        } else {
            style.style = Some(pc.name.clone());
            style.style_fixed = !pc.base.is_empty() && !auto(&pc.base);
            style.base = (!pc.base.is_empty()).then(|| nikon_title(&pc.base));
        }
    }

    // 0 Off, 1 Low, 3 Normal, 5 High, 7 Extra High, 65535 Auto.
    const ADL: &str = "Active D-Lighting";
    style
        .adaptive
        .push(match int_tag(tiff, &ifd, NIKON_ACTIVE_D_LIGHTING) {
            Some(0) => Adaptive::known(ADL, false),
            Some(1 | 3 | 5 | 7 | 65535) => Adaptive::known(ADL, true),
            _ => Adaptive::unknown(ADL),
        });
    // Contrast or saturation at Auto bends the control per scene the
    // way Active D-Lighting does.
    const AUTO_ADJUST: &str = "Auto Contrast or Saturation";
    style.adaptive.push(match pc.and_then(|pc| pc.auto_adjust) {
        Some(on) => Adaptive::known(AUTO_ADJUST, on),
        None => Adaptive::unknown(AUTO_ADJUST),
    });
    // The scene mode, and the program the consumer bodies write when
    // the dial is on Auto, a scene or an effect ("AUTO", "PORTRAIT"):
    // either renders in place of the Picture Control. Text, empty or
    // left out when the dial is on P, A, S or M.
    for (tag, name) in [
        (NIKON_SCENE_MODE, "Scene Mode"),
        (NIKON_VARI_PROGRAM, "Auto, Scene or Effects Program"),
    ] {
        let on = match find(&ifd, tag) {
            None => Some(false),
            Some(f) => tiff.ascii(&f).map(|t| !t.is_empty()),
        };
        style.adaptive.push(
            match on {
                Some(on) => Adaptive::known(name, on),
                None => Adaptive::unknown(name),
            }
            .replacing(),
        );
    }

    // 0 Off, 1 Low, 3 Normal, 5 High.
    style.peripheral_correction = match int_tag(tiff, &ifd, NIKON_VIGNETTE_CONTROL) {
        Some(0) => Some(false),
        Some(1 | 3 | 5) => Some(true),
        _ => None,
    };

    Ok(style)
}

// Sony. An ARW's maker note is a bare IFD in the file's byte order with
// offsets from the file's start; a compact's begins "SONY DSC " and
// three NULs first. Tag numbers and values are exiv2's (its Sony1 and
// Sony2 groups, and the scene modes of its Minolta tables).

const SONY_AUTO_HDR: u16 = 0x200a;
const SONY_PICTURE_EFFECT: u16 = 0x200e;
const SONY_VIGNETTING_CORRECTION: u16 = 0x2011;
const SONY_CREATIVE_STYLE: u16 = 0xb020;
const SONY_SCENE_MODE: u16 = 0xb023;
const SONY_DYNAMIC_RANGE_OPTIMIZER: u16 = 0xb025;
const SONY_INTELLIGENT_AUTO: u16 = 0xb052;

/// A Creative Style as the camera writes it, by exiv2's name for it.
/// The Creative Look bodies write their looks' short names, ST as
/// "Standard", FL, IN, SH and VV2 as themselves.
fn sony_style_name(code: &str) -> Option<&'static str> {
    Some(match code {
        "AdobeRGB" => "Adobe RGB",
        "Autumnleaves" => "Autumn leaves",
        "BW" => "Black and White",
        "Clear" => "Clear",
        "Deep" => "Deep",
        "FL" => "FL",
        "IN" => "IN",
        "Landscape" => "Landscape",
        "Light" => "Light",
        "Neutral" => "Neutral",
        "None" => "None",
        "Portrait" => "Portrait",
        "Real" => "Real",
        "SH" => "SH",
        "Sepia" => "Sepia",
        "Standard" => "Standard",
        "Sunset" => "Sunset",
        "Vivid" => "Vivid",
        "VV2" => "VV2",
        _ => return None,
    })
}

fn sony_from_note<R: Read + Seek>(tiff: &mut Tiff<R>, note: &Field) -> Result<CameraStyle> {
    let mut style = CameraStyle::bare(Maker::Sony);
    let head = tiff.read_at(note.at, 12)?;
    let at = match head.starts_with(b"SONY ") {
        true => note.at + 12,
        false => note.at,
    };
    let ifd = tiff.ifd(at, 0, note.endian)?;
    let int = |tiff: &mut Tiff<R>, tag| int_tag(tiff, &ifd, tag);

    let code = find(&ifd, SONY_CREATIVE_STYLE).and_then(|f| tiff.ascii(&f));
    match code.as_deref().map(|c| (c, sony_style_name(c))) {
        // Written where no Creative Style applies.
        Some((_, Some("None"))) | None => {}
        Some((_, Some(name))) => {
            style.style = Some(name.to_string());
            style.style_fixed = true;
        }
        Some((code, None)) => style.style = Some(format!("Unknown ({code})")),
    }

    // 0 Off; 1 Standard, 2 Advanced Auto, 3 Auto, 8 to 12 Advanced Lv1
    // to Lv5, 16 to 20 Lv1 to Lv5, every one a tone curve bent to the
    // scene or a fixed lift of the shadows.
    const DRO: &str = "Dynamic Range Optimizer";
    style
        .adaptive
        .push(match int(tiff, SONY_DYNAMIC_RANGE_OPTIMIZER) {
            Some(0) => Adaptive::known(DRO, false),
            Some(1..=3 | 8..=12 | 16..=20) => Adaptive::known(DRO, true),
            _ => Adaptive::unknown(DRO),
        });
    // The low byte: 0 Off, 1 Auto, 0x10 to 0x1a 1.0 to 6.0 EV. The
    // bodies without it do not write the tag, so absence is off.
    const HDR: &str = "Auto HDR";
    style.adaptive.push(match int(tiff, SONY_AUTO_HDR) {
        None => Adaptive::known(HDR, false),
        Some(v) => match v & 0xff {
            0 => Adaptive::known(HDR, false),
            0x01 | 0x10..=0x1a => Adaptive::known(HDR, true),
            _ => Adaptive::unknown(HDR),
        },
    });
    // 0 Standard; the scene modes and Auto, Auto+ and Superior Auto
    // render by the scene in place of the Creative Style. 21 is SLT's
    // Continuous Priority AE, a drive mode that leaves the style alone.
    const SCENE: &str = "Scene Mode";
    style.adaptive.push(match int(tiff, SONY_SCENE_MODE) {
        None | Some(0 | 21) => Adaptive::known(SCENE, false),
        Some(1..=9 | 16..=20 | 22..=28 | 33) => Adaptive::known(SCENE, true),
        _ => Adaptive::unknown(SCENE),
    });
    // 0 Off, 1 On, 2 Advanced.
    const IA: &str = "Intelligent Auto";
    style.adaptive.push(match int(tiff, SONY_INTELLIGENT_AUTO) {
        None | Some(0) => Adaptive::known(IA, false),
        Some(1 | 2) => Adaptive::known(IA, true),
        _ => Adaptive::unknown(IA),
    });
    // 0 Off; every other value of exiv2's table is an effect (Toy
    // Camera, Posterization, HDR Painting) drawn over the style.
    const EFFECT: &str = "Picture Effect";
    style.adaptive.push(match int(tiff, SONY_PICTURE_EFFECT) {
        None | Some(0) => Adaptive::known(EFFECT, false),
        Some(1..=10 | 13 | 16..=20 | 32..=34 | 48..=54 | 64..=66 | 80 | 97 | 98 | 112..=114) => {
            Adaptive::known(EFFECT, true)
        }
        _ => Adaptive::unknown(EFFECT),
    });
    // Every one after the DRO renders in place of the Creative Style
    // or over it.
    for a in &mut style.adaptive[1..] {
        *a = a.replacing();
    }

    // 0 Off, 2 Auto, 0xffffffff n/a.
    style.peripheral_correction = match int(tiff, SONY_VIGNETTING_CORRECTION) {
        Some(0) => Some(false),
        Some(2) => Some(true),
        _ => None,
    };

    Ok(style)
}

// Panasonic. An RW2's own Exif IFD has no maker note; the note is in the
// EXIF of the JPEG the RW2 embeds (IFD0's JpgFromRaw), "Panasonic" and
// three NULs, then an IFD with offsets from that EXIF's TIFF header.
// Tag numbers and values are exiv2's (its Panasonic and PanasonicRaw
// groups).

const PANASONIC_JPG_FROM_RAW: u16 = 0x002e;
const PANASONIC_SHOOTING_MODE: u16 = 0x001f;
const PANASONIC_INTELLIGENT_EXPOSURE: u16 = 0x005d;
const PANASONIC_INTELLIGENT_D_RANGE: u16 = 0x0079;
const PANASONIC_PHOTO_STYLE: u16 = 0x0089;
const PANASONIC_SHADING_COMPENSATION: u16 = 0x008a;
const PANASONIC_HDR: u16 = 0x009e;
const PANASONIC_FILTER_SETTINGS: u16 = 0x00a1;

/// A Photo Style code by exiv2's name for it, and whether it renders
/// every frame the same way. exiv2 calls 0 "NoAuto"; it is the style
/// the intelligent auto modes write, which picks by the scene, and is
/// named Auto here as ExifTool names it. 1 is the camera's Standard and
/// its custom styles alike, which the tag does not tell apart.
fn panasonic_style_name(code: i64) -> (String, bool) {
    let name = match code {
        0 => "Auto",
        1 => "Standard or Custom",
        2 => "Vivid",
        3 => "Natural",
        4 => "Monochrome",
        5 => "Scenery",
        6 => "Portrait",
        _ => return (format!("Unknown ({code})"), false),
    };
    (name.to_string(), code != 0)
}

/// Whether a ShootingMode code is a scene mode or an intelligent auto
/// mode, which render by the scene in place of the Photo Style: every
/// code in exiv2's table but Program, Aperture priority, Shutter-speed
/// priority and Manual. `None` for a code the table does not name.
fn panasonic_scene_mode(code: i64) -> Option<bool> {
    match code {
        6 | 7 | 8 | 11 => Some(false),
        0..=37 | 39 | 41..=46 | 51 | 55 | 57 | 59 | 62..=64 | 66..=90 => Some(true),
        _ => None,
    }
}

/// The settings from the maker note in the EXIF of the JPEG an RW2
/// embeds.
fn panasonic_from_jpeg<R: Read + Seek>(tiff: &mut Tiff<R>, ifd0: &[Field]) -> Result<CameraStyle> {
    match panasonic_jpeg_note(tiff, ifd0)? {
        Some((mut inner, note)) => panasonic_from_note(&mut inner, &note),
        None => Ok(CameraStyle::bare(Maker::Panasonic)),
    }
}

/// The EXIF of a JPEG read as a TIFF of its own, and the maker note in
/// it.
type JpegNote = (Tiff<Cursor<Vec<u8>>>, Field);

/// The EXIF of the JPEG an RW2 embeds, and the maker note in it; `None`
/// for an RW2 with no JPEG, or one whose JPEG has no EXIF or no note.
fn panasonic_jpeg_note<R: Read + Seek>(
    tiff: &mut Tiff<R>,
    ifd0: &[Field],
) -> Result<Option<JpegNote>> {
    let Some(jpeg) = find(ifd0, PANASONIC_JPG_FROM_RAW) else {
        return Ok(None);
    };
    let n = (jpeg.count as u64).min(JPEG_HEAD);
    if jpeg.at.checked_add(n).is_none_or(|end| end > tiff.len) {
        return Err(note_error(format!(
            "{n} bytes at {} run past the end of the file",
            jpeg.at
        )));
    }
    let head = jpeg_head(&mut tiff.r, jpeg.at, n)?;
    let Some(exif) = jpeg_exif(&head) else {
        return Ok(None);
    };
    let mut inner = Tiff::new(Cursor::new(exif.to_vec()))?;
    let (ifd0, endian) = tiff_ifd0(&mut inner)?;
    Ok(maker_note(&mut inner, &ifd0, endian)?.map(|note| (inner, note)))
}

fn panasonic_from_note<R: Read + Seek>(tiff: &mut Tiff<R>, note: &Field) -> Result<CameraStyle> {
    let mut style = CameraStyle::bare(Maker::Panasonic);
    let head = tiff.read_at(note.at, 12)?;
    if !head.starts_with(b"Panasonic\0") {
        return Ok(style);
    }
    let ifd = tiff.ifd(note.at + 12, 0, note.endian)?;
    let int = |tiff: &mut Tiff<R>, tag| int_tag(tiff, &ifd, tag);

    if let Some(code) = int(tiff, PANASONIC_PHOTO_STYLE) {
        let (name, fixed) = panasonic_style_name(code);
        style.style = Some(name);
        style.style_fixed = fixed;
    }

    // 0 Off, 1 Low, 2 Standard, 3 High. The bodies before Intelligent
    // D-Range called the same tone lift Intelligent Exposure; a body
    // writes one of them, and one that writes neither is not known.
    let level = |name, v: Option<i64>| match v {
        Some(0) => Adaptive::known(name, false),
        Some(1..=3) => Adaptive::known(name, true),
        _ => Adaptive::unknown(name),
    };
    const IDR: &str = "Intelligent D-Range";
    const IEX: &str = "Intelligent Exposure";
    let idr = int(tiff, PANASONIC_INTELLIGENT_D_RANGE);
    let iex = int(tiff, PANASONIC_INTELLIGENT_EXPOSURE);
    match (idr, iex) {
        (None, Some(_)) => style.adaptive.push(level(IEX, iex)),
        (_, None) => style.adaptive.push(level(IDR, idr)),
        (Some(_), Some(_)) => {
            style.adaptive.push(level(IDR, idr));
            style.adaptive.push(level(IEX, iex));
        }
    }
    // 0 Off; 100, 200, 300 the EV, and 32868, 32968, 33068 the same
    // with Auto. The bodies without it do not write the tag.
    const HDR: &str = "HDR";
    style.adaptive.push(
        match int(tiff, PANASONIC_HDR) {
            None | Some(0) => Adaptive::known(HDR, false),
            Some(100 | 200 | 300 | 32868 | 32968 | 33068) => Adaptive::known(HDR, true),
            _ => Adaptive::unknown(HDR),
        }
        .replacing(),
    );
    const SCENE: &str = "Scene or Intelligent Auto Mode";
    style.adaptive.push(
        match int(tiff, PANASONIC_SHOOTING_MODE).and_then(panasonic_scene_mode) {
            Some(on) => Adaptive::known(SCENE, on),
            None => Adaptive::unknown(SCENE),
        }
        .replacing(),
    );
    // The Filter Settings, a creative filter (Expressive, Retro, Toy
    // Effect and the rest) drawn over the Photo Style, usable in P, A,
    // S and M too: two 32-bit words, both zero with no filter. exiv2's
    // table has no entry for the tag; its layout and the zero for off
    // are ExifTool's (FilterEffect), and every body sampled writes
    // zeros but one.
    const FILTER: &str = "Filter Settings";
    let filter = find(&ifd, PANASONIC_FILTER_SETTINGS);
    let words = filter.and_then(|f| {
        let b = tiff.bytes(&f)?;
        (b.len() == 8).then(|| [u32_of(f.endian, &b[..4]), u32_of(f.endian, &b[4..])])
    });
    style.adaptive.push(
        match (filter, words) {
            (None, _) | (_, Some([0, 0])) => Adaptive::known(FILTER, false),
            (Some(_), Some(_)) => Adaptive::known(FILTER, true),
            (Some(_), None) => Adaptive::unknown(FILTER),
        }
        .replacing(),
    );

    // 0 Off, 1 On.
    style.peripheral_correction = match int(tiff, PANASONIC_SHADING_COMPENSATION) {
        Some(0) => Some(false),
        Some(1) => Some(true),
        _ => None,
    };

    Ok(style)
}

// Olympus and OM System. An ORF's maker note is in its Exif IFD, in one
// of three forms: "OM SYSTEM", three NULs, the byte order and a version
// (16 bytes), or "OLYMPUS", a NUL, the byte order and a version (12
// bytes), each an IFD after the header with offsets from the note's
// start; or the first bodies' "OLYMP", a NUL and a version (8 bytes),
// an IFD in the file's byte order with offsets from the file's start.
// The settings are in the note's Camera Settings sub-IFD. Tag numbers
// and values are exiv2's (its Olympus2 and OlympusCs groups), checked
// against exiv2's output on OM-1 and OM-5 files; the Tone Level and
// Stacked Image layouts, which exiv2 does not name, are ExifTool's.

pub(super) const OLYMPUS_CAMERA_SETTINGS: u16 = 0x2020;
const OLYMPUS_SCENE_MODE: u16 = 0x0509;
const OLYMPUS_SHADING_COMPENSATION: u16 = 0x050c;
const OLYMPUS_GRADATION: u16 = 0x050f;
const OLYMPUS_PICTURE_MODE: u16 = 0x0520;
const OLYMPUS_BW_FILTER: u16 = 0x0525;
const OLYMPUS_PICTURE_TONE: u16 = 0x0526;
const OLYMPUS_ART_FILTER: u16 = 0x0529;
const OLYMPUS_MAGIC_FILTER: u16 = 0x052c;
const OLYMPUS_TONE_LEVEL: u16 = 0x052e;
const OLYMPUS_STACKED_IMAGE: u16 = 0x0804;

/// A Picture Mode code by exiv2's name for it, and whether it renders
/// every frame the same way. i-Enhance picks its colors by the scene
/// and e-Portrait smooths the skin it finds, as Canon's Auto adapts;
/// Color Creator and the Color and Monochrome Profiles are the user's
/// own, with no preset the file names as their base, as a Nikon custom
/// control with no base is. ExifTool's 8 (Underwater) and 17 (Art
/// Mode) exiv2 does not name.
fn olympus_mode_name(code: i64) -> (String, bool) {
    let (name, fixed) = match code {
        1 => ("Vivid", true),
        2 => ("Natural", true),
        3 => ("Muted", true),
        4 => ("Portrait", true),
        5 => ("i-Enhance", false),
        6 => ("e-Portrait", false),
        7 => ("Color Creator", false),
        9 => ("Color Profile 1", false),
        10 => ("Color Profile 2", false),
        11 => ("Color Profile 3", false),
        12 => ("Monochrome Profile 1", false),
        13 => ("Monochrome Profile 2", false),
        14 => ("Monochrome Profile 3", false),
        256 => ("Monotone", true),
        512 => ("Sepia", true),
        _ => return (format!("Unknown ({code})"), false),
    };
    (name.to_string(), fixed)
}

/// Monotone's color filter and toning by exiv2's names, 1 the neutral
/// one and 0 not applicable.
fn olympus_filter_name(code: i64) -> Option<&'static str> {
    Some(match code {
        1 => "Neutral",
        2 => "Yellow",
        3 => "Orange",
        4 => "Red",
        5 => "Green",
        _ => return None,
    })
}

fn olympus_tone_name(code: i64) -> Option<&'static str> {
    Some(match code {
        1 => "Neutral",
        2 => "Sepia",
        3 => "Blue",
        4 => "Purple",
        5 => "Green",
        _ => return None,
    })
}

/// Whether an Art Filter or Magic Filter code is one exiv2 names (0 is
/// Off).
fn olympus_filter_named(code: i64) -> bool {
    matches!(code, 0..=6 | 9 | 10 | 12..=29 | 31..=41)
}

/// Whether a Scene Mode code is one exiv2 names (0 is Standard, no
/// scene).
fn olympus_scene_named(code: i64) -> bool {
    matches!(code, 0 | 6..=20 | 22..=50)
}

/// An Olympus note's main IFD, the base its offsets count from, and its
/// byte order; `None` for a note of no header the reader knows.
pub(super) fn olympus_note<R: Read + Seek>(
    tiff: &mut Tiff<R>,
    note: &Field,
) -> Result<Option<(Vec<Field>, u64, Endian)>> {
    let head = tiff.read_at(note.at, (note.count as u64).min(16))?;
    let order = |b: &[u8]| match b {
        b"II" => Some(Endian::Little),
        b"MM" => Some(Endian::Big),
        _ => None,
    };
    // Where the IFD is, the offsets' base and the byte order.
    let (at, base, endian) = if head.len() >= 16 && head.starts_with(b"OM SYSTEM\0\0\0") {
        match order(&head[12..14]) {
            Some(e) => (note.at + 16, note.at, e),
            None => return Ok(None),
        }
    } else if head.len() >= 12 && head.starts_with(b"OLYMPUS\0") {
        match order(&head[8..10]) {
            Some(e) => (note.at + 12, note.at, e),
            None => return Ok(None),
        }
    } else if head.len() >= 8 && head.starts_with(b"OLYMP\0") {
        (note.at + 8, 0, note.endian)
    } else {
        return Ok(None);
    };
    Ok(Some((tiff.ifd(at, base, endian)?, base, endian)))
}

/// A sub-IFD of an Olympus note by its tag: an offset (IFD or LONG), or
/// the older bodies' UNDEFINED block that is the IFD itself. `None`
/// when the note has no such entry.
pub(super) fn olympus_sub<R: Read + Seek>(
    tiff: &mut Tiff<R>,
    (ifd, base, endian): &(Vec<Field>, u64, Endian),
    tag: u16,
) -> Result<Option<Vec<Field>>> {
    let at = match find(ifd, tag) {
        Some(f) if f.typ == 7 && f.count > 4 => f.at,
        Some(f) if matches!(f.typ, 4 | 13) => match tiff.int(&f) {
            Some(offset) => base + offset as u64,
            None => return Ok(None),
        },
        _ => return Ok(None),
    };
    Ok(Some(tiff.ifd(at, *base, *endian)?))
}

// The lens a maker note names. A Panasonic body before the RW2's
// Camera IFD, and an Olympus or OM System body, may name its lens only
// there: Panasonic's LensType (ASCII, 0x0051, in the main note), and
// Olympus's LensModel (ASCII, 0x0203, in the note's Equipment sub-IFD,
// 0x2010). Tag numbers are exiv2's (its Panasonic and OlympusEq
// groups).

const PANASONIC_LENS_TYPE: u16 = 0x0051;
const OLYMPUS_EQUIPMENT: u16 = 0x2010;
const OLYMPUS_LENS_MODEL: u16 = 0x0203;
/// TIFF's ASCII, the type both lens names are written as.
const TYPE_ASCII: u16 = 2;

/// The lens a Panasonic RW2's or an Olympus or OM System ORF's maker
/// note names, as the camera wrote it; `None` for another maker's
/// file, a DNG (whose note, if it came along, counts its offsets from
/// a file that is gone), a note that names none, or a name that is not
/// one ([`a_lens_name`]). Read with the style's bounded walk, no
/// decode. An error is a TIFF or a note that is damaged.
pub(crate) fn maker_note_lens_stream(file: impl Read + Seek) -> Result<Option<String>> {
    let mut tiff = Tiff::new(file)?;
    let head = tiff.read_at(0, 2.min(tiff.len))?;
    if head != b"II" && head != b"MM" {
        return Ok(None);
    }
    let (ifd0, endian) = tiff_ifd0(&mut tiff)?;
    if find(&ifd0, TAG_DNG_VERSION).is_some() {
        return Ok(None);
    }
    let make = find(&ifd0, TAG_MAKE)
        .and_then(|f| tiff.ascii(&f))
        .unwrap_or_default();
    let name = match Maker::from_make(&make) {
        Maker::Panasonic => match maker_note(&mut tiff, &ifd0, endian)? {
            Some(note) => panasonic_lens(&mut tiff, &note)?,
            None => match panasonic_jpeg_note(&mut tiff, &ifd0)? {
                Some((mut inner, note)) => panasonic_lens(&mut inner, &note)?,
                None => None,
            },
        },
        Maker::Olympus | Maker::OmDigital => match maker_note(&mut tiff, &ifd0, endian)? {
            Some(note) => olympus_lens(&mut tiff, &note)?,
            None => None,
        },
        _ => None,
    };
    Ok(name.filter(|n| a_lens_name(n)))
}

fn panasonic_lens<R: Read + Seek>(tiff: &mut Tiff<R>, note: &Field) -> Result<Option<String>> {
    let head = tiff.read_at(note.at, 12.min(note.count as u64))?;
    if !head.starts_with(b"Panasonic\0") {
        return Ok(None);
    }
    let ifd = tiff.ifd(note.at + 12, 0, note.endian)?;
    Ok(find(&ifd, PANASONIC_LENS_TYPE)
        .filter(|f| f.typ == TYPE_ASCII)
        .and_then(|f| tiff.ascii(&f)))
}

fn olympus_lens<R: Read + Seek>(tiff: &mut Tiff<R>, note: &Field) -> Result<Option<String>> {
    let Some(main) = olympus_note(tiff, note)? else {
        return Ok(None);
    };
    let Some(eq) = olympus_sub(tiff, &main, OLYMPUS_EQUIPMENT)? else {
        return Ok(None);
    };
    Ok(find(&eq, OLYMPUS_LENS_MODEL)
        .filter(|f| f.typ == TYPE_ASCII)
        .and_then(|f| tiff.ascii(&f)))
}

/// Whether a maker note's text is a lens's name: printable ASCII with
/// a letter and a digit (every lens's name gives its focal length).
/// A body with no lens that speaks to it writes nothing, spaces, or a
/// word ("None"), and a damaged note writes bytes; none of these is a
/// name for the lens database to look up or an export to carry.
fn a_lens_name(s: &str) -> bool {
    s.bytes().all(|b| b == b' ' || b.is_ascii_graphic())
        && s.bytes().any(|b| b.is_ascii_alphabetic())
        && s.bytes().any(|b| b.is_ascii_digit())
}

fn olympus_from_note<R: Read + Seek>(
    tiff: &mut Tiff<R>,
    note: &Field,
    maker: Maker,
) -> Result<CameraStyle> {
    let mut style = CameraStyle::bare(maker);
    let Some(main) = olympus_note(tiff, note)? else {
        return Ok(style);
    };
    // A note without Camera Settings is a maker with no style, as a
    // Nikon type 1 note is.
    let Some(cs) = olympus_sub(tiff, &main, OLYMPUS_CAMERA_SETTINGS)? else {
        return Ok(style);
    };
    let int = |tiff: &mut Tiff<R>, tag| int_tag(tiff, &cs, tag);
    let ints = |tiff: &mut Tiff<R>, tag| find(&cs, tag).and_then(|f| tiff.ints(&f));
    // A tag exiv2 types int16s, read as one whatever type the file
    // declares, so a SHORT's 0xffff is -1 as an SSHORT's is.
    let i16s = |tiff: &mut Tiff<R>, tag| {
        ints(tiff, tag).map(|v| v.into_iter().map(|n| n as i16 as i64).collect::<Vec<_>>())
    };

    if let Some(code) = int(tiff, OLYMPUS_PICTURE_MODE) {
        let (mut name, mut fixed) = olympus_mode_name(code);
        // Monotone's filter and toning are part of the style, as a
        // Fujifilm monochrome simulation's filter is: "Monotone + Red
        // Filter + Sepia Tone". One the reader cannot name leaves the
        // style unfixed.
        if code == 256 {
            let filter = int(tiff, OLYMPUS_BW_FILTER).and_then(olympus_filter_name);
            let tone = int(tiff, OLYMPUS_PICTURE_TONE).and_then(olympus_tone_name);
            match (filter, tone) {
                (Some(filter), Some(tone)) => {
                    if filter != "Neutral" {
                        name.push_str(&format!(" + {filter} Filter"));
                    }
                    if tone != "Neutral" {
                        name.push_str(&format!(" + {tone} Tone"));
                    }
                }
                _ => fixed = false,
            }
        }
        style.style = Some(name);
        style.style_fixed = fixed;
    }

    // Gradation: three values and, on the newer bodies, a fourth.
    // Normal is "0 -1 1", Low Key "-1 -1 1" and High Key "1 -1 1", each
    // a tone curve on the Picture Mode; the fourth is 0 for the user's
    // choice (exiv2's "User-Selected") and 1 for the camera's
    // ("Auto-Override"). Gradation Auto is "0 -1 1 1" (an OM-1's): the
    // camera bending the tone per frame, so on whatever key it names.
    // A value exiv2 does not name and a note without the tag are not
    // known.
    const GRADATION: &str = "Gradation";
    style
        .adaptive
        .push(match i16s(tiff, OLYMPUS_GRADATION).as_deref() {
            Some([a, -1, 1] | [a, -1, 1, 0]) if (-1..=1).contains(a) => {
                Adaptive::known(GRADATION, *a != 0)
            }
            Some([a, -1, 1, 1]) if (-1..=1).contains(a) => Adaptive::known(GRADATION, true),
            _ => Adaptive::unknown(GRADATION),
        });
    // The Art Filter (Pop Art, Grainy Film, Dramatic Tone and the rest)
    // and the compacts' Magic Filter, from one table, drawn over the
    // Picture Mode; the first value is the filter, 0 for Off. The
    // bodies without one do not write the tag.
    for (tag, name) in [
        (OLYMPUS_ART_FILTER, "Art Filter"),
        (OLYMPUS_MAGIC_FILTER, "Magic Filter"),
    ] {
        style.adaptive.push(
            match find(&cs, tag).map(|f| tiff.int(&f)) {
                None | Some(Some(0)) => Adaptive::known(name, false),
                Some(Some(v)) if olympus_filter_named(v) => Adaptive::known(name, true),
                Some(_) => Adaptive::unknown(name),
            }
            .replacing(),
        );
    }
    // 0 Standard; every other is a scene mode, which renders in place
    // of the Picture Mode.
    const SCENE: &str = "Scene Mode";
    style.adaptive.push(
        match int(tiff, OLYMPUS_SCENE_MODE) {
            Some(0) => Adaptive::known(SCENE, false),
            Some(v) if olympus_scene_named(v) => Adaptive::known(SCENE, true),
            _ => Adaptive::unknown(SCENE),
        }
        .replacing(),
    );
    // Two 32-bit words, "0 0" for a single frame; anything else is a
    // frame the camera merged from several (in-camera HDR, Live ND,
    // Live Composite, a focus stack, high resolution). exiv2 does not
    // name the tag; the layout is ExifTool's (StackedImage). The bodies
    // without the modes do not write it.
    const STACKED: &str = "Stacked Image";
    style.adaptive.push(
        match find(&cs, OLYMPUS_STACKED_IMAGE).map(|f| tiff.ints(&f)) {
            None => Adaptive::known(STACKED, false),
            Some(Some(v)) if v.len() == 2 => Adaptive::known(STACKED, v != [0, 0]),
            Some(_) => Adaptive::unknown(STACKED),
        }
        .replacing(),
    );
    // Highlight and shadow control: groups of four, a kind (-31999
    // highlights, -31998 shadows, -31997 midtones), the step, its least
    // and most; a step off zero is a tone tweak on the Picture Mode,
    // listed only when moved, as Fujifilm's tones are. The layout is
    // ExifTool's (ToneLevel).
    if let Some(levels) = i16s(tiff, OLYMPUS_TONE_LEVEL) {
        for (kind, name) in [
            (-31999, "Highlight Tone"),
            (-31998, "Shadow Tone"),
            (-31997, "Midtone"),
        ] {
            let moved = levels
                .as_chunks::<4>()
                .0
                .iter()
                .any(|g| g[0] == kind && g[1] != 0);
            if moved {
                style.adaptive.push(Adaptive::known(name, true));
            }
        }
    }

    // 0 Off, 1 On.
    style.peripheral_correction = match int(tiff, OLYMPUS_SHADING_COMPENSATION) {
        Some(0) => Some(false),
        Some(1) => Some(true),
        _ => None,
    };

    Ok(style)
}

// The camera's frame: the rectangle the photographer chose in camera
// (an aspect ratio), when the raw keeps more of the sensor than that.
// Olympus and OM System bodies save the whole 4:3 sensor whatever the
// aspect, and record the choice in the note's Image Processing
// sub-IFD: AspectFrame, x0 y0 x1 y1 inclusive, in the coordinates of
// the sensor's valid area CropLeft, CropTop, CropWidth and CropHeight
// (the area rawler takes as the frame's crop). The tag numbers are
// exiv2's (its OlympusIp group); the coordinates were checked on a 3:2
// frame, whose camera picture is the area's middle 3:2 band.

pub(super) const OLYMPUS_IMAGE_PROCESSING: u16 = 0x2040;
const OLYMPUS_CROP_LEFT: u16 = 0x0612;
const OLYMPUS_CROP_TOP: u16 = 0x0613;
pub(super) const OLYMPUS_CROP_WIDTH: u16 = 0x0614;
pub(super) const OLYMPUS_CROP_HEIGHT: u16 = 0x0615;
pub(super) const OLYMPUS_ASPECT_FRAME: u16 = 0x1113;

/// The camera's frame of the raw read from `file`, in sensor samples:
/// `None` for a maker whose frame is not read, a note that does not
/// say, a frame that is the whole valid area, and one that does not lie
/// inside it. A DNG's is the frame its transparency mask asks for
/// (`transparency::dng_frame`: a merged panorama's), none for one
/// without a mask.
pub(crate) fn frame_stream(mut file: impl Read + Seek) -> Result<Option<CameraFrame>> {
    // From the start, wherever a reader before this one left it.
    file.seek(SeekFrom::Start(0))?;
    let mut head = [0u8; 2];
    if read_up_to(&mut file, &mut head)? < 2 || !(head == *b"II" || head == *b"MM") {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(0))?;
    let mut tiff = Tiff::new(file)?;
    let (ifd0, endian) = tiff_ifd0(&mut tiff)?;
    if find(&ifd0, TAG_DNG_VERSION).is_some() {
        return Ok(super::transparency::dng_frame(&mut tiff, &ifd0, endian));
    }
    let make = find(&ifd0, TAG_MAKE)
        .and_then(|f| tiff.ascii(&f))
        .unwrap_or_default();
    if !matches!(Maker::from_make(&make), Maker::Olympus | Maker::OmDigital) {
        return Ok(None);
    }
    // The image's declared size, where IFD0 says it: the valid area
    // lies inside it, or the note's numbers are of another picture.
    let declared =
        int_tag(&mut tiff, &ifd0, TAG_IMAGE_WIDTH).zip(int_tag(&mut tiff, &ifd0, TAG_IMAGE_LENGTH));
    let orientation = int_tag(&mut tiff, &ifd0, TAG_ORIENTATION)
        .and_then(|o| u16::try_from(o).ok())
        .and_then(crate::raw::Orientation::from_exif)
        .unwrap_or_default();
    let Some(note) = maker_note(&mut tiff, &ifd0, endian)? else {
        return Ok(None);
    };
    let Some(main) = olympus_note(&mut tiff, &note)? else {
        return Ok(None);
    };
    let Some(ip) = olympus_sub(&mut tiff, &main, OLYMPUS_IMAGE_PROCESSING)? else {
        return Ok(None);
    };
    let mut ints = |tag| find(&ip, tag).and_then(|f| tiff.ints(&f));
    // CropLeft and CropTop are two SHORTs, the second 0.
    let mut area = [0i64; 4];
    for (i, tag) in [
        OLYMPUS_CROP_LEFT,
        OLYMPUS_CROP_TOP,
        OLYMPUS_CROP_WIDTH,
        OLYMPUS_CROP_HEIGHT,
    ]
    .into_iter()
    .enumerate()
    {
        match ints(tag).as_deref() {
            Some([v, ..]) => area[i] = *v,
            _ => return Ok(None),
        }
    }
    let Some(&[x0, y0, x1, y1]) = ints(OLYMPUS_ASPECT_FRAME).as_deref() else {
        return Ok(None);
    };
    Ok(
        olympus_frame(area, [x0, y0, x1, y1], declared).map(|frame| CameraFrame {
            area: Rect {
                x: area[0] as usize,
                y: area[1] as usize,
                width: area[2] as usize,
                height: area[3] as usize,
            },
            frame,
            orientation,
        }),
    )
}

/// Whether the raw read from `file` is a DNG another program merged
/// from several frames (`transparency::dng_merged`); false for every
/// other file.
pub(crate) fn merged_stream(mut file: impl Read + Seek) -> Result<bool> {
    file.seek(SeekFrom::Start(0))?;
    let mut head = [0u8; 2];
    if read_up_to(&mut file, &mut head)? < 2 || !(head == *b"II" || head == *b"MM") {
        return Ok(false);
    }
    file.seek(SeekFrom::Start(0))?;
    let mut tiff = Tiff::new(file)?;
    let (ifd0, endian) = tiff_ifd0(&mut tiff)?;
    Ok(find(&ifd0, TAG_DNG_VERSION).is_some()
        && super::transparency::dng_merged(&mut tiff, &ifd0, endian))
}

// The sensor behind a merged frame. A High Res Shot is a frame the
// camera merged from several shifted exposures into more pixels than
// the sensor has photosites; its note says it is a stacked image (the
// Camera Settings' StackedImage, "0 0" on a single frame, "11 12" on
// a hand-held High Res Shot), and its valid area says how large, but
// nothing in it says how many photosites the sensor has: the merge's
// CropWidth is the merge's. So the sensor's size is the body's, from
// this table, which holds the bodies with the mode: each one's single
// frame, as its own CropWidth and CropHeight give it (the ORI beside
// a High Res Shot, or any ordinary frame). A body not here, and any
// other maker, is taken at its pixels.

/// The photosites of a single frame, by the body's IFD0 Model.
const OLYMPUS_HIGH_RES_SENSORS: [(&str, usize, usize); 11] = [
    ("E-M5MarkII", 4608, 3456),
    ("PEN-F", 5184, 3888),
    ("E-M1MarkII", 5184, 3888),
    ("E-M1X", 5184, 3888),
    ("E-M1MarkIII", 5184, 3888),
    ("E-M5MarkIII", 5184, 3888),
    ("OM-1", 5184, 3888),
    ("OM-1MarkII", 5184, 3888),
    ("OM-5", 5184, 3888),
    ("OM-5MarkII", 5184, 3888),
    ("OM-3", 5184, 3888),
];

/// The photosites (across, down) of the sensor behind a frame the
/// camera merged, read from `file`: `None` for a single frame (its
/// StackedImage "0 0" or absent), a DNG, a maker other than Olympus or
/// OM System, and a body not in the table. Whether the merge is one
/// with more pixels than this (a High Res Shot, not a Live ND or an
/// HDR) is the frame's size's to say ([`crate::raw::merged_pixels_per_site`]).
pub(crate) fn merged_sensor_stream(mut file: impl Read + Seek) -> Result<Option<(usize, usize)>> {
    file.seek(SeekFrom::Start(0))?;
    let mut head = [0u8; 2];
    if read_up_to(&mut file, &mut head)? < 2 || !(head == *b"II" || head == *b"MM") {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(0))?;
    let mut tiff = Tiff::new(file)?;
    let (ifd0, endian) = tiff_ifd0(&mut tiff)?;
    if find(&ifd0, TAG_DNG_VERSION).is_some() {
        return Ok(None);
    }
    let make = find(&ifd0, TAG_MAKE)
        .and_then(|f| tiff.ascii(&f))
        .unwrap_or_default();
    if !matches!(Maker::from_make(&make), Maker::Olympus | Maker::OmDigital) {
        return Ok(None);
    }
    let model = find(&ifd0, TAG_MODEL)
        .and_then(|f| tiff.ascii(&f))
        .unwrap_or_default();
    let Some(&(_, across, down)) = OLYMPUS_HIGH_RES_SENSORS
        .iter()
        .find(|(m, ..)| *m == model.trim())
    else {
        return Ok(None);
    };
    let Some(note) = maker_note(&mut tiff, &ifd0, endian)? else {
        return Ok(None);
    };
    let Some(main) = olympus_note(&mut tiff, &note)? else {
        return Ok(None);
    };
    let Some(cs) = olympus_sub(&mut tiff, &main, OLYMPUS_CAMERA_SETTINGS)? else {
        return Ok(None);
    };
    let stacked = find(&cs, OLYMPUS_STACKED_IMAGE)
        .and_then(|f| tiff.ints(&f))
        .is_some_and(|v| v.len() == 2 && v != [0, 0]);
    Ok(stacked.then_some((across, down)))
}

/// An AspectFrame (inclusive corners) inside the valid `area` (left,
/// top, width, height) as a rectangle of the sensor; `None` when it is
/// the whole area or not inside it, and when the two are not plausibly
/// of one picture: the area past the image's `declared` size (IFD0's,
/// where it says), or a frame that spans neither the area's whole width
/// nor its whole height, as every aspect a body offers does (3:2 and
/// 16:9 the width, 1:1 and 3:4 the height). A High Res Shot's note,
/// whose numbers may be of the sensor's own size, is unverified: it is
/// taken only where it passes these and the decode's own check.
fn olympus_frame(
    [left, top, width, height]: [i64; 4],
    [x0, y0, x1, y1]: [i64; 4],
    declared: Option<(i64, i64)>,
) -> Option<Rect> {
    let inside = left >= 0
        && top >= 0
        && (0..=x1).contains(&x0)
        && (0..=y1).contains(&y0)
        && x1 < width
        && y1 < height;
    let fits_declared = declared.is_none_or(|(dw, dh)| left + width <= dw && top + height <= dh);
    let (w, h) = (x1 - x0 + 1, y1 - y0 + 1);
    let spans = w == width || h == height;
    (inside && fits_declared && spans && (w, h) != (width, height)).then(|| Rect {
        x: (left + x0) as usize,
        y: (top + y0) as usize,
        width: w as usize,
        height: h as usize,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ::rawler::formats::tiff::GenericTiffReader;

    /// A piece no buffer can hold is an error, and the next is read.
    #[test]
    fn a_piece_no_buffer_can_hold_is_an_error() {
        let mut tiff = Tiff {
            r: std::io::Cursor::new(vec![7u8; 100]),
            len: u64::MAX,
        };
        assert!(tiff.read_at(0, u64::MAX / 2).is_err());
        assert_eq!(tiff.read_at(10, 3).unwrap(), [7, 7, 7]);
    }

    /// A JPEG said to be 0 or 1 bytes long is a head of that many bytes
    /// and no EXIF, not a panic; so is a RAF whose header says so, read
    /// for its style.
    #[test]
    fn a_jpeg_of_under_two_bytes_has_no_exif() {
        let file = [0xffu8, 0xd8, 0xff, 0xe1];
        for len in [0, 1] {
            let head = jpeg_head(&mut Cursor::new(&file), 0, len).unwrap();
            assert_eq!(head.len(), len as usize);
            assert_eq!(jpeg_exif(&head), None);
            let mut raf = RAF_MAGIC.to_vec();
            raf.resize(0x64, 0);
            raf[0x54..0x58].copy_from_slice(&0x64u32.to_be_bytes());
            raf[0x58..0x5c].copy_from_slice(&(len as u32).to_be_bytes());
            raf.extend([0xff, 0xd8, 0xff, 0xd9]);
            let style = read_stream(Cursor::new(raf)).unwrap().unwrap();
            assert_eq!(style.style, None);
        }
    }

    /// A JPEG's head read by its segments gives `jpeg_exif` what the
    /// head read whole gives it: the EXIF after a JFIF segment and an
    /// XMP one, a JPEG with no EXIF before its scan, a file cut short,
    /// a length that cuts the EXIF short, and no JPEG at all.
    #[test]
    fn a_jpegs_head_read_by_segments_finds_the_same_exif() {
        let segment = |marker: u8, body: &[u8]| {
            let mut s = vec![0xff, marker];
            s.extend_from_slice(&(body.len() as u16 + 2).to_be_bytes());
            s.extend_from_slice(body);
            s
        };
        let exif: Vec<u8> = b"Exif\0\0II*\0".iter().copied().chain(1..=200).collect();
        let jfif = segment(0xe0, &[7; 14]);
        let xmp = segment(0xe1, b"http://ns.adobe.com/xap/1.0/\0<x/>");
        let thumb = segment(0xe2, &[9; 60_000]);
        let jpeg = |parts: &[&[u8]]| {
            let mut j = vec![0xff, 0xd8];
            parts.iter().for_each(|p| j.extend_from_slice(p));
            j.extend_from_slice(&[0xff, 0xda, 0, 2]);
            j.resize(j.len() + 300_000, 5);
            j
        };
        let files = [
            jpeg(&[&jfif, &xmp, &segment(0xe1, &exif)]),
            jpeg(&[&thumb, &thumb, &segment(0xe1, &exif)]),
            jpeg(&[&jfif, &thumb]),
            jpeg(&[&jfif, &segment(0xe1, &exif)])[..40].to_vec(),
            vec![1, 2, 3],
        ];
        for jpeg in &files[..2] {
            let head = jpeg_head(&mut Cursor::new(jpeg), 0, jpeg.len() as u64).unwrap();
            assert_eq!(jpeg_exif(&head), Some(&exif[6..]));
        }
        let at = 100u64;
        for (i, jpeg) in files.iter().enumerate() {
            for len in [jpeg.len() as u64, 30, 1 << 20] {
                let mut file = vec![0u8; at as usize];
                file.extend_from_slice(jpeg);
                let end = (at + len.min(JPEG_HEAD)).min(file.len() as u64) as usize;
                let whole = file[at as usize..end].to_vec();
                let head = jpeg_head(&mut Cursor::new(&file), at, len).unwrap();
                assert_eq!(jpeg_exif(&head), jpeg_exif(&whole), "file {i}, {len} bytes");
            }
        }
    }

    const SHORT: u16 = 3;
    const LONG: u16 = 4;
    const UNDEFINED: u16 = 7;
    const SSHORT: u16 = 8;
    const SLONG: u16 = 9;

    /// A little-endian IFD at `start` within a buffer that begins at
    /// `base` bytes before it, entries sorted by tag, values that do
    /// not fit in four bytes stored after the IFD. Offsets are counted
    /// from the buffer's start.
    fn ifd_bytes(start: usize, entries: &[(u16, u16, u32, Vec<u8>)]) -> Vec<u8> {
        ifd_bytes_in(start, entries, false)
    }

    /// As [`ifd_bytes`], big-endian when `big`; the values' own bytes
    /// are written as given.
    fn ifd_bytes_in(start: usize, entries: &[(u16, u16, u32, Vec<u8>)], big: bool) -> Vec<u8> {
        let u16b = |v: u16| {
            if big {
                v.to_be_bytes()
            } else {
                v.to_le_bytes()
            }
        };
        let u32b = |v: u32| {
            if big {
                v.to_be_bytes()
            } else {
                v.to_le_bytes()
            }
        };
        let mut entries = entries.to_vec();
        entries.sort_by_key(|e| e.0);
        let table = 2 + 12 * entries.len() + 4;
        let mut out = Vec::new();
        let mut data = Vec::new();
        out.extend_from_slice(&u16b(entries.len() as u16));
        for (tag, typ, count, bytes) in &entries {
            out.extend_from_slice(&u16b(*tag));
            out.extend_from_slice(&u16b(*typ));
            out.extend_from_slice(&u32b(*count));
            if bytes.len() <= 4 {
                let mut inline = bytes.clone();
                inline.resize(4, 0);
                out.extend_from_slice(&inline);
            } else {
                let at = start + table + data.len();
                out.extend_from_slice(&u32b(at as u32));
                data.extend_from_slice(bytes);
                if data.len() % 2 == 1 {
                    data.push(0);
                }
            }
        }
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&data);
        out
    }

    fn tiff(entries: &[(u16, u16, u32, Vec<u8>)]) -> Vec<u8> {
        let mut out = b"II*\0".to_vec();
        out.extend_from_slice(&8u32.to_le_bytes());
        out.extend(ifd_bytes(8, entries));
        out
    }

    /// A file carries its own render with a gain table map where the
    /// decoder reads it: the second tag on IFD 0, or the first on the
    /// raw image's IFD, a SubIFD as an iPhone keeps it or IFD 0 as a
    /// Galaxy's linear DNG does, its preview the SubIFD; with IFD 0's
    /// tone curve or without one. Not with the curve alone, not with the
    /// first tag on a preview, and not for a file of ours: a merge, which
    /// says so in its private data, or one whose `Software` is ours
    /// with a `BaselineExposure`. A maker's own private data is no bar.
    /// A DNG's head says its maker's `BaselineExposure` and the body it
    /// names, as the decode reads them: signed, past sixteen stops
    /// none, and none for a file of ours or a merge of ours, whose tag
    /// is our headroom.
    #[test]
    fn a_dngs_head_says_its_makers_baseline_and_body() {
        let tag = |n: i32| (50730, 10, 1, [n, 100].map(i32::to_le_bytes).concat());
        let ascii = |t: u16, s: &str| {
            let b = format!("{s}\0").into_bytes();
            (t, 2, b.len() as u32, b)
        };
        let start =
            |e: &[(u16, u16, u32, Vec<u8>)]| dng_start_stream(Cursor::new(tiff(e))).unwrap();
        let s = start(&[
            ascii(271, "Leica Camera AG "),
            ascii(272, "LEICA M11"),
            tag(-35),
        ]);
        assert_eq!(s.makers_baseline, Some(-0.35));
        assert_eq!(
            (s.make.as_str(), s.model.as_str()),
            ("Leica Camera AG", "LEICA M11")
        );
        assert!(!s.own_render);
        assert_eq!(start(&[tag(90)]).makers_baseline, Some(0.9));
        assert_eq!(start(&[tag(1700)]).makers_baseline, None, "a damaged tag");
        assert_eq!(
            start(&[ascii(271, "Canon")]).makers_baseline,
            None,
            "no tag"
        );
        let ours = [tag(250), ascii(305, "greycard 0.14.0")];
        assert_eq!(start(&ours).makers_baseline, None, "ours");
        let merge = crate::merge::Tag {
            kind: "hdr".into(),
            ..Default::default()
        }
        .to_bytes();
        let merged = (TAG_DNG_PRIVATE_DATA, 1, merge.len() as u32, merge);
        assert_eq!(start(&[tag(250), merged]).makers_baseline, None, "a merge");
        assert_eq!(
            dng_start_stream(Cursor::new(b"not a tiff".to_vec())).unwrap(),
            DngStart::default()
        );
    }

    #[test]
    fn a_dng_with_a_map_offers_its_own_render() {
        let curve = (50940, 11, 4, vec![0; 16]);
        let map2 = (52544, UNDEFINED, 4, vec![0; 4]);
        let map1 = (52525, UNDEFINED, 4, vec![0; 4]);
        let full = (254, LONG, 1, 0u32.to_le_bytes().to_vec());
        let preview = (254, LONG, 1, 1u32.to_le_bytes().to_vec());
        let flat = (259, SHORT, 1, 1u16.to_le_bytes().to_vec());
        let jpeg = (259, SHORT, 1, 7u16.to_le_bytes().to_vec());
        let ycbcr = (262, SHORT, 1, 6u16.to_le_bytes().to_vec());
        let linear = (262, SHORT, 1, 34892u16.to_le_bytes().to_vec());
        let baseline = (50730, 10, 1, [300i32, 100].map(i32::to_le_bytes).concat());
        let merge = crate::merge::Tag {
            kind: "hdr".into(),
            frames: vec!["a.CR3".into()],
            ..Default::default()
        }
        .to_bytes();
        let merged = (TAG_DNG_PRIVATE_DATA, 1, merge.len() as u32, merge);
        let makers = (TAG_DNG_PRIVATE_DATA, 1, 8, b"Samsung\0".to_vec());
        let software = |s: &str| {
            let b = format!("{s}\0").into_bytes();
            (305, 2, b.len() as u32, b)
        };
        let own = |bytes: Vec<u8>| dng_start_stream(Cursor::new(bytes)).unwrap().own_render;
        let raw0 = |more: &[(u16, u16, u32, Vec<u8>)]| {
            let mut e = vec![full.clone(), flat.clone(), linear.clone()];
            e.extend_from_slice(more);
            tiff(&e)
        };
        assert!(own(raw0(&[curve.clone(), map2.clone()])));
        assert!(own(raw0(&[curve.clone(), map1.clone()])));
        assert!(!own(raw0(std::slice::from_ref(&curve))));
        assert!(own(raw0(std::slice::from_ref(&map2))));
        assert!(own(raw0(&[map1.clone(), baseline.clone(), makers.clone()])));
        assert!(!own(raw0(&[curve.clone(), map2.clone(), merged.clone()])));
        assert!(!own(raw0(&[map2.clone(), merged])));
        assert!(!own(raw0(&[
            map2.clone(),
            baseline.clone(),
            software("greycard 0.14.0")
        ])));
        assert!(own(raw0(&[
            map2.clone(),
            baseline.clone(),
            software("Some Phone")
        ])));
        // IFD 0 and one SubIFD after it, `sub` given its offset.
        let with_sub = |ifd0: Vec<(u16, u16, u32, Vec<u8>)>, sub: &[(u16, u16, u32, Vec<u8>)]| {
            let entries = |at: u32| {
                let mut e = ifd0.clone();
                e.push((330, LONG, 1, at.to_le_bytes().to_vec()));
                e
            };
            let at = 8 + ifd_bytes(8, &entries(0)).len();
            let mut file = b"II*\0".to_vec();
            file.extend_from_slice(&8u32.to_le_bytes());
            file.extend(ifd_bytes(8, &entries(at as u32)));
            file.extend(ifd_bytes(at, sub));
            file
        };
        // An iPhone's: a preview in IFD 0, the raw and its map a SubIFD.
        let iphone = with_sub(
            vec![preview.clone(), jpeg.clone(), ycbcr.clone(), curve.clone()],
            &[full.clone(), flat.clone(), map1.clone()],
        );
        assert!(own(iphone));
        // A Galaxy's: the raw and its map in IFD 0 with its baseline, a
        // same-size preview the SubIFD.
        let galaxy = with_sub(
            vec![
                full.clone(),
                flat.clone(),
                linear.clone(),
                map1.clone(),
                baseline.clone(),
            ],
            &[preview.clone(), jpeg.clone(), ycbcr.clone()],
        );
        assert!(own(galaxy));
        // The first tag on a preview is not the raw's.
        let on_preview = with_sub(vec![preview, jpeg, ycbcr, map1], &[full, flat, linear]);
        assert!(!own(on_preview));
        assert!(!own(b"not a raw at all".to_vec()));
    }

    fn i16s(v: &[i16]) -> Vec<u8> {
        v.iter().flat_map(|n| n.to_le_bytes()).collect()
    }

    fn i32s(v: &[i32]) -> Vec<u8> {
        v.iter().flat_map(|n| n.to_le_bytes()).collect()
    }

    /// A Canon maker note with a Picture Style, the LightingOpt flags
    /// and optionally VignettingCorr2.
    fn canon_note(
        style: i16,
        alo: i32,
        htp: i32,
        lio_peripheral: i32,
        vig2: Option<i32>,
    ) -> CameraStyle {
        let mut processing = vec![0i16; 14];
        processing[0] = 28;
        processing[9] = 5200;
        processing[CANON_PICTURE_STYLE] = style;
        let mut opt = vec![0i32; 12];
        opt[0] = 48;
        opt[CANON_PERIPHERAL_ILLUMINATION] = lio_peripheral;
        opt[CANON_AUTO_LIGHTING_OPTIMIZER] = alo;
        opt[CANON_HIGHLIGHT_TONE_PRIORITY] = htp;
        opt[10] = 1;
        let mut entries = vec![
            (CANON_PROCESSING_INFO, SSHORT, 14, i16s(&processing)),
            (
                CANON_PICTURE_STYLE_USER_DEF,
                SHORT,
                3,
                i16s(&[0x81, 0x87, 0x85]),
            ),
            (CANON_LIGHTING_OPT, SLONG, 12, i32s(&opt)),
        ];
        if let Some(v) = vig2 {
            let mut vig = vec![0i32; 10];
            vig[0] = 40;
            vig[CANON_PERIPHERAL_LIGHTING] = v;
            vig[6] = 1;
            entries.push((CANON_VIGNETTING_CORR2, SLONG, 10, i32s(&vig)));
        }
        let bytes = tiff(&entries);
        let reader = GenericTiffReader::new_with_buffer(&bytes, 0, 0, None).unwrap();
        canon_from_note(&reader)
    }

    #[test]
    fn canon_faithful_with_alo_off_is_fixed() {
        let s = canon_note(133, 3, 0, 0, Some(1));
        assert_eq!(s.maker, Maker::Canon);
        assert_eq!(s.style.as_deref(), Some("Faithful"));
        assert_eq!(
            s.adaptive,
            vec![
                Adaptive::known("Auto Lighting Optimizer", false),
                Adaptive::known("Highlight Tone Priority", false),
            ]
        );
        assert_eq!(s.peripheral_correction, Some(true));
        assert!(s.is_fixed());
        assert_eq!(s.group_key().as_deref(), Some("Canon Faithful"));
    }

    #[test]
    fn canon_alo_standard_or_htp_is_not_fixed() {
        let alo = canon_note(129, 0, 0, 0, None);
        assert_eq!(alo.style.as_deref(), Some("Standard"));
        assert!(alo.adaptive[0].on);
        assert!(!alo.is_fixed());
        assert_eq!(alo.group_key().as_deref(), Some("Canon Standard"));

        let htp = canon_note(129, 3, 1, 0, None);
        assert!(htp.adaptive[1].on);
        assert!(!htp.is_fixed());
    }

    #[test]
    fn canon_values_it_cannot_name_are_not_fixed() {
        let alo = canon_note(133, 7, 0, 0, None);
        assert_eq!(
            alo.adaptive[0],
            Adaptive::unknown("Auto Lighting Optimizer")
        );
        assert!(!alo.is_fixed());
        let htp = canon_note(133, 3, 2, 0, None);
        assert_eq!(
            htp.adaptive[1],
            Adaptive::unknown("Highlight Tone Priority")
        );
        assert!(!htp.is_fixed());
    }

    #[test]
    fn canon_without_lighting_opt_is_not_fixed() {
        let mut processing = vec![0i16; 14];
        processing[CANON_PICTURE_STYLE] = 133;
        let bytes = tiff(&[(CANON_PROCESSING_INFO, SSHORT, 14, i16s(&processing))]);
        let reader = GenericTiffReader::new_with_buffer(&bytes, 0, 0, None).unwrap();
        let s = canon_from_note(&reader);
        // Not known, so of no group: never sampled for Faithful's fit.
        assert_eq!(s.style.as_deref(), Some("Faithful"));
        assert_eq!(s.group_key(), None);
        assert_eq!(
            s.adaptive,
            vec![
                Adaptive::unknown("Auto Lighting Optimizer"),
                Adaptive::unknown("Highlight Tone Priority"),
            ]
        );
        assert!(!s.is_fixed());
        assert_eq!(s.peripheral_correction, None);
    }

    #[test]
    fn canon_auto_has_no_group() {
        let s = canon_note(135, 3, 0, 0, None);
        assert_eq!(s.style.as_deref(), Some("Auto"));
        assert_eq!(s.group_key(), None);
        assert!(!s.is_fixed());
    }

    #[test]
    fn canon_user_style_takes_its_base() {
        let one = canon_note(0x21, 3, 0, 0, None);
        assert_eq!(one.style.as_deref(), Some("User Def. 1"));
        assert_eq!(one.base.as_deref(), Some("Standard"));
        assert!(one.is_fixed());
        let two = canon_note(0x22, 3, 0, 0, None);
        assert_eq!(two.base.as_deref(), Some("Auto"));
        assert_eq!(two.group_key(), None);
    }

    #[test]
    fn canon_unknown_style_is_named_by_code_and_not_fitted() {
        let s = canon_note(0x99, 3, 0, 0, None);
        assert_eq!(s.style.as_deref(), Some("Unknown (153)"));
        assert_eq!(s.group_key(), None);
    }

    #[test]
    fn canon_peripheral_prefers_vignetting_corr2() {
        assert_eq!(
            canon_note(133, 3, 0, 0, Some(1)).peripheral_correction,
            Some(true)
        );
        assert_eq!(
            canon_note(133, 3, 0, 1, Some(0)).peripheral_correction,
            Some(false)
        );
        assert_eq!(
            canon_note(133, 3, 0, 1, None).peripheral_correction,
            Some(true)
        );
        assert_eq!(
            canon_note(133, 3, 0, 0, None).peripheral_correction,
            Some(false)
        );
    }

    #[test]
    fn canon_names_follow_exiv2() {
        let names: Vec<_> = (0x81..=0x88).map(|c| canon_style_name(c).0).collect();
        assert_eq!(
            names,
            [
                "Standard",
                "Portrait",
                "Landscape",
                "Neutral",
                "Faithful",
                "Monochrome",
                "Auto",
                "Fine Detail"
            ]
        );
    }

    /// A Fujifilm maker note: the header, then the IFD at 12 with
    /// offsets from the note's start.
    fn fuji_note(entries: &[(u16, u16, u32, Vec<u8>)]) -> Vec<u8> {
        let mut note = b"FUJIFILM".to_vec();
        note.extend_from_slice(&12u32.to_le_bytes());
        note.extend(ifd_bytes(12, entries));
        note
    }

    fn short(tag: u16, v: u16) -> (u16, u16, u32, Vec<u8>) {
        (tag, SHORT, 1, v.to_le_bytes().to_vec())
    }

    fn slong(tag: u16, v: i32) -> (u16, u16, u32, Vec<u8>) {
        (tag, SLONG, 1, v.to_le_bytes().to_vec())
    }

    fn fuji(entries: &[(u16, u16, u32, Vec<u8>)]) -> CameraStyle {
        fujifilm_from_note(&fuji_note(entries), false).unwrap()
    }

    #[test]
    fn fujifilm_reala_ace_dr100_is_fixed() {
        let s = fuji(&[
            short(FUJI_COLOR, 0),
            slong(FUJI_SHADOW_TONE, 0),
            slong(FUJI_HIGHLIGHT_TONE, 0),
            short(FUJI_FILM_MODE, 2816),
            short(FUJI_DYNAMIC_RANGE_SETTING, 1),
            short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 100),
        ]);
        assert_eq!(s.maker, Maker::Fujifilm);
        assert_eq!(s.style.as_deref(), Some("Reala Ace"));
        assert_eq!(
            s.adaptive,
            vec![
                Adaptive::known("Dynamic Range", false),
                Adaptive::known("D-Range Priority", false),
            ]
        );
        assert!(s.is_fixed());
        assert_eq!(s.group_key().as_deref(), Some("Fujifilm Reala Ace"));
        assert_eq!(s.peripheral_correction, None);
    }

    #[test]
    fn fujifilm_dr_it_cannot_decide_is_not_fixed() {
        for setting in [None, Some(32768), Some(2), Some(1)] {
            let mut entries = vec![short(FUJI_FILM_MODE, 0xb00)];
            if let Some(v) = setting {
                entries.push(short(FUJI_DYNAMIC_RANGE_SETTING, v));
            }
            let s = fuji(&entries);
            assert_eq!(
                s.adaptive[0],
                Adaptive::unknown("Dynamic Range"),
                "{setting:?}"
            );
            assert!(!s.is_fixed(), "{setting:?}");
        }
        for wide in [512, 513] {
            let s = fuji(&[
                short(FUJI_FILM_MODE, 0xb00),
                short(FUJI_DYNAMIC_RANGE_SETTING, wide),
            ]);
            assert_eq!(s.adaptive[0], Adaptive::known("Dynamic Range", true));
        }
        let standard = fuji(&[
            short(FUJI_FILM_MODE, 0xb00),
            short(FUJI_DYNAMIC_RANGE_SETTING, 256),
        ]);
        assert!(standard.is_fixed());
    }

    #[test]
    fn fujifilm_d_range_priority_gets_its_own_group_and_lift() {
        // Real X-H2 RAFs with D-Range Priority on omit 0x1402/0x1403/0x140b
        // and write 0x1443 plus 0x1444 (Fixed) or 0x1445 (Auto).
        for (mode, level_tag, level_val, expected_group, expected_lift) in [
            (
                0,
                FUJI_D_RANGE_PRIORITY_AUTO,
                1,
                "Fujifilm Reala Ace D-Range Priority Weak",
                1.0,
            ),
            (
                0,
                FUJI_D_RANGE_PRIORITY_AUTO,
                2,
                "Fujifilm Reala Ace D-Range Priority Strong",
                2.0,
            ),
            (
                1,
                FUJI_D_RANGE_PRIORITY_FIXED,
                1,
                "Fujifilm Reala Ace D-Range Priority Weak",
                1.0,
            ),
            (
                1,
                FUJI_D_RANGE_PRIORITY_FIXED,
                2,
                "Fujifilm Reala Ace D-Range Priority Strong",
                2.0,
            ),
        ] {
            let entries = [
                short(FUJI_FILM_MODE, 0xb00),
                short(FUJI_D_RANGE_PRIORITY, mode),
                short(level_tag, level_val),
            ];
            let s = fuji(&entries);
            assert!(s.is_fixed(), "mode={mode} level={level_val}");
            assert_eq!(s.group_key().as_deref(), Some(expected_group));
            assert_eq!(
                fujifilm_lift_of_note(&fuji_note(&entries)).unwrap(),
                Some(expected_lift)
            );
        }

        // 0x1443 wins when present even if 0x1402/0x1403 are also present.
        let both = [
            short(FUJI_FILM_MODE, 0xb00),
            short(FUJI_DYNAMIC_RANGE_SETTING, 1),
            short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 100),
            short(FUJI_D_RANGE_PRIORITY, 1),
            short(FUJI_D_RANGE_PRIORITY_FIXED, 2),
        ];
        let s = fuji(&both);
        assert!(s.is_fixed());
        assert_eq!(
            s.group_key().as_deref(),
            Some("Fujifilm Reala Ace D-Range Priority Strong")
        );
        assert_eq!(fujifilm_lift_of_note(&fuji_note(&both)).unwrap(), Some(2.0));

        // Unknown mode, missing level tag, or unknown level is not read
        // as a Priority level: no lift, and the frame is as it was
        // before, with no Dynamic Range tags to group it by.
        for (bad, drp) in [
            (
                vec![short(FUJI_D_RANGE_PRIORITY, 5)],
                Adaptive::unknown("D-Range Priority"),
            ),
            (
                vec![short(FUJI_D_RANGE_PRIORITY, 0)],
                Adaptive::known("D-Range Priority", true),
            ),
            (
                vec![short(FUJI_D_RANGE_PRIORITY, 1)],
                Adaptive::known("D-Range Priority", true),
            ),
            (
                vec![
                    short(FUJI_D_RANGE_PRIORITY, 1),
                    short(FUJI_D_RANGE_PRIORITY_FIXED, 3),
                ],
                Adaptive::known("D-Range Priority", true),
            ),
            // Wrong level tag for the mode (Auto reading Fixed).
            (
                vec![
                    short(FUJI_D_RANGE_PRIORITY, 0),
                    short(FUJI_D_RANGE_PRIORITY_FIXED, 1),
                ],
                Adaptive::known("D-Range Priority", true),
            ),
        ] {
            let mut entries = vec![short(FUJI_FILM_MODE, 0xb00)];
            entries.extend(bad);
            let s = fuji(&entries);
            assert!(!s.is_fixed());
            assert_eq!(s.group_key(), None);
            assert_eq!(s.adaptive, vec![Adaptive::unknown("Dynamic Range"), drp]);
            assert_eq!(fujifilm_lift_of_note(&fuji_note(&entries)).unwrap(), None);
        }
    }

    /// A value of D-Range Priority we do not know reads the plain
    /// Dynamic Range tags, lift and adaptive alike, as before the
    /// reader knew the Priority tags.
    #[test]
    fn an_unknown_d_range_priority_falls_back_to_the_dynamic_range_tags() {
        for (percent, lift) in [(200, Some(1.0)), (100, Some(0.0))] {
            let base = [
                short(FUJI_FILM_MODE, 0xb00),
                short(FUJI_DYNAMIC_RANGE_SETTING, 1),
                short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, percent),
            ];
            for (extra, expected) in [
                (
                    vec![short(FUJI_D_RANGE_PRIORITY, 5)],
                    Adaptive::unknown("D-Range Priority"),
                ),
                (
                    vec![short(FUJI_D_RANGE_PRIORITY, 0)],
                    Adaptive::known("D-Range Priority", true),
                ),
                (
                    vec![short(FUJI_D_RANGE_PRIORITY, 1)],
                    Adaptive::known("D-Range Priority", true),
                ),
                (
                    vec![
                        short(FUJI_D_RANGE_PRIORITY, 1),
                        short(FUJI_D_RANGE_PRIORITY_FIXED, 3),
                    ],
                    Adaptive::known("D-Range Priority", true),
                ),
            ] {
                let mut entries = base.to_vec();
                entries.extend(extra);
                let s = fuji(&entries);
                assert_eq!(
                    s.adaptive[0],
                    Adaptive::known("Dynamic Range", percent == 200)
                );
                assert_eq!(s.adaptive[1], expected);
                assert!(!s.is_fixed());
                assert_eq!(fujifilm_lift_of_note(&fuji_note(&entries)).unwrap(), lift);
            }
        }
    }

    /// A frame without the Priority tags is read as it was before them:
    /// the same adaptive tags and the same camera-match group key.
    #[test]
    fn a_fujifilm_frame_without_d_range_priority_keeps_its_group_key() {
        let dr100 = fuji(&[
            short(FUJI_FILM_MODE, 0xb00),
            short(FUJI_DYNAMIC_RANGE_SETTING, 1),
            short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 100),
        ]);
        assert_eq!(dr100.group_key().as_deref(), Some("Fujifilm Reala Ace"));
        assert_eq!(
            dr100.adaptive,
            vec![
                Adaptive::known("Dynamic Range", false),
                Adaptive::known("D-Range Priority", false),
            ]
        );
        let standard = fuji(&[
            short(FUJI_FILM_MODE, 0xb00),
            short(FUJI_DYNAMIC_RANGE_SETTING, 256),
        ]);
        assert_eq!(standard.group_key().as_deref(), Some("Fujifilm Reala Ace"));
        let dr200 = fuji(&[
            short(FUJI_FILM_MODE, 0xb00),
            short(FUJI_DYNAMIC_RANGE_SETTING, 1),
            short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 200),
        ]);
        assert_eq!(dr200.group_key().as_deref(), Some("Fujifilm Reala Ace"));
        assert!(!dr200.is_fixed());
    }

    #[test]
    fn fujifilm_dr400_and_auto_are_adaptive() {
        let dr400 = fuji(&[
            short(FUJI_FILM_MODE, 0),
            short(FUJI_DYNAMIC_RANGE_SETTING, 1),
            short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 400),
        ]);
        assert_eq!(dr400.style.as_deref(), Some("Provia"));
        assert!(dr400.adaptive[0].on);
        assert!(!dr400.is_fixed());
        assert_eq!(dr400.group_key().as_deref(), Some("Fujifilm Provia"));

        let auto = fuji(&[
            short(FUJI_FILM_MODE, 0),
            short(FUJI_DYNAMIC_RANGE_SETTING, 0),
        ]);
        assert!(auto.adaptive[0].on);
        assert!(!auto.is_fixed());
        assert_eq!(auto.group_key().as_deref(), Some("Fujifilm Provia"));

        for chosen in [200, 400, 300] {
            let auto_lifted = fuji(&[
                short(FUJI_FILM_MODE, 0),
                short(FUJI_DYNAMIC_RANGE_SETTING, 0),
                short(FUJI_AUTO_DYNAMIC_RANGE, chosen),
            ]);
            assert_eq!(
                auto_lifted.adaptive[0],
                Adaptive::known("Dynamic Range", true),
                "chosen={chosen}"
            );
            assert!(!auto_lifted.is_fixed(), "chosen={chosen}");
            assert_eq!(
                auto_lifted.group_key().as_deref(),
                Some("Fujifilm Provia"),
                "chosen={chosen}"
            );
        }
    }

    #[test]
    fn fujifilm_dr_auto_at_100_is_fixed() {
        let s = fuji(&[
            short(FUJI_FILM_MODE, 0xb00),
            short(FUJI_DYNAMIC_RANGE_SETTING, 0),
            short(FUJI_AUTO_DYNAMIC_RANGE, 100),
        ]);
        assert_eq!(
            s.adaptive,
            vec![
                Adaptive::known("Dynamic Range", false),
                Adaptive::known("D-Range Priority", false),
            ]
        );
        assert!(s.is_fixed());
        assert_eq!(s.group_key().as_deref(), Some("Fujifilm Reala Ace"));
    }

    #[test]
    fn fujifilm_tones_are_listed_only_when_moved() {
        let s = fuji(&[
            short(FUJI_FILM_MODE, 0x600),
            slong(FUJI_HIGHLIGHT_TONE, -16),
            slong(FUJI_SHADOW_TONE, 0),
            short(FUJI_DYNAMIC_RANGE_SETTING, 256),
        ]);
        assert_eq!(s.style.as_deref(), Some("Classic Chrome"));
        assert_eq!(
            s.adaptive,
            vec![
                Adaptive::known("Dynamic Range", false),
                Adaptive::known("D-Range Priority", false),
                Adaptive::known("Highlight Tone", true),
            ]
        );
        assert!(!s.is_fixed());
    }

    #[test]
    fn fujifilm_color_and_chrome_effects_mark_not_fixed() {
        // Color = 0, Color Chrome Effect = 0, Color Chrome FX Blue = 0
        // (or absent on older bodies) leave a color simulation fixed.
        let neutral = fuji(&[
            short(FUJI_FILM_MODE, 0x120),
            short(FUJI_COLOR, 0),
            slong(FUJI_COLOR_CHROME_EFFECT, 0),
            slong(FUJI_COLOR_CHROME_FX_BLUE, 0),
            short(FUJI_DYNAMIC_RANGE_SETTING, 256),
        ]);
        assert!(neutral.is_fixed());
        assert_eq!(neutral.group_key().as_deref(), Some("Fujifilm Astia"));

        // Nonzero Color on a color simulation (verified across X-Pro1,
        // X-Pro2, and X-H2: +1, +2, +3, -3) marks it not fixed while
        // keeping its group key.
        for code in [0x80, 0x100, 0xc0, 0x400] {
            let s = fuji(&[
                short(FUJI_FILM_MODE, 0x120),
                short(FUJI_COLOR, code),
                short(FUJI_DYNAMIC_RANGE_SETTING, 256),
            ]);
            assert!(!s.is_fixed(), "color={code:#x}");
            assert_eq!(s.group_key().as_deref(), Some("Fujifilm Astia"));
            assert!(s.adaptive.contains(&Adaptive::known("Color", true)));
        }

        // Color Chrome Effect (Weak=32, Strong=64, or unknown nonzero)
        // and Color Chrome FX Blue mark not fixed while keeping the group.
        for (tag, name) in [
            (FUJI_COLOR_CHROME_EFFECT, "Color Chrome Effect"),
            (FUJI_COLOR_CHROME_FX_BLUE, "Color Chrome FX Blue"),
        ] {
            for val in [32, 64, 96] {
                let s = fuji(&[
                    short(FUJI_FILM_MODE, 0xb00),
                    slong(tag, val),
                    short(FUJI_DYNAMIC_RANGE_SETTING, 256),
                ]);
                assert!(!s.is_fixed(), "{name}={val}");
                assert_eq!(s.group_key().as_deref(), Some("Fujifilm Reala Ace"));
                assert!(s.adaptive.contains(&Adaptive::known(name, true)));
            }
        }

        // D-Range Priority frames with Color or Color Chrome on are not
        // fixed either, keeping their D-Range Priority group key.
        let drp = fuji(&[
            short(FUJI_FILM_MODE, 0x120),
            short(FUJI_COLOR, 0x100),
            slong(FUJI_COLOR_CHROME_EFFECT, 32),
            short(FUJI_D_RANGE_PRIORITY, 1),
            short(FUJI_D_RANGE_PRIORITY_FIXED, 1),
        ]);
        assert!(!drp.is_fixed());
        assert_eq!(
            drp.group_key().as_deref(),
            Some("Fujifilm Astia D-Range Priority Weak")
        );
        assert_eq!(drp.recipe, None);
    }

    /// A white balance shift is in the camera's JPEG and, unless the
    /// body is one of [`FUJI_SHIFT_IN_RAW`], taken as not in the raw's
    /// as-shot gains: the frame is not fixed, stays in its simulation's
    /// group, and its recipe is named with the shift. On a body of the
    /// list the shift is not read.
    #[test]
    fn fujifilm_white_balance_shift_is_of_the_look_unless_the_raw_is_known_to_carry_it() {
        let entries = |r: i32, b: i32| {
            let bytes = [r.to_le_bytes(), b.to_le_bytes()].concat();
            vec![
                short(FUJI_FILM_MODE, 0x120),
                short(FUJI_COLOR, 0),
                (FUJI_WHITE_BALANCE_SHIFT, SLONG, 2, bytes),
                short(FUJI_DYNAMIC_RANGE_SETTING, 256),
            ]
        };
        let shifted = |r, b| fujifilm_from_note(&fuji_note(&entries(r, b)), true).unwrap();
        let none = shifted(0, 0);
        assert!(none.is_fixed());
        assert_eq!(none.recipe, None);

        let s = shifted(100, -40);
        assert!(!s.is_fixed());
        assert_eq!(s.group_key().as_deref(), Some("Fujifilm Astia"));
        assert_eq!(s.recipe.as_deref(), Some("WB R+5 B-2"));
        assert_ne!(shifted(100, 0).recipe, shifted(60, 0).recipe);

        // Not a whole step: not known, so of no group and no recipe.
        let odd = shifted(7, 0);
        assert_eq!(odd.group_key(), None);
        assert_eq!(odd.recipe, None);

        // The body is read from the RAF's header: an X-H2's raw carries
        // the shift; a GFX 50R's does not, and neither is a body nobody
        // has measured taken to (the helper's GFX100S II, and an X-H2S,
        // which is not the X-H2).
        let unmeasured = fuji_raf(&entries(100, -40));
        let body = |name: &[u8]| {
            let mut raf = unmeasured.clone();
            raf[RAF_MODEL].fill(0);
            raf[28..28 + name.len()].copy_from_slice(name);
            camera_style_bytes(&raf).unwrap().unwrap()
        };
        for name in [&b"X-H2"[..], b"GFX100RF"] {
            assert!(body(name).is_fixed());
            assert_eq!(body(name).recipe, None);
        }
        for name in [&b"GFX 50R"[..], b"GFX100S II", b"X-H2S"] {
            assert!(!body(name).is_fixed());
            assert!(body(name).recipe.is_some());
        }
    }

    #[test]
    fn fujifilm_settings_say_what_was_moved() {
        let shift = |red: i32, blue: i32| {
            let v = [red.to_le_bytes(), blue.to_le_bytes()].concat();
            (FUJI_WHITE_BALANCE_SHIFT, SLONG, 2, v)
        };
        let base = |more: Vec<(u16, u16, u32, Vec<u8>)>| {
            let mut entries = vec![short(FUJI_FILM_MODE, 0x600)];
            entries.extend(more);
            entries.sort_by_key(|e| e.0);
            fuji(&entries)
        };
        // An X-T5's, as the camera wrote it: DR400 pools into the same
        // recipe without DR400 or Grain, while `settings` shows all of them.
        let xt5 = base(vec![
            short(FUJI_COLOR, 0x100),
            shift(40, -100),
            slong(FUJI_SHADOW_TONE, 16),
            slong(FUJI_HIGHLIGHT_TONE, 32),
            slong(FUJI_GRAIN_ROUGHNESS, 32),
            slong(FUJI_COLOR_CHROME_EFFECT, 64),
            slong(FUJI_GRAIN_SIZE, 16),
            slong(FUJI_COLOR_CHROME_FX_BLUE, 32),
            short(FUJI_DYNAMIC_RANGE_SETTING, 1),
            short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 400),
        ]);
        assert_eq!(xt5.style.as_deref(), Some("Classic Chrome"));
        assert_eq!(
            xt5.recipe.as_deref(),
            Some("Color +2, Chrome Strong, Chrome Blue Weak, Highlight -2, Shadow -1")
        );
        assert_eq!(
            xt5.settings.as_deref(),
            Some(
                "DR400, Color +2, Chrome Strong, Chrome Blue Weak, Highlight -2, Shadow -1, \
                 Grain Weak Small, WB R+2 B-5"
            )
        );

        // All neutral says nothing.
        let neutral = base(vec![
            short(FUJI_COLOR, 0),
            shift(0, 0),
            slong(FUJI_GRAIN_ROUGHNESS, 0),
            short(FUJI_DYNAMIC_RANGE_SETTING, 1),
            short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 100),
        ]);
        assert_eq!(neutral.settings, None);

        // Auto says the range it chose.
        let auto = base(vec![
            short(FUJI_DYNAMIC_RANGE_SETTING, 0),
            short(FUJI_AUTO_DYNAMIC_RANGE, 200),
        ]);
        assert_eq!(auto.settings.as_deref(), Some("DR200"));

        // One side shifted, one side; a value not known is left out and
        // the rest said, where a recipe would be none.
        let odd = base(vec![
            short(FUJI_COLOR, 0x7777),
            shift(0, 60),
            slong(FUJI_SHADOW_TONE, 8),
            short(FUJI_DYNAMIC_RANGE_SETTING, 256),
        ]);
        assert_eq!(odd.recipe, None);
        assert_eq!(odd.settings.as_deref(), Some("Shadow -0.5, WB B+3"));
        assert_eq!(base(vec![shift(7, 0)]).settings, None);
        assert_eq!(base(vec![shift(400, 0)]).settings, None);
    }

    #[test]
    fn fujifilm_recipe_formats_known_dr100_tweaks() {
        // Neutral DR100 has no recipe.
        let neutral = fuji(&[
            short(FUJI_FILM_MODE, 0x120),
            short(FUJI_COLOR, 0),
            slong(FUJI_COLOR_CHROME_EFFECT, 0),
            slong(FUJI_COLOR_CHROME_FX_BLUE, 0),
            slong(FUJI_HIGHLIGHT_TONE, 0),
            slong(FUJI_SHADOW_TONE, 0),
            short(FUJI_DYNAMIC_RANGE_SETTING, 0),
            short(FUJI_AUTO_DYNAMIC_RANGE, 100),
        ]);
        assert!(neutral.is_fixed());
        assert_eq!(neutral.recipe, None);

        // Full X-H2 everyday recipe at DR100.
        let xh2 = fuji(&[
            short(FUJI_FILM_MODE, 0x120),
            short(FUJI_COLOR, 0x100),
            slong(FUJI_COLOR_CHROME_EFFECT, 32),
            slong(FUJI_COLOR_CHROME_FX_BLUE, 32),
            slong(FUJI_HIGHLIGHT_TONE, 8),
            slong(FUJI_SHADOW_TONE, 8),
            short(FUJI_DYNAMIC_RANGE_SETTING, 0),
            short(FUJI_AUTO_DYNAMIC_RANGE, 100),
        ]);
        assert!(!xh2.is_fixed());
        assert_eq!(
            xh2.recipe.as_deref(),
            Some("Color +2, Chrome Weak, Chrome Blue Weak, Highlight -0.5, Shadow -0.5")
        );

        // X-Pro2 recipe (no Color Chrome tags) at Manual DR100.
        let xpro2 = fuji(&[
            short(FUJI_FILM_MODE, 0x200),
            short(FUJI_COLOR, 0x100),
            slong(FUJI_HIGHLIGHT_TONE, 16),
            slong(FUJI_SHADOW_TONE, -16),
            short(FUJI_DYNAMIC_RANGE_SETTING, 1),
            short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 100),
        ]);
        assert_eq!(
            xpro2.recipe.as_deref(),
            Some("Color +2, Highlight -1, Shadow +1")
        );

        // Negative Color codes match exiv2/ExifTool (-2 = 0x400, -3 = 0x4c0,
        // -4 = 0x4e0), while older bodies' plain Low (0x200) gets no recipe.
        for (code, expected) in [
            (0x0180, Some("Color -1")),
            (0x0400, Some("Color -2")),
            (0x04c0, Some("Color -3")),
            (0x04e0, Some("Color -4")),
            (0x0200, None),
        ] {
            let s = fuji(&[
                short(FUJI_FILM_MODE, 0x120),
                short(FUJI_COLOR, code),
                short(FUJI_DYNAMIC_RANGE_SETTING, 256),
            ]);
            assert!(!s.is_fixed(), "color={code:#x}");
            assert_eq!(s.recipe.as_deref(), expected, "color={code:#x}");
        }

        // Monochrome with Highlight/Shadow tweaks ignores Color (it names Acros).
        let mono = fuji(&[
            short(FUJI_COLOR, 0x501),
            slong(FUJI_HIGHLIGHT_TONE, -16),
            slong(FUJI_SHADOW_TONE, 16),
            short(FUJI_DYNAMIC_RANGE_SETTING, 256),
        ]);
        assert_eq!(mono.recipe.as_deref(), Some("Highlight +1, Shadow -1"));

        // Lifted DR200 and DR400 frames (Manual or DR Auto -> 200/400) get
        // the same canonical recipe string as DR100 (no DR prefix) while
        // keeping Dynamic Range marked adaptive.
        for dr_entries in [
            vec![
                short(FUJI_DYNAMIC_RANGE_SETTING, 1),
                short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 200),
            ],
            vec![
                short(FUJI_DYNAMIC_RANGE_SETTING, 1),
                short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 400),
            ],
            vec![
                short(FUJI_DYNAMIC_RANGE_SETTING, 0),
                short(FUJI_AUTO_DYNAMIC_RANGE, 200),
            ],
            vec![
                short(FUJI_DYNAMIC_RANGE_SETTING, 0),
                short(FUJI_AUTO_DYNAMIC_RANGE, 400),
            ],
        ] {
            let mut entries = vec![
                short(FUJI_FILM_MODE, 0x120),
                short(FUJI_COLOR, 0x100),
                slong(FUJI_HIGHLIGHT_TONE, 8),
            ];
            entries.extend(dr_entries);
            let s = fuji(&entries);
            assert!(!s.is_fixed());
            assert!(s.adaptive.contains(&Adaptive::known("Dynamic Range", true)));
            assert_eq!(s.recipe.as_deref(), Some("Color +2, Highlight -0.5"));
        }

        // Neutral DR200/DR400 frames (all tweaks 0) keep recipe = None.
        let neutral_dr400 = fuji(&[
            short(FUJI_FILM_MODE, 0x120),
            short(FUJI_COLOR, 0),
            short(FUJI_DYNAMIC_RANGE_SETTING, 1),
            short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 400),
        ]);
        assert!(!neutral_dr400.is_fixed());
        assert_eq!(neutral_dr400.recipe, None);

        // DR400 with a look-side WB shift includes the shift in the recipe.
        let shifted_dr400 = fujifilm_from_note(
            &fuji_note(&[
                short(FUJI_FILM_MODE, 0x120),
                short(FUJI_COLOR, 0x100),
                (
                    FUJI_WHITE_BALANCE_SHIFT,
                    SLONG,
                    2,
                    [60i32.to_le_bytes(), (-40i32).to_le_bytes()].concat(),
                ),
                short(FUJI_DYNAMIC_RANGE_SETTING, 1),
                short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 400),
            ]),
            true,
        )
        .unwrap();
        assert!(!shifted_dr400.is_fixed());
        assert_eq!(
            shifted_dr400.recipe.as_deref(),
            Some("Color +2, WB R+3 B-2")
        );

        // Wide modes (512, 513) and DR Auto without a known AutoDynamicRange
        // never get a recipe.
        for bad_dr in [
            vec![short(FUJI_DYNAMIC_RANGE_SETTING, 512)],
            vec![short(FUJI_DYNAMIC_RANGE_SETTING, 513)],
            vec![short(FUJI_DYNAMIC_RANGE_SETTING, 0)],
            vec![
                short(FUJI_DYNAMIC_RANGE_SETTING, 0),
                short(FUJI_AUTO_DYNAMIC_RANGE, 300),
            ],
        ] {
            let mut entries = vec![
                short(FUJI_FILM_MODE, 0x120),
                short(FUJI_COLOR, 0x100),
                slong(FUJI_HIGHLIGHT_TONE, 8),
            ];
            entries.extend(bad_dr);
            assert_eq!(fuji(&entries).recipe, None);
        }

        // Unknown nonzero code fails safe to None.
        let unknown = fuji(&[
            short(FUJI_FILM_MODE, 0x120),
            short(FUJI_COLOR, 0x999),
            short(FUJI_DYNAMIC_RANGE_SETTING, 256),
        ]);
        assert!(!unknown.is_fixed());
        assert_eq!(unknown.recipe, None);
    }

    #[test]
    fn fujifilm_monochrome_comes_from_color() {
        let s = fuji(&[
            short(FUJI_COLOR, 0x501),
            short(FUJI_DYNAMIC_RANGE_SETTING, 256),
        ]);
        assert_eq!(s.style.as_deref(), Some("Acros + R Filter"));
        assert!(s.is_fixed());
        // Canon's Monochrome is another group.
        assert_eq!(
            fuji(&[
                short(FUJI_COLOR, 0x300),
                short(FUJI_DYNAMIC_RANGE_SETTING, 256)
            ])
            .group_key()
            .as_deref(),
            Some("Fujifilm Monochrome")
        );
        assert_eq!(
            canon_note(0x86, 3, 0, 0, None).group_key().as_deref(),
            Some("Canon Monochrome")
        );
        let unknown = fuji(&[short(FUJI_FILM_MODE, 0xc00)]);
        assert_eq!(unknown.style.as_deref(), Some("Unknown (3072)"));
        assert_eq!(unknown.group_key(), None);
    }

    /// A camera JPEG's head holding `note` as its EXIF's maker note:
    /// IFD0 at 8 with one entry, the ExifIFD pointer, and the Exif IFD
    /// right after it.
    fn fuji_jpeg(note: Vec<u8>) -> Vec<u8> {
        let exif_at = 8 + 2 + 12 + 4;
        let mut body = b"II*\0".to_vec();
        body.extend_from_slice(&8u32.to_le_bytes());
        body.extend(ifd_bytes(
            8,
            &[(
                TAG_EXIF_IFD,
                LONG,
                1,
                (exif_at as u32).to_le_bytes().to_vec(),
            )],
        ));
        body.extend(ifd_bytes(
            exif_at,
            &[(TAG_MAKER_NOTE, UNDEFINED, note.len() as u32, note)],
        ));
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend(body);
        let mut jpeg = vec![0xff, 0xd8];
        // An APP0 first, as a camera writes one.
        jpeg.extend_from_slice(&[0xff, 0xe0, 0x00, 0x04, 0x00, 0x00]);
        jpeg.extend_from_slice(&[0xff, 0xe1]);
        jpeg.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
        jpeg.extend(app1);
        jpeg.extend_from_slice(&[0xff, 0xda, 0x00, 0x02]);
        jpeg
    }

    /// A RAF's head, scrubbed: the magic and a model in the header,
    /// the JPEG's offset and length at 84 and 88, and the JPEG of
    /// [`fuji_jpeg`] after it; no sensor data.
    pub(crate) fn fuji_raf(entries: &[(u16, u16, u32, Vec<u8>)]) -> Vec<u8> {
        let jpeg = fuji_jpeg(fuji_note(entries));
        let mut raf = vec![0u8; 160];
        raf[..16].copy_from_slice(RAF_MAGIC);
        raf[28..38].copy_from_slice(b"GFX100S II");
        raf[84..88].copy_from_slice(&160u32.to_be_bytes());
        raf[88..92].copy_from_slice(&(jpeg.len() as u32).to_be_bytes());
        raf.extend(jpeg);
        raf
    }

    /// The tags of a frame at a Dynamic Range setting, as exiv2 names
    /// them: DynamicRangeSetting, DevelopmentDynamicRange and
    /// AutoDynamicRange, each left out at `None`.
    pub(crate) fn fuji_dr(
        setting: Option<u16>,
        development: Option<u16>,
        auto: Option<u16>,
    ) -> Vec<(u16, u16, u32, Vec<u8>)> {
        let mut entries = vec![short(FUJI_FILM_MODE, 0xb00)];
        for (tag, v) in [
            (FUJI_DYNAMIC_RANGE_SETTING, setting),
            (FUJI_DEVELOPMENT_DYNAMIC_RANGE, development),
            (FUJI_AUTO_DYNAMIC_RANGE, auto),
        ] {
            if let Some(v) = v {
                entries.push(short(tag, v));
            }
        }
        entries
    }

    #[test]
    fn fujifilm_note_is_found_through_the_jpeg_exif() {
        let jpeg = fuji_jpeg(fuji_note(&[short(FUJI_FILM_MODE, 0xb00)]));
        let s = fujifilm_from_jpeg(&jpeg, false).unwrap();
        assert_eq!(s.style.as_deref(), Some("Reala Ace"));
    }

    /// The stops each Dynamic Range setting says the raw was exposed
    /// under: the percentage the camera applied, by the tag the setting
    /// puts it in, and none where no tag says it.
    #[test]
    fn fujifilm_lift_is_the_dr_the_camera_applied() {
        let lift = |setting, development, auto| {
            fujifilm_lift_of_note(&fuji_note(&fuji_dr(setting, development, auto))).unwrap()
        };
        // Manual: DevelopmentDynamicRange.
        assert_eq!(lift(Some(1), Some(100), None), Some(0.0));
        assert_eq!(lift(Some(1), Some(200), None), Some(1.0));
        assert_eq!(lift(Some(1), Some(400), None), Some(2.0));
        // Manual's percentage and not Auto's, should both be there.
        assert_eq!(lift(Some(1), Some(400), Some(100)), Some(2.0));
        // A body that writes only the result.
        assert_eq!(lift(None, Some(200), None), Some(1.0));
        // Auto: what the camera chose.
        assert_eq!(lift(Some(0), None, Some(400)), Some(2.0));
        assert_eq!(lift(Some(0), Some(100), Some(200)), Some(1.0));
        assert_eq!(lift(Some(0), Some(100), Some(100)), Some(0.0));
        assert_eq!(lift(Some(0), Some(400), None), None);
        // Standard is DR100.
        assert_eq!(lift(Some(256), None, None), Some(0.0));
        // No amount: the wide modes, the film simulation mode, a code
        // or a percentage the reader cannot name, no tag at all.
        for setting in [512, 513, 32768, 2] {
            assert_eq!(lift(Some(setting), Some(400), Some(400)), None, "{setting}");
        }
        assert_eq!(lift(Some(1), Some(300), None), None);
        assert_eq!(lift(Some(1), None, None), None);
        assert_eq!(lift(None, None, None), None);
        assert_eq!(fujifilm_lift_of_note(b"NOTFUJI\0\0\0\0\0").unwrap(), None);
    }

    /// The lift read from a RAF's head, as the decoder and the probe
    /// read it; nothing for a file that is not a RAF.
    #[test]
    fn a_rafs_head_says_its_lift() {
        let at = |entries: &[(u16, u16, u32, Vec<u8>)]| {
            exposure_lift_stream(Cursor::new(fuji_raf(entries))).unwrap()
        };
        assert_eq!(at(&fuji_dr(Some(1), Some(400), None)), Some(2.0));
        assert_eq!(at(&fuji_dr(Some(1), Some(200), None)), Some(1.0));
        assert_eq!(at(&fuji_dr(Some(1), Some(100), None)), Some(0.0));
        assert_eq!(at(&fuji_dr(Some(0), None, Some(400))), Some(2.0));
        assert_eq!(at(&fuji_dr(Some(32768), None, None)), None);
        // The style reads the same head.
        let style = read_stream(Cursor::new(fuji_raf(&fuji_dr(Some(1), Some(400), None))))
            .unwrap()
            .unwrap();
        assert_eq!(style.adaptive[0], Adaptive::known("Dynamic Range", true));
        assert_eq!(
            exposure_lift_stream(Cursor::new(b"II*\0\x08\0\0\0")).unwrap(),
            None
        );
        assert_eq!(exposure_lift_stream(Cursor::new(b"")).unwrap(), None);
    }

    #[test]
    fn a_jpeg_without_exif_gives_no_style() {
        let s = fujifilm_from_jpeg(&[0xff, 0xd8, 0xff, 0xda, 0x00, 0x02], false).unwrap();
        assert_eq!(s, CameraStyle::bare(Maker::Fujifilm));
    }

    #[test]
    fn a_tiff_whose_ifd_chains_to_itself_is_read_once() {
        // 26 bytes: the header, one IFD at 8 with one entry, and a
        // next-IFD pointer back to 8. An unbounded chain walk never ends.
        let mut bytes = b"II*\0".to_vec();
        bytes.extend_from_slice(&8u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&0x0100u16.to_le_bytes());
        bytes.extend_from_slice(&SHORT.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&[64, 0, 0, 0]);
        bytes.extend_from_slice(&8u32.to_le_bytes());
        assert_eq!(bytes.len(), 26);
        let start = std::time::Instant::now();
        let mut t = Tiff::new(Cursor::new(&bytes)).unwrap();
        let (ifd, _) = tiff_ifd0(&mut t).unwrap();
        assert_eq!(ifd.len(), 1);
        assert!(start.elapsed() < std::time::Duration::from_secs(1));

        let path =
            std::env::temp_dir().join(format!("greycard-style-cycle-{}.tif", std::process::id()));
        std::fs::write(&path, &bytes).unwrap();
        let read = CameraStyle::read(&path);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(read.unwrap(), None);
    }

    #[test]
    fn a_file_that_looks_like_tiff_and_is_not_is_an_error() {
        let mut t = Tiff::new(Cursor::new(b"II\x01\x02garbage")).unwrap();
        assert!(tiff_ifd0(&mut t).is_err());
        let mut t = Tiff::new(Cursor::new(b"II*")).unwrap();
        assert!(tiff_ifd0(&mut t).is_err());
    }

    /// A damaged DNG's merge-tag read says so, apart from the style
    /// read's "maker note".
    #[test]
    fn a_damaged_merge_tag_read_says_merge_tag() {
        let mut bytes = b"II*\0".to_vec();
        bytes.extend_from_slice(&1000u32.to_le_bytes());
        let Err(Error::Decode(message)) = merge_tag_stream(Cursor::new(bytes)) else {
            panic!("an IFD past the end is an error");
        };
        assert!(message.starts_with("merge tag: "), "{message}");
    }

    /// A CMT3 box's TIFF holding the four records the capture modes
    /// are read from, each value at the index exiv2's tables give it
    /// and every other element a marker that is never the answer.
    pub(crate) fn mode_note(shutter: i16, htp: i32, lenr: i32, dpr: i32, hdr: i32) -> Vec<u8> {
        mode_note_as(true, [shutter, 0], [htp, lenr, dpr, hdr], None, false)
    }

    /// [`mode_note`] in either byte order (`modes` HTP, LENR, DPR, and
    /// HDR), with an `extra` entry of the tag and type given, count 1,
    /// whose value is the offset of a one-entry directory after the data,
    /// and with the next-directory word pointing to that one when
    /// `next`. Every offset in it lies inside the note.
    fn mode_note_as(
        le: bool,
        [shutter, _]: [i16; 2],
        [htp, lenr, dpr, hdr]: [i32; 4],
        extra: Option<(u16, u16)>,
        next: bool,
    ) -> Vec<u8> {
        let u16b = |v: u16| if le { v.to_le_bytes() } else { v.to_be_bytes() };
        let u32b = |v: u32| if le { v.to_le_bytes() } else { v.to_be_bytes() };
        let i16b = |v: i16| if le { v.to_le_bytes() } else { v.to_be_bytes() };
        let i32b = |v: i32| if le { v.to_le_bytes() } else { v.to_be_bytes() };
        // (tag, type, count, bytes)
        let mut file_info = [-7i16; 24];
        file_info[3] = 1;
        file_info[23] = shutter;
        let mut lighting = [-7i32; 12];
        lighting[3] = htp;
        lighting[4] = lenr;
        lighting[11] = dpr;
        let entries: Vec<(u16, u16, u32, Vec<u8>)> = vec![
            (
                0x0093,
                8,
                24,
                file_info.iter().flat_map(|&v| i16b(v)).collect(),
            ),
            (
                0x009a,
                4,
                5,
                [0u32, 6000, 4000, 0, 0]
                    .iter()
                    .flat_map(|&v| u32b(v))
                    .collect(),
            ),
            (
                0x4018,
                9,
                12,
                lighting.iter().flat_map(|&v| i32b(v)).collect(),
            ),
            (
                0x4025,
                9,
                2,
                [-7i32, hdr].iter().flat_map(|&v| i32b(v)).collect(),
            ),
        ];
        let n = entries.len() + usize::from(extra.is_some());
        let ifd_len = 2 + n * 12 + 4;
        let empty_at = (8 + ifd_len + entries.iter().map(|e| e.3.len()).sum::<usize>()) as u32;
        let mut out = if le { b"II*\0" } else { b"MM\0*" }.to_vec();
        out.extend_from_slice(&u32b(8));
        let mut data_at = 8 + ifd_len;
        let mut data = Vec::new();
        out.extend_from_slice(&u16b(n as u16));
        for (tag, typ, count, bytes) in &entries {
            out.extend_from_slice(&u16b(*tag));
            out.extend_from_slice(&u16b(*typ));
            out.extend_from_slice(&u32b(*count));
            out.extend_from_slice(&u32b(data_at as u32));
            data_at += bytes.len();
            data.extend_from_slice(bytes);
        }
        if let Some((tag, typ)) = extra {
            out.extend_from_slice(&u16b(tag));
            out.extend_from_slice(&u16b(typ));
            out.extend_from_slice(&u32b(1));
            out.extend_from_slice(&u32b(empty_at));
        }
        out.extend_from_slice(&u32b(if next { empty_at } else { 0 }));
        out.extend_from_slice(&data);
        assert_eq!(out.len(), empty_at as usize);
        if extra.is_none() && !next {
            return out;
        }
        // The directory pointed to: one short (rawler wants an entry),
        // no next.
        out.extend_from_slice(&u16b(1));
        out.extend_from_slice(&u16b(0x0001));
        out.extend_from_slice(&u16b(3));
        out.extend_from_slice(&u32b(1));
        out.extend_from_slice(&u32b(0));
        out.extend_from_slice(&u32b(0));
        out
    }

    /// A note rawler reads but [`note_fits`] refuses has no modes, so a
    /// note pointing anywhere but its own values is never walked; one
    /// in big-endian order is read as the little-endian one. Without
    /// the check each refused note here would be read.
    #[test]
    fn a_note_pointing_past_its_values_is_refused() {
        let read = |note: &[u8]| {
            let tiff = GenericTiffReader::new_with_buffer(note, 0, 0, None).unwrap();
            modes_of(&tiff)
        };
        let on = ([2, 0], [1, 2, 1, 1]);
        let want = canon_modes_of_note(&mode_note(2, 1, 2, 1, 1)).unwrap();
        let big = mode_note_as(false, on.0, on.1, None, false);
        assert_eq!(read(&big), want);
        assert_eq!(canon_modes_of_note(&big), Some(want));
        for (what, extra, next) in [
            ("a next directory", None, true),
            ("SubIFDs", Some((0x014a, 4)), false),
            ("the Exif pointer", Some((0x8769, 4)), false),
            ("a directory value", Some((0x7777, 13)), false),
        ] {
            for le in [true, false] {
                let note = mode_note_as(le, on.0, on.1, extra, next);
                assert_eq!(read(&note), want, "{what}: rawler reads it");
                assert_eq!(canon_modes_of_note(&note), None, "{what}");
            }
        }
    }

    /// Each mode is read at its own index, as exiv2's tables have it:
    /// a value moved to a neighbor is read as the marker, never as off.
    #[test]
    fn the_capture_modes_are_read_at_their_indexes() {
        let modes = canon_modes_of_note(&mode_note(2, 1, 2, 1, 1)).unwrap();
        assert_eq!(
            modes,
            CanonModes {
                shutter: Some(2),
                highlight_tone_priority: Some(1),
                long_exposure_nr: Some(2),
                dual_pixel_raw: Some(1),
                hdr: Some(1),
                bracket: Some(1),
                aspect: Some((0, 6000, 4000)),
            }
        );
        // The exposure's and the ISO's brackets, and no other.
        for (bracket, want) in [
            (Some(1), Some(true)),
            (Some(3), Some(true)),
            (Some(0), Some(false)),
            (Some(2), Some(false)),
            (Some(4), Some(false)),
            (Some(-7), None),
            (None, None),
        ] {
            assert_eq!(brackets_of(&CanonModes { bracket, ..modes }), want);
        }
        let off = canon_modes_of_note(&mode_note(0, 0, 0, 0, 0)).unwrap();
        assert_eq!(off.highlight_tone_priority, Some(0));
        assert_eq!(off.hdr, Some(0));
        // Not a TIFF, no modes; a TIFF with none of the records, none said.
        assert_eq!(canon_modes_of_note(b"not a tiff"), None);
        let empty = canon_modes_of_note(&mode_note(0, 0, 0, 0, 0)[..8]);
        assert!(empty.is_none_or(|m| m.shutter.is_none() && m.aspect.is_none()));
    }

    /// The fuzz target's checks on its seed cut short at every length
    /// and with every byte flipped: never a panic, the same answer twice.
    #[test]
    fn mutated_notes_never_panic() {
        let seed = mode_note(2, 1, 2, 1, 1);
        for n in 0..seed.len() {
            let _ = canon_modes_of_note(&seed[..n]);
        }
        for i in 0..seed.len() {
            for bit in 0..8 {
                let mut m = seed.clone();
                m[i] ^= 1 << bit;
                assert_eq!(canon_modes_of_note(&m), canon_modes_of_note(&m));
            }
        }
    }

    /// Writes the fuzz target's seed (a note with every mode on) into the
    /// folder `GREYCARD_MODES_SEEDS` names.
    #[test]
    #[ignore]
    fn write_mode_seeds() {
        let Some(dir) = std::env::var_os("GREYCARD_MODES_SEEDS") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        std::fs::write(dir.join("seed-note-modes-on"), mode_note(2, 1, 2, 1, 1)).unwrap();
        std::fs::write(dir.join("seed-note-modes-off"), mode_note(1, 0, 0, 0, 0)).unwrap();
    }

    #[test]
    fn a_truncated_cr3_says_what_was_read() {
        let mut bytes = 24u32.to_be_bytes().to_vec();
        bytes.extend_from_slice(b"ftypcrx \0\0\0\x01crx isom");
        bytes.extend_from_slice(&1000u32.to_be_bytes());
        bytes.extend_from_slice(b"moov");
        let Err(Error::Decode(message)) = canon_cr3(Cursor::new(bytes)) else {
            panic!("a truncated CR3 is an error");
        };
        assert!(message.starts_with("reading the CR3 boxes: "), "{message}");
        assert!(!message.contains("DNG"), "{message}");
    }

    #[test]
    fn a_file_that_is_no_raw_has_no_style() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        assert_eq!(CameraStyle::read(&path).unwrap(), None);
    }

    /// A Canon CRW begins `II` as a TIFF does but is a CIFF heap: no
    /// style, and no error the index would warn of on every one.
    #[test]
    fn a_crw_has_no_style_and_no_error() {
        let mut crw = b"II\x1a\0\0\0HEAPCCDR\x01\0\x02\0".to_vec();
        crw.resize(64, 0);
        assert_eq!(read_stream(Cursor::new(&crw)).unwrap(), None);
        // A head too short to say is read as before.
        assert!(read_stream(Cursor::new(b"II\x1a\0\0\0HEAP")).is_err());
    }

    #[test]
    fn makers_from_make_strings() {
        assert_eq!(Maker::from_make("Canon"), Maker::Canon);
        assert_eq!(Maker::from_make("NIKON CORPORATION"), Maker::Nikon);
        assert_eq!(Maker::from_make("SONY"), Maker::Sony);
        assert_eq!(Maker::from_make("Panasonic"), Maker::Panasonic);
        assert_eq!(Maker::from_make("FUJIFILM"), Maker::Fujifilm);
        assert_eq!(Maker::from_make("OLYMPUS IMAGING CORP."), Maker::Olympus);
        assert_eq!(Maker::from_make("OLYMPUS CORPORATION"), Maker::Olympus);
        assert_eq!(Maker::from_make("OLYMPUS OPTICAL CO.,LTD"), Maker::Olympus);
        assert_eq!(
            Maker::from_make("OM Digital Solutions   "),
            Maker::OmDigital
        );
        assert_eq!(
            Maker::from_make("RICOH IMAGING COMPANY, LTD."),
            Maker::Ricoh
        );
        assert_eq!(Maker::from_make("Hasselblad"), Maker::Hasselblad);
        assert_eq!(Maker::from_make("Leica Camera AG"), Maker::Leica);
    }

    const BYTE: u16 = TYPE_BYTE;

    /// The IFD0 entries of an M11's own DNG beside its Make: the Model,
    /// the mosaic's Photometric and the DNG version.
    fn m11_ifd0(model: &str) -> Vec<(u16, u16, u32, Vec<u8>)> {
        vec![
            ascii(TAG_MODEL, model),
            shorts(TAG_PHOTOMETRIC, &[PHOTOMETRIC_CFA as u16]),
            (TAG_DNG_VERSION, BYTE, 4, vec![1, 4, 0, 0]),
        ]
    }

    /// A Leica DNG as an M11 lays out its style: IFD0 with the Make and
    /// `ifd0`, an Exif IFD with `exif` (every value inline) and the
    /// maker note `note(at)` built for its place `at` in the file.
    fn leica_file(
        ifd0: &[(u16, u16, u32, Vec<u8>)],
        exif: &[(u16, u16, u32, Vec<u8>)],
        note: impl Fn(usize) -> Vec<u8>,
    ) -> Vec<u8> {
        assert!(exif.iter().all(|e| e.3.len() <= 4));
        let first = |at: u32| {
            let mut entries = vec![ascii(TAG_MAKE, "Leica Camera AG"), long(TAG_EXIF_IFD, at)];
            entries.extend_from_slice(ifd0);
            ifd_bytes(8, &entries)
        };
        let exif_at = 8 + first(0).len();
        let note = note(exif_at + 2 + 12 * (exif.len() + 1) + 4);
        let mut entries = exif.to_vec();
        entries.push((TAG_MAKER_NOTE, UNDEFINED, note.len() as u32, note));
        let mut out = b"II*\0".to_vec();
        out.extend_from_slice(&8u32.to_le_bytes());
        out.extend(first(exif_at as u32));
        out.extend(ifd_bytes(exif_at, &entries));
        out
    }

    /// An M11's maker note at `at`: the header and an IFD of `entries`.
    fn leica_note(at: usize, entries: &[(u16, u16, u32, Vec<u8>)]) -> Vec<u8> {
        [&LEICA_NOTE_HEAD[..], &ifd_bytes(at + 8, entries)].concat()
    }

    /// The film style entry with `code` as its first byte, and a
    /// neighbor the reader passes over.
    fn leica_styled(code: u8) -> Vec<(u16, u16, u32, Vec<u8>)> {
        vec![
            (LEICA_FILM_STYLE, BYTE, 4, vec![code, 0, 0, 0]),
            (0x0412, LONG, 1, 2u32.to_le_bytes().to_vec()),
        ]
    }

    fn m11_style(code: u8) -> CameraStyle {
        let file = leica_file(&m11_ifd0("LEICA M11"), &[], |at| {
            leica_note(at, &leica_styled(code))
        });
        read_bytes(file).unwrap().unwrap()
    }

    /// Where the scrubbed M11 head keeps its film style: the value field
    /// of the note IFD's entry 25 (the note at 6144, its IFD at 6152,
    /// entries from 6154, twelve bytes each, the value eight bytes in),
    /// found by walking the head's IFDs to the entry tagged 0x0411. The
    /// five frames the head was cut from differed in this byte alone.
    const M11_HEAD_STYLE_AT: usize = 6154 + 12 * 25 + 8;

    /// The scrubbed head of an M11 DNG shot in Standard, read as it is
    /// and with its film style byte set to each other style's code:
    /// each a fixed style and a group of its own. The head is cut at
    /// 6,542 bytes, after the maker note's IFD, with every byte zeroed
    /// but the TIFF header, the tag, type, and count of each entry of
    /// IFD0, the Exif IFD, and the note's IFD, the value fields the
    /// reader follows or reads (Make, Model, Photometric, the Exif
    /// pointer, the DNG version, the maker note, and the film style),
    /// the Make and Model, and the note's 8-byte header: 531 bytes not
    /// zero, and no picture, preview, date, name, or serial number.
    #[test]
    fn m11_heads_read_their_film_styles() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/scrubbed-m11-head.DNG");
        let head = std::fs::read(&path).unwrap();
        let entry = M11_HEAD_STYLE_AT - 8;
        assert_eq!(head[entry..entry + 2], LEICA_FILM_STYLE.to_le_bytes());
        assert_eq!(head[M11_HEAD_STYLE_AT], 1);
        let read = CameraStyle::read(&path).unwrap().unwrap();
        assert_eq!(read.style.as_deref(), Some("Standard"));
        for (code, name) in [
            (1, "Standard"),
            (2, "Vivid"),
            (3, "Natural"),
            (4, "Monochrom"),
            (5, "Monochrom High Contrast"),
        ] {
            let mut file = head.clone();
            file[M11_HEAD_STYLE_AT] = code;
            let s = read_bytes(file).unwrap().unwrap();
            assert_eq!(s.maker, Maker::Leica, "{name}");
            assert_eq!(s.style.as_deref(), Some(name), "{name}");
            assert!(s.adaptive.is_empty() && s.base.is_none(), "{name}");
            assert_eq!(s.peripheral_correction, None, "{name}");
            assert!(s.is_fixed(), "{name}");
            assert_eq!(s.group_key(), Some(format!("Leica {name}")), "{name}");
        }
    }

    /// Each film style code by the camera's name for it; a code we have
    /// not seen is named by its number and is no group; a note with no
    /// film style is the maker and no style.
    #[test]
    fn m11_film_styles_by_code() {
        for (code, name) in [
            (1, "Standard"),
            (2, "Vivid"),
            (3, "Natural"),
            (4, "Monochrom"),
            (5, "Monochrom High Contrast"),
        ] {
            let s = m11_style(code);
            assert_eq!(s.style.as_deref(), Some(name));
            assert!(s.is_fixed());
        }
        for code in [0, 6, 255] {
            let s = m11_style(code);
            assert_eq!(s.style, Some(format!("Unknown ({code})")));
            assert!(!s.style_fixed);
            assert_eq!(s.group_key(), None);
        }
        let file = leica_file(&m11_ifd0("LEICA M11"), &[], |at| {
            leica_note(at, &leica_styled(1)[1..])
        });
        let s = read_bytes(file).unwrap().unwrap();
        assert_eq!((s.maker, s.style.as_deref()), (Maker::Leica, None));
        assert_eq!(s.group_key(), None);
    }

    /// The film style is read only from a BYTE entry that holds a byte:
    /// one of another type, even with the same code first, or with a
    /// count of zero, is no style.
    #[test]
    fn an_m11_film_style_of_another_type_or_no_bytes_is_not_read() {
        for entry in [
            (LEICA_FILM_STYLE, SHORT, 2, vec![1, 0, 0, 0]),
            (LEICA_FILM_STYLE, LONG, 1, vec![1, 0, 0, 0]),
            (LEICA_FILM_STYLE, UNDEFINED, 4, vec![1, 0, 0, 0]),
            (LEICA_FILM_STYLE, ASCII, 2, vec![b'1', 0, 0, 0]),
            (LEICA_FILM_STYLE, BYTE, 0, vec![1, 0, 0, 0]),
        ] {
            let file = leica_file(&m11_ifd0("LEICA M11"), &[], |at| {
                leica_note(at, std::slice::from_ref(&entry))
            });
            let s = read_bytes(file).unwrap().unwrap();
            assert_eq!(
                (s.maker, s.style.as_deref()),
                (Maker::Leica, None),
                "{entry:?}"
            );
            assert_eq!(s.group_key(), None, "{entry:?}");
        }
    }

    /// A big-endian file of the M11's layout: its note's IFD is read in
    /// the file's byte order, and a note IFD that says more entries than
    /// the file holds is an error, as in a little-endian one.
    #[test]
    fn a_big_endian_m11_note_is_read_in_its_byte_order() {
        let file = |entries: u16| {
            let ifd0 = |exif_at: u32| {
                [
                    ascii(TAG_MAKE, "Leica Camera AG"),
                    ascii(TAG_MODEL, "LEICA M11"),
                    be_short(TAG_PHOTOMETRIC, PHOTOMETRIC_CFA as u16),
                    (TAG_EXIF_IFD, LONG, 1, exif_at.to_be_bytes().to_vec()),
                    (TAG_DNG_VERSION, BYTE, 4, vec![1, 4, 0, 0]),
                ]
            };
            let exif_at = 8 + ifd_bytes_in(8, &ifd0(0), true).len();
            let ifd0 = ifd0(exif_at as u32);
            let note_at = exif_at + 2 + 12 + 4;
            let mut note = LEICA_NOTE_HEAD.to_vec();
            note.extend(ifd_bytes_in(
                note_at + 8,
                &[(LEICA_FILM_STYLE, BYTE, 4, vec![3, 0, 0, 0])],
                true,
            ));
            note[8..10].copy_from_slice(&entries.to_be_bytes());
            let exif = [(TAG_MAKER_NOTE, UNDEFINED, note.len() as u32, note)];
            let mut out = b"MM\0*".to_vec();
            out.extend_from_slice(&8u32.to_be_bytes());
            out.extend(ifd_bytes_in(8, &ifd0, true));
            assert_eq!(out.len(), exif_at);
            out.extend(ifd_bytes_in(exif_at, &exif, true));
            out
        };
        let s = read_bytes(file(1)).unwrap().unwrap();
        assert_eq!(s.style.as_deref(), Some("Natural"));
        assert!(s.is_fixed());
        let err = read_bytes(file(5000)).unwrap_err().to_string();
        assert!(err.contains("maker note"), "{err}");
    }

    /// The Exif Contrast and Saturation an M11 writes when either is
    /// moved off zero (Soft or Hard, Low or High) leave the frame in
    /// its style's group, as other makers' fixed steps do.
    #[test]
    fn m11_contrast_and_saturation_leave_the_style_its_group() {
        let contrast = |v: u16| shorts(0xa408, &[v]);
        let saturation = |v: u16| shorts(0xa409, &[v]);
        for exif in [
            vec![contrast(0), saturation(0)],
            vec![contrast(1), saturation(0)],
            vec![contrast(2), saturation(0)],
            vec![contrast(0), saturation(1)],
            vec![contrast(0), saturation(2)],
        ] {
            let file = leica_file(&m11_ifd0("LEICA M11"), &exif, |at| {
                leica_note(at, &leica_styled(1))
            });
            let s = read_bytes(file).unwrap().unwrap();
            assert_eq!(s.group_key().as_deref(), Some("Leica Standard"), "{exif:?}");
            assert!(s.is_fixed(), "{exif:?}");
        }
    }

    /// Where the note's layout is not known to be the M11's, the file is
    /// the maker and no style: another body, another header, no note,
    /// and a DNG that is not the camera's own (no DNG version, a first
    /// IFD that is not the mosaic, the raw it was made from named, or
    /// private data, as a merge of ours carries).
    #[test]
    fn a_leica_note_of_another_layout_is_not_read() {
        let bare = |file: Vec<u8>| {
            let s = read_bytes(file).unwrap().unwrap();
            assert_eq!((s.maker, s.style.as_deref()), (Maker::Leica, None));
            assert_eq!(s.group_key(), None);
        };
        let styled = |at| leica_note(at, &leica_styled(2));
        for model in [
            "LEICA M10",
            "LEICA M11-P",
            "LEICA Q3",
            "LEICA M11 Monochrom",
            "",
        ] {
            bare(leica_file(&m11_ifd0(model), &[], styled));
        }
        bare(leica_file(&m11_ifd0("LEICA M11"), &[], |at| {
            let mut note = styled(at);
            note[7] = 0xff;
            note
        }));
        bare(leica_file(&m11_ifd0("LEICA M11"), &[], |_| {
            b"LEICA".to_vec()
        }));
        let mut no_note = b"II*\0".to_vec();
        no_note.extend_from_slice(&8u32.to_le_bytes());
        let mut entries = m11_ifd0("LEICA M11");
        entries.push(ascii(TAG_MAKE, "Leica Camera AG"));
        no_note.extend(ifd_bytes(8, &entries));
        bare(no_note);

        let without = |tag: u16| -> Vec<_> {
            m11_ifd0("LEICA M11")
                .into_iter()
                .filter(|e| e.0 != tag)
                .collect()
        };
        bare(leica_file(&without(TAG_DNG_VERSION), &[], styled));
        bare(leica_file(&without(TAG_PHOTOMETRIC), &[], styled));
        let linear = [
            without(TAG_PHOTOMETRIC),
            vec![shorts(TAG_PHOTOMETRIC, &[34892])],
        ]
        .concat();
        bare(leica_file(&linear, &[], styled));
        for more in [
            ascii(TAG_ORIGINAL_RAW_FILE_NAME, "X.DNG"),
            (TAG_DNG_PRIVATE_DATA, BYTE, 6, b"greyc\0".to_vec()),
        ] {
            let ifd0 = [m11_ifd0("LEICA M11"), vec![more]].concat();
            bare(leica_file(&ifd0, &[], styled));
        }
    }

    /// A damaged M11 note is an error, never a panic: an IFD that says
    /// more entries than any holds, and every cut of a whole file short.
    #[test]
    fn a_damaged_m11_note_is_an_error() {
        let file = leica_file(&m11_ifd0("LEICA M11"), &[], |at| {
            let mut note = leica_note(at, &leica_styled(1));
            note[8..10].copy_from_slice(&5000u16.to_le_bytes());
            note
        });
        let err = read_bytes(file).unwrap_err().to_string();
        assert!(err.contains("maker note"), "{err}");

        let whole = leica_file(&m11_ifd0("LEICA M11"), &[], |at| {
            leica_note(at, &leica_styled(4))
        });
        let fixed = read_bytes(whole.clone()).unwrap().unwrap();
        assert_eq!(fixed.style.as_deref(), Some("Monochrom"));
        for len in 0..whole.len() {
            // Ok or an error; a cut that leaves the film style's entry
            // whole reads it.
            if let Ok(Some(s)) = read_bytes(whole[..len].to_vec()) {
                assert!(s.style.is_none() || s == fixed, "cut at {len}: {s:?}");
            }
        }
    }

    /// A Hasselblad raw as a 3FR is laid out where the style is: IFD0
    /// with the Make (and `more`), an Exif IFD with `exif` and a maker
    /// note of the camera's own IFD shape that is never read.
    fn hasselblad_file(
        more: &[(u16, u16, u32, Vec<u8>)],
        exif: &[(u16, u16, u32, Vec<u8>)],
    ) -> Vec<u8> {
        hasselblad_file_with(more, exif, [&[1u8, 0][..], &[0xee; 16]].concat())
    }

    /// [`hasselblad_file`] with the maker note `note`.
    fn hasselblad_file_with(
        more: &[(u16, u16, u32, Vec<u8>)],
        exif: &[(u16, u16, u32, Vec<u8>)],
        note: Vec<u8>,
    ) -> Vec<u8> {
        let ifd0 = |at: u32| {
            let mut entries = vec![ascii(TAG_MAKE, "Hasselblad"), long(TAG_EXIF_IFD, at)];
            entries.extend_from_slice(more);
            ifd_bytes(8, &entries)
        };
        let exif_at = 8 + ifd0(0).len();
        let mut entries = exif.to_vec();
        entries.push((TAG_MAKER_NOTE, UNDEFINED, note.len() as u32, note));
        let mut out = b"II*\0".to_vec();
        out.extend_from_slice(&8u32.to_le_bytes());
        out.extend(ifd0(exif_at as u32));
        out.extend(ifd_bytes(exif_at, &entries));
        out
    }

    /// A Hasselblad 3FR names no style: its one rendering is fixed,
    /// with nothing adaptive, where its JPEG is sRGB, and its group is
    /// the maker alone, "Hasselblad". Any other color space, or none
    /// said, is no group; a DNG's is its converter's rendering, no
    /// group either.
    #[test]
    fn a_hasselblad_raw_is_of_one_rendering_in_srgb() {
        let space = |v: u16| (TAG_COLOR_SPACE, SHORT, 1, v.to_le_bytes().to_vec());
        let s = read_bytes(hasselblad_file(&[], &[space(1)]))
            .unwrap()
            .unwrap();
        assert_eq!(s.maker, Maker::Hasselblad);
        assert_eq!(s.style, None);
        assert!(s.style_fixed && s.adaptive.is_empty() && s.base.is_none());
        assert_eq!(s.peripheral_correction, None);
        assert_eq!(s.group_key().as_deref(), Some("Hasselblad"));
        assert!(s.is_fixed());
        for exif in [vec![space(0xffff)], vec![space(2)], vec![]] {
            let s = read_bytes(hasselblad_file(&[], &exif)).unwrap().unwrap();
            assert_eq!(
                (s.maker, s.style.as_deref(), s.style_fixed),
                (Maker::Hasselblad, None, false),
                "{exif:?}"
            );
            assert_eq!(s.group_key(), None);
        }
        // Not one of Hasselblad's own bodies, so read as no maker: a
        // DNG, and a Sony-made body's ARW, by Sony's private data in
        // IFD0 or by Sony's maker note, each alone and both.
        let dng = (TAG_DNG_VERSION, 1, 4, vec![1, 4, 0, 0]);
        let sr2 = (
            TAG_DNG_PRIVATE_DATA,
            LONG,
            1,
            4096u32.to_le_bytes().to_vec(),
        );
        let sony = || [&b"SONY DSC \0\0\0"[..], &[0; 14]].concat();
        for (more, note) in [
            (vec![dng], None),
            (vec![sr2.clone()], None),
            (vec![], Some(sony())),
            (vec![sr2], Some(sony())),
        ] {
            let bytes = match note {
                Some(note) => hasselblad_file_with(&more, &[space(1)], note),
                None => hasselblad_file(&more, &[space(1)]),
            };
            assert_eq!(read_bytes(bytes).unwrap(), None, "{more:?}");
        }
        // No Exif IFD at all.
        let bare = {
            let mut out = b"II*\0".to_vec();
            out.extend_from_slice(&8u32.to_le_bytes());
            out.extend(ifd_bytes(8, &[ascii(TAG_MAKE, "Hasselblad")]));
            out
        };
        let s = read_bytes(bare).unwrap().unwrap();
        assert_eq!((s.maker, s.style.as_deref()), (Maker::Hasselblad, None));
        assert_eq!(s.group_key(), None);
    }

    const ASCII: u16 = 2;

    fn ascii(tag: u16, text: &str) -> (u16, u16, u32, Vec<u8>) {
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0);
        (tag, ASCII, bytes.len() as u32, bytes)
    }

    fn long(tag: u16, v: u32) -> (u16, u16, u32, Vec<u8>) {
        (tag, LONG, 1, v.to_le_bytes().to_vec())
    }

    /// A little-endian TIFF raw: IFD0 with the Make and a pointer to an
    /// Exif IFD that holds one maker note, `note(at)` built for its
    /// place `at` in the file.
    fn raw_file(make: &str, note: impl Fn(usize) -> Vec<u8>) -> Vec<u8> {
        raw_file_with(make, &[], note)
    }

    /// [`raw_file`] with more entries in IFD0.
    fn raw_file_with(
        make: &str,
        more: &[(u16, u16, u32, Vec<u8>)],
        note: impl Fn(usize) -> Vec<u8>,
    ) -> Vec<u8> {
        let ifd0 = |exif: u32| {
            let mut entries = vec![ascii(TAG_MAKE, make), long(TAG_EXIF_IFD, exif)];
            entries.extend_from_slice(more);
            ifd_bytes(8, &entries)
        };
        let exif_at = 8 + ifd0(0).len();
        let note = note(exif_at + 2 + 12 + 4);
        let mut out = b"II*\0".to_vec();
        out.extend_from_slice(&8u32.to_le_bytes());
        out.extend(ifd0(exif_at as u32));
        out.extend(ifd_bytes(
            exif_at,
            &[(TAG_MAKER_NOTE, UNDEFINED, note.len() as u32, note)],
        ));
        out
    }

    fn read_bytes(bytes: Vec<u8>) -> Result<Option<CameraStyle>> {
        read_stream(Cursor::new(bytes))
    }

    /// A Picture Control record of `version` with a name, a base, and
    /// contrast and saturation bytes, every other adjustment at 0x80.
    fn picture_control(version: &str, name: &str, base: &str, contrast: u8, sat: u8) -> Vec<u8> {
        let (name_at, base_at, c_at, s_at, len) = match &version[..2] {
            "01" => (4, 24, 51, 53, 58),
            "02" => (4, 24, 55, 59, 68),
            _ => (8, 28, 63, 67, 76),
        };
        let mut pc = vec![0x80u8; len];
        pc[..4].copy_from_slice(version.as_bytes());
        if version.starts_with("03") {
            pc[4..8].copy_from_slice(version.as_bytes());
        }
        for (at, text) in [(name_at, name), (base_at, base)] {
            pc[at..at + 20].fill(0);
            pc[at..at + text.len()].copy_from_slice(text.as_bytes());
        }
        pc[c_at] = contrast;
        pc[s_at] = sat;
        pc
    }

    /// A NEF with a Nikon maker note, its TIFF big-endian as the
    /// cameras write it, holding the tags given (values big-endian).
    fn nef(entries: &[(u16, u16, u32, Vec<u8>)]) -> Vec<u8> {
        let entries = entries.to_vec();
        raw_file("NIKON CORPORATION", move |_| {
            let mut note = b"Nikon\0\x02\x10\0\0MM\0*".to_vec();
            note.extend_from_slice(&8u32.to_be_bytes());
            note.extend(ifd_bytes_in(8, &entries, true));
            note
        })
    }

    fn be_short(tag: u16, v: u16) -> (u16, u16, u32, Vec<u8>) {
        (tag, SHORT, 1, v.to_be_bytes().to_vec())
    }

    fn nikon(pc: Option<Vec<u8>>, adl: Option<u16>, vignette: Option<u16>) -> CameraStyle {
        let mut entries = Vec::new();
        if let Some(pc) = pc {
            entries.push((NIKON_PICTURE_CONTROL, UNDEFINED, pc.len() as u32, pc));
        }
        if let Some(v) = adl {
            entries.push(be_short(NIKON_ACTIVE_D_LIGHTING, v));
        }
        if let Some(v) = vignette {
            entries.push(be_short(NIKON_VIGNETTE_CONTROL, v));
        }
        read_bytes(nef(&entries)).unwrap().unwrap()
    }

    #[test]
    fn nikon_picture_control_in_its_three_layouts() {
        for version in ["0100", "0200", "0310"] {
            let pc = picture_control(version, "NEUTRAL", "NEUTRAL", 0x80, 0x80);
            assert_eq!(
                nikon_picture_control(&pc),
                Some(PictureControl {
                    name: "NEUTRAL".into(),
                    base: "NEUTRAL".into(),
                    auto_adjust: Some(false),
                }),
                "{version}"
            );
            for (contrast, sat) in [(0x00, 0x80), (0x80, 0x00)] {
                let auto = picture_control(version, "STANDARD", "STANDARD", contrast, sat);
                assert_eq!(
                    nikon_picture_control(&auto).unwrap().auto_adjust,
                    Some(true)
                );
            }
            // A custom curve (0x01) and n/a (0xff) are not Auto.
            let user = picture_control(version, "STANDARD", "STANDARD", 0x01, 0xff);
            assert_eq!(
                nikon_picture_control(&user).unwrap().auto_adjust,
                Some(false)
            );
        }
        let mut short = picture_control("0310", "FLAT", "FLAT", 0x80, 0x80);
        short.truncate(60);
        assert_eq!(nikon_picture_control(&short).unwrap().auto_adjust, None);
        assert_eq!(nikon_picture_control(b"0400STANDARD"), None);
        assert_eq!(nikon_picture_control(b"01"), None);
    }

    #[test]
    fn nikon_neutral_with_adl_off_is_fixed() {
        let s = nikon(
            Some(picture_control("0310", "NEUTRAL", "NEUTRAL", 0x80, 0x80)),
            Some(0),
            Some(3),
        );
        assert_eq!(s.maker, Maker::Nikon);
        assert_eq!(s.style.as_deref(), Some("Neutral"));
        assert_eq!(s.base, None);
        assert_eq!(
            s.adaptive,
            vec![
                Adaptive::known("Active D-Lighting", false),
                Adaptive::known("Auto Contrast or Saturation", false),
                Adaptive::known("Scene Mode", false).replacing(),
                Adaptive::known("Auto, Scene or Effects Program", false).replacing(),
            ]
        );
        assert_eq!(s.peripheral_correction, Some(true));
        assert!(s.is_fixed());
        assert_eq!(s.group_key().as_deref(), Some("Nikon Neutral"));
    }

    #[test]
    fn nikon_scene_and_auto_programs_take_the_frame_out_of_its_group() {
        let pc = picture_control("0310", "NEUTRAL", "NEUTRAL", 0x80, 0x80);
        let with = |tag: u16, text: &str| {
            let mut entries = vec![
                (
                    NIKON_PICTURE_CONTROL,
                    UNDEFINED,
                    pc.len() as u32,
                    pc.clone(),
                ),
                be_short(NIKON_ACTIVE_D_LIGHTING, 0),
            ];
            let mut bytes = text.as_bytes().to_vec();
            bytes.push(0);
            entries.push((tag, ASCII, bytes.len() as u32, bytes));
            read_bytes(nef(&entries)).unwrap().unwrap()
        };
        for (tag, index) in [(NIKON_SCENE_MODE, 2), (NIKON_VARI_PROGRAM, 3)] {
            // Spaces only, as the cameras write it on P, A, S and M.
            let off = with(tag, "                ");
            assert!(!off.adaptive[index].on, "{tag:#x}");
            assert!(off.is_fixed(), "{tag:#x}");
            let on = with(tag, "PORTRAIT");
            assert_eq!(on.adaptive[index].kind, AdaptiveKind::Replaces);
            assert!(on.adaptive[index].on && on.adaptive[index].known);
            assert_eq!(on.group_key(), None, "{tag:#x}");
        }
    }

    #[test]
    fn a_type_one_nikon_note_is_a_maker_with_no_style() {
        let bytes = raw_file("NIKON", |_| {
            let mut note = b"Nikon\0\x01\0".to_vec();
            note.extend(ifd_bytes(8, &[short(0x0002, 1)]));
            note.resize(40, 0);
            note
        });
        assert_eq!(
            read_bytes(bytes).unwrap(),
            Some(CameraStyle::bare(Maker::Nikon))
        );
    }

    /// A NEF whose Nikon note holds `entries`, the note's TIFF in
    /// big-endian when `big` and little-endian when not, its values
    /// written as given; the file around it is little-endian.
    fn nef_in(entries: &[(u16, u16, u32, Vec<u8>)], big: bool) -> Vec<u8> {
        let entries = entries.to_vec();
        raw_file("NIKON CORPORATION", move |_| {
            let mut note = b"Nikon\0\x02\x10\0\0".to_vec();
            if big {
                note.extend_from_slice(b"MM\0*");
                note.extend_from_slice(&8u32.to_be_bytes());
            } else {
                note.extend_from_slice(b"II*\0");
                note.extend_from_slice(&8u32.to_le_bytes());
            }
            note.extend(ifd_bytes_in(8, &entries, big));
            note
        })
    }

    /// A World Time record: the zone in minutes in the given byte
    /// order, the daylight saving byte, and a date format of 0.
    pub(crate) fn world_time(zone: i16, daylight: u8, big: bool) -> Vec<u8> {
        let mut record = if big {
            zone.to_be_bytes().to_vec()
        } else {
            zone.to_le_bytes().to_vec()
        };
        record.extend([daylight, 0]);
        record
    }

    /// A NEF whose note carries `record` as its World Time, UNDEFINED
    /// as the cameras write it, or no World Time for `None`, beside
    /// one other tag.
    pub(crate) fn nef_with_world_time(record: Option<Vec<u8>>, big: bool) -> Vec<u8> {
        let off = if big {
            0u16.to_be_bytes()
        } else {
            0u16.to_le_bytes()
        };
        let mut entries = vec![(NIKON_ACTIVE_D_LIGHTING, SHORT, 1, off.to_vec())];
        if let Some(r) = record {
            entries.push((NIKON_WORLD_TIME, UNDEFINED, r.len() as u32, r));
        }
        nef_in(&entries, big)
    }

    fn zone_of(bytes: Vec<u8>) -> Option<i32> {
        nikon_zone_stream(Cursor::new(bytes)).unwrap()
    }

    #[test]
    fn nikon_world_time_is_the_zone_and_its_daylight_hour() {
        for big in [false, true] {
            let e = if big { Endian::Big } else { Endian::Little };
            let wt = |zone, dst| nikon_world_time(&world_time(zone, dst, big), e);
            assert_eq!(wt(-480, 0), Some(-480), "UTC-8, big {big}");
            assert_eq!(wt(-480, 1), Some(-420), "UTC-8 in summer, big {big}");
            assert_eq!(wt(330, 0), Some(330), "+05:30, big {big}");
            assert_eq!(wt(345, 0), Some(345), "+05:45, big {big}");
            assert_eq!(wt(840, 0), Some(840), "+14:00, big {big}");
            assert_eq!(wt(-720, 0), Some(-720), "-12:00, big {big}");
            assert_eq!(wt(0, 0), Some(0), "UTC, big {big}");
        }
    }

    #[test]
    fn a_world_time_no_place_keeps_is_no_zone() {
        let e = Endian::Little;
        let wt = |zone, dst| nikon_world_time(&world_time(zone, dst, false), e);
        // Past the ends, the daylight hour included.
        assert_eq!(wt(840, 1), None, "+15:00");
        assert_eq!(wt(-780, 0), None, "-13:00");
        assert_eq!(wt(900, 0), None);
        // Not a quarter hour.
        assert_eq!(wt(-481, 0), None);
        assert_eq!(wt(7, 0), None);
        // A daylight byte that is neither off nor on.
        assert_eq!(wt(-480, 2), None);
        assert_eq!(wt(-480, 0xff), None);
        assert_eq!(wt(i16::MIN, 0), None);
        assert_eq!(wt(i16::MAX, 1), None);
        // Truncated: the zone's word with no daylight byte, half a
        // word, nothing.
        assert_eq!(nikon_world_time(&[0x20, 0xfe], e), None);
        assert_eq!(nikon_world_time(&[0x20], e), None);
        assert_eq!(nikon_world_time(&[], e), None);
        // Three bytes are enough: the date format is not read.
        assert_eq!(nikon_world_time(&[0x20, 0xfe, 1], e), Some(-420));
    }

    #[test]
    fn a_nefs_note_says_its_zone_in_either_byte_order() {
        for big in [false, true] {
            let nef = |zone, dst| nef_with_world_time(Some(world_time(zone, dst, big)), big);
            assert_eq!(zone_of(nef(-480, 0)), Some(-480), "big {big}");
            assert_eq!(zone_of(nef(-480, 1)), Some(-420), "big {big}");
            assert_eq!(zone_of(nef(330, 0)), Some(330), "big {big}");
            assert_eq!(zone_of(nef(840, 0)), Some(840), "big {big}");
            assert_eq!(zone_of(nef(-720, 0)), Some(-720), "big {big}");
            assert_eq!(zone_of(nef(900, 0)), None, "big {big}");
            assert_eq!(zone_of(nef_with_world_time(None, big)), None);
        }
    }

    #[test]
    fn a_world_time_read_in_the_other_byte_order_is_not_believed() {
        // -480 written little-endian in a big-endian note reads as
        // 0x20fe, 8446 minutes: no zone, not a wrong one.
        let nef = nef_with_world_time(Some(world_time(-480, 0, false)), true);
        assert_eq!(zone_of(nef), None);
    }

    #[test]
    fn a_world_time_of_another_type_or_too_short_is_no_zone() {
        let record = world_time(-480, 0, true);
        let short = nef_in(&[(NIKON_WORLD_TIME, SHORT, 2, record.clone())], true);
        assert_eq!(zone_of(short), None);
        let two = nef_in(
            &[(NIKON_WORLD_TIME, UNDEFINED, 2, record[..2].to_vec())],
            true,
        );
        assert_eq!(zone_of(two), None);
    }

    #[test]
    fn only_a_nikons_note_is_read_for_a_zone() {
        let entries = [(NIKON_WORLD_TIME, UNDEFINED, 4, world_time(-480, 0, true))];
        let other = raw_file("SONY", |_| {
            let mut note = b"Nikon\0\x02\x10\0\0MM\0*".to_vec();
            note.extend_from_slice(&8u32.to_be_bytes());
            note.extend(ifd_bytes_in(8, &entries, true));
            note
        });
        assert_eq!(zone_of(other), None);
        // A type 1 note has no TIFF header and is not read.
        let type_one = raw_file("NIKON", |_| {
            let mut note = b"Nikon\0\x01\0".to_vec();
            let record = world_time(-480, 0, false);
            note.extend(ifd_bytes(8, &[(NIKON_WORLD_TIME, UNDEFINED, 4, record)]));
            note.resize(40, 0);
            note
        });
        assert_eq!(zone_of(type_one), None);
        assert_eq!(zone_of(b"not a raw at all".to_vec()), None);
    }

    #[test]
    fn a_truncated_nef_never_says_a_wrong_zone_nor_panics() {
        let whole = nef_with_world_time(Some(world_time(-480, 1, true)), true);
        assert_eq!(zone_of(whole.clone()), Some(-420));
        let mut refused = 0;
        for len in 0..whole.len() {
            match nikon_zone_stream(Cursor::new(whole[..len].to_vec())) {
                // Only the IFD's next pointer, never read, is cut.
                Ok(Some(zone)) => {
                    assert_eq!(zone, -420, "cut at {len}");
                    assert!(len + 4 >= whole.len(), "cut at {len}");
                }
                Ok(None) | Err(_) => refused += 1,
            }
        }
        assert!(refused >= whole.len() - 4);
    }

    #[test]
    fn nikon_auto_and_what_is_built_on_it_are_not_fixed() {
        let auto = nikon(
            Some(picture_control("0200", "AUTO", "AUTO", 0xff, 0xff)),
            Some(0),
            Some(0),
        );
        assert_eq!(auto.style.as_deref(), Some("Auto"));
        assert_eq!(auto.group_key(), None);
        assert!(!auto.is_fixed());
        assert_eq!(auto.peripheral_correction, Some(false));

        let custom = nikon(
            Some(picture_control("0300", "MY-LOOK", "AUTO", 0x80, 0x80)),
            Some(0),
            None,
        );
        assert_eq!(custom.style.as_deref(), Some("MY-LOOK"));
        assert_eq!(custom.base.as_deref(), Some("Auto"));
        assert!(!custom.is_fixed());
        assert_eq!(custom.peripheral_correction, None);

        let vivid = nikon(
            Some(picture_control("0300", "VIVID-KR", "VIVID", 0x80, 0x8c)),
            Some(0),
            None,
        );
        assert_eq!(vivid.base.as_deref(), Some("Vivid"));
        assert!(vivid.is_fixed());
        assert_eq!(vivid.group_key().as_deref(), Some("Nikon VIVID-KR"));

        let unbased = nikon(
            Some(picture_control("0100", "MINE", "", 0x80, 0x80)),
            Some(0),
            None,
        );
        assert!(!unbased.is_fixed());
    }

    #[test]
    fn nikon_adaptive_settings_on_or_unnamed_are_not_fixed() {
        let pc = || Some(picture_control("0310", "STANDARD", "STANDARD", 0x80, 0x80));
        for (adl, expected) in [
            (Some(1), Adaptive::known("Active D-Lighting", true)),
            (Some(3), Adaptive::known("Active D-Lighting", true)),
            (Some(7), Adaptive::known("Active D-Lighting", true)),
            (Some(65535), Adaptive::known("Active D-Lighting", true)),
            (Some(2), Adaptive::unknown("Active D-Lighting")),
            (None, Adaptive::unknown("Active D-Lighting")),
        ] {
            let s = nikon(pc(), adl, Some(3));
            assert_eq!(s.adaptive[0], expected, "{adl:?}");
            assert!(!s.is_fixed(), "{adl:?}");
            // A tone setting on keeps the group; one not known does not.
            let group = expected.known.then_some("Nikon Standard");
            assert_eq!(s.group_key().as_deref(), group, "{adl:?}");
        }
        let auto_contrast = nikon(
            Some(picture_control("0310", "STANDARD", "STANDARD", 0x00, 0x80)),
            Some(0),
            None,
        );
        assert_eq!(
            auto_contrast.adaptive[1],
            Adaptive::known("Auto Contrast or Saturation", true)
        );
        assert!(!auto_contrast.is_fixed());
        // No Picture Control at all: no style, the adjustment not known.
        let none = nikon(None, Some(0), None);
        assert_eq!(none.style, None);
        assert_eq!(
            none.adaptive[1],
            Adaptive::unknown("Auto Contrast or Saturation")
        );
    }

    #[test]
    fn a_dng_keeps_its_maker_and_has_no_style() {
        let note = |_| {
            let pc = picture_control("0310", "NEUTRAL", "NEUTRAL", 0x80, 0x80);
            let mut note = b"Nikon\0\x02\x10\0\0MM\0*".to_vec();
            note.extend_from_slice(&8u32.to_be_bytes());
            note.extend(ifd_bytes_in(
                8,
                &[
                    (NIKON_PICTURE_CONTROL, UNDEFINED, pc.len() as u32, pc),
                    be_short(NIKON_ACTIVE_D_LIGHTING, 0),
                ],
                true,
            ));
            note
        };
        let nef = read_bytes(raw_file("NIKON CORPORATION", note))
            .unwrap()
            .unwrap();
        assert!(nef.is_fixed());
        let dng = raw_file_with(
            "NIKON CORPORATION",
            &[(TAG_DNG_VERSION, 1, 4, vec![1, 6, 0, 0])],
            note,
        );
        assert_eq!(
            read_bytes(dng).unwrap(),
            Some(CameraStyle::bare(Maker::Nikon))
        );
    }

    #[test]
    fn nikon_without_its_note_header_is_bare() {
        let bytes = raw_file("NIKON CORPORATION", |_| {
            b"Olympus\0\0\0\0\0\0\0\0\0\0\0".to_vec()
        });
        assert_eq!(
            read_bytes(bytes).unwrap(),
            Some(CameraStyle::bare(Maker::Nikon))
        );
        let no_exif = tiff(&[ascii(TAG_MAKE, "NIKON CORPORATION")]);
        assert_eq!(
            read_bytes(no_exif).unwrap(),
            Some(CameraStyle::bare(Maker::Nikon))
        );
    }

    /// An ARW: a bare little-endian IFD for the note, offsets from the
    /// file's start.
    fn arw(entries: &[(u16, u16, u32, Vec<u8>)]) -> CameraStyle {
        let entries = entries.to_vec();
        read_bytes(raw_file("SONY", move |at| ifd_bytes(at, &entries)))
            .unwrap()
            .unwrap()
    }

    fn sony_base() -> Vec<(u16, u16, u32, Vec<u8>)> {
        vec![
            ascii(SONY_CREATIVE_STYLE, "Neutral"),
            long(SONY_DYNAMIC_RANGE_OPTIMIZER, 0),
            long(SONY_AUTO_HDR, 0),
            long(SONY_SCENE_MODE, 0),
            short(SONY_INTELLIGENT_AUTO, 0),
            short(SONY_PICTURE_EFFECT, 0),
            long(SONY_VIGNETTING_CORRECTION, 2),
        ]
    }

    fn sony_with(tag: u16, entry: Option<(u16, u16, u32, Vec<u8>)>) -> CameraStyle {
        let mut entries: Vec<_> = sony_base().into_iter().filter(|e| e.0 != tag).collect();
        entries.extend(entry);
        arw(&entries)
    }

    #[test]
    fn sony_neutral_with_dro_off_is_fixed() {
        let s = arw(&sony_base());
        assert_eq!(s.maker, Maker::Sony);
        assert_eq!(s.style.as_deref(), Some("Neutral"));
        assert_eq!(
            s.adaptive,
            vec![
                Adaptive::known("Dynamic Range Optimizer", false),
                Adaptive::known("Auto HDR", false).replacing(),
                Adaptive::known("Scene Mode", false).replacing(),
                Adaptive::known("Intelligent Auto", false).replacing(),
                Adaptive::known("Picture Effect", false).replacing(),
            ]
        );
        assert_eq!(s.peripheral_correction, Some(true));
        assert!(s.is_fixed());
        assert_eq!(s.group_key().as_deref(), Some("Sony Neutral"));
        // The bodies without Auto HDR, a scene mode tag, Intelligent
        // Auto or Picture Effect write none of them.
        let older: Vec<_> = sony_base()
            .into_iter()
            .filter(|e| [SONY_CREATIVE_STYLE, SONY_DYNAMIC_RANGE_OPTIMIZER].contains(&e.0))
            .collect();
        let older = arw(&older);
        assert!(older.is_fixed());
        assert_eq!(older.peripheral_correction, None);
    }

    #[test]
    fn sony_dro_and_the_auto_modes_are_adaptive() {
        for (v, expected) in [
            (Some(3), Adaptive::known("Dynamic Range Optimizer", true)),
            (Some(1), Adaptive::known("Dynamic Range Optimizer", true)),
            (Some(20), Adaptive::known("Dynamic Range Optimizer", true)),
            (Some(4), Adaptive::unknown("Dynamic Range Optimizer")),
            (None, Adaptive::unknown("Dynamic Range Optimizer")),
        ] {
            let s = sony_with(
                SONY_DYNAMIC_RANGE_OPTIMIZER,
                v.map(|v| long(SONY_DYNAMIC_RANGE_OPTIMIZER, v)),
            );
            assert_eq!(s.adaptive[0], expected, "{v:?}");
            assert!(!s.is_fixed(), "{v:?}");
            // DRO bends the tone and keeps the frame in Neutral's group,
            // where it can fill a group short of fixed frames; a DRO
            // not known does not.
            let group = expected.known.then_some("Sony Neutral");
            assert_eq!(s.group_key().as_deref(), group, "{v:?}");
        }
        // Each of these renders in place of the style: of no group.
        for (tag, entry, index) in [
            (SONY_AUTO_HDR, long(SONY_AUTO_HDR, 0x0001_0012), 1),
            (SONY_SCENE_MODE, long(SONY_SCENE_MODE, 16), 2),
            (SONY_SCENE_MODE, long(SONY_SCENE_MODE, 24), 2),
            (SONY_INTELLIGENT_AUTO, short(SONY_INTELLIGENT_AUTO, 1), 3),
            (SONY_PICTURE_EFFECT, short(SONY_PICTURE_EFFECT, 1), 4),
        ] {
            let s = sony_with(tag, Some(entry));
            assert!(s.adaptive[index].on, "{tag:#x}");
            assert!(s.adaptive[index].known, "{tag:#x}");
            assert_eq!(s.adaptive[index].kind, AdaptiveKind::Replaces);
            assert!(!s.is_fixed(), "{tag:#x}");
            assert_eq!(s.group_key(), None, "{tag:#x}");
        }
        for (tag, entry, index) in [
            (SONY_SCENE_MODE, long(SONY_SCENE_MODE, 0xffff), 2),
            (SONY_PICTURE_EFFECT, short(SONY_PICTURE_EFFECT, 11), 4),
        ] {
            let s = sony_with(tag, Some(entry));
            assert!(!s.adaptive[index].known, "{tag:#x}");
            assert!(!s.is_fixed(), "{tag:#x}");
            assert_eq!(s.group_key(), None, "{tag:#x}");
        }
        // SLT's Continuous Priority AE leaves the style alone.
        assert!(sony_with(SONY_SCENE_MODE, Some(long(SONY_SCENE_MODE, 21))).is_fixed());
    }

    #[test]
    fn sony_style_names_follow_exiv2() {
        let named =
            |code: &str| sony_with(SONY_CREATIVE_STYLE, Some(ascii(SONY_CREATIVE_STYLE, code)));
        let bw = named("BW");
        assert_eq!(bw.style.as_deref(), Some("Black and White"));
        assert!(bw.is_fixed());
        let unknown = named("XX");
        assert_eq!(unknown.style.as_deref(), Some("Unknown (XX)"));
        assert_eq!(unknown.group_key(), None);
        assert_eq!(named("None").style, None);
        assert_eq!(sony_with(SONY_CREATIVE_STYLE, None).style, None);
    }

    #[test]
    fn sony_note_with_its_header_is_read() {
        let bytes = raw_file("SONY", |at| {
            let mut note = b"SONY DSC \0\0\0".to_vec();
            note.extend(ifd_bytes(at + 12, &sony_base()));
            note
        });
        let s = read_bytes(bytes).unwrap().unwrap();
        assert_eq!(s.group_key().as_deref(), Some("Sony Neutral"));
    }

    /// An RW2: IFD0 with the Make and the camera's JPEG, whose EXIF
    /// holds the Panasonic maker note with these tags.
    fn rw2(entries: &[(u16, u16, u32, Vec<u8>)]) -> CameraStyle {
        read_bytes(rw2_bytes(entries)).unwrap().unwrap()
    }

    /// The bytes of [`rw2`]'s file.
    fn rw2_bytes(entries: &[(u16, u16, u32, Vec<u8>)]) -> Vec<u8> {
        let entries = entries.to_vec();
        let exif = raw_file("Panasonic", move |at| {
            let mut note = b"Panasonic\0\0\0".to_vec();
            note.extend(ifd_bytes(at + 12, &entries));
            note
        });
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend(exif);
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
        jpeg.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
        jpeg.extend(app1);
        jpeg.extend_from_slice(&[0xff, 0xda, 0x00, 0x02]);
        let mut out = b"IIU\0".to_vec();
        out.extend_from_slice(&8u32.to_le_bytes());
        out.extend(ifd_bytes(
            8,
            &[
                (PANASONIC_JPG_FROM_RAW, UNDEFINED, jpeg.len() as u32, jpeg),
                ascii(TAG_MAKE, "Panasonic"),
            ],
        ));
        out
    }

    fn panasonic_base() -> Vec<(u16, u16, u32, Vec<u8>)> {
        vec![
            short(PANASONIC_SHOOTING_MODE, 11),
            short(PANASONIC_INTELLIGENT_D_RANGE, 0),
            short(PANASONIC_PHOTO_STYLE, 3),
            short(PANASONIC_SHADING_COMPENSATION, 1),
            short(PANASONIC_HDR, 0),
        ]
    }

    fn panasonic_with(tag: u16, entry: Option<(u16, u16, u32, Vec<u8>)>) -> CameraStyle {
        let mut entries: Vec<_> = panasonic_base()
            .into_iter()
            .filter(|e| e.0 != tag)
            .collect();
        entries.extend(entry);
        rw2(&entries)
    }

    #[test]
    fn panasonic_natural_with_idr_off_is_fixed() {
        let s = rw2(&panasonic_base());
        assert_eq!(s.maker, Maker::Panasonic);
        assert_eq!(s.style.as_deref(), Some("Natural"));
        assert_eq!(
            s.adaptive,
            vec![
                Adaptive::known("Intelligent D-Range", false),
                Adaptive::known("HDR", false).replacing(),
                Adaptive::known("Scene or Intelligent Auto Mode", false).replacing(),
                Adaptive::known("Filter Settings", false).replacing(),
            ]
        );
        assert_eq!(s.peripheral_correction, Some(true));
        assert!(s.is_fixed());
        assert_eq!(s.group_key().as_deref(), Some("Panasonic Natural"));
    }

    #[test]
    fn panasonic_idr_hdr_and_the_auto_modes_are_adaptive() {
        let idr = panasonic_with(
            PANASONIC_INTELLIGENT_D_RANGE,
            Some(short(PANASONIC_INTELLIGENT_D_RANGE, 2)),
        );
        assert_eq!(
            idr.adaptive[0],
            Adaptive::known("Intelligent D-Range", true)
        );
        assert!(!idr.is_fixed());
        // A tone lift: the frame stays in the group.
        assert_eq!(idr.group_key().as_deref(), Some("Panasonic Natural"));
        // An older body's Intelligent Exposure in its place.
        let iex = panasonic_with(
            PANASONIC_INTELLIGENT_D_RANGE,
            Some(short(PANASONIC_INTELLIGENT_EXPOSURE, 0)),
        );
        assert_eq!(
            iex.adaptive[0],
            Adaptive::known("Intelligent Exposure", false)
        );
        assert!(iex.is_fixed());
        let neither = panasonic_with(PANASONIC_INTELLIGENT_D_RANGE, None);
        assert_eq!(
            neither.adaptive[0],
            Adaptive::unknown("Intelligent D-Range")
        );
        assert!(!neither.is_fixed());
        let hdr = panasonic_with(PANASONIC_HDR, Some(short(PANASONIC_HDR, 32968)));
        assert!(hdr.adaptive[1].on && hdr.adaptive[1].known);
        assert_eq!(hdr.group_key(), None);
        assert!(panasonic_with(PANASONIC_HDR, None).is_fixed());
        let ia = panasonic_with(
            PANASONIC_SHOOTING_MODE,
            Some(short(PANASONIC_SHOOTING_MODE, 37)),
        );
        assert!(ia.adaptive[2].on && ia.adaptive[2].known);
        assert_eq!(ia.group_key(), None);
        let unnamed = panasonic_with(
            PANASONIC_SHOOTING_MODE,
            Some(short(PANASONIC_SHOOTING_MODE, 60)),
        );
        assert_eq!(
            unnamed.adaptive[2],
            Adaptive::unknown("Scene or Intelligent Auto Mode").replacing()
        );
        assert_eq!(unnamed.group_key(), None);
        for mode in [6, 7, 8, 11] {
            let s = panasonic_with(
                PANASONIC_SHOOTING_MODE,
                Some(short(PANASONIC_SHOOTING_MODE, mode)),
            );
            assert!(s.is_fixed(), "{mode}");
        }
    }

    #[test]
    fn panasonic_filter_settings_take_the_frame_out_of_its_group() {
        const RATIONAL: u16 = 5;
        let words = |a: u32, b: u32| {
            let mut v = a.to_le_bytes().to_vec();
            v.extend_from_slice(&b.to_le_bytes());
            (PANASONIC_FILTER_SETTINGS, RATIONAL, 1, v)
        };
        let off = panasonic_with(PANASONIC_FILTER_SETTINGS, Some(words(0, 0)));
        assert_eq!(
            off.adaptive[3],
            Adaptive::known("Filter Settings", false).replacing()
        );
        assert!(off.is_fixed());
        for (a, b) in [(0, 1), (0, 512), (1, 0)] {
            let on = panasonic_with(PANASONIC_FILTER_SETTINGS, Some(words(a, b)));
            assert_eq!(
                on.adaptive[3],
                Adaptive::known("Filter Settings", true).replacing()
            );
            assert_eq!(on.group_key(), None, "{a} {b}");
        }
        // A value of another size is not known.
        let odd = panasonic_with(
            PANASONIC_FILTER_SETTINGS,
            Some(short(PANASONIC_FILTER_SETTINGS, 0)),
        );
        assert!(!odd.adaptive[3].known);
        assert_eq!(odd.group_key(), None);
    }

    #[test]
    fn panasonic_auto_and_unnamed_styles_are_not_fitted() {
        let style = |code| {
            panasonic_with(
                PANASONIC_PHOTO_STYLE,
                Some(short(PANASONIC_PHOTO_STYLE, code)),
            )
        };
        let auto = style(0);
        assert_eq!(auto.style.as_deref(), Some("Auto"));
        assert_eq!(auto.group_key(), None);
        let unknown = style(20);
        assert_eq!(unknown.style.as_deref(), Some("Unknown (20)"));
        assert_eq!(unknown.group_key(), None);
        assert_eq!(
            style(1).group_key().as_deref(),
            Some("Panasonic Standard or Custom")
        );
    }

    /// The scrubbed heads of five OM-1 ORFs, one a Picture Mode, all
    /// with Gradation Normal, no Art Filter, no scene mode and shading
    /// compensation off: each a fixed style and a group of its own.
    /// Each head is cut at 12,632 bytes, after the last Camera Settings
    /// value read, with every byte zeroed but the TIFF header, the
    /// tag, type and count of each entry of IFD0, the Exif IFD, the
    /// maker note's IFD and its Camera Settings IFD, the value fields
    /// the reader follows or reads, the Make, the note's 16-byte header
    /// and the Camera Settings values read: about 735 bytes not zero,
    /// and no picture, thumbnail, date or serial number.
    #[test]
    fn olympus_om1_heads_read_their_picture_modes() {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        for (file, name) in [
            ("monotone", "Monotone"),
            ("muted", "Muted"),
            ("natural", "Natural"),
            ("portrait", "Portrait"),
            ("vivid", "Vivid"),
        ] {
            let path = fixtures.join(format!("scrubbed-om1-{file}-head.ORF"));
            let s = CameraStyle::read(&path).unwrap().unwrap();
            assert_eq!(s.maker, Maker::OmDigital, "{file}");
            assert_eq!(s.style.as_deref(), Some(name), "{file}");
            assert_eq!(
                s.adaptive,
                vec![
                    Adaptive::known("Gradation", false),
                    Adaptive::known("Art Filter", false).replacing(),
                    Adaptive::known("Magic Filter", false).replacing(),
                    Adaptive::known("Scene Mode", false).replacing(),
                    Adaptive::known("Stacked Image", false).replacing(),
                ],
                "{file}"
            );
            assert_eq!(s.peripheral_correction, Some(false), "{file}");
            assert!(s.is_fixed(), "{file}");
            assert_eq!(
                s.group_key(),
                Some(format!("OM Digital Solutions {name}")),
                "{file}"
            );
        }
    }

    fn sshorts(tag: u16, v: &[i16]) -> (u16, u16, u32, Vec<u8>) {
        (tag, SSHORT, v.len() as u32, i16s(v))
    }

    fn shorts(tag: u16, v: &[u16]) -> (u16, u16, u32, Vec<u8>) {
        let bytes = v.iter().flat_map(|n| n.to_le_bytes()).collect();
        (tag, SHORT, v.len() as u32, bytes)
    }

    /// Camera Settings as the OM-1 heads carry them: Vivid, Gradation
    /// Normal, no Art Filter, Standard (no scene), a single frame, no
    /// highlight or shadow control, shading compensation off.
    fn olympus_base() -> Vec<(u16, u16, u32, Vec<u8>)> {
        let mut levels = vec![0i16; 28];
        for (i, kind) in [-31999i16, -31998, -31997].into_iter().enumerate() {
            levels[4 * i..4 * i + 4].copy_from_slice(&[kind, 0, -7, 7]);
        }
        vec![
            shorts(OLYMPUS_PICTURE_MODE, &[1, 2]),
            sshorts(OLYMPUS_GRADATION, &[0, -1, 1, 0]),
            shorts(OLYMPUS_ART_FILTER, &[0, 0, 0, 0]),
            short(OLYMPUS_SCENE_MODE, 0),
            short(OLYMPUS_SHADING_COMPENSATION, 0),
            (OLYMPUS_STACKED_IMAGE, LONG, 2, vec![0; 8]),
            sshorts(OLYMPUS_TONE_LEVEL, &levels),
        ]
    }

    /// An ORF with a maker note of the given header ("OM SYSTEM",
    /// "OLYMPUS" or the first bodies' "OLYMP") whose Camera Settings
    /// hold `cs`, little-endian.
    fn orf_with(make: &str, header: &'static [u8], cs: &[(u16, u16, u32, Vec<u8>)]) -> Vec<u8> {
        let cs = cs.to_vec();
        raw_file(make, move |at| {
            // OLYMP's offsets count from the file's start, the others'
            // from the note's.
            let base = if header.starts_with(b"OLYMP\0") {
                at
            } else {
                0
            };
            let main_at = header.len();
            let cs_at = main_at + 18;
            let mut note = header.to_vec();
            note.extend(ifd_bytes(
                base + main_at,
                &[long(OLYMPUS_CAMERA_SETTINGS, (base + cs_at) as u32)],
            ));
            note.extend(ifd_bytes(base + cs_at, &cs));
            note
        })
    }

    const OM_SYSTEM: &[u8] = b"OM SYSTEM\0\0\0II\x04\0";

    fn orf(cs: &[(u16, u16, u32, Vec<u8>)]) -> CameraStyle {
        read_bytes(orf_with("OM Digital Solutions", OM_SYSTEM, cs))
            .unwrap()
            .unwrap()
    }

    fn olympus_with(tag: u16, entry: Option<(u16, u16, u32, Vec<u8>)>) -> CameraStyle {
        let mut entries: Vec<_> = olympus_base().into_iter().filter(|e| e.0 != tag).collect();
        entries.extend(entry);
        orf(&entries)
    }

    #[test]
    fn olympus_vivid_with_gradation_normal_is_fixed() {
        let s = orf(&olympus_base());
        assert_eq!(s.style.as_deref(), Some("Vivid"));
        assert!(s.is_fixed());
        assert_eq!(s.group_key().as_deref(), Some("OM Digital Solutions Vivid"));
        // The same note under an Olympus header and Make.
        for header in [&b"OLYMPUS\0II\x03\0"[..], &b"OLYMP\0\x01\0"[..]] {
            let bytes = orf_with("OLYMPUS IMAGING CORP.", header, &olympus_base());
            let s = read_bytes(bytes).unwrap().unwrap();
            assert_eq!(s.maker, Maker::Olympus);
            assert_eq!(s.group_key().as_deref(), Some("Olympus Vivid"));
            assert!(s.is_fixed());
        }
    }

    #[test]
    fn olympus_gradation_bends_the_tone_and_what_it_cannot_name_is_not_known() {
        let gradation = |v: &[i16]| {
            olympus_with(OLYMPUS_GRADATION, Some(sshorts(OLYMPUS_GRADATION, v))).adaptive[0]
        };
        // Low Key and High Key: on, a tone curve; the frame keeps its
        // group and is not fixed.
        for v in [[-1, -1, 1, 0], [1, -1, 1, 0]] {
            assert_eq!(gradation(&v), Adaptive::known("Gradation", true), "{v:?}");
            let s = olympus_with(OLYMPUS_GRADATION, Some(sshorts(OLYMPUS_GRADATION, &v)));
            assert!(!s.is_fixed());
            assert_eq!(s.group_key().as_deref(), Some("OM Digital Solutions Vivid"));
        }
        // The older bodies' three values.
        assert_eq!(gradation(&[0, -1, 1]), Adaptive::known("Gradation", false));
        assert_eq!(
            gradation(&[0, -1, 1, 0]),
            Adaptive::known("Gradation", false)
        );
        // Auto (an OM-1's "0 -1 1 1") and any key the camera chose: on,
        // the frame in its group as High Key's is.
        for v in [[0, -1, 1, 1], [-1, -1, 1, 1], [1, -1, 1, 1]] {
            assert_eq!(gradation(&v), Adaptive::known("Gradation", true), "{v:?}");
            let s = olympus_with(OLYMPUS_GRADATION, Some(sshorts(OLYMPUS_GRADATION, &v)));
            assert!(!s.is_fixed());
            assert_eq!(s.group_key().as_deref(), Some("OM Digital Solutions Vivid"));
        }
        // A value exiv2 does not name, and no tag.
        for v in [
            &[2, -1, 1, 0][..],
            &[2, -1, 1, 1],
            &[0, -1, 1, 2],
            &[0, -1, 1, -1],
            &[0, 0, 0, 0],
            &[0, -1, 1, 1, 0],
        ] {
            assert_eq!(gradation(v), Adaptive::unknown("Gradation"), "{v:?}");
        }
        let none = olympus_with(OLYMPUS_GRADATION, None);
        assert_eq!(none.adaptive[0], Adaptive::unknown("Gradation"));
        assert_eq!(none.group_key(), None);
    }

    #[test]
    fn olympus_art_filters_scenes_and_stacks_take_the_frame_out_of_its_group() {
        for (tag, entry, index) in [
            (
                OLYMPUS_ART_FILTER,
                shorts(OLYMPUS_ART_FILTER, &[2, 0, 0, 0]),
                1,
            ),
            (
                OLYMPUS_ART_FILTER,
                shorts(OLYMPUS_ART_FILTER, &[39, 0, 0, 2]),
                1,
            ),
            (
                OLYMPUS_MAGIC_FILTER,
                shorts(OLYMPUS_MAGIC_FILTER, &[12, 0, 0, 0]),
                2,
            ),
            (OLYMPUS_SCENE_MODE, short(OLYMPUS_SCENE_MODE, 8), 3),
            (
                OLYMPUS_STACKED_IMAGE,
                (OLYMPUS_STACKED_IMAGE, LONG, 2, i32s(&[5, 4])),
                4,
            ),
            (
                OLYMPUS_STACKED_IMAGE,
                (OLYMPUS_STACKED_IMAGE, LONG, 2, i32s(&[3, 8])),
                4,
            ),
            // An OM-1's hand-held High Res Shot (`.ORF`); its base
            // frame (`.ORI`) says "0 0", as `olympus_base` does.
            (
                OLYMPUS_STACKED_IMAGE,
                (OLYMPUS_STACKED_IMAGE, LONG, 2, i32s(&[11, 12])),
                4,
            ),
        ] {
            let s = olympus_with(tag, Some(entry));
            let a = s.adaptive[index];
            assert!(a.on && a.known, "{tag:#x}");
            assert_eq!(a.kind, AdaptiveKind::Replaces, "{tag:#x}");
            assert_eq!(s.group_key(), None, "{tag:#x}");
        }
        // Codes exiv2 does not name, and a scene mode not written: not
        // known, so of no group.
        for (tag, entry, index) in [
            (
                OLYMPUS_ART_FILTER,
                Some(shorts(OLYMPUS_ART_FILTER, &[7, 0, 0, 0])),
                1,
            ),
            (OLYMPUS_SCENE_MODE, Some(short(OLYMPUS_SCENE_MODE, 21)), 3),
            (OLYMPUS_SCENE_MODE, None, 3),
            (
                OLYMPUS_STACKED_IMAGE,
                Some(short(OLYMPUS_STACKED_IMAGE, 0)),
                4,
            ),
        ] {
            let s = olympus_with(tag, entry);
            assert!(!s.adaptive[index].known, "{tag:#x}");
            assert_eq!(s.group_key(), None, "{tag:#x}");
        }
        // The bodies without Art Filters or the stacked modes do not
        // write them.
        assert!(olympus_with(OLYMPUS_ART_FILTER, None).is_fixed());
        assert!(olympus_with(OLYMPUS_STACKED_IMAGE, None).is_fixed());
    }

    #[test]
    fn olympus_tone_levels_are_listed_only_when_moved() {
        let mut levels = vec![0i16; 28];
        levels[..12].copy_from_slice(&[-31999, -2, -7, 7, -31998, 0, -7, 7, -31997, 3, -7, 7]);
        let s = olympus_with(
            OLYMPUS_TONE_LEVEL,
            Some(sshorts(OLYMPUS_TONE_LEVEL, &levels)),
        );
        assert_eq!(
            s.adaptive[5..],
            [
                Adaptive::known("Highlight Tone", true),
                Adaptive::known("Midtone", true),
            ]
        );
        assert!(!s.is_fixed());
        assert_eq!(s.group_key().as_deref(), Some("OM Digital Solutions Vivid"));
        assert!(olympus_with(OLYMPUS_TONE_LEVEL, None).is_fixed());
    }

    /// Tone Level and Gradation stored as SHORT rather than SSHORT read
    /// the same: a moved highlight is listed, Low Key is on.
    #[test]
    fn olympus_signed_tags_stored_unsigned_read_the_same() {
        let as_short = |tag: u16, v: &[i16]| (tag, SHORT, v.len() as u32, i16s(v));
        let mut levels = vec![0i16; 28];
        levels[..4].copy_from_slice(&[-31999, -2, -7, 7]);
        let s = olympus_with(
            OLYMPUS_TONE_LEVEL,
            Some(as_short(OLYMPUS_TONE_LEVEL, &levels)),
        );
        assert_eq!(s.adaptive[5..], [Adaptive::known("Highlight Tone", true)]);
        assert!(!s.is_fixed());
        let s = olympus_with(
            OLYMPUS_GRADATION,
            Some(as_short(OLYMPUS_GRADATION, &[-1, -1, 1, 0])),
        );
        assert_eq!(s.adaptive[0], Adaptive::known("Gradation", true));
        assert!(!s.is_fixed());
    }

    /// The older bodies' Camera Settings as an UNDEFINED block that is
    /// the IFD itself, its values' offsets from the note's start.
    #[test]
    fn olympus_camera_settings_as_an_undefined_block() {
        let bytes = raw_file("OLYMPUS IMAGING CORP.", |_| {
            let header = b"OLYMPUS\0II\x03\0";
            // The note's IFD at 12, one entry and no inline value: 18
            // bytes, the block's data right after it.
            let cs_at = header.len() + 18;
            let block = ifd_bytes(cs_at, &olympus_base());
            let mut note = header.to_vec();
            note.extend(ifd_bytes(
                header.len(),
                &[(
                    OLYMPUS_CAMERA_SETTINGS,
                    UNDEFINED,
                    block.len() as u32,
                    block,
                )],
            ));
            note
        });
        let s = read_bytes(bytes).unwrap().unwrap();
        assert_eq!(s.group_key().as_deref(), Some("Olympus Vivid"));
        assert!(s.is_fixed());
    }

    /// A big-endian "OLYMPUS" note in a little-endian file.
    #[test]
    fn olympus_big_endian_note() {
        let bytes = raw_file("OLYMPUS CORPORATION", |_| {
            let header = b"OLYMPUS\0MM\x03\0";
            let cs_at = header.len() + 18;
            let be16 = |v: &[i16]| v.iter().flat_map(|n| n.to_be_bytes()).collect::<Vec<_>>();
            let cs = [
                (OLYMPUS_PICTURE_MODE, SHORT, 2, be16(&[1, 2])),
                (OLYMPUS_GRADATION, SSHORT, 4, be16(&[0, -1, 1, 0])),
                (OLYMPUS_ART_FILTER, SHORT, 4, be16(&[0, 0, 0, 0])),
                (OLYMPUS_SCENE_MODE, SHORT, 1, be16(&[0])),
                (OLYMPUS_SHADING_COMPENSATION, SHORT, 1, be16(&[1])),
            ];
            let mut note = header.to_vec();
            note.extend(ifd_bytes_in(
                header.len(),
                &[(
                    OLYMPUS_CAMERA_SETTINGS,
                    LONG,
                    1,
                    (cs_at as u32).to_be_bytes().to_vec(),
                )],
                true,
            ));
            note.extend(ifd_bytes_in(cs_at, &cs, true));
            note
        });
        let s = read_bytes(bytes).unwrap().unwrap();
        assert_eq!(s.style.as_deref(), Some("Vivid"));
        assert_eq!(s.peripheral_correction, Some(true));
        assert!(s.is_fixed());
        assert_eq!(s.group_key().as_deref(), Some("Olympus Vivid"));
    }

    #[test]
    fn olympus_modes_that_adapt_or_are_the_users_own_are_not_fitted() {
        let mode = |code: u16| {
            olympus_with(
                OLYMPUS_PICTURE_MODE,
                Some(shorts(OLYMPUS_PICTURE_MODE, &[code, 2])),
            )
        };
        for (code, name) in [
            (5, "i-Enhance"),
            (6, "e-Portrait"),
            (7, "Color Creator"),
            (9, "Color Profile 1"),
            (14, "Monochrome Profile 3"),
            (8, "Unknown (8)"),
            (17, "Unknown (17)"),
        ] {
            let s = mode(code);
            assert_eq!(s.style.as_deref(), Some(name));
            assert_eq!(s.group_key(), None, "{name}");
        }
        for (code, name) in [
            (2, "Natural"),
            (3, "Muted"),
            (4, "Portrait"),
            (512, "Sepia"),
        ] {
            assert_eq!(
                mode(code).group_key(),
                Some(format!("OM Digital Solutions {name}"))
            );
        }
        assert_eq!(olympus_with(OLYMPUS_PICTURE_MODE, None).style, None);
    }

    #[test]
    fn olympus_monotone_takes_its_filter_and_tone() {
        let monotone = |filter: Option<i16>, tone: Option<i16>| {
            let mut entries: Vec<_> = olympus_base()
                .into_iter()
                .filter(|e| e.0 != OLYMPUS_PICTURE_MODE)
                .collect();
            entries.push(shorts(OLYMPUS_PICTURE_MODE, &[256, 2]));
            entries.extend(filter.map(|v| sshorts(OLYMPUS_BW_FILTER, &[v])));
            entries.extend(tone.map(|v| sshorts(OLYMPUS_PICTURE_TONE, &[v])));
            orf(&entries)
        };
        for (filter, tone, name) in [
            (1, 1, "Monotone"),
            (4, 1, "Monotone + Red Filter"),
            (1, 2, "Monotone + Sepia Tone"),
            (2, 3, "Monotone + Yellow Filter + Blue Tone"),
        ] {
            let s = monotone(Some(filter), Some(tone));
            assert_eq!(s.style.as_deref(), Some(name));
            assert!(s.is_fixed(), "{name}");
        }
        for (filter, tone) in [(Some(0), Some(0)), (Some(9), Some(1)), (None, Some(1))] {
            let s = monotone(filter, tone);
            assert_eq!(s.style.as_deref(), Some("Monotone"));
            assert_eq!(s.group_key(), None, "{filter:?} {tone:?}");
        }
    }

    #[test]
    fn olympus_notes_it_cannot_read_are_bare() {
        // An unknown header, and a note with no Camera Settings.
        let other = raw_file("OM Digital Solutions", |_| {
            b"SOMETHING ELSE\0\0\0\0\0\0".to_vec()
        });
        assert_eq!(
            read_bytes(other).unwrap(),
            Some(CameraStyle::bare(Maker::OmDigital))
        );
        let no_cs = raw_file("OLYMPUS CORPORATION", |_| {
            let mut note = OM_SYSTEM.to_vec();
            note.extend(ifd_bytes(16, &[short(0x0200, 0)]));
            note
        });
        assert_eq!(
            read_bytes(no_cs).unwrap(),
            Some(CameraStyle::bare(Maker::Olympus))
        );
        // A Camera Settings pointer past the end is an error.
        let past = raw_file("OM Digital Solutions", |_| {
            let mut note = OM_SYSTEM.to_vec();
            note.extend(ifd_bytes(16, &[long(OLYMPUS_CAMERA_SETTINGS, 1 << 30)]));
            note
        });
        assert!(read_bytes(past).is_err());
    }

    #[test]
    fn damaged_counts_and_offsets_are_held_to_the_file() {
        // A DRO whose count asks for 16 GiB: not read, and not known.
        let s = sony_with(
            SONY_DYNAMIC_RANGE_OPTIMIZER,
            Some((SONY_DYNAMIC_RANGE_OPTIMIZER, LONG, u32::MAX, vec![0; 8])),
        );
        assert_eq!(s.adaptive[0], Adaptive::unknown("Dynamic Range Optimizer"));
        // A Creative Style whose bytes run past the end: no style.
        let mut bytes = raw_file("SONY", |at| ifd_bytes(at, &sony_base()));
        let len = bytes.len();
        bytes.truncate(len - 4);
        assert_eq!(read_bytes(bytes).unwrap().unwrap().style, None);

        // An IFD that says it has 60000 entries is an error.
        let mut bytes = b"II*\0".to_vec();
        bytes.extend_from_slice(&8u32.to_le_bytes());
        bytes.extend_from_slice(&60000u16.to_le_bytes());
        bytes.resize(64, 0);
        assert!(read_bytes(bytes).is_err());

        // An Exif IFD pointer past the end is an error, as is a maker
        // note IFD that runs past it.
        let past = tiff(&[ascii(TAG_MAKE, "SONY"), long(TAG_EXIF_IFD, 1 << 30)]);
        assert!(read_bytes(past).is_err());
        let nef_bytes = nef(&[be_short(NIKON_ACTIVE_D_LIGHTING, 0)]);
        let cut = nef_bytes[..nef_bytes.len() - 10].to_vec();
        assert!(read_bytes(cut).is_err());

        // Through the guard, as files.
        for (i, bytes) in [
            tiff(&[ascii(TAG_MAKE, "SONY"), long(TAG_EXIF_IFD, 1 << 30)]),
            b"IIU\0\x08\0\0\0\xff\xff".to_vec(),
        ]
        .into_iter()
        .enumerate()
        {
            let path = std::env::temp_dir().join(format!(
                "greycard-style-damaged-{}-{i}.tif",
                std::process::id()
            ));
            std::fs::write(&path, &bytes).unwrap();
            let read = CameraStyle::read(&path);
            std::fs::remove_file(&path).unwrap();
            assert!(read.is_err(), "{i}");
        }
    }

    /// A lens name as a maker note's ASCII entry: the bytes as given,
    /// a NUL after them.
    fn lens_entry(tag: u16, name: &[u8]) -> (u16, u16, u32, Vec<u8>) {
        let mut bytes = name.to_vec();
        bytes.push(0);
        (tag, TYPE_ASCII, bytes.len() as u32, bytes)
    }

    /// An RW2 whose embedded JPEG's maker note names its lens `name`
    /// in LensType, as a body before the Camera IFD writes it.
    pub(crate) fn rw2_lensed(name: &[u8]) -> Vec<u8> {
        let mut entries = panasonic_base();
        entries.push(lens_entry(PANASONIC_LENS_TYPE, name));
        rw2_bytes(&entries)
    }

    /// An ORF of `make` whose maker note's Equipment names its lens
    /// `name` in LensModel.
    pub(crate) fn orf_lensed(make: &str, name: &[u8]) -> Vec<u8> {
        let entry = lens_entry(OLYMPUS_LENS_MODEL, name);
        raw_file(make, move |_| {
            let main_at = OM_SYSTEM.len();
            let eq_at = main_at + 18;
            let mut note = OM_SYSTEM.to_vec();
            note.extend(ifd_bytes(main_at, &[long(OLYMPUS_EQUIPMENT, eq_at as u32)]));
            note.extend(ifd_bytes(eq_at, std::slice::from_ref(&entry)));
            note
        })
    }

    fn lens_of(bytes: Vec<u8>) -> Option<String> {
        maker_note_lens_stream(Cursor::new(bytes)).unwrap()
    }

    /// A Panasonic's LensType is read from the note in its JPEG's EXIF,
    /// or from one in the file's own Exif IFD, and an Olympus's or an
    /// OM System's LensModel from its note's Equipment, trailing spaces
    /// trimmed.
    #[test]
    fn a_maker_notes_lens_is_read_where_each_maker_writes_it() {
        let m17 = Some("OLYMPUS M.17mm F2.8".to_string());
        assert_eq!(lens_of(rw2_lensed(b"OLYMPUS M.17mm F2.8")), m17);
        let sigma = b"24-70mm F2.8 DG DN | Art 019          ";
        assert_eq!(
            lens_of(rw2_lensed(sigma)).as_deref(),
            Some("24-70mm F2.8 DG DN | Art 019")
        );
        let own = raw_file("Panasonic", |at| {
            let mut note = b"Panasonic\0\0\0".to_vec();
            note.extend(ifd_bytes(
                at + 12,
                &[lens_entry(PANASONIC_LENS_TYPE, b"LUMIX G 20/F1.7 II")],
            ));
            note
        });
        assert_eq!(lens_of(own).as_deref(), Some("LUMIX G 20/F1.7 II"));
        for make in ["OM Digital Solutions", "OLYMPUS CORPORATION"] {
            let orf = orf_lensed(make, b"OLYMPUS M.17mm F2.8");
            assert_eq!(lens_of(orf), m17, "{make}");
        }
    }

    /// An empty name, spaces, a word, and bytes that are no text name
    /// no lens; another maker's file, and a note of another header,
    /// are not read for one.
    #[test]
    fn a_maker_note_that_names_no_lens_gives_none() {
        for junk in [
            &b""[..],
            b"    ",
            b"None",
            b"-----",
            b"\xff\xfe17mm\x01",
            b"\x07\x0812",
        ] {
            assert_eq!(lens_of(rw2_lensed(junk)), None, "{junk:?}");
            let orf = orf_lensed("OM Digital Solutions", junk);
            assert_eq!(lens_of(orf), None, "{junk:?}");
        }
        assert_eq!(lens_of(orf_lensed("Canon", b"RF50mm F1.8 STM")), None);
        let other = raw_file("Panasonic", |at| {
            let mut note = b"Leica\0\0\0\0\0\0\0".to_vec();
            note.extend(ifd_bytes(
                at + 12,
                &[lens_entry(PANASONIC_LENS_TYPE, b"LUMIX G 20/F1.7 II")],
            ));
            note
        });
        assert_eq!(lens_of(other), None);
        assert_eq!(lens_of(b"not a raw".to_vec()), None);
    }

    /// An ORF whose note's Image Processing holds the valid area at
    /// (8, 8), 5184 by 3888, the aspect, and `frame` as its
    /// AspectFrame (none left out), under `header`, little-endian.
    fn orf_framed(make: &str, header: &'static [u8], frame: Option<[u16; 4]>) -> Vec<u8> {
        let mut ip = vec![
            shorts(OLYMPUS_CROP_LEFT, &[8, 0]),
            shorts(OLYMPUS_CROP_TOP, &[8, 0]),
            long(OLYMPUS_CROP_WIDTH, 5184),
            long(OLYMPUS_CROP_HEIGHT, 3888),
            (OLYMPUS_ASPECT_FRAME - 1, 1, 2, vec![3, 2]),
        ];
        ip.extend(frame.map(|f| shorts(OLYMPUS_ASPECT_FRAME, &f)));
        raw_file(make, move |at| {
            let base = if header.starts_with(b"OLYMP\0") {
                at
            } else {
                0
            };
            let main_at = header.len();
            let ip_at = main_at + 18;
            let mut note = header.to_vec();
            note.extend(ifd_bytes(
                base + main_at,
                &[long(OLYMPUS_IMAGE_PROCESSING, (base + ip_at) as u32)],
            ));
            note.extend(ifd_bytes(base + ip_at, &ip));
            note
        })
    }

    fn frame_of(bytes: Vec<u8>) -> Option<Rect> {
        let read = frame_stream(Cursor::new(bytes)).unwrap();
        if let Some(c) = read {
            let area = Rect {
                x: 8,
                y: 8,
                width: 5184,
                height: 3888,
            };
            assert_eq!(c.area, area);
        }
        read.map(|c| c.frame)
    }

    /// A frame shot at 3:2 on the 4:3 sensor is the area's middle
    /// band, 5184 by 3456, as a rectangle of the sensor, under each
    /// header; one at 1:1 the middle square.
    #[test]
    fn an_olympus_frame_shot_at_a_ratio_reads_as_that_part_of_the_sensor() {
        let band = Some(Rect {
            x: 8,
            y: 8 + 216,
            width: 5184,
            height: 3456,
        });
        let frame = Some([0, 216, 5183, 3671]);
        assert_eq!(
            frame_of(orf_framed("OM Digital Solutions", OM_SYSTEM, frame)),
            band
        );
        for header in [&b"OLYMPUS\0II\x03\0"[..], &b"OLYMP\0\x01\0"[..]] {
            assert_eq!(
                frame_of(orf_framed("OLYMPUS CORPORATION", header, frame)),
                band
            );
        }
        // On the stream the style reader read first, as the index
        // reads a raw's head once for both: from the start all the same.
        let mut stream = Cursor::new(orf_framed("OM Digital Solutions", OM_SYSTEM, frame));
        read_stream(&mut stream).unwrap();
        stream.set_position(10);
        assert_eq!(frame_stream(&mut stream).unwrap().map(|c| c.frame), band);
        let square = Some([648, 0, 4535, 3887]);
        assert_eq!(
            frame_of(orf_framed("OLYMPUS CORPORATION", OM_SYSTEM, square)),
            Some(Rect {
                x: 8 + 648,
                y: 8,
                width: 3888,
                height: 3888,
            })
        );
    }

    /// A frame is taken only where the note's numbers are plausibly of
    /// one picture: the area inside the image's declared size, and the
    /// frame spanning the area's whole width or whole height.
    #[test]
    fn an_olympus_frame_of_numbers_not_of_one_picture_is_none() {
        let area = [8, 8, 5184, 3888];
        let band = [0, 216, 5183, 3671];
        assert!(olympus_frame(area, band, None).is_some());
        assert!(olympus_frame(area, band, Some((5200, 3904))).is_some());
        // The area past the declared image: another picture's numbers.
        assert!(olympus_frame(area, band, Some((2600, 1952))).is_none());
        // A frame spanning neither side, as a frame in other units would.
        assert!(olympus_frame(area, [0, 0, 2591, 1727], None).is_none());
        // 1:1 spans the height.
        assert!(olympus_frame(area, [648, 0, 4535, 3887], Some((5200, 3904))).is_some());
    }

    /// A frame shot at the sensor's own 4:3 is the whole area and says
    /// nothing; nor does a frame outside the area, a note without the
    /// tag, another maker's file, a DNG, or a file that is no TIFF.
    #[test]
    fn an_olympus_frame_that_is_the_whole_area_or_unread_is_none() {
        let make = "OM Digital Solutions";
        for frame in [
            Some([0, 0, 5183, 3887]),
            Some([0, 216, 5184, 3671]),
            Some([10, 216, 9, 3671]),
            None,
        ] {
            assert_eq!(
                frame_of(orf_framed(make, OM_SYSTEM, frame)),
                None,
                "{frame:?}"
            );
        }
        let frame = Some([0, 216, 5183, 3671]);
        assert_eq!(
            frame_of(orf_framed("NIKON CORPORATION", OM_SYSTEM, frame)),
            None
        );
        assert_eq!(frame_of(orf_with(make, OM_SYSTEM, &olympus_base())), None);
        let dng = raw_file_with(make, &[(TAG_DNG_VERSION, 1, 4, vec![1, 6, 0, 0])], |at| {
            let mut note = OM_SYSTEM.to_vec();
            note.extend(ifd_bytes(at + OM_SYSTEM.len(), &[]));
            note
        });
        assert_eq!(frame_of(dng), None);
        assert_eq!(frame_of(b"\0\0\0\x0cftypcrx ".to_vec()), None);
    }

    /// An ORF from `model` whose Camera Settings say `stacked`, or say
    /// nothing of it for none.
    pub(crate) fn orf_stacked(make: &str, model: &str, stacked: Option<[i32; 2]>) -> Vec<u8> {
        let cs: Vec<_> = stacked
            .map(|v| (OLYMPUS_STACKED_IMAGE, LONG, 2, i32s(&v)))
            .into_iter()
            .collect();
        raw_file_with(make, &[ascii(TAG_MODEL, model)], move |_| {
            let cs_at = OM_SYSTEM.len() + 18;
            let mut note = OM_SYSTEM.to_vec();
            note.extend(ifd_bytes(
                OM_SYSTEM.len(),
                &[long(OLYMPUS_CAMERA_SETTINGS, cs_at as u32)],
            ));
            note.extend(ifd_bytes(cs_at, &cs));
            note
        })
    }

    /// A High Res Shot's note says it is stacked, and the body's table
    /// says the sensor's photosites; a single frame, a body not in the
    /// table, another maker, and a DNG have none.
    #[test]
    fn a_merges_sensor_is_its_bodys() {
        let om = "OM Digital Solutions";
        let read = |bytes: Vec<u8>| merged_sensor_stream(Cursor::new(bytes)).unwrap();
        assert_eq!(
            read(orf_stacked(om, "OM-3", Some([11, 12]))),
            Some((5184, 3888))
        );
        assert_eq!(
            read(orf_stacked(
                "OLYMPUS IMAGING CORP.  ",
                "E-M5MarkII      ",
                Some([8, 8])
            )),
            Some((4608, 3456))
        );
        assert_eq!(read(orf_stacked(om, "OM-3", Some([0, 0]))), None);
        assert_eq!(read(orf_stacked(om, "OM-3", None)), None);
        assert_eq!(read(orf_stacked(om, "TG-7", Some([11, 12]))), None);
        assert_eq!(
            read(orf_stacked("Panasonic", "DC-G9", Some([11, 12]))),
            None
        );
        let dng = raw_file_with(
            om,
            &[
                ascii(TAG_MODEL, "OM-3"),
                (TAG_DNG_VERSION, 1, 4, vec![1, 6, 0, 0]),
            ],
            |at| {
                let mut note = OM_SYSTEM.to_vec();
                note.extend(ifd_bytes(at + OM_SYSTEM.len(), &[]));
                note
            },
        );
        assert_eq!(read(dng), None);
        assert_eq!(read(b"\0\0\0\x0cftypcrx ".to_vec()), None);
    }

    /// With `GREYCARD_FRAME_FILE` a raw: its camera frame, printed, for
    /// checking the reader against exiv2 on a real file.
    #[test]
    #[ignore]
    fn the_camera_frame_of_a_file() {
        let Some(path) = std::env::var_os("GREYCARD_FRAME_FILE") else {
            return;
        };
        println!("{:?}", crate::decode::camera_frame_path(&path));
    }

    /// A little-endian TIFF with an IFD0 of `Software` (when given) and
    /// `DNGVersion` (when `dng`).
    fn identity_tiff(software: Option<&str>, dng: bool) -> Vec<u8> {
        let text = software.map(|s| {
            let mut b = s.as_bytes().to_vec();
            b.push(0);
            b
        });
        let n = u16::from(text.is_some()) + u16::from(dng);
        let ifd_len = 2 + 12 * n as usize + 4;
        let data_at = 8 + ifd_len as u32;
        let mut b = b"II*\0".to_vec();
        b.extend(8u32.to_le_bytes());
        b.extend(n.to_le_bytes());
        if let Some(t) = &text {
            b.extend(TAG_SOFTWARE.to_le_bytes());
            b.extend(2u16.to_le_bytes());
            b.extend((t.len() as u32).to_le_bytes());
            b.extend(data_at.to_le_bytes());
        }
        if dng {
            b.extend(TAG_DNG_VERSION.to_le_bytes());
            b.extend(1u16.to_le_bytes());
            b.extend(4u32.to_le_bytes());
            b.extend([1u8, 6, 0, 0]);
        }
        b.extend(0u32.to_le_bytes());
        if let Some(t) = text {
            b.extend(t);
        }
        b
    }

    /// A file's own word on what it is: a DNG or not, and what wrote it;
    /// anything that is not a TIFF, or is cut short, is an error, never a
    /// panic.
    #[test]
    fn a_tiff_says_what_it_is_and_what_wrote_it() {
        let read = |b: Vec<u8>| tiff_identity_stream(Cursor::new(b));
        let pureraw = read(identity_tiff(Some("DxO PureRAW 6.0"), true)).unwrap();
        assert!(pureraw.dng);
        assert_eq!(pureraw.software.as_deref(), Some("DxO PureRAW 6.0"));
        let ours = read(identity_tiff(Some("greycard 0.13.0"), true)).unwrap();
        assert!(crate::raw::is_ours(ours.software.as_deref().unwrap()));
        let tif = read(identity_tiff(None, false)).unwrap();
        assert!(!tif.dng && tif.software.is_none());
        assert!(read(b"\xff\xd8\xff\xe0 a JPEG".to_vec()).is_err());
        assert!(read(Vec::new()).is_err());
        let whole = identity_tiff(Some("DxO PureRAW 6.0"), true);
        for n in 0..whole.len() {
            let _ = read(whole[..n].to_vec());
        }
        // A BigTIFF says the same, either way round, cut short or not.
        for big in [false, true] {
            let whole = identity_big_tiff("DxO PureRAW 6.0", big);
            let id = read(whole.clone()).unwrap();
            assert!(id.dng);
            assert_eq!(id.software.as_deref(), Some("DxO PureRAW 6.0"));
            for n in 0..whole.len() {
                let _ = read(whole[..n].to_vec());
            }
            // Counts and places past any file.
            for at in [8, 16, 24 + 4, 24 + 12] {
                let mut odd = whole.clone();
                odd[at..at + 8].copy_from_slice(&[0xff; 8]);
                let _ = read(odd);
            }
        }
    }

    /// A BigTIFF of `Software` and `DNGVersion`, big-endian when `big`.
    fn identity_big_tiff(software: &str, big: bool) -> Vec<u8> {
        let mut text = software.as_bytes().to_vec();
        text.push(0);
        let u16s = |v: u16| {
            if big {
                v.to_be_bytes()
            } else {
                v.to_le_bytes()
            }
        };
        let u64s = |v: u64| {
            if big {
                v.to_be_bytes()
            } else {
                v.to_le_bytes()
            }
        };
        let mut b = if big { b"MM".to_vec() } else { b"II".to_vec() };
        b.extend(u16s(43));
        b.extend(u16s(8));
        b.extend(u16s(0));
        b.extend(u64s(16));
        b.extend(u64s(2));
        b.extend(u16s(TAG_SOFTWARE));
        b.extend(u16s(2));
        b.extend(u64s(text.len() as u64));
        b.extend(u64s(16 + 8 + 2 * 20 + 8));
        b.extend(u16s(TAG_DNG_VERSION));
        b.extend(u16s(1));
        b.extend(u64s(4));
        b.extend([1u8, 7, 0, 0, 0, 0, 0, 0]);
        b.extend(u64s(0));
        b.extend(text);
        b
    }

    #[test]
    fn focal_length_35mm_is_read_from_tiff_jpeg_raf_and_png() {
        let with_exif = |entries: &[(u16, u16, u32, Vec<u8>)]| {
            let exif = tiff(entries);
            // Put the Exif IFD's entries at offset `8 + 2 + 12 + 4 = 26`.
            let ifd0 = tiff(&[long(TAG_EXIF_IFD, 26)]);
            let mut out = ifd0;
            // Copy Exif IFD starting from its entry count (skip the 8-byte TIFF header).
            let exif_count = u16::from_le_bytes([exif[8], exif[9]]) as usize;
            let exif_len = 2 + exif_count * 12 + 4;
            out.extend_from_slice(&exif[8..8 + exif_len]);
            out
        };

        let read = |bytes: &[u8]| focal_length_35mm_stream(std::io::Cursor::new(bytes)).unwrap();

        // TIFF with FocalLengthIn35mmFormat = 70.
        let tiff_70 = with_exif(&[short(TAG_FOCAL_LENGTH_IN_35MM, 70)]);
        assert_eq!(read(&tiff_70), Some(70));

        // Zero means unknown in EXIF and is omitted.
        let tiff_0 = with_exif(&[short(TAG_FOCAL_LENGTH_IN_35MM, 0)]);
        assert_eq!(read(&tiff_0), None);

        // Missing tag.
        let tiff_none = with_exif(&[short(0x9000, 1)]);
        assert_eq!(read(&tiff_none), None);

        // JPEG APP1 Exif\0\0 wrapping the same TIFF.
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
        let seg_len = (2 + 6 + tiff_70.len()) as u16;
        jpeg.extend_from_slice(&seg_len.to_be_bytes());
        jpeg.extend_from_slice(b"Exif\0\0");
        jpeg.extend_from_slice(&tiff_70);
        jpeg.extend_from_slice(&[0xff, 0xd9]);
        assert_eq!(read(&jpeg), Some(70));

        // Fujifilm RAF embedding that JPEG.
        let mut raf = vec![0u8; 92];
        raf[..16].copy_from_slice(RAF_MAGIC);
        raf[84..88].copy_from_slice(&92u32.to_be_bytes());
        raf[88..92].copy_from_slice(&(jpeg.len() as u32).to_be_bytes());
        raf.extend_from_slice(&jpeg);
        assert_eq!(read(&raf), Some(70));

        // Non-EXIF bytes.
        assert_eq!(read(b"\x89PNG\r\n\x1a\n"), None);

        // PNG carrying the same TIFF in its eXIf chunk, after the header
        // and a chunk longer than the probe's first read.
        let png = |chunks: &[(&[u8; 4], &[u8])]| {
            let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
            for (kind, data) in chunks {
                out.extend((data.len() as u32).to_be_bytes());
                out.extend(*kind);
                out.extend(*data);
                // The walk passes over the CRC unread.
                out.extend([0u8; 4]);
            }
            out
        };
        let (header, long) = ([0u8; 13], vec![0u8; crate::picture::PROBE_HEAD]);
        let around = |exif: &[u8]| {
            png(&[
                (b"IHDR", &header),
                (b"iCCP", &long),
                (b"eXIf", exif),
                (b"IDAT", &[0]),
            ])
        };
        assert_eq!(read(&around(&tiff_70)), Some(70));
        assert_eq!(read(&around(&tiff_0)), None);
        assert_eq!(read(&around(&tiff_none)), None);

        // PNG with no eXIf, and one cut off inside it.
        assert_eq!(read(&png(&[(b"IHDR", &header), (b"IDAT", &[0])])), None);
        let whole = png(&[(b"IHDR", &header), (b"eXIf", &tiff_70)]);
        assert_eq!(read(&whole[..whole.len() - 10]), None);
    }

    // Ricoh GR. The byte patterns are a GR III HDF's, as its notes hold
    // them; no file's bytes beyond these values.

    /// 0x0247 as a GR writes it for a color style at its defaults: nine
    /// parameters at 0, two words of 0x8000, and the eleven that never
    /// change.
    fn gr_words() -> [i16; 22] {
        let mut w = [0i16; 22];
        w[7] = i16::MIN;
        w[8] = i16::MIN;
        for (i, &v) in RICOH_PARAMS_REST.iter().enumerate() {
            w[11 + i] = v as i16;
        }
        w
    }

    /// The parameters with each `(word, value)` set, as UNDEFINED.
    fn gr_params(sets: &[(usize, i16)]) -> Option<(u16, u32, Vec<u8>)> {
        let mut w = gr_words();
        for &(i, v) in sets {
            w[i] = v;
        }
        let b: Vec<u8> = w.iter().flat_map(|v| v.to_le_bytes()).collect();
        Some((UNDEFINED, b.len() as u32, b))
    }

    /// A GR's maker note entries in their plain state: Standard (or
    /// `code`), every parameter at its default, the white balance
    /// unshifted, both corrections off, and the peripheral correction on.
    fn gr_entries(code: u16) -> Vec<(u16, u16, u32, Vec<u8>)> {
        let mut color = vec![0u8; 18];
        color[0] = 0x7b;
        color[1] = 0x20;
        let params = gr_params(&[]).unwrap();
        vec![
            shorts(RICOH_IMAGE_CONTROL, &[code]),
            (RICOH_HIGHLIGHT_CORRECTION, UNDEFINED, 4, vec![0, 0, 0, 0]),
            (RICOH_SHADOW_CORRECTION, BYTE, 2, vec![0, 0]),
            (RICOH_LENS_CORR, BYTE, 4, vec![0, 0, 1, 0]),
            (RICOH_COLOR_INFO, UNDEFINED, 18, color),
            (RICOH_IMAGE_CONTROL_PARAMS, params.0, params.1, params.2),
            (0x0005, LONG, 1, 7u32.to_le_bytes().to_vec()),
        ]
    }

    /// `entries` with `tag`'s value replaced, or dropped for `None`.
    fn gr_with(
        mut entries: Vec<(u16, u16, u32, Vec<u8>)>,
        tag: u16,
        value: Option<(u16, u32, Vec<u8>)>,
    ) -> Vec<(u16, u16, u32, Vec<u8>)> {
        entries.retain(|e| e.0 != tag);
        if let Some((typ, count, bytes)) = value {
            entries.push((tag, typ, count, bytes));
        }
        entries
    }

    /// A Ricoh-style maker note: "RICOH\0II" and an IFD whose offsets
    /// count from the header.
    fn gr_note(entries: &[(u16, u16, u32, Vec<u8>)]) -> Vec<u8> {
        [&b"RICOH\0II"[..], &ifd_bytes(8, entries)].concat()
    }

    /// A GR DNG of `model` with `note` in IFD0's DNGPrivateData and
    /// `more` beside it.
    fn gr_dng(model: &str, note: Vec<u8>, more: &[(u16, u16, u32, Vec<u8>)]) -> Vec<u8> {
        let mut entries = vec![
            ascii(TAG_MAKE, "RICOH IMAGING COMPANY, LTD."),
            ascii(TAG_MODEL, model),
            (TAG_DNG_VERSION, BYTE, 4, vec![1, 4, 0, 0]),
            (TAG_DNG_PRIVATE_DATA, BYTE, note.len() as u32, note),
        ];
        entries.extend_from_slice(more);
        tiff(&entries)
    }

    fn gr_style(entries: &[(u16, u16, u32, Vec<u8>)]) -> CameraStyle {
        read_bytes(gr_dng("RICOH GR III", gr_note(entries), &[]))
            .unwrap()
            .unwrap()
    }

    /// Each Image Control code is named. The five whose parameters we
    /// read group under "Ricoh" and the name, fixed in their plain state;
    /// the others, whose parameters we do not read, and HDR Tone, which
    /// maps each scene its own way, are not fixed and of no group.
    #[test]
    fn a_gr_names_its_image_control() {
        let names = [
            "Standard",
            "Vivid",
            "Monotone",
            "Soft Monotone",
            "Hard Monotone",
            "Hi-Contrast B&W",
            "Positive Film",
            "Bleach Bypass",
            "Retro",
            "HDR Tone",
            "Cross Processing",
            "Negative Film",
        ];
        for (i, name) in names.into_iter().enumerate() {
            let s = gr_style(&gr_entries(256 + i as u16));
            assert_eq!((s.maker, s.style.as_deref()), (Maker::Ricoh, Some(name)));
            assert_eq!(s.peripheral_correction, Some(true), "{name}");
            if !matches!(
                name,
                "Standard" | "Vivid" | "Positive Film" | "Retro" | "Negative Film"
            ) {
                assert_eq!(s.group_key(), None, "{name}");
                assert_eq!(
                    s.summary(),
                    format!("Ricoh {name}, no group: style not fixed; peripheral correction on")
                );
            } else {
                assert!(s.is_fixed(), "{name}: {s:?}");
                assert_eq!(s.group_key(), Some(format!("Ricoh {name}")));
                assert_eq!(
                    s.summary(),
                    format!("Ricoh {name} (fixed); peripheral correction on")
                );
            }
        }
    }

    /// A code we have no name for, or a Pentax body's tone, is no style
    /// we would guess at: `Unknown`, of no group. A style tag of a type
    /// not read, or missing, is no style.
    #[test]
    fn a_gr_code_not_named_is_no_group() {
        for code in [0u16, 7, 255, 268, 0x8000, 0xffff] {
            let s = gr_style(&gr_entries(code));
            assert_eq!(s.style, Some(format!("Unknown ({code})")));
            assert_eq!(s.group_key(), None, "{code}");
            assert!(!s.is_fixed());
        }
        let as_long = gr_with(
            gr_entries(256),
            RICOH_IMAGE_CONTROL,
            Some((LONG, 1, 256u32.to_le_bytes().to_vec())),
        );
        let as_byte = gr_with(
            gr_entries(256),
            RICOH_IMAGE_CONTROL,
            Some((BYTE, 1, vec![6])),
        );
        let gone = gr_with(gr_entries(256), RICOH_IMAGE_CONTROL, None);
        for entries in [as_long, as_byte, gone] {
            let s = gr_style(&entries);
            assert_eq!((s.style.as_deref(), s.group_key()), (None, None));
            assert!(
                s.summary().starts_with("Ricoh, no style"),
                "{}",
                s.summary()
            );
        }
        // Two bytes in the note's order are the same code as a SHORT.
        let undefined = gr_with(
            gr_entries(256),
            RICOH_IMAGE_CONTROL,
            Some((UNDEFINED, 2, 262u16.to_le_bytes().to_vec())),
        );
        assert_eq!(gr_style(&undefined).style.as_deref(), Some("Positive Film"));
    }

    /// Each parameter moved to either end keeps the frame in its style's
    /// group, not fixed, and reads as that parameter alone: a negative
    /// word does not spill into the next.
    #[test]
    fn a_gr_parameter_reads_alone_at_either_end() {
        for (i, name, _) in RICOH_PARAMS {
            for step in [-4i16, -1, 4] {
                let entries = gr_with(
                    gr_entries(256),
                    RICOH_IMAGE_CONTROL_PARAMS,
                    gr_params(&[(i, step)]),
                );
                let s = gr_style(&entries);
                assert!(s.group_key().is_some() && !s.is_fixed(), "{name} {step}");
                let on: Vec<_> = s.adaptive.iter().filter(|a| a.on).collect();
                assert_eq!(on.len(), 1, "{name} {step}: {on:?}");
                assert_eq!(
                    (on[0].name, on[0].value),
                    (name, Some(AdaptiveValue::Step(step.into())))
                );
            }
        }
        let s = gr_style(&gr_with(
            gr_entries(256),
            RICOH_IMAGE_CONTROL_PARAMS,
            gr_params(&[(4, -4)]),
        ));
        assert_eq!(
            s.summary(),
            "Ricoh Standard, not fixed: Contrast (Highlight) -4; peripheral correction on"
        );
    }

    /// The custom slots' patterns: Negative Film with Saturation +2,
    /// Contrast +3, Contrast (Highlight) -4, Contrast (Shadow) -1, and
    /// Sharpness +1; Positive Film with High/Low Key -1, Contrast +3,
    /// Contrast (Highlight) -1, and Contrast (Shadow) -2. Each groups
    /// with its base style, not fixed.
    #[test]
    fn a_gr_custom_slot_groups_with_its_base() {
        let negative = gr_params(&[(0, 2), (3, 3), (4, -4), (5, -1), (6, 1)]);
        let s = gr_style(&gr_with(
            gr_entries(267),
            RICOH_IMAGE_CONTROL_PARAMS,
            negative,
        ));
        assert_eq!(s.group_key().as_deref(), Some("Ricoh Negative Film"));
        assert_eq!(
            s.summary(),
            "Ricoh Negative Film, not fixed: Saturation +2, Contrast +3, \
             Contrast (Highlight) -4, Contrast (Shadow) -1, Sharpness +1; \
             peripheral correction on"
        );
        let positive = gr_params(&[(2, -1), (3, 3), (4, -1), (5, -2)]);
        let s = gr_style(&gr_with(
            gr_entries(262),
            RICOH_IMAGE_CONTROL_PARAMS,
            positive,
        ));
        assert_eq!(
            s.summary(),
            "Ricoh Positive Film, not fixed: High/Low Key -1, Contrast +3, \
             Contrast (Highlight) -1, Contrast (Shadow) -2; peripheral correction on"
        );
    }

    /// A word past the range, a word of the eleven that never change
    /// changed, or the tag too short or of a type not read, is a
    /// parameter not known: no group. 0x8000 is a parameter that does
    /// not apply, and leaves the frame fixed.
    #[test]
    fn a_gr_parameter_word_out_of_pattern_is_not_known() {
        // 0x8000 where it was seen, words 7 and 8, does not apply;
        // anywhere else it is not read.
        let s = gr_style(&gr_with(
            gr_entries(256),
            RICOH_IMAGE_CONTROL_PARAMS,
            gr_params(&[(7, i16::MIN), (8, i16::MIN)]),
        ));
        assert!(s.is_fixed(), "{s:?}");
        for (i, name, may_not_apply) in RICOH_PARAMS {
            if may_not_apply {
                continue;
            }
            let s = gr_style(&gr_with(
                gr_entries(256),
                RICOH_IMAGE_CONTROL_PARAMS,
                gr_params(&[(i, i16::MIN)]),
            ));
            let want = format!("no group: {name} not read");
            assert!(s.summary().contains(&want), "{}", s.summary());
        }
        let s = gr_style(&gr_with(
            gr_entries(262),
            RICOH_IMAGE_CONTROL_PARAMS,
            gr_params(&[(7, 0), (8, 2)]),
        ));
        let line = s.summary();
        assert!(
            line.contains("not fixed: Image Control word 8 +2"),
            "{line}"
        );
        let s = gr_style(&gr_with(
            gr_entries(256),
            RICOH_IMAGE_CONTROL_PARAMS,
            gr_params(&[(3, 5)]),
        ));
        assert!(
            s.summary().contains("no group: Contrast not read"),
            "{}",
            s.summary()
        );
        for i in 11..22 {
            let s = gr_style(&gr_with(
                gr_entries(256),
                RICOH_IMAGE_CONTROL_PARAMS,
                gr_params(&[(i, 3)]),
            ));
            assert!(
                s.summary()
                    .contains("no group: Image Control parameters not read"),
                "{i}: {}",
                s.summary()
            );
        }
        let short = gr_params(&[]).map(|(t, _, b)| (t, 42, b[..42].to_vec()));
        for v in [short, Some((LONG, 11, vec![0; 44])), None] {
            let s = gr_style(&gr_with(gr_entries(256), RICOH_IMAGE_CONTROL_PARAMS, v));
            assert_eq!(s.group_key(), None);
        }
    }

    /// Vivid and Retro, whose parameters a GR IIIx HDF writes in the
    /// layout we read, are fixed at zeros and not fixed with any word
    /// moved, Retro's word 8 too (what it sets is not known), or with
    /// either correction on or the white balance shifted. The styles
    /// whose layout we do not read are never fixed, at zeros or in their
    /// own layout.
    #[test]
    fn a_gr_vivid_or_retro_is_fixed_only_at_zeros() {
        for (code, name) in [(257u16, "Vivid"), (264, "Retro")] {
            let group = Some(format!("Ricoh {name}"));
            let s = gr_style(&gr_entries(code));
            assert!(s.is_fixed(), "{name}: {s:?}");
            assert_eq!(s.group_key(), group);
            for (i, word, _) in RICOH_PARAMS {
                for step in [-4i16, 1, 4] {
                    let s = gr_style(&gr_with(
                        gr_entries(code),
                        RICOH_IMAGE_CONTROL_PARAMS,
                        gr_params(&[(i, step)]),
                    ));
                    assert!(!s.is_fixed(), "{name} {word} {step}");
                    assert_eq!(s.group_key(), group, "{name} {word} {step}");
                }
            }
            // Word 8 at 0, as a style it applies to may set it, reads as
            // 0x8000 does; out of range, it is not read.
            let zero = gr_params(&[(8, 0)]);
            let s = gr_style(&gr_with(gr_entries(code), RICOH_IMAGE_CONTROL_PARAMS, zero));
            assert!(s.is_fixed(), "{name}: {s:?}");
            let wide = gr_params(&[(8, 5)]);
            let s = gr_style(&gr_with(gr_entries(code), RICOH_IMAGE_CONTROL_PARAMS, wide));
            assert_eq!(s.group_key(), None, "{name}");
            let mut shifted = gr_entries(code);
            for e in &mut shifted {
                if e.0 == RICOH_COLOR_INFO {
                    e.3[RICOH_WB_SHIFT_AB] = (-7i8) as u8;
                }
            }
            let shadow = gr_with(
                gr_entries(code),
                RICOH_SHADOW_CORRECTION,
                Some((BYTE, 2, vec![2, 4])),
            );
            let highlight = gr_with(
                gr_entries(code),
                RICOH_HIGHLIGHT_CORRECTION,
                Some((UNDEFINED, 4, vec![1, 2, 0, 0])),
            );
            for entries in [shifted, shadow, highlight] {
                let s = gr_style(&entries);
                assert!(!s.is_fixed(), "{name}: {}", s.summary());
                assert_eq!(s.group_key(), group, "{name}");
            }
        }
        // Retro as a GR IIIx HDF wrote it with the owner's settings.
        let retro = gr_params(&[(2, 2), (3, -3), (6, -3), (8, 1), (9, -3)]);
        let s = gr_style(&gr_with(gr_entries(264), RICOH_IMAGE_CONTROL_PARAMS, retro));
        assert_eq!(
            s.summary(),
            "Ricoh Retro, not fixed: High/Low Key +2, Contrast -3, Sharpness -3, \
             Image Control word 8 +1, Shading -3; peripheral correction on"
        );
        // The unread layout: a word of the eleven that never change
        // changed, as no frame of the layout we read has.
        for code in [258u16, 259, 260, 261, 263, 265, 266] {
            for params in [gr_params(&[]), gr_params(&[(11, 3)])] {
                let s = gr_style(&gr_with(
                    gr_entries(code),
                    RICOH_IMAGE_CONTROL_PARAMS,
                    params,
                ));
                assert!(!s.is_fixed(), "{code}");
                assert_eq!(s.group_key(), None, "{code}");
            }
        }
    }

    /// Highlight and Shadow Correction as the GR writes them, and the
    /// white balance shift; a value we cannot name is not known, and
    /// leaves no group.
    #[test]
    fn a_gr_reads_its_corrections_and_white_balance_shift() {
        let hc = |b: Vec<u8>| {
            let n = b.len() as u32;
            gr_style(&gr_with(
                gr_entries(256),
                RICOH_HIGHLIGHT_CORRECTION,
                Some((UNDEFINED, n, b)),
            ))
        };
        assert!(hc(vec![0, 0, 0, 0]).is_fixed());
        // Auto that the camera did not apply.
        assert!(hc(vec![0, 2, 0, 0]).is_fixed());
        let on = hc(vec![1, 1, 0, 0]).summary();
        assert!(on.contains("not fixed: Highlight Correction On;"), "{on}");
        let auto = hc(vec![1, 2, 0, 0]).summary();
        assert!(
            auto.contains("not fixed: Highlight Correction Auto;"),
            "{auto}"
        );
        for b in [
            vec![0, 1, 0, 0],
            vec![1, 0, 0, 0],
            vec![2, 0, 0, 0],
            vec![1],
            vec![0],
        ] {
            let s = hc(b.clone());
            assert!(
                s.summary()
                    .contains("no group: Highlight Correction not read"),
                "{b:?}"
            );
        }

        let sc = |b: Vec<u8>| {
            let n = b.len() as u32;
            gr_style(&gr_with(
                gr_entries(256),
                RICOH_SHADOW_CORRECTION,
                Some((BYTE, n, b)),
            ))
        };
        assert!(sc(vec![0, 0]).is_fixed());
        for (b, level) in [
            (vec![1, 1], "Low"),
            (vec![1, 2], "Medium"),
            (vec![1, 3], "High"),
            (vec![2, 4], "Auto"),
        ] {
            let s = sc(b.clone());
            assert!(s.group_key().is_some(), "{b:?}");
            let want = format!("not fixed: Shadow Correction {level};");
            assert!(s.summary().contains(&want), "{b:?}: {}", s.summary());
        }
        for b in [
            vec![0],
            vec![1],
            vec![2],
            vec![1, 9],
            vec![1, 0],
            vec![0, 1],
        ] {
            assert_eq!(sc(b.clone()).group_key(), None, "{b:?}");
        }

        let mut shifted = vec![0u8; 18];
        shifted[RICOH_WB_SHIFT_AB] = 0xff;
        shifted[RICOH_WB_SHIFT_GM] = 0x02;
        let s = gr_style(&gr_with(
            gr_entries(256),
            RICOH_COLOR_INFO,
            Some((UNDEFINED, 18, shifted)),
        ));
        assert_eq!(s.group_key().as_deref(), Some("Ricoh Standard"));
        assert!(
            s.summary()
                .contains("not fixed: White Balance Shift A-B -1, White Balance Shift G-M +2;")
        );

        let lens = |b: Vec<u8>| {
            let n = b.len() as u32;
            gr_style(&gr_with(
                gr_entries(256),
                RICOH_LENS_CORR,
                Some((BYTE, n, b)),
            ))
        };
        assert_eq!(lens(vec![0, 0, 0, 0]).peripheral_correction, Some(false));
        assert_eq!(lens(vec![0, 0]).peripheral_correction, None);
        assert_eq!(lens(vec![0, 0, 5]).peripheral_correction, None);
        assert_eq!(
            lens(vec![0, 0, 0, 0]).summary(),
            "Ricoh Standard (fixed); peripheral correction off"
        );
    }

    /// A tag the reader expects and cannot find, or finds too short, is
    /// a setting not known: no group, never fixed.
    #[test]
    fn a_gr_tag_missing_is_not_known() {
        for (tag, short) in [
            (RICOH_HIGHLIGHT_CORRECTION, None),
            (RICOH_SHADOW_CORRECTION, None),
            (RICOH_IMAGE_CONTROL_PARAMS, None),
            (RICOH_COLOR_INFO, Some((UNDEFINED, 17, vec![0; 17]))),
            (RICOH_COLOR_INFO, None),
        ] {
            let gone = gr_style(&gr_with(gr_entries(256), tag, None));
            assert_eq!(gone.group_key(), None, "{tag:04x}");
            assert!(gone.summary().contains("not read"), "{}", gone.summary());
            if let Some(v) = short {
                let s = gr_style(&gr_with(gr_entries(256), tag, Some(v)));
                assert_eq!(s.group_key(), None, "{tag:04x}");
            }
        }
        // The lens's correction missing says nothing either way.
        let s = gr_style(&gr_with(gr_entries(256), RICOH_LENS_CORR, None));
        assert_eq!((s.is_fixed(), s.peripheral_correction), (true, None));
        assert_eq!(s.summary(), "Ricoh Standard (fixed)");
    }

    /// The note is found as the Exif IFD's MakerNote too, with Pentax's
    /// header, and big-endian; a GR IIIx and a GR IV are read as the
    /// GR III is.
    #[test]
    fn a_gr_note_is_found_where_the_dng_keeps_it() {
        let entries = gr_entries(262);
        for model in ["RICOH GR IIIx", "RICOH GR IV", "RICOH GR III HDF"] {
            let s = read_bytes(gr_dng(model, gr_note(&entries), &[]))
                .unwrap()
                .unwrap();
            assert_eq!(
                s.group_key().as_deref(),
                Some("Ricoh Positive Film"),
                "{model}"
            );
        }
        let pentax = [&b"PENTAX \0II"[..], &ifd_bytes(10, &entries)].concat();
        let s = read_bytes(gr_dng("RICOH GR III", pentax, &[]))
            .unwrap()
            .unwrap();
        assert_eq!(s.group_key().as_deref(), Some("Ricoh Positive Film"));

        let big: Vec<_> = entries
            .iter()
            .map(|(tag, typ, count, b)| {
                let b = match *typ {
                    SHORT => b.chunks(2).flat_map(|c| [c[1], c[0]]).collect(),
                    LONG => b.chunks(4).flat_map(|c| [c[3], c[2], c[1], c[0]]).collect(),
                    _ if *tag == RICOH_IMAGE_CONTROL_PARAMS => {
                        b.chunks(2).flat_map(|c| [c[1], c[0]]).collect()
                    }
                    _ => b.clone(),
                };
                (*tag, *typ, *count, b)
            })
            .collect();
        let note = [&b"RICOH\0MM"[..], &ifd_bytes_in(8, &big, true)].concat();
        let s = read_bytes(gr_dng("RICOH GR III", note, &[]))
            .unwrap()
            .unwrap();
        assert_eq!(s.group_key().as_deref(), Some("Ricoh Positive Film"));
        assert!(s.is_fixed(), "{s:?}");

        // In the Exif IFD instead, with other private data in IFD0.
        let note = gr_note(&entries);
        let first = |at: u32| {
            ifd_bytes(
                8,
                &[
                    ascii(TAG_MAKE, "RICOH IMAGING COMPANY, LTD."),
                    ascii(TAG_MODEL, "RICOH GR III"),
                    (TAG_DNG_VERSION, BYTE, 4, vec![1, 4, 0, 0]),
                    (TAG_DNG_PRIVATE_DATA, BYTE, 8, b"Other\0\0\0".to_vec()),
                    long(TAG_EXIF_IFD, at),
                ],
            )
        };
        let exif_at = 8 + first(0).len();
        let mut file = b"II*\0".to_vec();
        file.extend_from_slice(&8u32.to_le_bytes());
        file.extend(first(exif_at as u32));
        file.extend(ifd_bytes(
            exif_at,
            &[(TAG_MAKER_NOTE, UNDEFINED, note.len() as u32, note)],
        ));
        let s = read_bytes(file.clone()).unwrap().unwrap();
        assert_eq!(s.group_key().as_deref(), Some("Ricoh Positive Film"));
        let lines = style_debug_stream(Cursor::new(file)).unwrap();
        assert!(lines[0].contains("MakerNote RICOH II"), "{}", lines[0]);
    }

    /// A Pentax body of Ricoh's make is not read, as before; a GR's DNG
    /// a converter wrote, or one with no note we read, is the maker and
    /// no style.
    #[test]
    fn a_gr_dng_not_the_cameras_own_has_no_style() {
        let note = gr_note(&gr_entries(256));
        assert_eq!(
            read_bytes(gr_dng("PENTAX K-1", note.clone(), &[])).unwrap(),
            None
        );
        assert_eq!(
            read_bytes(gr_dng("GR II", note.clone(), &[])).unwrap(),
            None
        );
        let bare = |file: Vec<u8>| {
            let s = read_bytes(file).unwrap().unwrap();
            assert_eq!(
                (s.maker, s.style.as_deref(), s.group_key()),
                (Maker::Ricoh, None, None)
            );
            assert_eq!(s.summary(), "Ricoh, no style");
        };
        bare(gr_dng(
            "RICOH GR III",
            note.clone(),
            &[ascii(TAG_ORIGINAL_RAW_FILE_NAME, "R0001.DNG")],
        ));
        bare(gr_dng("RICOH GR III", b"Adobe\0MakN".to_vec(), &[]));
        // No DNG version: not a GR's own DNG.
        bare(tiff(&[
            ascii(TAG_MAKE, "RICOH IMAGING COMPANY, LTD."),
            ascii(TAG_MODEL, "RICOH GR III"),
            (TAG_DNG_PRIVATE_DATA, BYTE, note.len() as u32, note.clone()),
        ]));
        bare(gr_dng("RICOH GR III", b"Ricoh\0\0\0\0\0".to_vec(), &[]));
        bare(gr_dng("RICOH GR III", b"RICOH\0XX\0\0".to_vec(), &[]));
    }

    /// The debug lines name where the note was and give each tag's type,
    /// count, and bytes, and every entry in short; nothing for a file
    /// not a GR's.
    #[test]
    fn a_gr_debug_line_gives_the_bytes_read() {
        let entries = gr_with(
            gr_entries(262),
            RICOH_IMAGE_CONTROL_PARAMS,
            gr_params(&[(3, -1)]),
        );
        let file = gr_dng("RICOH GR III", gr_note(&entries), &[]);
        let lines = style_debug_stream(Cursor::new(file)).unwrap();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("style debug   RICOH GR III: DNGPrivateData RICOH II"));
        assert!(lines[0].contains(" 004f t3 n1 0601"), "{}", lines[0]);
        assert!(
            lines[0].contains(" 0247 t7 n44 000000000000ffff0000000000000080008000000000ffff"),
            "{}",
            lines[0]
        );
        assert!(lines[0].contains(" 0079 t1 n2 0000"));
        assert!(lines[0].contains(" also 001f absent"));
        assert!(lines[1].contains(" 0005:4:1=07000000"), "{}", lines[1]);
        let other = tiff(&[ascii(TAG_MAKE, "Canon")]);
        assert!(style_debug_stream(Cursor::new(other)).unwrap().is_empty());
        let none = gr_dng("RICOH GR III", b"Adobe\0MakN".to_vec(), &[]);
        let lines = style_debug_stream(Cursor::new(none)).unwrap();
        assert!(lines[0].contains("no Ricoh or Pentax maker note; DNGPrivateData 41646f6265"));
    }

    /// A GR's DNG cut short anywhere, or with any byte of its note
    /// changed, reads or fails; it never panics, and its debug lines
    /// neither.
    #[test]
    fn a_damaged_gr_dng_never_panics() {
        let file = gr_dng("RICOH GR III", gr_note(&gr_entries(262)), &[]);
        for n in 0..file.len() {
            let _ = read_bytes(file[..n].to_vec());
            let _ = style_debug_stream(Cursor::new(&file[..n]));
        }
        let note_at = file.windows(8).position(|w| w == b"RICOH\0II").unwrap();
        for i in note_at..file.len() {
            for v in [0x00, 0x7f, 0x80, 0xff] {
                let mut bad = file.clone();
                bad[i] = v;
                let _ = read_bytes(bad.clone());
                let _ = style_debug_stream(Cursor::new(bad));
            }
        }
    }

    /// The fuzzer's ways in read what the DNG's reading does: the note's
    /// bytes alone give the style the whole file gives, and bytes not a
    /// note give none.
    #[test]
    fn a_gr_note_read_alone_reads_as_in_its_dng() {
        let entries = gr_with(
            gr_entries(267),
            RICOH_IMAGE_CONTROL_PARAMS,
            gr_params(&[(0, 2)]),
        );
        let note = gr_note(&entries);
        let file = gr_dng("RICOH GR III", note.clone(), &[]);
        let whole = camera_style_bytes(&file).unwrap().unwrap();
        assert_eq!(ricoh_style_of_note(&note).unwrap(), Some(whole.clone()));
        assert_eq!(whole.group_key().as_deref(), Some("Ricoh Negative Film"));
        assert_eq!(ricoh_style_of_note(b"Nikon\0\x02").unwrap(), None);
        assert!(ricoh_style_of_note(b"RICOH\0II\xff\xff").is_err());
    }

    /// Build a synthetic JPEG with APP1 EXIF, optional APP2 ICC payload,
    /// and a SOF0 header for testing [`jpeg_scan_meta`] and
    /// [`fujifilm_external_jpeg_from_meta`].
    #[allow(clippy::too_many_arguments)]
    fn ext_test_jpeg(
        make: &str,
        model: &str,
        software: Option<&str>,
        orientation: u16,
        dt: Option<&str>,
        color_space: Option<u16>,
        note: Vec<u8>,
        icc: Option<&[u8]>,
        dims: (u16, u16),
    ) -> Vec<u8> {
        let mut ifd0_entries = vec![
            ascii(TAG_MAKE, make),
            ascii(TAG_MODEL, model),
            short(TAG_ORIENTATION, orientation),
        ];
        if let Some(sw) = software {
            ifd0_entries.push(ascii(TAG_SOFTWARE, sw));
        }
        let ifd0_placeholder = {
            let mut tmp = ifd0_entries.clone();
            tmp.push(long(TAG_EXIF_IFD, 0));
            ifd_bytes(8, &tmp)
        };
        let exif_at = 8 + ifd0_placeholder.len();
        ifd0_entries.push(long(TAG_EXIF_IFD, exif_at as u32));

        let mut exif_entries = Vec::new();
        if let Some(dt) = dt {
            exif_entries.push(ascii(TAG_DATE_TIME_ORIGINAL, dt));
        }
        if let Some(cs) = color_space {
            exif_entries.push(short(TAG_COLOR_SPACE, cs));
        }
        exif_entries.push((TAG_MAKER_NOTE, UNDEFINED, note.len() as u32, note));

        let mut tiff = b"II*\0".to_vec();
        tiff.extend_from_slice(&8u32.to_le_bytes());
        tiff.extend(ifd_bytes(8, &ifd0_entries));
        tiff.extend(ifd_bytes(exif_at, &exif_entries));

        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend(tiff);

        let mut jpeg = vec![0xff, 0xd8];
        jpeg.extend_from_slice(&[0xff, 0xe1]);
        jpeg.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
        jpeg.extend(app1);
        if let Some(icc_bytes) = icc {
            let mut app2 = b"ICC_PROFILE\0\x01\x01".to_vec();
            app2.extend_from_slice(icc_bytes);
            jpeg.extend_from_slice(&[0xff, 0xe2]);
            jpeg.extend_from_slice(&((app2.len() + 2) as u16).to_be_bytes());
            jpeg.extend(app2);
        }
        // SOF0: precision(1) + height(2) + width(2) + components(1)
        jpeg.extend_from_slice(&[0xff, 0xc0, 0x00, 0x08, 0x08]);
        jpeg.extend_from_slice(&dims.1.to_be_bytes());
        jpeg.extend_from_slice(&dims.0.to_be_bytes());
        jpeg.push(3);
        jpeg.extend_from_slice(&[0xff, 0xda, 0x00, 0x02]);
        jpeg
    }

    fn scan_meta(jpeg: &[u8]) -> JpegMeta {
        let mut c = Cursor::new(jpeg);
        jpeg_scan_meta(&mut c, 0, jpeg.len() as u64).unwrap()
    }

    #[test]
    fn fujifilm_external_jpeg_validates_and_reads_lowered_lift() {
        // Raw embedded JPEG: X-H2, Astia, Manual DR200 (lift 1.0), WB Auto.
        let raw_note = fuji_note(&[
            short(FUJI_FILM_MODE, 0x130),
            short(FUJI_DYNAMIC_RANGE_SETTING, 1),
            short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 200),
            short(FUJI_WHITE_BALANCE, 0),
        ]);
        let raw_jpeg = ext_test_jpeg(
            "FUJIFILM",
            "X-H2",
            Some("Digital Camera X-H2 Ver5.30"),
            1,
            Some("2026:03:01 12:00:00"),
            Some(1),
            raw_note,
            None,
            (7728, 5152),
        );
        let raw_meta = scan_meta(&raw_jpeg);

        // Valid external JPEG: Classic Neg., lowered DR100 (lift None), same WB & shot.
        let ext_note = fuji_note(&[
            short(FUJI_FILM_MODE, 0x800),
            short(FUJI_DYNAMIC_RANGE_SETTING, 1),
            short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 100),
            short(FUJI_WHITE_BALANCE, 0),
        ]);
        let ok_jpeg = ext_test_jpeg(
            "FUJIFILM",
            "X-H2",
            Some("Digital Camera X-H2 Ver5.30"),
            1,
            Some("2026:03:01 12:00:00"),
            Some(1),
            ext_note.clone(),
            None,
            (7728, 5152),
        );
        let got = fujifilm_external_jpeg_from_meta("X-H2", &raw_meta, &scan_meta(&ok_jpeg))
            .unwrap()
            .expect("valid external JPEG");
        assert_eq!(
            got.style.group_key().as_deref(),
            Some("Fujifilm Classic Neg.")
        );
        assert!(got.style.is_fixed());
        assert_eq!(got.lift, Some(0.0));

        // Orientation-swapped matching aspect ratio (portrait 6 with swapped SOF dims) passes.
        let rotated_ok = ext_test_jpeg(
            "FUJIFILM",
            "X-H2",
            Some("Digital Camera X-H2 Ver5.30"),
            6,
            Some("2026:03:01 12:00:00"),
            Some(1),
            ext_note.clone(),
            None,
            (5152, 7728),
        );
        assert!(
            fujifilm_external_jpeg_from_meta("X-H2", &raw_meta, &scan_meta(&rotated_ok))
                .unwrap()
                .is_some()
        );

        // Rejections: model, DateTimeOriginal, third-party Software, ColorSpace,
        // ASCII Adobe RGB ICC, UTF-16BE Display P3 ICC, cropped aspect ratio, mismatched WB.
        let cases: Vec<(&str, Vec<u8>)> = vec![
            (
                "wrong model",
                ext_test_jpeg(
                    "FUJIFILM",
                    "X-T5",
                    Some("Digital Camera X-T5 Ver1.00"),
                    1,
                    Some("2026:03:01 12:00:00"),
                    Some(1),
                    ext_note.clone(),
                    None,
                    (7728, 5152),
                ),
            ),
            (
                "wrong DateTimeOriginal",
                ext_test_jpeg(
                    "FUJIFILM",
                    "X-H2",
                    Some("Digital Camera X-H2 Ver5.30"),
                    1,
                    Some("2026:03:01 12:00:01"),
                    Some(1),
                    ext_note.clone(),
                    None,
                    (7728, 5152),
                ),
            ),
            (
                "third-party software",
                ext_test_jpeg(
                    "FUJIFILM",
                    "X-H2",
                    Some("Adobe Photoshop Lightroom Classic 14.0"),
                    1,
                    Some("2026:03:01 12:00:00"),
                    Some(1),
                    ext_note.clone(),
                    None,
                    (7728, 5152),
                ),
            ),
            (
                "AdobeRGB ColorSpace",
                ext_test_jpeg(
                    "FUJIFILM",
                    "X-H2",
                    Some("Digital Camera X-H2 Ver5.30"),
                    1,
                    Some("2026:03:01 12:00:00"),
                    Some(65535),
                    ext_note.clone(),
                    None,
                    (7728, 5152),
                ),
            ),
            (
                "ASCII Adobe RGB ICC",
                ext_test_jpeg(
                    "FUJIFILM",
                    "X-H2",
                    Some("Digital Camera X-H2 Ver5.30"),
                    1,
                    Some("2026:03:01 12:00:00"),
                    Some(1),
                    ext_note.clone(),
                    Some(b"desc....Adobe RGB (1998)"),
                    (7728, 5152),
                ),
            ),
            (
                "UTF-16BE Display P3 ICC",
                ext_test_jpeg(
                    "FUJIFILM",
                    "X-H2",
                    Some("Digital Camera X-H2 Ver5.30"),
                    1,
                    Some("2026:03:01 12:00:00"),
                    Some(1),
                    ext_note.clone(),
                    Some(b"\0D\0i\0s\0p\0l\0a\0y\0 \0P\x003"),
                    (7728, 5152),
                ),
            ),
            (
                "cropped 16:9 aspect ratio",
                ext_test_jpeg(
                    "FUJIFILM",
                    "X-H2",
                    Some("Digital Camera X-H2 Ver5.30"),
                    1,
                    Some("2026:03:01 12:00:00"),
                    Some(1),
                    ext_note.clone(),
                    None,
                    (7728, 4347),
                ),
            ),
            (
                "different base WB",
                ext_test_jpeg(
                    "FUJIFILM",
                    "X-H2",
                    Some("Digital Camera X-H2 Ver5.30"),
                    1,
                    Some("2026:03:01 12:00:00"),
                    Some(1),
                    fuji_note(&[
                        short(FUJI_FILM_MODE, 0x800),
                        short(FUJI_DYNAMIC_RANGE_SETTING, 1),
                        short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 100),
                        short(FUJI_WHITE_BALANCE, 0x100),
                    ]),
                    None,
                    (7728, 5152),
                ),
            ),
        ];
        for (why, jpeg) in cases {
            assert_eq!(
                fujifilm_external_jpeg_from_meta("X-H2", &raw_meta, &scan_meta(&jpeg)).unwrap(),
                None,
                "{why} should be rejected"
            );
        }
    }

    /// Only a JPEG the camera signed is taken: not one an editor saved,
    /// whatever its name, one with no Software, or one signed as another
    /// body.
    #[test]
    fn an_external_jpeg_is_signed_by_its_camera() {
        for (model, version) in [
            ("X-T2", "Ver1.10"),
            ("X-T4", "Ver2.12"),
            ("X100VI", "Ver1.21"),
            ("GFX100S II", "Ver1.20"),
        ] {
            let software = format!("Digital Camera {model} {version}");
            assert!(is_camera_software(&software, model), "{software}");
        }
        let jpeg = |software: Option<&str>| {
            scan_meta(&ext_test_jpeg(
                "FUJIFILM",
                "X-H2",
                software,
                1,
                Some("2026:03:01 12:00:00"),
                Some(1),
                fuji_note(&[
                    short(FUJI_FILM_MODE, 0x130),
                    short(FUJI_DYNAMIC_RANGE_SETTING, 1),
                    short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 100),
                    short(FUJI_WHITE_BALANCE, 0),
                ]),
                None,
                (7728, 5152),
            ))
        };
        let signed = jpeg(Some("Digital Camera X-H2 Ver5.30"));
        let taken = |software| {
            fujifilm_external_jpeg_from_meta("X-H2", &signed, &jpeg(software))
                .unwrap()
                .is_some()
        };
        assert!(taken(Some("Digital Camera X-H2 Ver5.33")));
        for software in [
            None,
            Some("Windows Photo Editor 10.0.10011.16384"),
            Some("digiKam-8.4.0"),
            Some("Pixelmator Pro 3.6"),
            Some("SILKYPIX Developer Studio"),
            Some("Adobe Photoshop Lightroom Classic 14.0"),
            Some("Digital Camera X-H2S Ver5.30"),
            Some("Digital Camera"),
        ] {
            assert!(!taken(software), "{software:?}");
        }
    }

    /// A RAF of an X-H2, `jpeg` embedded and its own size given in its
    /// metadata as height, then width.
    fn ext_test_raf(jpeg: &[u8], (w, h): (u16, u16)) -> Vec<u8> {
        let mut raf = vec![0u8; RAF_HEAD];
        raf[..RAF_MAGIC.len()].copy_from_slice(RAF_MAGIC);
        raf[RAF_MODEL.start..RAF_MODEL.start + 4].copy_from_slice(b"X-H2");
        let mut section = 1u32.to_be_bytes().to_vec();
        section.extend([0x01, 0x11, 0x00, 0x04]);
        section.extend(h.to_be_bytes());
        section.extend(w.to_be_bytes());
        let words = [
            RAF_HEAD as u32,
            jpeg.len() as u32,
            (RAF_HEAD + jpeg.len()) as u32,
            section.len() as u32,
        ];
        for (at, word) in (84..).step_by(4).zip(words) {
            raf[at..at + 4].copy_from_slice(&word.to_be_bytes());
        }
        raf.extend(jpeg);
        raf.extend(section);
        raf
    }

    /// A JPEG beside a raw is taken from half the embedded one's size
    /// each way up to the raw's own, read from the RAF, and no smaller
    /// or larger.
    #[test]
    fn an_external_jpeg_is_no_larger_than_the_raw_nor_far_smaller_than_its_own() {
        let jpeg = |film: u16, dims| {
            ext_test_jpeg(
                "FUJIFILM",
                "X-H2",
                Some("Digital Camera X-H2 Ver5.30"),
                1,
                Some("2026:03:01 12:00:00"),
                Some(1),
                fuji_note(&[
                    short(FUJI_FILM_MODE, film),
                    short(FUJI_DYNAMIC_RANGE_SETTING, 1),
                    short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 100),
                    short(FUJI_WHITE_BALANCE, 0),
                ]),
                None,
                dims,
            )
        };
        let dir = std::env::temp_dir().join(format!("greycard-ext-size-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (raw, beside) = (dir.join("a.RAF"), dir.join("a.jpg"));
        std::fs::write(&raw, ext_test_raf(&jpeg(0x130, (4416, 2944)), (7728, 5152))).unwrap();
        for (dims, taken) in [
            ((7728, 5152), true),
            ((3888, 2592), true),
            ((2208, 1472), true),
            ((2100, 1400), false),
            ((300, 200), false),
            ((7734, 5156), false),
            ((60000, 40000), false),
        ] {
            std::fs::write(&beside, jpeg(0x800, dims)).unwrap();
            let got = read_fujifilm_external_jpeg(&raw, &beside).unwrap();
            assert_eq!(got.is_some(), taken, "{dims:?}");
        }
        crate::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn fujifilm_external_jpeg_respects_wb_shift_in_raw_rules() {
        let shift_tag = |r: i32, b: i32| {
            let mut bytes = Vec::with_capacity(8);
            bytes.extend_from_slice(&(r * 20).to_le_bytes());
            bytes.extend_from_slice(&(b * 20).to_le_bytes());
            (FUJI_WHITE_BALANCE_SHIFT, SLONG, 2, bytes)
        };
        let make_meta = |model: &str, film: u16, shift: (i32, i32)| {
            let note = fuji_note(&[
                short(FUJI_FILM_MODE, film),
                short(FUJI_DYNAMIC_RANGE_SETTING, 1),
                short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 100),
                short(FUJI_WHITE_BALANCE, 0),
                shift_tag(shift.0, shift.1),
            ]);
            scan_meta(&ext_test_jpeg(
                "FUJIFILM",
                model,
                Some(&format!("Digital Camera {model} Ver1.00")),
                1,
                Some("2026:03:01 12:00:00"),
                Some(1),
                note,
                None,
                (6000, 4000),
            ))
        };

        // X-H2 (FUJI_SHIFT_IN_RAW): unshifted raw + shifted ext -> shift belongs to the look.
        let raw0 = make_meta("X-H2", 0x130, (0, 0));
        let ext_shifted = make_meta("X-H2", 0x800, (2, -3));
        let got = fujifilm_external_jpeg_from_meta("X-H2", &raw0, &ext_shifted)
            .unwrap()
            .expect("unshifted raw + shifted external JPEG");
        assert_eq!(got.style.recipe.as_deref(), Some("WB R+2 B-3"));
        assert!(!got.style.is_fixed());

        // X-H2: shifted raw + different external shift -> rejected.
        let raw_shifted = make_meta("X-H2", 0x130, (1, -1));
        assert_eq!(
            fujifilm_external_jpeg_from_meta("X-H2", &raw_shifted, &ext_shifted).unwrap(),
            None
        );

        // X-H2: shifted raw + identical external shift -> accepted, shift stays out of look.
        let ext_same = make_meta("X-H2", 0x800, (1, -1));
        let got = fujifilm_external_jpeg_from_meta("X-H2", &raw_shifted, &ext_same)
            .unwrap()
            .expect("matching shift on FUJI_SHIFT_IN_RAW");
        assert_eq!(got.style.recipe, None);
        assert!(got.style.is_fixed());

        // X-T3 (not in FUJI_SHIFT_IN_RAW): shifted raw + different ext -> accepted, shift in look.
        let xt3_raw = make_meta("X-T3", 0x130, (1, -1));
        let xt3_ext = make_meta("X-T3", 0x800, (2, -3));
        let got = fujifilm_external_jpeg_from_meta("X-T3", &xt3_raw, &xt3_ext)
            .unwrap()
            .expect("non-FUJI_SHIFT_IN_RAW body");
        assert_eq!(got.style.recipe.as_deref(), Some("WB R+2 B-3"));
    }

    #[test]
    fn jpeg_scan_meta_reads_both_buffered_head_and_seek_fallback() {
        let note = fuji_note(&[short(FUJI_FILM_MODE, 0x800)]);
        let base = ext_test_jpeg(
            "FUJIFILM",
            "X-H2",
            None,
            1,
            Some("2026:03:01 12:00:00"),
            Some(1),
            note,
            None,
            (7728, 5152),
        );
        // Fast path: all markers within JPEG_HEAD (160 KB).
        let fast = scan_meta(&base);
        assert!(fast.exif.is_some());
        assert_eq!(fast.dims, Some((7728, 5152)));

        // Seek fallback: insert 3 × 60 KB dummy APP0 segments before SOF0 so
        // SOF0 sits past JPEG_HEAD (160 KB) while EXIF is in the head.
        let sof_pos = base.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
        let mut big = base[..sof_pos].to_vec();
        for _ in 0..3 {
            let payload_len = 60_000usize;
            big.extend_from_slice(&[0xff, 0xe0]);
            big.extend_from_slice(&((payload_len + 2) as u16).to_be_bytes());
            big.resize(big.len() + payload_len, 0);
        }
        big.extend_from_slice(&base[sof_pos..]);
        assert!(big.len() as u64 > JPEG_HEAD);
        let fallback = scan_meta(&big);
        assert_eq!(fallback.exif, fast.exif);
        assert_eq!(fallback.dims, Some((7728, 5152)));
    }
}
