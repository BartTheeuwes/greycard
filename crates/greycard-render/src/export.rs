//! Export: the finished picture in a chosen format, size and color
//! space, with the profile that says which. The desktop's file
//! chooser for where it goes is the window's, in `chooser`.

use crate::border::Border;
use crate::finish;
use crate::watermark::{Channel, Mark};
use anyhow::{Context, Result, bail};
use greycard_core::RgbSpace;
use greycard_core::color::{CAT, WORKING_SPACE};
use greycard_core::decode::RawMetadata;
use greycard_core::develop::sharpen;
pub use greycard_core::exif::Rights;
use greycard_core::exif::{self, Provenance, Tags};
use greycard_core::image::WorkingImage;
use std::path::Path;

/// What an export does when a file of that name is already there,
/// and what it decided ([`greycard_core::output::Resolved`]). The
/// engine holds them, since the command line writes files too and the
/// policy is one thing, not two.
pub use greycard_core::output::OnExists;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// 8-bit, lossy, with a quality.
    Jpeg,
    /// 8-bit, lossless.
    Png,
    /// 16-bit, lossless.
    Tiff,
    /// 8-bit, lossless: the 16-bit TIFF's file but for the samples'
    /// size, dithered as a PNG is.
    Tiff8,
    /// 8-bit, lossless; WebP's lossy mode is libwebp's, a C library,
    /// and not here.
    WebP,
    /// 16-bit, lossy with a quality, and lossless at the quality's top
    /// ([`jxl::distance`]).
    JpegXl,
}

impl Format {
    pub const ALL: [Format; 6] = [
        Format::Jpeg,
        Format::Png,
        Format::Tiff8,
        Format::Tiff,
        Format::WebP,
        Format::JpegXl,
    ];

    /// The name the panel shows.
    pub fn name(self) -> &'static str {
        match self {
            Format::Jpeg => "JPEG",
            Format::Png => "PNG",
            Format::Tiff => "TIFF 16-bit",
            Format::Tiff8 => "TIFF 8-bit",
            Format::WebP => "WebP",
            Format::JpegXl => "JPEG XL",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.name() == name)
    }

    pub fn extension(self) -> &'static str {
        match self {
            Format::Jpeg => "jpg",
            Format::Png => "png",
            Format::Tiff | Format::Tiff8 => "tif",
            Format::WebP => "webp",
            Format::JpegXl => "jxl",
        }
    }

    /// Whether the sheet's Quality says anything of the file.
    pub fn has_quality(self) -> bool {
        matches!(self, Format::Jpeg | Format::JpegXl)
    }

    /// The format a path's extension asks for: a `.tif` is the 16-bit
    /// TIFF ([`Format::over_path`] keeps an 8-bit one asked for).
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "jpg" | "jpeg" => Some(Format::Jpeg),
            "png" => Some(Format::Png),
            "tif" | "tiff" => Some(Format::Tiff),
            "webp" => Some(Format::WebP),
            "jxl" => Some(Format::JpegXl),
            _ => None,
        }
    }

    /// The format to write `path` in when `self` was asked for: the one
    /// its extension names, but `self` where the two share an
    /// extension (an 8-bit TIFF to a `.tif`); `self` when it names none.
    pub fn over_path(self, path: &Path) -> Self {
        match Self::from_path(path) {
            Some(f) if f.extension() == self.extension() => self,
            Some(f) => f,
            None => self,
        }
    }

    /// The file chooser's filter for the format.
    #[cfg(any(test, feature = "testing"))]
    pub fn globs(self) -> &'static [&'static str] {
        match self {
            Format::Jpeg => &["*.jpg", "*.jpeg"],
            Format::Png => &["*.png"],
            Format::Tiff | Format::Tiff8 => &["*.tif", "*.tiff"],
            Format::WebP => &["*.webp"],
            Format::JpegXl => &["*.jxl"],
        }
    }
}

/// Adobe RGB (1998)'s transfer function: a pure power, 563/256. The
/// monitor profile of the same name reads this too.
pub const ADOBE_RGB_GAMMA: f64 = 563.0 / 256.0;

/// ProPhoto RGB's transfer function as its common profile (the one
/// Photoshop and Lightroom embed) has it: a pure power, 1.8 as a
/// profile's single gamma entry holds it, 461/256. ROMM RGB's own
/// encoding (ISO 22028-2) is linear, by 16, under 1/512 and the same
/// power over it; the two meet at 1/512 and part only in the deepest
/// shadow, under an encoded 1/32. A file is read through its profile,
/// so we encode the curve the profile everyone embeds says.
pub const PROPHOTO_GAMMA: f64 = 461.0 / 256.0;

/// The output's primaries and transfer function. sRGB, Display P3 and
/// Rec.2020 take the sRGB curve; Adobe RGB and ProPhoto RGB take their
/// own gammas. The embedded profile says which.
///
/// ProPhoto's white is D50 and the working space's D65: its matrix
/// adapts by Bradford ([`CAT`]), as every profile's colorants do on
/// their way to the connection space, so a color is the same light
/// in each.
///
/// A grey space ([`Space::GREY`]) is one channel under a curve of its
/// own: the picture is finished as for sRGB and taken to its [`luma`]
/// at the end, so color anywhere in it, toning and grain's dyes among
/// it, is dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Space {
    Srgb,
    DisplayP3,
    Rec2020,
    AdobeRgb,
    ProPhotoRgb,
    GreyGamma22,
}

impl Space {
    /// The color spaces.
    pub const ALL: [Space; 5] = [
        Space::Srgb,
        Space::DisplayP3,
        Space::Rec2020,
        Space::AdobeRgb,
        Space::ProPhotoRgb,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Space::Srgb => "sRGB",
            Space::DisplayP3 => "Display P3",
            Space::Rec2020 => "Rec.2020",
            Space::AdobeRgb => "Adobe RGB",
            Space::ProPhotoRgb => "ProPhoto RGB",
            Space::GreyGamma22 => "Gray Gamma 2.2",
        }
    }

    /// The name its profile gives itself. Adobe's names are its marks,
    /// and ProPhoto is Kodak's: the profile says "compatible", as
    /// darktable's and RawTherapee's do.
    fn description(self) -> &'static str {
        match self {
            Space::AdobeRgb => "Adobe RGB (compatible)",
            Space::ProPhotoRgb => "ProPhoto RGB (compatible)",
            Space::GreyGamma22 => "Gray Gamma 2.2 (compatible)",
            _ => self.name(),
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .chain(Self::GREY)
            .find(|s| s.name() == name)
    }

    /// The grey spaces.
    pub const GREY: [Space; 1] = [Space::GreyGamma22];

    pub fn is_grey(self) -> bool {
        Self::GREY.contains(&self)
    }

    /// The color space a grey one's picture is finished in, sRGB, for
    /// what shows or hands over the picture in color; a color space is
    /// its own.
    pub fn in_color(self) -> Space {
        if self.is_grey() { Space::Srgb } else { self }
    }

    /// The primaries; sRGB's for a grey space, whose picture is finished
    /// as sRGB's is.
    pub(crate) fn rgb(self) -> RgbSpace {
        match self {
            Space::Srgb => RgbSpace::SRGB,
            Space::DisplayP3 => RgbSpace::DISPLAY_P3,
            Space::Rec2020 => RgbSpace::REC2020,
            Space::AdobeRgb => RgbSpace::ADOBE_RGB,
            Space::ProPhotoRgb => RgbSpace::PROPHOTO,
            Space::GreyGamma22 => RgbSpace::SRGB,
        }
    }

    /// The gamma of a space whose transfer function is a pure power;
    /// `None` for the spaces under the sRGB curve.
    fn gamma(self) -> Option<f64> {
        match self {
            // 2.2 as a profile's single gamma entry holds it, in 256ths.
            Space::AdobeRgb | Space::GreyGamma22 => Some(ADOBE_RGB_GAMMA),
            Space::ProPhotoRgb => Some(PROPHOTO_GAMMA),
            Space::Srgb | Space::DisplayP3 | Space::Rec2020 => None,
        }
    }

    /// A value the finish encoded with the sRGB curve, recoded with
    /// this space's own. The finish encodes every picture with the
    /// sRGB curve (its curves and look tables work on that encoding);
    /// the spaces under it keep the value as it is, so their files are
    /// what they were.
    pub fn recode(self, v: f32) -> f32 {
        match self.gamma() {
            None => v,
            Some(g) => crate::finish::decode(v).max(0.0).powf((1.0 / g) as f32),
        }
    }

    /// The working space to this one, linear, rows.
    pub fn matrix(self) -> [[f32; 3]; 3] {
        WORKING_SPACE
            .to_space_matrix(&self.rgb(), CAT)
            .expect("the working space reaches every output space")
            .rows
            .map(|row| row.map(|v| v as f32))
    }

    /// An ICC profile for the space: its primaries and white, its
    /// transfer curve, and its name. Built once a process: lcms stamps the
    /// header with the second the profile was made, so two builds
    /// straddling a tick differ in four bytes, and an export's profile
    /// and a check of it a moment later must be the same bytes.
    ///
    /// A version 2 profile, built as Lightroom's and the common sRGB
    /// and Adobe RGB profiles are: Windows' photo viewer ignores a
    /// version 4 one and shows the file unmanaged.
    pub fn icc(self) -> Result<Vec<u8>> {
        self.cached_icc(false)
    }

    /// The profile of the encoding the finish hands the display table:
    /// the space's primaries under the sRGB curve, the same colors as
    /// `icc()` for the spaces that take it, in lcms's own version 4
    /// bytes since only lcms reads it. For Adobe RGB and ProPhoto RGB
    /// it differs in the curve too, and the table reading the finish's
    /// values through it shows the colors the file's own values
    /// (`recode`) hold.
    pub fn finish_icc(self) -> Result<Vec<u8>> {
        self.in_color().cached_icc(true)
    }

    fn cached_icc(self, finish: bool) -> Result<Vec<u8>> {
        static BUILT: [std::sync::OnceLock<Vec<u8>>; 12] =
            [const { std::sync::OnceLock::new() }; 12];
        let slot = &BUILT[self as usize * 2 + usize::from(finish)];
        if let Some(bytes) = slot.get() {
            return Ok(bytes.clone());
        }
        let bytes = if finish {
            self.build_finish_icc()?
        } else if self.is_grey() {
            self.build_grey_icc()?
        } else {
            self.build_icc()?
        };
        Ok(slot.get_or_init(|| bytes).clone())
    }

    /// The version 4 profile lcms builds from the primaries, with
    /// parametric curves: the finish's view, which only lcms reads,
    /// and the colorants the exported profile copies.
    fn v4_profile(self, finish: bool) -> Result<lcms2::Profile> {
        use lcms2::{CIExyY, CIExyYTRIPLE, Locale, MLU, Profile, Tag, TagSignature, ToneCurve};
        let s = self.rgb();
        let point = |x: f64, y: f64| CIExyY { x, y, Y: 1.0 };
        let white = point(s.white.x, s.white.y);
        let primaries = CIExyYTRIPLE {
            Red: point(s.red.x, s.red.y),
            Green: point(s.green.x, s.green.y),
            Blue: point(s.blue.x, s.blue.y),
        };
        // The sRGB transfer function, lcms's parametric type 4; or a
        // gamma, type 1.
        let curve = match self.gamma().filter(|_| !finish) {
            Some(g) => ToneCurve::new_parametric(1, &[g])
                .map_err(|e| anyhow::anyhow!("the {} curve: {e}", self.name()))?,
            None => ToneCurve::new_parametric(
                4,
                &[2.4, 1.0 / 1.055, 0.055 / 1.055, 1.0 / 12.92, 0.04045],
            )
            .map_err(|e| anyhow::anyhow!("the sRGB curve: {e}"))?,
        };
        let mut profile = Profile::new_rgb(&white, &primaries, &[&curve, &curve, &curve])
            .map_err(|e| anyhow::anyhow!("building the {} profile: {e}", self.name()))?;
        let mut description = MLU::new(1);
        description.set_text_ascii(self.description(), Locale::none());
        profile.write_tag(TagSignature::ProfileDescriptionTag, Tag::MLU(&description));
        let mut copyright = MLU::new(1);
        copyright.set_text_ascii("No copyright, use freely", Locale::none());
        profile.write_tag(TagSignature::CopyrightTag, Tag::MLU(&copyright));
        Ok(profile)
    }

    fn build_finish_icc(self) -> Result<Vec<u8>> {
        self.v4_profile(true)?
            .icc()
            .map_err(|e| anyhow::anyhow!("writing the {} profile: {e}", self.name()))
    }

    fn build_icc(self) -> Result<Vec<u8>> {
        use lcms2::{
            CIEXYZ, ColorSpaceSignature, Locale, MLU, Profile, ProfileClassSignature, Tag,
            TagSignature, ToneCurve,
        };
        let colorants = self.v4_profile(false)?;
        let colorant = |sig: TagSignature| -> Result<CIEXYZ> {
            match colorants.read_tag(sig) {
                Tag::CIEXYZ(xyz) => Ok(*xyz),
                _ => anyhow::bail!("the {} profile has no {sig:?}", self.name()),
            }
        };
        let s = self.rgb();
        // Version 2's white point is the space's own white, the
        // colorants staying D50 adapted; lcms reads a version 2
        // display profile's white as D50 whatever it says. A D50
        // space's is the connection space's to the digit, which the
        // colorants lcms adapted to it sum to.
        let d50 = greycard_core::illuminant::D50;
        let white = if (s.white.x - d50.x).abs() < 1e-4 && (s.white.y - d50.y).abs() < 1e-4 {
            PCS_D50
        } else {
            CIEXYZ {
                X: s.white.x / s.white.y,
                Y: 1.0,
                Z: (1.0 - s.white.x - s.white.y) / s.white.y,
            }
        };
        // Version 2 has no parametric curves: a single gamma entry is
        // its pure power, and the sRGB curve a table.
        let curve = match self.gamma() {
            Some(g) => ToneCurve::new_parametric(1, &[g])
                .map_err(|e| anyhow::anyhow!("the {} curve: {e}", self.name()))?,
            None => {
                let table: Vec<u16> = (0..1024)
                    .map(|i| {
                        let v = i as f64 / 1023.0;
                        let lin = if v <= 0.04045 {
                            v / 12.92
                        } else {
                            ((v + 0.055) / 1.055).powf(2.4)
                        };
                        (lin * 65535.0).round() as u16
                    })
                    .collect();
                ToneCurve::new_tabulated(&table)
            }
        };
        let mut profile = Profile::new_placeholder();
        // The version first: lcms picks each tag's type by the version
        // when the tag is written.
        profile.set_version(2.1);
        profile.set_device_class(ProfileClassSignature::DisplayClass);
        profile.set_color_space(ColorSpaceSignature::RgbData);
        profile.set_pcs(ColorSpaceSignature::XYZData);
        let mut description = MLU::new(1);
        description.set_text_ascii(self.description(), Locale::none());
        let mut copyright = MLU::new(1);
        copyright.set_text_ascii("No copyright, use freely", Locale::none());
        let written = [
            profile.write_tag(TagSignature::ProfileDescriptionTag, Tag::MLU(&description)),
            profile.write_tag(TagSignature::CopyrightTag, Tag::MLU(&copyright)),
            profile.write_tag(TagSignature::MediaWhitePointTag, Tag::CIEXYZ(&white)),
            profile.write_tag(
                TagSignature::RedColorantTag,
                Tag::CIEXYZ(&colorant(TagSignature::RedColorantTag)?),
            ),
            profile.write_tag(
                TagSignature::GreenColorantTag,
                Tag::CIEXYZ(&colorant(TagSignature::GreenColorantTag)?),
            ),
            profile.write_tag(
                TagSignature::BlueColorantTag,
                Tag::CIEXYZ(&colorant(TagSignature::BlueColorantTag)?),
            ),
            profile.write_tag(TagSignature::RedTRCTag, Tag::ToneCurve(&curve)),
            // One curve the three channels share, as Lightroom's do.
            profile.link_tag(TagSignature::GreenTRCTag, TagSignature::RedTRCTag),
            profile.link_tag(TagSignature::BlueTRCTag, TagSignature::RedTRCTag),
        ];
        anyhow::ensure!(
            written.iter().all(|w| *w),
            "writing the {} profile's tags",
            self.name()
        );
        profile
            .icc()
            .map_err(|e| anyhow::anyhow!("writing the {} profile: {e}", self.name()))
    }

    /// A grey space's profile: version 2, as [`Space::build_icc`]'s is,
    /// one curve, its gamma, and no colorants.
    fn build_grey_icc(self) -> Result<Vec<u8>> {
        use lcms2::{
            ColorSpaceSignature, Locale, MLU, Profile, ProfileClassSignature, Tag, TagSignature,
            ToneCurve,
        };
        let gamma = self
            .gamma()
            .with_context(|| format!("the {} curve", self.name()))?;
        let curve = ToneCurve::new_parametric(1, &[gamma])
            .map_err(|e| anyhow::anyhow!("the {} curve: {e}", self.name()))?;
        let mut profile = Profile::new_placeholder();
        profile.set_version(2.1);
        profile.set_device_class(ProfileClassSignature::DisplayClass);
        profile.set_color_space(ColorSpaceSignature::GrayData);
        profile.set_pcs(ColorSpaceSignature::XYZData);
        let mut description = MLU::new(1);
        description.set_text_ascii(self.description(), Locale::none());
        let mut copyright = MLU::new(1);
        copyright.set_text_ascii("No copyright, use freely", Locale::none());
        // No primaries to have a white: the connection space's.
        let written = [
            profile.write_tag(TagSignature::ProfileDescriptionTag, Tag::MLU(&description)),
            profile.write_tag(TagSignature::CopyrightTag, Tag::MLU(&copyright)),
            profile.write_tag(TagSignature::MediaWhitePointTag, Tag::CIEXYZ(&PCS_D50)),
            profile.write_tag(TagSignature::GrayTRCTag, Tag::ToneCurve(&curve)),
        ];
        anyhow::ensure!(
            written.iter().all(|w| *w),
            "writing the {} profile's tags",
            self.name()
        );
        profile
            .icc()
            .map_err(|e| anyhow::anyhow!("writing the {} profile: {e}", self.name()))
    }
}

pub mod file_profile;
pub mod jxl;
pub use file_profile::{FileProfile, Refused};

/// What an export's values are in: one of our spaces, or an RGB matrix
/// profile loaded from a file ([`FileProfile`]), whose own bytes the
/// file embeds. The finish takes either to its linear RGB by a matrix
/// from the working space and brings it into that cube by the gamut
/// op, as for any space; only the curve after it and the profile
/// differ.
///
/// A sheet naming a file that does not serve (gone, changed into one
/// we refuse) is [`Output::Unusable`]: kept with its reason so the
/// export refuses it ([`Output::check`]) rather than write the picture
/// in another space.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Output {
    Space(Space),
    File(std::sync::Arc<FileProfile>),
    Unusable {
        path: std::path::PathBuf,
        why: Refused,
    },
}

impl From<Space> for Output {
    fn from(space: Space) -> Self {
        Output::Space(space)
    }
}

impl PartialEq<Space> for Output {
    fn eq(&self, other: &Space) -> bool {
        matches!(self, Output::Space(s) if s == other)
    }
}

impl Output {
    /// The output a sheet names by `key`: a space's name, else a
    /// profile file by its whole path ([`file_key`]), loaded, whatever
    /// its name ends in; none for any other name, as a space from
    /// another version is.
    pub fn from_key(key: &str) -> Option<Output> {
        if let Some(space) = Space::from_name(key) {
            return Some(Output::Space(space));
        }
        let path = file_key(key)?;
        Some(match FileProfile::load(path) {
            Ok(p) => Output::File(p),
            Err(why) => {
                tracing::debug!("the export profile {}: {why}", path.display());
                Output::Unusable {
                    path: path.to_path_buf(),
                    why,
                }
            }
        })
    }

    /// As a sheet keeps it: the space's name, or the file's path.
    pub fn key(&self) -> String {
        match self {
            Output::Space(s) => s.name().to_string(),
            Output::File(p) => p.path().to_string_lossy().into_owned(),
            Output::Unusable { path, .. } => path.to_string_lossy().into_owned(),
        }
    }

    /// The name it goes by: a space's, or a profile's description.
    pub fn name(&self) -> std::borrow::Cow<'_, str> {
        match self {
            Output::Space(s) => s.name().into(),
            Output::File(p) => p.description().into(),
            Output::Unusable { path, .. } => path.to_string_lossy(),
        }
    }

    /// The space, when it is one of ours.
    pub fn space(&self) -> Option<Space> {
        match self {
            Output::Space(s) => Some(*s),
            _ => None,
        }
    }

    /// Whether the export may be written in it, and why not.
    pub fn check(&self) -> Result<()> {
        match self {
            Output::Unusable { path, why } => {
                bail!(
                    "the profile {} cannot be exported to: {why}",
                    path.display()
                )
            }
            _ => Ok(()),
        }
    }

    pub fn is_grey(&self) -> bool {
        self.space().is_some_and(Space::is_grey)
    }

    /// As [`Space::in_color`]: a profile's own.
    pub fn in_color(&self) -> Output {
        match self {
            Output::Space(s) => Output::Space(s.in_color()),
            other => other.clone(),
        }
    }

    /// The working space to this one, linear, rows. An unusable file's
    /// is sRGB's, never written ([`Output::check`]).
    pub fn matrix(&self) -> [[f32; 3]; 3] {
        match self {
            Output::Space(s) => s.matrix(),
            Output::File(p) => p.matrix(),
            Output::Unusable { .. } => Space::Srgb.matrix(),
        }
    }

    /// Channel `channel`'s value the finish encoded with the sRGB
    /// curve, recoded with this output's curve for it
    /// ([`Space::recode`], [`FileProfile::recode`]).
    pub fn recode(&self, channel: usize, v: f32) -> f32 {
        match self {
            Output::Space(s) => s.recode(v),
            Output::File(p) => p.recode(channel, v),
            Output::Unusable { .. } => v,
        }
    }

    /// The profile a file in it embeds: a space's, built, or the
    /// loaded file's bytes as they are.
    pub fn icc(&self) -> Result<Vec<u8>> {
        self.check()?;
        match self {
            Output::Space(s) => s.icc(),
            Output::File(p) => Ok(p.bytes().to_vec()),
            Output::Unusable { .. } => unreachable!("checked"),
        }
    }

    /// The profile of the encoding the finish hands the viewport's
    /// display table ([`Space::finish_icc`]); an unusable file's is
    /// sRGB's, as its matrix is.
    pub fn finish_icc(&self) -> Result<Vec<u8>> {
        match self {
            Output::Space(s) => s.finish_icc(),
            Output::File(p) => p.finish_icc(),
            Output::Unusable { .. } => Space::Srgb.finish_icc(),
        }
    }

    /// Linear sRGB to this output's linear RGB, rows; none for sRGB.
    pub(crate) fn srgb_to_this(&self) -> Option<[[f32; 3]; 3]> {
        if *self == Space::Srgb {
            return None;
        }
        if let Output::Space(s) = self {
            return Some(
                RgbSpace::SRGB
                    .to_space_matrix(&s.rgb(), CAT)
                    .expect("sRGB reaches every output space")
                    .rows
                    .map(|row| row.map(|v| v as f32)),
            );
        }
        let to_working = RgbSpace::SRGB
            .to_space_matrix(&WORKING_SPACE, CAT)
            .expect("sRGB reaches the working space")
            .rows
            .map(|row| row.map(|v| v as f32));
        Some(greycard_core::color::mul3(self.matrix(), to_working))
    }
}

/// The profile file a sheet's color space names, when it names one:
/// a whole path that is no space's name. A relative one names none,
/// as it would be read against wherever the program was started.
pub fn file_key(key: &str) -> Option<&Path> {
    let path = Path::new(key);
    (Space::from_name(key).is_none() && path.is_absolute()).then_some(path)
}

/// The key a sheet keeps a profile file under: its path, when the path
/// is whole and its text reads back as the same path ([`file_key`]);
/// none for one that would not, which a chooser can answer with (a
/// name that is not UTF-8, a relative path).
pub fn key_of_file(path: &Path) -> Option<String> {
    let key = path.to_str()?;
    (file_key(key) == Some(path)).then(|| key.to_string())
}

/// The profile connection space's white, D50, as ICC gives it.
const PCS_D50: lcms2::CIEXYZ = lcms2::CIEXYZ {
    X: 0.9642,
    Y: 1.0,
    Z: 0.8249,
};

/// The grey of a pixel under the sRGB curve: its luma, Y′, Rec. 709's
/// weights (sRGB's luminance weights) on the encoded channels rather
/// than on the linear light. On a neutral pixel the two are the one
/// value; on a toned one luma is the picture desaturated as the sRGB
/// export holds it, and the grey file's light through its profile is
/// that sRGB file's.
pub(crate) fn luma([r, g, b]: [f32; 3]) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// A grey space's sample of a pixel the finish encoded under the sRGB
/// curve: its [`luma`] on `space`'s curve, rounded once.
fn grey_sample<T: Channel>(px: [f32; 3], space: &Output) -> T {
    T::from_f32(space.recode(0, luma(px)) * T::MAX)
}

/// An 8-bit sample of `v`, a value 0 to 1 already on the file's curve,
/// at column `x` and row `y` of the output and in `channel`: rounded
/// after a dither of triangular density one level either side, so a
/// slow ramp comes out as a fine grain between two levels rather than
/// as bands a level apart, its mean the ramp's own.
///
/// Triangular rather than rectangular: its noise is the same at every
/// value, where a rectangular one's vanishes at the levels and so
/// leaves a stripe of clean pixels at each, a band of its own; and
/// white rather than blue, since a JPEG keeps a blue noise's high
/// frequencies least and gave the bands back where white noise kept
/// fewer of them. The price is that a value exactly on a level is
/// dithered too, a level off in a quarter of its pixels.
///
/// Within a level of black or white the dither narrows, to nothing
/// within half a level: a blown sky the rail holds a hair under white
/// (§735) stays solid 255, and a shadow a hair over black solid 0,
/// where a full dither clamped at the end would speckle them and pull
/// their mean in. The width `2d - 1` of the distance `d` to the end
/// is continuous and never reaches past the end, so nothing is
/// clamped; that last level is rounded more than dithered.
///
/// Drawn from the pixel's place alone, so an export made twice is the
/// same bytes; never more than a level from the rounded value.
pub fn dithered(v: f32, x: usize, y: usize, channel: usize) -> u8 {
    let level = (v * 255.0).clamp(0.0, 255.0);
    let width = (2.0 * level.min(255.0 - level) - 1.0).clamp(0.0, 1.0);
    if width == 0.0 {
        return level.round() as u8;
    }
    let h = mix(mix(x as u32 ^ mix(y as u32)) ^ (channel as u32 + 1).wrapping_mul(0x9e37_79b9));
    // Two uniforms on (0, 1), sixteen bits each: their difference is
    // the triangle on (-1, 1).
    let a = ((h & 0xffff) as f32 + 0.5) / 65536.0;
    let b = ((h >> 16) as f32 + 0.5) / 65536.0;
    (level + width * (a - b)).round() as u8
}

/// The lowest JPEG quality an export is dithered at. Below it the
/// encoder's quantization strips the dither's grain from smooth areas
/// and leaves its remnant as 8x8 block staircases at the band edges,
/// worse than the plain bands; at and above it enough of the grain
/// survives to smooth them. Measured on slow clean ramps through the
/// export's JPEG encoder, the band left after a 32-pixel blur in
/// levels, rounded against dithered: grey 0.26 against 0.32 at 80,
/// 0.22 at 90, 0.13 at 95, 0.10 at 100; a dark sRGB blue 0.67 against
/// 0.76 at 90 and 0.74 at 92, 0.59 at 95, 0.48 at 100; a red 0.60
/// against 0.65 at 80, 0.47 at 95. Every case measured is better at 95
/// and above, and some are worse at 92 and under. PNG and WebP,
/// lossless, are always dithered (0.26 against 0.01).
pub const DITHER_JPEG_QUALITY: u8 = 95;

/// A 32-bit integer hash (Wellons's `lowbias32`): every bit of the
/// input reaches every bit of the output.
fn mix(mut h: u32) -> u32 {
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846c_a68b);
    h ^= h >> 16;
    h
}

/// Output sharpening: how much a resized export is sharpened after
/// its resize, which softens it. The capture sharpening's
/// deconvolution (§21) again, on the small picture, under a point
/// spread that is the resize's rather than the lens's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sharpen {
    Off,
    Low,
    #[default]
    Standard,
    High,
}

impl Sharpen {
    pub const ALL: [Sharpen; 4] = [Sharpen::Off, Sharpen::Low, Sharpen::Standard, Sharpen::High];

    pub fn name(self) -> &'static str {
        match self {
            Sharpen::Off => "Off",
            Sharpen::Low => "Low",
            Sharpen::Standard => "Standard",
            Sharpen::High => "High",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name() == name)
    }

    /// The deconvolution's options for the level, or none when off.
    /// A Lanczos downsize leaves a point spread of about half a pixel,
    /// so the radius sits near the narrowest the deconvolution
    /// assumes, and the levels differ mostly in how far it iterates;
    /// the contrast threshold is measured on the resized picture as the
    /// capture sharpening measures its own, so its flat parts keep
    /// their grain. An enlarging takes the same: at 1.25, 1.5, and 2
    /// times, the radius nearest to the picture from before it was made
    /// smaller by as much was 0.45 to 0.7.
    pub fn options(self) -> Option<sharpen::SharpenOptions> {
        let (radius, iterations) = match self {
            Sharpen::Off => return None,
            Sharpen::Low => (0.45, 20),
            Sharpen::Standard => (0.55, 20),
            Sharpen::High => (0.65, 20),
        };
        Some(sharpen::SharpenOptions {
            radius: sharpen::Radius::Fixed(radius),
            iterations,
            contrast: sharpen::Threshold::Auto,
            stop_early: true,
            part: None,
            level_scale: 1.0,
            pixels_per_site: 1.0,
        })
    }
}

/// How much larger than the picture an export at its own size is made.
/// Fixed steps, by the same Lanczos as the downsize: it draws the
/// picture's pixels over more of them and adds no detail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Enlarge {
    #[default]
    Off,
    X125,
    X150,
    X200,
}

impl Enlarge {
    pub const ALL: [Enlarge; 4] = [Enlarge::Off, Enlarge::X125, Enlarge::X150, Enlarge::X200];

    pub fn name(self) -> &'static str {
        match self {
            Enlarge::Off => "Off",
            Enlarge::X125 => "1.25x",
            Enlarge::X150 => "1.5x",
            Enlarge::X200 => "2x",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.name() == name)
    }

    /// Each side of the export over the picture's.
    pub fn factor(self) -> f64 {
        match self {
            Enlarge::Off => 1.0,
            Enlarge::X125 => 1.25,
            Enlarge::X150 => 1.5,
            Enlarge::X200 => 2.0,
        }
    }
}

/// What an export says about where it came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Metadata {
    /// The camera's EXIF, and in the XMP the source's name, what the
    /// sheet asked for and the edit that made it.
    #[default]
    All,
    /// All of that but the edit: a picture to hand on without the
    /// recipe.
    NoEdit,
    /// Nothing but the profile: no EXIF, no XMP. The camera, the time,
    /// any location, and the user's own author and copyright
    /// ([`Settings::rights`]) stay behind.
    None,
}

impl Metadata {
    pub const ALL: [Metadata; 3] = [Metadata::All, Metadata::NoEdit, Metadata::None];

    pub fn name(self) -> &'static str {
        match self {
            Metadata::All => "All",
            Metadata::NoEdit => "No edit",
            Metadata::None => "None",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.name() == name)
    }
}

/// What an export is.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub format: Format,
    /// JPEG quality, 1 to 100.
    pub quality: u8,
    /// The long side in pixels; none is the picture's own size. Never
    /// enlarges: [`Settings::enlarge`] does.
    pub long_edge: Option<u32>,
    /// How much larger than its own size the picture is made; read only
    /// where `long_edge` asks for no size.
    pub enlarge: Enlarge,
    pub space: Output,
    /// Write the space's ICC profile into the file. Only an sRGB file
    /// may go without one: any other space writes it whatever this
    /// says ([`Settings::embeds_profile`]).
    pub embed_profile: bool,
    /// Sharpening after the resize; nothing without one.
    pub sharpen: Sharpen,
    /// What the file says about where it came from.
    pub metadata: Metadata,
    /// A band added round the picture after its resize and sharpening,
    /// before the mark; the long edge is the picture's, without it.
    pub border: Option<Border>,
    /// A mark laid over the picture after its resize, and over the
    /// border when there is one.
    pub watermark: Option<Mark>,
    /// The user's author and copyright, over the camera's; written
    /// under every `metadata` but [`Metadata::None`], which writes
    /// nothing. Not the sheet's: the settings' or the command line's,
    /// laid on by the caller.
    pub rights: Rights,
    /// Whether eight bits may be dithered ([`dithered`]) rather than
    /// rounded; a JPEG is only at [`DITHER_JPEG_QUALITY`] and above.
    /// On for a picture to look at. Off for one a model reads, where a
    /// region rendered alone must be the whole picture's pixels to the
    /// byte; for a picture whose file had 8 bits, whose values are on
    /// the grid already and never were smooth (§50: untouched, it
    /// comes out as it went in); and for a picture kept as a JPEG
    /// thumbnail under the threshold. Not the sheet's.
    pub dither: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            format: Format::Jpeg,
            quality: 92,
            long_edge: None,
            enlarge: Enlarge::Off,
            space: Space::Srgb.into(),
            embed_profile: true,
            sharpen: Sharpen::Standard,
            metadata: Metadata::All,
            border: None,
            watermark: None,
            rights: Rights::default(),
            dither: true,
        }
    }
}

/// The sheet's name for the picture's own size.
pub const FULL: &str = "Full";

/// The sizes the panel offers, by name; `CUSTOM` beside them takes
/// its pixels from a field.
pub const SIZES: [(&str, Option<u32>); 4] = [
    (FULL, None),
    ("4096", Some(4096)),
    ("2048", Some(2048)),
    ("1024", Some(1024)),
];

/// The sheet's name for a long edge typed in.
pub const CUSTOM: &str = "Custom";

/// The smallest long edge a typed number can ask for; under it the
/// number is a slip, not a picture.
pub const MIN_EDGE: u32 = 16;

/// The long edge the sheet's choice asks for: a size by name, the
/// typed pixels for `CUSTOM`, and the picture's own (none) for `Full`
/// or for text that is not a size.
pub fn long_edge(size: &str, custom: &str) -> Option<u32> {
    if size == CUSTOM {
        return parse_edge(custom);
    }
    SIZES
        .iter()
        .find(|(name, _)| *name == size)
        .and_then(|(_, edge)| *edge)
}

/// A typed long edge: whole pixels, `MIN_EDGE` or more, spaces
/// around it forgiven; anything else is no size at all.
pub fn parse_edge(text: &str) -> Option<u32> {
    text.trim().parse::<u32>().ok().filter(|n| *n >= MIN_EDGE)
}

pub enum Pixels {
    Eight(Vec<u8>),
    Sixteen(Vec<u16>),
}

/// A finished picture, interleaved RGB, or one channel in a grey space.
pub struct Rendered {
    pub width: u32,
    pub height: u32,
    pub pixels: Pixels,
    /// The pixels of each row the picture covers, first and one past
    /// the last, where a crop past the picture's edge
    /// (`Geometry::past_edge`) leaves the rest empty and black; none
    /// when the picture covers every pixel. The border's Match takes
    /// its mean from these alone, and leaves none behind it.
    pub picture: Option<Vec<(u32, u32)>>,
}

impl Rendered {
    /// Whether it is one channel.
    pub fn is_grey(&self) -> bool {
        let samples = match &self.pixels {
            Pixels::Eight(p) => p.len(),
            Pixels::Sixteen(p) => p.len(),
        };
        samples == self.width as usize * self.height as usize
    }
}

/// The working image, already through the edit's geometry, finished
/// for `settings`: resized in linear light if asked and sharpened
/// after it, then the viewport's transform into the output space,
/// the local adjustments placed by the developed picture's size
/// `source`, their learned masks from `learned` by adjustment id and
/// component and their Depth shapes from its depth map. `clip_level` is the develop's: the value a channel is
/// clipped at or above, which the sharpen leaves alone.
///
/// `kind` says whether the image is a raw's scene or a picture
/// already rendered, which takes no baseline and no display curve.
///
/// `guide` is the tone equalizer's plane, the worker's own, made from
/// the developed picture before the geometry; it is read through
/// the same mapping the masks are, so the export and the viewport read
/// one plane at one place and the resize below cannot move it.
///
/// `white` is the develop's white and the profile it was resolved
/// through, which the masks' own white balances are made matrices
/// from (`finish::Local::of`), as the viewport makes them.
///
/// `loader` reads the look's table the edit names, as the viewport's
/// is read.
// The picture, the edit and its loader, and each plane the develop made.
#[allow(clippy::too_many_arguments)]
pub fn render(
    image: &WorkingImage,
    edit: &greycard_edit::Edit,
    loader: &dyn greycard_edit::Loader,
    source: (u32, u32),
    settings: &Settings,
    learned: &finish::Learned,
    clip_level: f32,
    guide: Option<&finish::Guide>,
    kind: finish::Source,
    white: Option<&greycard_edit::WhiteShift>,
    detail: Option<(&crate::detail::BandImages, &crate::detail::DetailMeta)>,
) -> Rendered {
    render_framed(
        image,
        image.width as f32,
        image.width as f32,
        edit,
        loader,
        source,
        settings,
        learned,
        clip_level,
        guide,
        kind,
        white,
        detail,
    )
}

/// [`render`] of an image that stands for a framed picture `framed`
/// pixels wide, which it may be smaller than: the frame's own picture
/// already reduced, as the pictures kept of an edit are made, so the
/// masks, the guide plane and the vignette are placed by the frame and
/// not by the reduced copy's pixels.
///
/// `full_framed` is the frame's width at the full-size develop, which
/// `framed` is when the image was not reduced before it: what the
/// color mean's span is measured against ([`finish::finish_reaching`]).
///
/// `detail` is the masks' bands ([`crate::detail::DetailPlanes`])
/// brought into the frame as `image` was, the same size as it: they
/// are resized here with the picture, by the same filter.
// The picture, the edit and its loader, and each plane the develop made.
#[allow(clippy::too_many_arguments)]
pub fn render_framed(
    image: &WorkingImage,
    framed: f32,
    full_framed: f32,
    edit: &greycard_edit::Edit,
    loader: &dyn greycard_edit::Loader,
    source: (u32, u32),
    settings: &Settings,
    learned: &finish::Learned,
    clip_level: f32,
    guide: Option<&finish::Guide>,
    kind: finish::Source,
    white: Option<&greycard_edit::WhiteShift>,
    detail: Option<(&crate::detail::BandImages, &crate::detail::DetailMeta)>,
) -> Rendered {
    // The file's own curve, each pixel encoded for it as the finish
    // hands it over: a grey space's taken to one channel there, so
    // nothing more of the frame is held than its samples. Eight bits
    // are dithered on that curve where the settings ask, sixteen only
    // rounded.
    let space = settings.file_space();
    let grey = settings.space.is_grey();
    let dither = settings.dither
        && (settings.format != Format::Jpeg || settings.quality >= DITHER_JPEG_QUALITY);
    let eight = |v: f32, x: usize, y: usize, c: usize| {
        if dither {
            dithered(v, x, y, c)
        } else {
            u8::from_f32(v * 255.0)
        }
    };
    macro_rules! finished {
        ($encode:expr) => {
            finish_framed(
                image,
                framed,
                full_framed,
                edit,
                loader,
                source,
                settings,
                learned,
                clip_level,
                guide,
                kind,
                white,
                detail,
                $encode,
            )
        };
    }
    let (pixels, (width, height), picture) = match settings.format {
        Format::Tiff | Format::JpegXl if grey => {
            let (p, size, picture) = finished!(|px, _, _| [grey_sample::<u16>(px, &space)]);
            (Pixels::Sixteen(p), size, picture)
        }
        _ if grey => {
            let (p, size, picture) =
                finished!(|px, x, y| [eight(space.recode(0, luma(px)), x, y, 0)]);
            (Pixels::Eight(p), size, picture)
        }
        Format::Tiff | Format::JpegXl => {
            let (p, size, picture) =
                finished!(|px: [f32; 3], _, _| [0, 1, 2]
                    .map(|k| (space.recode(k, px[k]) * 65535.0).round() as u16));
            (Pixels::Sixteen(p), size, picture)
        }
        Format::Jpeg | Format::Png | Format::Tiff8 | Format::WebP => {
            let (p, size, picture) = finished!(|px: [f32; 3], x, y| [0, 1, 2].map(|k| eight(
                space.recode(k, px[k]),
                x,
                y,
                k
            )));
            (Pixels::Eight(p), size, picture)
        }
    };
    Rendered {
        width,
        height,
        pixels,
        picture,
    }
}

/// A frame's rows of picture: in each, the first pixel and one past
/// the last ([`Rendered::picture`]).
type PictureRows = Vec<(u32, u32)>;

/// The pixels of each row of a `width` by `height` frame whose
/// centers are on the picture, first and one past the last, where
/// `on_picture` says which are. The picture is convex in the frame (a
/// rectangle through a perspective), so a row's are one run.
fn picture_rows(
    width: usize,
    height: usize,
    on_picture: impl Fn(usize, usize) -> bool + Sync,
) -> PictureRows {
    use rayon::prelude::*;
    (0..height)
        .into_par_iter()
        .map(|y| {
            let first = (0..width).find(|&x| on_picture(x, y));
            let Some(first) = first else {
                return (0, 0);
            };
            let last = (first..width)
                .rev()
                .find(|&x| on_picture(x, y))
                .unwrap_or(first);
            (first as u32, last as u32 + 1)
        })
        .collect()
}

/// [`render_framed`]'s picture, each output pixel, three channels under
/// the sRGB curve, encoded into `N` samples by `encode`; and its size.
// The picture, the edit and its loader, and each plane the develop made.
#[allow(clippy::too_many_arguments)]
fn finish_framed<T: Copy + Default + Send, const N: usize>(
    image: &WorkingImage,
    framed: f32,
    full_framed: f32,
    edit: &greycard_edit::Edit,
    loader: &dyn greycard_edit::Loader,
    source: (u32, u32),
    settings: &Settings,
    learned: &finish::Learned,
    clip_level: f32,
    guide: Option<&finish::Guide>,
    kind: finish::Source,
    white: Option<&greycard_edit::WhiteShift>,
    detail: Option<(&crate::detail::BandImages, &crate::detail::DetailMeta)>,
    encode: impl Fn([f32; 3], usize, usize) -> [T; N] + Sync,
) -> (Vec<T>, (u32, u32), Option<PictureRows>) {
    let settings = settings.for_edit(edit);
    let settings = &*settings;
    // The picture from before the Detail section, when it came with
    // the bands: what the range masks read, through the resize with
    // the picture.
    let reads = edit
        .adjustments
        .iter()
        .any(|a| a.enabled && a.mask.reads_picture());
    let sample = detail
        .and_then(|(d, _)| d.sample.as_deref())
        .filter(|_| reads)
        .filter(|s| {
            crate::detail::fits((s.width, s.height), image.width, image.height, "the export")
        });
    // The size the resize takes the picture to, none when it keeps its
    // own.
    let size = settings.resized(image.width, image.height);
    // The bands with the picture through its resize, when one reads
    // them and they are the picture's size.
    let detail = detail
        .filter(|_| {
            edit.adjustments
                .iter()
                .any(|a| a.enabled && !a.mask.is_empty() && a.look.detail.enabled)
        })
        .filter(|(d, _)| {
            crate::detail::fits(
                (d.width(), d.height()),
                image.width,
                image.height,
                "the export",
            )
        });
    let mut detail_fitted = detail
        .and_then(|(d, meta)| d.fit(size, sample.is_some(), image, meta.sharpened, meta.pedestal));
    let sample_fitted = match &detail_fitted {
        Some(d) => d.sample.clone(),
        None => sample
            .zip(size)
            .and_then(|(s, (w, h))| fit_exact(s, w, h).map(std::sync::Arc::new)),
    };
    let fitted;
    // Without that picture the range masks read the one from before
    // the output sharpen, so an export at any size samples the stage
    // the viewport does (`finish::sample`); kept only when one reads it.
    let unsharpened;
    let mut sampled = sample_fitted.as_deref().or(sample);
    let image = match size.and_then(|(w, h)| fit_exact(image, w, h)) {
        Some(mut f) => {
            // At the scene's exposure, as the capture sharpen reads a
            // merge's levels.
            if let Some(options) = settings
                .sharpen
                .options()
                .map(|o| o.at_headroom(kind.headroom()))
            {
                if reads && sampled.is_none() {
                    unsharpened = f.clone();
                    sampled = Some(&unsharpened);
                }
                // The picture on the sharpen's other side, output
                // sharpened alike, so the masks' Sharpen of one reaches
                // it after this step as before it.
                let (sharpened, pedestal) = detail.map_or((false, options.pedestal()), |(_, m)| {
                    (m.sharpened, m.pedestal)
                });
                let other = detail_fitted
                    .as_ref()
                    .and_then(|d| d.sharpen.as_ref())
                    .filter(|d| (d.width, d.height) == (f.width, f.height))
                    .map(|d| crate::detail::other_side(&f, d, sharpened, pedestal));
                sharpen::sharpen(&mut f, &options, None, clip_level);
                if let (Some(mut other), Some(d)) = (other, detail_fitted.as_mut()) {
                    sharpen::sharpen(&mut other, &options, None, clip_level);
                    d.sharpen = Some(crate::detail::delta_between(
                        &f, &other, sharpened, pedestal,
                    ));
                }
            }
            fitted = f;
            &fitted
        }
        None => image,
    };
    let global = finish::Baked::global(edit, kind)
        .with_profile_tone(crate::profile_tone::ProfileTone::of(edit, loader));
    // The light that acts: with its section off, no exposure. Over a
    // film's print, what the film took of the scene.
    let stops = global.source.baseline(&global.light) + global.light.exposure + kind.region_stops();
    let (sw, sh) = (source.0 as f32, source.1 as f32);
    let locals: Vec<finish::Local> = edit
        .adjustments
        .iter()
        .take(finish::MAX_LOCALS)
        .map(|a| {
            let rasters = finish::rasterize(&a.mask, sh / sw, |i| learned.get(&(a.id, i)).cloned());
            let mut local =
                finish::Local::of(a, sh / sw, rasters, white).with_depth(learned.depth.as_ref());
            // A mask nothing could make: nothing it would have kept
            // out of is changed.
            local.hold_back(|_, _| false);
            if local.enabled
                && let Some(p) = guide.and_then(|g| g.picture.as_ref())
            {
                local.refine(p, sh / sw, global.light.exposure, stops);
            }
            local
        })
        .collect();
    // A pixel of the image, through the resize and the frame, to the
    // source, in units of the source's width.
    let frame = edit.geometry.frame(sw, sh, None);
    let scale = framed / image.width as f32;
    let reach = image.width as f32 / full_framed;
    let position = |x: usize, y: usize| {
        let r = (
            frame.origin.0 + (x as f32 + 0.5) * scale,
            frame.origin.1 + (y as f32 + 0.5) * scale,
        );
        let s = edit.geometry.to_source(r, sw, sh);
        (s.0 / sw, s.1 / sw)
    };
    // The vignette over the frame as written, whatever its size.
    let vignette = edit.vignette;
    let (iw, ih) = (image.width as f32, image.height as f32);
    let stops = |x: usize, y: usize| {
        if vignette.is_off() {
            0.0
        } else {
            vignette.amount * vignette.at((x as f32 + 0.5) / iw, (y as f32 + 0.5) / ih, iw / ih)
        }
    };
    // The grain's one field over the frame as written: the picture's,
    // or at its Size and kind for the masks alone where only a mask's
    // share lays it on; the finish scales it by the masks' shares at
    // each pixel (`finish::grain_share`).
    let grain =
        finish::grain_drawn(&finish::picture_grain(edit, global.source), &locals).map(|(g, _)| g);
    let frame_at = |x: usize, y: usize| {
        let noise = grain.map(|g| g.at((x as f32 + 0.5) / iw, (y as f32 + 0.5) / ih, iw / ih));
        (stops(x, y), noise)
    };
    let m = settings.space.matrix();
    // The look table, read once for the whole image; the viewport is
    // handed the same one (the loader keeps it), so the two agree.
    // A look at no strength is no look, and skipping it here spares
    // the finish a branch a pixel.
    // A table fitted under another display curve is no look here, as
    // it is none in the viewport (`LookLut::look_under`).
    // A table of ours is not laid over a camera profile's own curve
    // (`look::over_profile_curve`), as the viewport does not lay it.
    // A film's print takes the look's place, as it takes the curve's.
    let look = edit
        .look_lut
        .look_under(loader, edit.display_curve)
        .filter(|_| !global.source.is_film())
        .filter(|l| !l.is_off())
        .filter(|l| global.profile_curve().is_none() || greycard_edit::look::over_profile_curve(l));
    // The plane is only read where a shift asks for it; the pixel's
    // own luminance is the same answer when none does, and skipping it
    // spares the finish a lookup a pixel. A plane with nothing in it
    // is no plane, as `Renderer::set_guide` also has it, and the same
    // fallback is the right answer for it.
    let guide = guide
        .filter(|g| !g.data.is_empty())
        .filter(|_| reads_guide(edit))
        .map(|g| (g, sw));
    let detail = detail.map(|(d, meta)| (detail_fitted.as_ref().unwrap_or(d), meta));
    // Where a crop past the picture's edge leaves the frame empty. The
    // picture ran on as its edge there until now
    // (`geometry::sample_of`); here, after everything that reads a
    // pixel's neighbors, each pixel keeps the share of it the picture
    // covers (`geometry::covered`), by the very map the masks are
    // placed with, so the edge is where they have it at any size and
    // smooth along its length. A pixel the picture misses whole is
    // written black, exactly, whatever the file's curve and with no
    // dither; one it covers whole is as it was.
    //
    // The frame's corners on the source is the whole frame on it: the
    // picture is convex in the frame. Else the rows of pixels whose
    // centers are on it tell which pixels need counting: one whose
    // eight neighbors' centers are on it with its own is covered
    // whole, convex again.
    let on_source = |x: f32, y: f32| {
        let r = (frame.origin.0 + x * scale, frame.origin.1 + y * scale);
        let s = edit.geometry.to_source(r, sw, sh);
        s.0 >= 0.0 && s.1 >= 0.0 && s.0 < sw && s.1 < sh
    };
    let spans = (edit.geometry.past_edge
        && ![(0.0, 0.0), (iw, 0.0), (0.0, ih), (iw, ih)]
            .iter()
            .all(|&(x, y)| on_source(x, y)))
    .then(|| {
        picture_rows(image.width, image.height, |x, y| {
            on_source(x as f32 + 0.5, y as f32 + 0.5)
        })
    });
    let share = |x: usize, y: usize| {
        let Some(rows) = &spans else {
            return 1.0;
        };
        let within = x > 0
            && y > 0
            && y + 1 < image.height
            && (y - 1..=y + 1).all(|r| (x as u32) > rows[r].0 && (x as u32) + 1 < rows[r].1);
        if within {
            return 1.0;
        }
        let at = (
            frame.origin.0 + (x as f32 + 0.5) * scale,
            frame.origin.1 + (y as f32 + 0.5) * scale,
        );
        crate::geometry::covered(&edit.geometry, (sw, sh), at, scale)
    };
    let encode = |px: [f32; 3], x: usize, y: usize| {
        let k = share(x, y);
        if k <= 0.0 {
            [T::default(); N]
        } else if k >= 1.0 {
            encode(px, x, y)
        } else {
            // Mixed with the black in light, as everything else in the
            // pipeline mixes, not in the curve's values.
            encode(
                px.map(|v| crate::finish::encode(crate::finish::decode(v) * k)),
                x,
                y,
            )
        }
    };
    let pixels = finish::finish_encoded(
        image,
        reach,
        sampled,
        &global,
        &locals,
        position,
        frame_at,
        guide,
        detail,
        look.as_ref(),
        &m,
        encode,
    );
    // The rows the picture's own are in, for a mean taken of it alone
    // (the border's Match); none when every pixel's center is on it.
    let picture = spans.filter(|rows| {
        rows.iter()
            .any(|&(a, b)| a != 0 || b as usize != image.width)
    });
    (pixels, (image.width as u32, image.height as u32), picture)
}

/// What the finish is handed for a frame, before any pixel goes
/// through it: the picture through the resize (never the sharpen), in
/// the linear working space, with the guide plane's value and the
/// vignette's stops at each of its pixels. For a measurement that
/// emulates the finish on a block's means rather than finishing the
/// whole picture again for every setting tried
/// (`--fit-lightroom`).
pub struct Scene {
    pub image: WorkingImage,
    /// The guide at each pixel, none when no shift reads it or the
    /// frame has no plane; the plane's range beside it.
    pub guide: Option<Vec<f32>>,
    pub range: [f32; 2],
    /// The vignette's stops at each pixel, zero where it is off.
    pub stops: Vec<f32>,
}

/// [`render`]'s picture, guide and vignette before the finish, as
/// [`Scene`] has them: the same resize, the same mapping of a pixel to
/// the source and the same reading of the plane, so a block's mean of
/// these is what the finish would have read over that block.
pub fn scene_framed(
    image: &WorkingImage,
    edit: &greycard_edit::Edit,
    source: (u32, u32),
    settings: &Settings,
    guide: Option<&finish::Guide>,
) -> Scene {
    let fitted;
    let image = match fit(image, settings.long_edge) {
        Some(f) => {
            fitted = f;
            &fitted
        }
        None => image,
    };
    let (sw, sh) = (source.0 as f32, source.1 as f32);
    let frame = edit.geometry.frame(sw, sh, None);
    let scale = sw / image.width as f32;
    let position = |x: usize, y: usize| {
        let r = (
            frame.origin.0 + (x as f32 + 0.5) * scale,
            frame.origin.1 + (y as f32 + 0.5) * scale,
        );
        let s = edit.geometry.to_source(r, sw, sh);
        (s.0 / sw, s.1 / sw)
    };
    let plane = guide
        .filter(|g| !g.data.is_empty())
        .filter(|_| reads_guide(edit));
    let (w, h) = (image.width, image.height);
    let guide_at = plane.map(|g| {
        let mut out = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let (u, v) = position(x, y);
                out.push(g.at(u * sw, v * sw, finish::guide_luminance(image.pixel(x, y))));
            }
        }
        out
    });
    let vignette = edit.vignette;
    let (iw, ih) = (w as f32, h as f32);
    let mut stops = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            stops.push(if vignette.is_off() {
                0.0
            } else {
                vignette.amount * vignette.at((x as f32 + 0.5) / iw, (y as f32 + 0.5) / ih, iw / ih)
            });
        }
    }
    Scene {
        image: image.clone(),
        guide: guide_at,
        range: plane.map_or([0.0, 0.0], |g| g.range),
        stops,
    }
}

/// Add the settings' border, if any, round a rendered picture: on the
/// finished, encoded pixels, after the resize and the sharpening,
/// before the watermark and the file's encode. The picture grows by
/// the band on every side.
pub fn border(rendered: &mut Rendered, settings: &Settings) {
    let Some(border) = &settings.border else {
        return;
    };
    let (w, h) = (rendered.width, rendered.height);
    let space = settings.file_space();
    // The band is no part of the picture's rows, so they end here.
    let picture = rendered.picture.take();
    let picture = picture.as_deref();
    let (width, height) = match &mut rendered.pixels {
        Pixels::Eight(p) => {
            let (out, ow, oh) = border.apply_in(p, w, h, picture, |k, l| space.recode(k, l));
            *p = out;
            (ow, oh)
        }
        Pixels::Sixteen(p) => {
            let (out, ow, oh) = border.apply_in(p, w, h, picture, |k, l| space.recode(k, l));
            *p = out;
            (ow, oh)
        }
    };
    rendered.width = width;
    rendered.height = height;
}

/// Lay the settings' watermark, if any, over a rendered picture: on
/// the finished, encoded pixels, after the resize and the sharpening,
/// before the file's encode.
pub fn mark(rendered: &mut Rendered, settings: &Settings) -> Result<()> {
    let Some(mark) = &settings.watermark else {
        return Ok(());
    };
    let (w, h) = (rendered.width, rendered.height);
    let space = settings.file_space();
    let start = std::time::Instant::now();
    match &mut rendered.pixels {
        Pixels::Eight(p) => mark.apply(p, w, h, &space)?,
        Pixels::Sixteen(p) => mark.apply(p, w, h, &space)?,
    }
    tracing::debug!(
        "watermark on {w}x{h} in {:.3} s",
        start.elapsed().as_secs_f64()
    );
    Ok(())
}

/// Whether an exposure shift or the whites is set, in the
/// picture's own look or in a local adjustment that acts: the only
/// things that read the guide plane. The shifts read its regions;
/// whites, a white point on the pixel's own luminance, reads only the
/// frame's range from it, where its pivot sits.
pub fn reads_guide(edit: &greycard_edit::Edit) -> bool {
    let set = |t: &greycard_edit::Tone| {
        t.highlights != 0.0 || t.midtones != 0.0 || t.shadows != 0.0 || t.whites != 0.0
    };
    set(&edit.look().light.effective().tone)
        || edit.adjustments.iter().any(|a| {
            a.enabled
                && a.strength() > 0.0
                && !a.mask.is_empty()
                && set(&a.look.light.effective().tone)
        })
}

/// The image no larger than `long_edge` on its long side, in linear
/// light, Lanczos; none when it already fits.
pub fn fit(image: &WorkingImage, long_edge: Option<u32>) -> Option<WorkingImage> {
    let (w, h) = fit_size(image.width, image.height, long_edge)?;
    fit_exact(image, w, h)
}

/// The size a frame of `size`, too large to hold within `limit`
/// pixels, is cut at instead for an export of `long_edge`: twice the
/// size [`fit`] would take it to, or as near that as `limit` allows,
/// and always larger than it, so the fit still takes it the rest of
/// the way, sharpening after it as ever, to the same size it would
/// have taken the whole frame to. None when the export asks for no
/// smaller size or for one that cannot be held either.
pub fn reduced_frame(
    size: (usize, usize),
    long_edge: Option<u32>,
    limit: usize,
) -> Option<(usize, usize)> {
    let edge = long_edge? as usize;
    let fitted = fit_size(size.0, size.1, long_edge)?;
    let (tw, th) = (fitted.0 as usize, fitted.1 as usize);
    let room = (limit as f64 / (tw as f64 * th as f64)).sqrt().min(2.0);
    let (w, h) = (
        (tw as f64 * room).floor() as usize,
        (th as f64 * room).floor() as usize,
    );
    // The floor may land the fit a pixel off the whole frame's on
    // the short side; the nearest a pixel either way on each that
    // lands on it, the floor itself first.
    let near = |n: usize| [n, n.saturating_sub(1), n + 1];
    let fits = |(w, h): (usize, usize)| {
        w.min(h) >= 1
            && w.max(h) > edge
            && w * h <= limit
            && fit_size(w, h, long_edge) == Some(fitted)
    };
    near(w)
        .into_iter()
        .flat_map(|w| near(h).map(|h| (w, h)))
        .find(|&c| fits(c))
        .or_else(|| {
            // None of those: where the limit is tight and the short
            // side narrow, the one short side that rounds to the fit's
            // at a long side may not be held with it. So each long side
            // down from there to just past the export's, the largest
            // short side held with it, among the few that round to the
            // fit's: at most `edge` long sides, four short ones each.
            let (long, short) = (tw.max(th), tw.min(th));
            let wide = size.0 >= size.1;
            let top = (long as f64 * room).floor() as usize + 1;
            (edge + 1..=top).rev().find_map(|l| {
                let most = (limit / l)
                    .min((l as f64 * (short as f64 + 0.5) / edge as f64).ceil() as usize);
                (most.saturating_sub(3)..=most)
                    .rev()
                    .map(|s| if wide { (l, s) } else { (s, l) })
                    .find(|&c| fits(c))
            })
        })
}

/// The size [`fit`] takes a picture of this size to, or none when it
/// already fits.
pub(crate) fn fit_size(width: usize, height: usize, long_edge: Option<u32>) -> Option<(u32, u32)> {
    let long = width.max(height) as u32;
    let edge = long_edge?;
    if edge >= long {
        return None;
    }
    let scale = edge as f64 / long as f64;
    let w = ((width as f64 * scale).round() as u32).max(1);
    let h = ((height as f64 * scale).round() as u32).max(1);
    Some((w, h))
}

/// `image` resampled to `w` by `h` as [`fit`] resamples it, up or down,
/// by our Lanczos3 ([`crate::lanczos`]), which keeps light over one and
/// values under zero; `None` when it is that size already.
pub fn fit_exact(image: &WorkingImage, w: u32, h: u32) -> Option<WorkingImage> {
    if (image.width as u32, image.height as u32) == (w, h) {
        return None;
    }
    let (w, h) = (w as usize, h as usize);
    Some(WorkingImage {
        width: w,
        height: h,
        data: crate::lanczos::resize(&image.data, image.width, image.height, 3, w, h),
    })
}

/// [`fit_exact`] on a plane of one channel, `width` by `height`, by
/// the same filter: what it does to each channel of a picture.
pub fn fit_exact_plane(
    data: &[f32],
    width: usize,
    height: usize,
    w: u32,
    h: u32,
) -> Option<Vec<f32>> {
    if (width as u32, height as u32) == (w, h) {
        return None;
    }
    Some(crate::lanczos::resize(
        data, width, height, 1, w as usize, h as usize,
    ))
}

/// What an export says about itself beyond the source's tags: where
/// it came from and the edit that made it, both into the XMP; and the
/// frame's own words, over the settings' rights.
#[derive(Debug, Clone, Default)]
pub struct Origin {
    /// The source file's name.
    pub source_name: Option<String>,
    /// The edit's JSON, less what makes none of the picture.
    pub edit: Option<String>,
    /// The frame's title, caption, keywords, location, stars, and label
    /// ([`said_of`]), each over the settings' [`Settings::rights`]
    /// where it is said.
    pub said: Rights,
    /// The 35 mm equivalent focal length (`FocalLengthIn35mmFormat`),
    /// in millimeters, when the source file carries one.
    pub focal_length_35mm: Option<u16>,
}

/// What a frame's meta says for its exports: its creator, its rights,
/// and its creator's contact ([`Rights::with_credit`]), its title, its caption,
/// and its location, as [`Rights::with_frame`] reads them, its
/// keywords as flat words ([`Rights::with_keywords`], every part of a
/// path, as Lightroom exports its parents) with their paths beside
/// them in Lightroom's form ([`Rights::with_hierarchy`]), its stars and
/// its label's name as the sidecar's XMP writes them
/// ([`Rights::with_marks`]), and its position, for the GPS directory
/// ([`Rights::with_position`]), or its position withheld, which leaves
/// the camera's out ([`Rights::with_position_withheld`]). A reject is
/// not said, nor written as the sidecar's `-1`: as with Lightroom, a
/// flag stays with the catalog. With nothing said of the position here,
/// the worker reads another tool's from the XMP beside the frame
/// (`queue::Frame::take_position`).
/// An author and a copyright it does not say are the settings'.
pub fn said_of(meta: &greycard_edit::Meta) -> Rights {
    let label = match meta.label {
        greycard_edit::meta::Label::None => "",
        l => l.name(),
    };
    let credit = &meta.credit;
    let said = Rights::default()
        .with_credit(
            &credit.creator,
            &credit.copyright,
            credit.status.marked(),
            greycard_core::exif::Terms {
                usage_terms: &credit.usage_terms,
                web_statement: &credit.rights_url,
                email: &credit.email,
                website: &credit.website,
                phone: &credit.phone,
                address: &credit.address,
                contact_city: &credit.contact_city,
                contact_region: &credit.contact_region,
                contact_postcode: &credit.contact_postcode,
                contact_country: &credit.contact_country,
                data_mining: &credit.data_mining,
            },
        )
        .with_frame(
            &meta.title,
            &meta.caption,
            [&meta.sublocation, &meta.city, &meta.state, &meta.country],
        )
        .with_keywords(
            greycard_edit::meta::flat_words(&meta.keywords)
                .iter()
                .map(String::as_str),
        )
        .with_hierarchy(
            greycard_edit::meta::lightroom_paths(&meta.keywords)
                .iter()
                .map(String::as_str),
        )
        .with_marks(meta.rating, label);
    match meta.position {
        Some(greycard_edit::meta::Place::Withheld) => said.with_position_withheld(),
        place => said.with_position(place.and_then(|p| p.at()).map(Into::into)),
    }
}

impl Settings {
    /// The size a picture of `width` by `height` is resized to: down to
    /// the long edge asked for, or up by [`Settings::enlarge`] where
    /// none is; none when it keeps its own.
    pub fn resized(&self, width: usize, height: usize) -> Option<(u32, u32)> {
        if self.long_edge.is_some() {
            return fit_size(width, height, self.long_edge);
        }
        if self.enlarge == Enlarge::Off {
            return None;
        }
        let side = |n: usize| (n as f64 * self.enlarge.factor()).round() as u32;
        Some((side(width), side(height)))
    }

    /// Whether the export is made larger than the picture.
    pub fn enlarges(&self) -> bool {
        self.long_edge.is_none() && self.enlarge != Enlarge::Off
    }

    /// The sheet as a frame under `edit` is exported by it: with the
    /// sheet's Sharpen off where the edit's Output sharpen acts (the
    /// picture's on, or a mask adding to it), since that sharpen is in
    /// the pixels of the picture made and a second after the resize
    /// stacks on it. A mask's take alone does not act. Per frame, so a
    /// set mixes both.
    pub fn for_edit(&self, edit: &greycard_edit::Edit) -> std::borrow::Cow<'_, Settings> {
        if self.sharpen != Sharpen::Off && edit.output_sharpens() {
            std::borrow::Cow::Owned(Settings {
                sharpen: Sharpen::Off,
                ..self.clone()
            })
        } else {
            std::borrow::Cow::Borrowed(self)
        }
    }

    /// The space whose curve and profile the file's values take: the
    /// space asked for, but sRGB for a grey one in a WebP. A WebP's
    /// pixels are always color (its lossless form is ARGB, where a grey
    /// profile means nothing), so the grey picture goes in as three
    /// equal channels under sRGB's profile: the same light as the grey
    /// file's, and no color.
    pub fn file_space(&self) -> Output {
        if self.space.is_grey() && self.format == Format::WebP {
            Space::Srgb.into()
        } else {
            self.space.clone()
        }
    }

    /// Whether the file says its color: always but in sRGB, where the
    /// switch decides, and in a JPEG XL, whose header names a space
    /// whatever is asked. A file in any other space without its
    /// profile is read as sRGB by every viewer, flat and washed out,
    /// so the switch's off is taken only where nothing is lost. The
    /// space is the file's ([`Settings::file_space`]): a grey WebP is
    /// sRGB's.
    pub fn embeds_profile(&self) -> bool {
        self.embed_profile || self.forces_profile()
    }

    /// Whether the file says its color whatever the switch says.
    pub fn forces_profile(&self) -> bool {
        self.format == Format::JpegXl || self.file_space() != Space::Srgb
    }

    /// What the sheet asked for, in words, for the export's XMP.
    pub fn describe(&self) -> String {
        let mut s = self.format.name().to_string();
        if self.format.has_quality() {
            s.push_str(&format!(" quality {}", self.quality));
        }
        match self.long_edge {
            Some(edge) => s.push_str(&format!(", long edge {edge}")),
            None if self.enlarges() => {
                s.push_str(&format!(", enlarged {}", self.enlarge.name()));
            }
            None => s.push_str(", full size"),
        }
        s.push_str(&format!(", {}", self.space.name()));
        if !self.embeds_profile() {
            s.push_str(" without its profile");
        }
        if self.sharpen != Sharpen::Off && (self.long_edge.is_some() || self.enlarges()) {
            s.push_str(&format!(", output sharpening {}", self.sharpen.name()));
        }
        if let Some(b) = &self.border {
            let percent = (b.width * 1000.0).round() / 10.0;
            s.push_str(&match b.color {
                crate::border::Color::Match => {
                    format!(", a border {percent} % in the picture's mean color")
                }
                c => format!(", a {} border {percent} %", c.name().to_lowercase()),
            });
        }
        match self.watermark.as_ref().map(|m| &m.kind) {
            Some(crate::watermark::Kind::Text { .. }) => s.push_str(", a text watermark"),
            Some(crate::watermark::Kind::Image { .. }) => s.push_str(", an image watermark"),
            None => {}
        }
        s
    }
}

/// Write a rendered picture to `path` in the settings' format, with
/// the source's EXIF carried over when `source` gives it, and the
/// export's own account of itself in the XMP; the frame's words and the
/// settings' rights over the source's, or alone when there is nothing
/// else to carry. Under [`Metadata::None`], none of them.
pub fn write(
    rendered: &Rendered,
    settings: &Settings,
    path: &Path,
    source: Option<&RawMetadata>,
    origin: &Origin,
) -> Result<()> {
    let bytes = encode(rendered, settings, source, origin)?;
    land(path, &bytes, Onto::Any).with_context(|| format!("writing {}", path.display()))
}

/// The file [`write`] writes, whole in memory: what an export hashes
/// for its record and then puts in place ([`land`]), with no second pass
/// over it and no moment between the write and a read-back for another
/// program to put its own in.
pub fn encode(
    rendered: &Rendered,
    settings: &Settings,
    source: Option<&RawMetadata>,
    origin: &Origin,
) -> Result<Vec<u8>> {
    use image::codecs::{
        jpeg::{JpegEncoder, PixelDensity},
        png::PngEncoder,
    };
    use image::{ExtendedColorType, ImageEncoder};
    // A grey space's picture is one channel and a color space's three;
    // anything else was not rendered for these settings.
    let grey = rendered.is_grey();
    // A sheet's profile file that does not serve is refused here as
    // well as before the render, so nothing is written in its place.
    settings.space.check()?;
    if grey != settings.space.is_grey() {
        bail!(
            "a picture of {} channels for {}",
            if grey { 1 } else { 3 },
            settings.space.name()
        );
    }
    // What the sheet asked for, in its words; the file's own color
    // facts (its profile, the EXIF's color space) follow the space its
    // values are in.
    let output = settings.describe();
    let settings = &Settings {
        space: settings.file_space(),
        ..settings.clone()
    };
    let eight = if grey {
        ExtendedColorType::L8
    } else {
        ExtendedColorType::Rgb8
    };
    let icc = if settings.embeds_profile() {
        Some(settings.space.icc()?)
    } else {
        None
    };
    let (w, h) = (rendered.width, rendered.height);
    let rights = origin.said.clone().over(&settings.rights);
    let source = source.filter(|_| settings.metadata != Metadata::None);
    let edit = origin
        .edit
        .as_deref()
        .filter(|_| settings.metadata == Metadata::All);
    let provenance = source.map(|metadata| Provenance {
        metadata,
        software: SOFTWARE,
        width: w,
        height: h,
        srgb: settings.space == Space::Srgb,
        written: Some(std::time::SystemTime::now()),
        source_name: origin.source_name.as_deref(),
        output: Some(&output),
        edit,
        rights: &rights,
        focal_length_35mm: origin.focal_length_35mm,
    });
    // With no source's tags to carry, the user's rights and words alone,
    // when said; under Metadata None nothing, theirs included.
    let tags = match &provenance {
        Some(p) => Tags::Provenance(p),
        None if settings.metadata != Metadata::None && !rights.is_empty() => Tags::Rights(&rights),
        None => Tags::Nothing,
    };
    let payload = match tags {
        Tags::Provenance(p) => Some(exif::payload(p).context("the EXIF")?),
        Tags::Rights(r) => exif::rights_payload(r).context("the EXIF")?,
        Tags::Nothing => None,
    };
    let packet = |limit: Option<usize>| match tags {
        Tags::Provenance(p) => Some(exif::xmp(p, limit)),
        Tags::Rights(r) => exif::rights_xmp(r),
        Tags::Nothing => None,
    };
    // The image crate's encoders take no XMP: the JPEG and the PNG are
    // encoded to memory and get their packet before they are written.
    let mut bytes: Vec<u8> = Vec::new();
    match (&rendered.pixels, settings.format) {
        (Pixels::Eight(p), Format::Jpeg) => {
            let mut enc = JpegEncoder::new_with_quality(&mut bytes, settings.quality.clamp(1, 100));
            enc.set_pixel_density(PixelDensity::dpi(exif::EXPORT_PPI));
            if let Some(icc) = icc {
                enc.set_icc_profile(icc).context("a profile in a JPEG")?;
            }
            if let Some(exif) = payload {
                enc.set_exif_metadata(exif).context("EXIF in a JPEG")?;
            }
            enc.write_image(p, w, h, eight)?;
        }
        (Pixels::Eight(p), Format::Png) => {
            let mut enc = PngEncoder::new(&mut bytes);
            if let Some(icc) = icc {
                enc.set_icc_profile(icc).context("a profile in a PNG")?;
            }
            if let Some(exif) = payload {
                enc.set_exif_metadata(exif).context("EXIF in a PNG")?;
            }
            enc.write_image(p, w, h, eight)?;
            bytes = exif::with_png_resolution(bytes);
        }
        (Pixels::Sixteen(p), Format::Tiff) => {
            let mut cursor = std::io::Cursor::new(&mut bytes);
            let write = if grey {
                exif::write_grey16_tiff_tagged
            } else {
                exif::write_rgb16_tiff_tagged
            };
            write(&mut cursor, w, h, p, icc.as_deref(), tags).context("writing the TIFF")?;
        }
        (Pixels::Eight(p), Format::Tiff8) => {
            let mut cursor = std::io::Cursor::new(&mut bytes);
            let write = if grey {
                exif::write_grey8_tiff_tagged
            } else {
                exif::write_rgb8_tiff_tagged
            };
            write(&mut cursor, w, h, p, icc.as_deref(), tags).context("writing the TIFF")?;
        }
        // image-webp straight, not through the image crate, whose
        // encoder takes no XMP: here the packet goes in as a chunk of
        // its own, with the profile and the EXIF.
        (Pixels::Eight(p), Format::WebP) => {
            use image_webp::{ColorType, EncodingError, WebPEncoder};
            // libwebp, which most readers are, takes no side over
            // 16383 px; image-webp writes 16384. Refused as image-webp
            // refuses a larger one, in its own words.
            if w > WEBP_MAX_SIDE || h > WEBP_MAX_SIDE {
                return Err(EncodingError::InvalidDimensions.into());
            }
            let mut enc = WebPEncoder::new(&mut bytes);
            if let Some(icc) = icc {
                enc.set_icc_profile(icc);
            }
            if let Some(exif) = payload {
                enc.set_exif_metadata(exif);
            }
            if let Some(packet) = packet(None) {
                enc.set_xmp_metadata(packet.into_bytes());
            }
            // One channel goes in as three equal ones (`file_space`).
            let kind = if grey { ColorType::L8 } else { ColorType::Rgb8 };
            enc.encode(p, w, h, kind)?;
        }
        (Pixels::Sixteen(p), Format::JpegXl) => {
            let said = jxl::Said {
                exif: payload,
                xmp: packet(None).map(String::into_bytes),
            };
            bytes = jxl::encode(p, (w, h), grey, &settings.space, settings.quality, said)?;
        }
        _ => bail!("the pixels are not the format's"),
    }
    if !matches!(tags, Tags::Nothing) && matches!(settings.format, Format::Jpeg | Format::Png) {
        bytes = exif::with_packet(bytes, |limit| packet(limit).unwrap_or_default());
    }
    Ok(bytes)
}

/// What [`land`] may put a file in place of. The name was chosen before
/// the picture was developed, and another program may have been there
/// since.
pub enum Onto<'a> {
    /// Whatever is there.
    Any,
    /// Nothing: a file there stays.
    Nothing,
    /// A file this still says yes of, asked at the last moment; any
    /// other there stays.
    If(&'a dyn Fn() -> bool),
}

/// An export's bytes put at `path` whole: written and synced under a
/// temporary name beside it and renamed over it, as a sidecar is
/// ([`greycard_edit::Staged`]), so a quit, a crash, or a full disk
/// leaves the file that was there, or none, and never a cut-off one.
///
/// What a write into the file itself kept is kept: the file's
/// permissions stay, and a file that may not be written is refused,
/// which a rename alone would replace. What is no plain file (a pipe)
/// has nothing to replace and is written straight.
///
/// Nothing is written through a link: the folder may be somebody else's,
/// and the link one they left there. Onto anything, the link itself is
/// replaced, and otherwise it stays, as a file we did not make. Only
/// under `/dev`, a name the user typed, is what it leads to written
/// (`/dev/stdout` is a link on Linux).
///
/// A file there that `onto` does not take is an error of kind
/// `AlreadyExists`, the file as it was and no temporary one left. Onto
/// nothing, the rename itself refuses to replace
/// ([`greycard_edit::Staged::commit_new`]); a file asked about is asked
/// just before its rename, which is as near as a rename comes.
pub fn land(path: &Path, bytes: &[u8], onto: Onto) -> std::io::Result<()> {
    let taken = || Err(std::io::ErrorKind::AlreadyExists.into());
    let device = path.starts_with("/dev");
    let looked = if device {
        std::fs::metadata(path)
    } else {
        std::fs::symlink_metadata(path)
    };
    let there = match looked {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let staged = greycard_edit::Staged::write(path, bytes)?;
            return match onto {
                Onto::Any => staged.commit(),
                Onto::Nothing | Onto::If(_) => staged.commit_new(),
            };
        }
        Err(e) => return Err(e),
    };
    if matches!(onto, Onto::Nothing) {
        return taken();
    }
    if there.file_type().is_symlink() {
        // The rename takes the link's place, not its target's.
        return match onto {
            Onto::Any => greycard_edit::Staged::write(path, bytes)?.commit(),
            Onto::Nothing | Onto::If(_) => taken(),
        };
    }
    if !there.is_file() {
        return std::fs::write(path, bytes);
    }
    // Opened for writing and not cut: only whether it may be.
    drop(std::fs::OpenOptions::new().write(true).open(path)?);
    let target = if device && path.is_symlink() {
        std::fs::canonicalize(path)?
    } else {
        path.to_path_buf()
    };
    let staged = greycard_edit::Staged::write(&target, bytes)?;
    // A volume with no permissions to set still takes the export.
    if let Err(e) = std::fs::set_permissions(staged.temp(), there.permissions()) {
        tracing::debug!("{}: its permissions not kept: {e}", target.display());
    }
    if let Onto::If(still) = onto
        && !still()
    {
        return taken();
    }
    staged.commit()
}

/// The longest side a WebP export may have: libwebp's
/// `WEBP_MAX_DIMENSION`.
pub const WEBP_MAX_SIDE: u32 = 16383;

/// The `Software` tag on what the editor writes.
pub const SOFTWARE: &str = concat!("greycard ", env!("CARGO_PKG_VERSION"));

#[cfg(test)]
mod tests {
    use super::*;

    /// A frame too large to hold is cut at twice the export's size, or
    /// as near it as the limit allows, always larger than the export
    /// and fitting to the very size the whole frame would; never for an
    /// export at full size, or one as large as the frame, or one that
    /// cannot be held itself.
    #[test]
    fn a_frame_too_large_is_cut_near_the_size_asked() {
        let limit = 200_000_000;
        let frame = (22_917, 15_311);
        let at = reduced_frame(frame, Some(2048), limit).unwrap();
        let fitted = fit_size(frame.0, frame.1, Some(2048)).unwrap();
        assert_eq!(at, (2 * fitted.0 as usize, 2 * fitted.1 as usize));
        for (edge, frame) in [
            (13_000, (22_917, 15_311)),
            (15_000, (15_311, 22_917)),
            (16_000, (24_001, 16_003)),
            (9_999, (17_001, 12_997)),
        ] {
            let at = reduced_frame(frame, Some(edge), limit).unwrap();
            assert!(at.0 * at.1 <= limit, "{at:?}");
            assert!(at.0.max(at.1) > edge as usize, "{at:?}");
            assert_eq!(
                fit_size(at.0, at.1, Some(edge)),
                fit_size(frame.0, frame.1, Some(edge)),
                "{frame:?} at {edge}"
            );
        }
        assert_eq!(reduced_frame(frame, None, limit), None);
        assert_eq!(reduced_frame(frame, Some(22_917), limit), None);
        assert_eq!(reduced_frame(frame, Some(20_000), limit), None);
    }

    /// Where the limit is tight and the short side narrow, the one
    /// short side that rounds to the fit's beside the long side a
    /// pixel either way of the room the limit leaves is not held with
    /// it; a long side further down still finds a cut, the one of
    /// the longest long side, held and fitting to the whole frame's
    /// size.
    #[test]
    fn a_frame_too_large_is_cut_further_down_where_it_must_be() {
        for (frame, edge, limit, want) in [
            ((4388, 417), 2968, 884_014, (3048, 290)),
            ((164, 4013), 137, 1412, (8, 176)),
            ((3746, 267), 1414, 277_652, (1969, 141)),
            ((214_077, 12_961), 53_419, 200_000_000, (57_474, 3479)),
        ] {
            let at = reduced_frame(frame, Some(edge), limit);
            assert_eq!(at, Some(want), "{frame:?} at {edge}");
            assert!(want.0 * want.1 <= limit && want.0.max(want.1) > edge as usize);
            assert_eq!(
                fit_size(want.0, want.1, Some(edge)),
                fit_size(frame.0, frame.1, Some(edge))
            );
        }
    }

    /// A synthetic camera profile with a tone curve, a look table fitted
    /// under per channel, and a general one, by name.
    struct Curved;

    fn table(comment: &str) -> greycard_core::lut::Look {
        // A 2-node table that swaps red and blue: plainly visible.
        let cube = format!(
            "{comment}LUT_3D_SIZE 2\n0 0 0\n0 0 1\n0 1 0\n0 1 1\n1 0 0\n1 0 1\n1 1 0\n1 1 1\n"
        );
        let lut = greycard_core::lut::Lut3d::from_cube(&cube).unwrap();
        greycard_core::lut::Look::new(std::sync::Arc::new(lut), 1.0).unwrap()
    }

    impl greycard_edit::Loader for Curved {
        fn profile(&self, _: &str) -> Option<std::sync::Arc<greycard_core::color::Profile>> {
            let bytes = greycard_core::testing::dcp::synthetic();
            let dcp = greycard_core::dcp::Dcp::from_bytes(&bytes).unwrap();
            Some(std::sync::Arc::new(dcp.profile().unwrap()))
        }
        fn look(
            &self,
            name: &str,
            _: f32,
            _: greycard_edit::DisplayCurve,
        ) -> Option<greycard_core::lut::Look> {
            Some(match name {
                "Fitted" => table("# display_curve: channels\n"),
                _ => table(""),
            })
        }
    }

    /// Under the profile's own tone curve a look of ours is skipped and
    /// a general one still applies; off, the fitted one is back. The
    /// stored choice is never touched.
    #[test]
    fn a_fitted_look_is_skipped_under_the_profiles_curve_and_back_after() {
        use greycard_edit::camera::{Camera, ProfileChoice};
        use greycard_edit::look::{LookLut, LutChoice};
        let (w, h) = (6, 4);
        let mut image = WorkingImage::new(w, h);
        for (i, v) in image.data.iter_mut().enumerate() {
            *v = 0.02 + (i % 7) as f32 * 0.04 + (i % 3) as f32 * 0.03;
        }
        let render_with = |curve: bool, look: Option<&str>| -> Vec<u16> {
            let edit = greycard_edit::Edit {
                camera: Camera {
                    profile: ProfileChoice::Named("P".into()),
                    look_table: true,
                    tone_curve: curve,
                },
                look_lut: LookLut {
                    enabled: true,
                    lut: look.map_or(LutChoice::None, |n| LutChoice::Named(n.into())),
                    strength: 1.0,
                },
                ..Default::default()
            };
            let settings = Settings {
                format: Format::Tiff,
                ..Settings::default()
            };
            let rendered = render(
                &image,
                &edit,
                &Curved,
                (w as u32, h as u32),
                &settings,
                &Default::default(),
                1.0,
                None,
                finish::Source::SCENE,
                None,
                None,
            );
            match rendered.pixels {
                Pixels::Sixteen(p) => p,
                Pixels::Eight(p) => p.into_iter().map(u16::from).collect(),
            }
        };
        let bare_on = render_with(true, None);
        assert_ne!(bare_on, render_with(false, None), "the curve renders");
        assert_eq!(
            render_with(true, Some("Fitted")),
            bare_on,
            "fitted: skipped"
        );
        assert_ne!(render_with(true, Some("Film")), bare_on, "general: laid on");
        assert_ne!(
            render_with(false, Some("Fitted")),
            render_with(false, None),
            "switch off: the fitted look is back"
        );
    }

    #[test]
    fn the_sheets_size_names_a_long_edge() {
        assert_eq!(long_edge("Full", "1600"), None);
        assert_eq!(long_edge("2048", "1600"), Some(2048));
        assert_eq!(long_edge(CUSTOM, "1600"), Some(1600));
        assert_eq!(long_edge(CUSTOM, " 3000 "), Some(3000));
        // Not a size: the picture's own, as Full.
        assert_eq!(long_edge(CUSTOM, ""), None);
        assert_eq!(long_edge(CUSTOM, "big"), None);
        assert_eq!(long_edge(CUSTOM, "-5"), None);
        assert_eq!(long_edge(CUSTOM, "1.5e3"), None);
        assert_eq!(long_edge(CUSTOM, "8"), None);
        assert_eq!(long_edge(CUSTOM, "16"), Some(16));
        // A name from another version is the picture's own too.
        assert_eq!(long_edge("Huge", "1600"), None);
    }

    /// Enlarge acts at the picture's own size alone, and the export's
    /// account of itself says it.
    #[test]
    fn an_enlarging_is_of_the_full_size() {
        for e in Enlarge::ALL {
            assert_eq!(Enlarge::from_name(e.name()), Some(e));
        }
        let of = |long_edge, enlarge| Settings {
            long_edge,
            enlarge,
            ..Settings::default()
        };
        assert_eq!(of(None, Enlarge::Off).resized(6000, 4000), None);
        assert_eq!(
            of(None, Enlarge::X125).resized(6001, 4001),
            Some((7501, 5001))
        );
        assert_eq!(
            of(None, Enlarge::X150).resized(6000, 4000),
            Some((9000, 6000))
        );
        assert_eq!(
            of(None, Enlarge::X200).resized(6000, 4000),
            Some((12000, 8000))
        );
        // A long edge asked for is what the export is made at, and one
        // over the picture's leaves it as it is.
        let small = of(Some(3000), Enlarge::X200);
        assert_eq!(small.resized(6000, 4000), Some((3000, 2000)));
        assert!(!small.enlarges());
        assert_eq!(of(Some(9000), Enlarge::X200).resized(6000, 4000), None);

        let said = of(None, Enlarge::X150).describe();
        assert!(
            said.contains(", enlarged 1.5x,") && said.contains("output sharpening Standard"),
            "{said}"
        );
        assert!(!small.describe().contains("enlarged"));
    }

    /// An export made larger is the picture at that size: a mask and the
    /// vignette stay on the same place of it, and a range mask reads the
    /// enlarged picture. Made smaller again it is the export at the
    /// picture's own size.
    #[test]
    fn an_enlarged_export_is_the_same_picture() {
        use greycard_edit::mask::{Component, Shape};
        let (w, h) = (96usize, 64usize);
        let mut image = WorkingImage::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let k = (y * w + x) * 3;
                image.data[k] = 0.05 + 0.3 * x as f32 / w as f32;
                image.data[k + 1] = 0.05 + 0.3 * y as f32 / h as f32;
                image.data[k + 2] = 0.2;
            }
        }
        let mut edit = greycard_edit::Edit::default();
        edit.vignette.enabled = true;
        edit.vignette.amount = -0.6;
        let mut a = greycard_edit::Adjustment {
            id: 1,
            ..Default::default()
        };
        a.mask.components.push(Component {
            shape: Shape::Radial {
                center: [0.3, 0.2],
                radius: [0.2, 0.15],
                angle: 10.0,
                feather: 1.0,
            },
            ..Default::default()
        });
        a.look.light.exposure = 1.0;
        edit.adjustments.push(a);
        let radial_alone = edit.clone();
        let mut a = greycard_edit::Adjustment {
            id: 2,
            ..Default::default()
        };
        a.mask.components.push(Component {
            shape: Shape::Luminance {
                low: 0.5,
                high: 1.0,
                low_feather: 0.3,
                high_feather: 0.0,
            },
            ..Default::default()
        });
        a.look.light.exposure = 0.5;
        edit.adjustments.push(a);
        let made = |edit: &greycard_edit::Edit, enlarge| {
            let settings = Settings {
                format: Format::Tiff,
                enlarge,
                sharpen: Sharpen::Off,
                ..Settings::default()
            };
            let r = render(
                &image,
                edit,
                &greycard_edit::NoStores,
                (w as u32, h as u32),
                &settings,
                &Default::default(),
                f32::INFINITY,
                None,
                finish::Source::Display,
                None,
                None,
            );
            let Pixels::Sixteen(p) = r.pixels else {
                panic!("a TIFF is sixteen bits")
            };
            (r.width as usize, r.height as usize, p)
        };
        let (_, _, own) = made(&edit, Enlarge::Off);
        assert!(
            own != made(&radial_alone, Enlarge::Off).2,
            "the range mask acts"
        );
        let (lw, lh, large) = made(&edit, Enlarge::X200);
        assert_eq!((lw, lh), (2 * w, 2 * h));
        // The large picture's blocks of four against the picture's
        // pixels, and against the pixels one to the right, which is how
        // far off a misplaced one would be. Off the edges, where the
        // filter reads the border twice.
        let (mut off, mut beside) = (0.0f64, 0.0f64);
        for y in 4..h - 4 {
            for x in 4..w - 4 {
                for c in 0..3 {
                    let at = |x: usize, y: usize| f32::from(large[(y * lw + x) * 3 + c]);
                    let mean = (at(2 * x, 2 * y)
                        + at(2 * x + 1, 2 * y)
                        + at(2 * x, 2 * y + 1)
                        + at(2 * x + 1, 2 * y + 1))
                        / 4.0;
                    let was = |x: usize| f32::from(own[(y * w + x) * 3 + c]);
                    off += f64::from((mean - was(x)).abs());
                    beside += f64::from((mean - was(x + 1)).abs());
                }
            }
        }
        assert!(off * 50.0 < beside, "{off} against {beside}");
    }

    #[test]
    fn names_and_extensions_round_trip() {
        for f in Format::ALL {
            assert_eq!(Format::from_name(f.name()), Some(f));
            // A `.tif` is the 16-bit TIFF unless the 8-bit one is asked for.
            assert_eq!(
                Format::from_path(Path::new(&format!("a.{}", f.extension()))),
                Some(if f == Format::Tiff8 { Format::Tiff } else { f })
            );
            assert_eq!(f.over_path(Path::new(&format!("a.{}", f.extension()))), f);
        }
        assert_eq!(Format::from_path(Path::new("a.JPEG")), Some(Format::Jpeg));
        assert_eq!(Format::from_path(Path::new("a.cr3")), None);
        for s in Space::ALL {
            assert_eq!(Space::from_name(s.name()), Some(s));
        }
        for s in Sharpen::ALL {
            assert_eq!(Sharpen::from_name(s.name()), Some(s));
        }
        assert!(Sharpen::Off.options().is_none());
    }

    #[test]
    fn the_profiles_say_what_the_matrices_do() {
        // A working-space color through the matrix into the space,
        // encoded, then through the profile back to XYZ, lands where
        // the same color through the sRGB matrix and profile does.
        use lcms2::{Intent, PixelFormat, Profile, Transform};
        let to_xyz = |space: Space, rgb: [f32; 3]| -> [f64; 3] {
            let profile = Profile::new_icc(&space.icc().unwrap()).unwrap();
            let xyz = Profile::new_xyz();
            let t: Transform<[f32; 3], [f64; 3]> = Transform::new(
                &profile,
                PixelFormat::RGB_FLT,
                &xyz,
                PixelFormat::XYZ_DBL,
                Intent::RelativeColorimetric,
            )
            .unwrap();
            let m = space.matrix();
            let lin = [0, 1, 2].map(|r| m[r][0] * rgb[0] + m[r][1] * rgb[1] + m[r][2] * rgb[2]);
            let enc = lin.map(|v| space.recode(finish::encode(v.clamp(0.0, 1.0))));
            let mut out = [[0f64; 3]];
            t.transform_pixels(&[enc], &mut out);
            out[0]
        };
        // A color inside all three gamuts.
        let color = [0.4, 0.3, 0.2];
        let reference = to_xyz(Space::Srgb, color);
        for space in [
            Space::DisplayP3,
            Space::Rec2020,
            Space::AdobeRgb,
            Space::ProPhotoRgb,
        ] {
            let xyz = to_xyz(space, color);
            for k in 0..3 {
                assert!(
                    (xyz[k] - reference[k]).abs() < 2e-3,
                    "{}: {xyz:?} vs {reference:?}",
                    space.name()
                );
            }
        }
        // Rec.2020 is the working space: its matrix is the identity.
        let m = Space::Rec2020.matrix();
        for r in 0..3 {
            for c in 0..3 {
                let want = if r == c { 1.0 } else { 0.0 };
                assert!((m[r][c] - want).abs() < 1e-5, "{m:?}");
            }
        }
    }

    #[test]
    fn the_five_names_round_trip() {
        let names = [
            "sRGB",
            "Display P3",
            "Rec.2020",
            "Adobe RGB",
            "ProPhoto RGB",
        ];
        assert_eq!(Space::ALL.map(Space::name), names);
        for name in names {
            assert_eq!(Space::from_name(name).map(Space::name), Some(name));
        }
        assert_eq!(Space::from_name("Adobe"), None);
        assert_eq!(Space::from_name("ProPhoto"), None);
    }

    #[test]
    fn the_spaces_under_the_srgb_curve_encode_as_they_did() {
        // `recode` leaves the finish's value alone, bit for bit, and a
        // render writes what the finish quantizes, as it did before
        // there was a curve to choose.
        for space in [Space::Srgb, Space::DisplayP3, Space::Rec2020] {
            for i in 0..=65535u32 {
                let v = i as f32 / 65535.0;
                assert_eq!(space.recode(v).to_bits(), v.to_bits(), "{}", space.name());
            }
        }
        let (w, h) = (24, 16);
        let data: Vec<f32> = (0..w * h * 3)
            .map(|i| ((i * 37) % 101) as f32 / 90.0)
            .collect();
        let image = WorkingImage {
            width: w,
            height: h,
            data,
        };
        let edit = greycard_edit::Edit::default();
        let source = (w as u32, h as u32);
        for space in [Space::Srgb, Space::DisplayP3, Space::Rec2020] {
            for format in [Format::Jpeg, Format::Tiff] {
                let settings = Settings {
                    format,
                    space: space.into(),
                    ..Settings::default()
                };
                let rendered = render(
                    &image,
                    &edit,
                    &greycard_edit::NoStores,
                    source,
                    &settings,
                    &Default::default(),
                    1.0,
                    None,
                    finish::Source::SCENE,
                    None,
                    None,
                );
                let global = finish::Baked::global(&edit, finish::Source::SCENE);
                let m = space.matrix();
                let plain = |q: &(dyn Fn(f32) -> u32 + Sync)| -> Vec<u32> {
                    finish::finish_with(
                        &image,
                        None,
                        &global,
                        &[],
                        |x, y| (x as f32 / w as f32, y as f32 / w as f32),
                        |_, _| (0.0, None),
                        None,
                        None,
                        None,
                        &m,
                        q,
                    )
                };
                match &rendered.pixels {
                    // A JPEG at the default quality, under the dither's.
                    Pixels::Eight(p) => {
                        let want = plain(&|v| (v * 255.0).round() as u32);
                        assert!(p.iter().zip(&want).all(|(a, b)| *a as u32 == *b));
                    }
                    Pixels::Sixteen(p) => {
                        let want = plain(&|v| (v * 65535.0).round() as u32);
                        assert!(p.iter().zip(&want).all(|(a, b)| *a as u32 == *b));
                    }
                }
            }
        }
    }

    #[test]
    fn a_border_keeps_its_grey_on_every_curve() {
        use crate::border::{Border, Color};
        let (w, h) = (8usize, 6usize);
        let image = WorkingImage {
            width: w,
            height: h,
            data: vec![0.3; w * h * 3],
        };
        let edit = greycard_edit::Edit::default();
        let render_with = |space: Space, color: Color| {
            let settings = Settings {
                format: Format::Tiff,
                space: space.into(),
                border: Some(Border { width: 0.25, color }),
                ..Settings::default()
            };
            let mut rendered = render(
                &image,
                &edit,
                &greycard_edit::NoStores,
                (w as u32, h as u32),
                &settings,
                &Default::default(),
                1.0,
                None,
                finish::Source::SCENE,
                None,
                None,
            );
            let plain = match &rendered.pixels {
                Pixels::Sixteen(p) => p.clone(),
                _ => unreachable!(),
            };
            border(&mut rendered, &settings);
            (rendered, plain, settings)
        };
        // The old spaces: the border is what `apply` makes of the
        // picture, with no recode.
        for space in [Space::Srgb, Space::DisplayP3, Space::Rec2020] {
            for color in Color::ALL {
                let (rendered, plain, settings) = render_with(space, color);
                let want = settings.border.unwrap().apply(&plain, w as u32, h as u32);
                let Pixels::Sixteen(p) = &rendered.pixels else {
                    unreachable!()
                };
                assert_eq!(p, &want.0, "{} {}", space.name(), color.name());
            }
        }
        // Adobe RGB and ProPhoto RGB: the grey is the same light, so
        // the same L*.
        for (space, gamma) in [
            (Space::AdobeRgb, ADOBE_RGB_GAMMA),
            (Space::ProPhotoRgb, PROPHOTO_GAMMA),
        ] {
            for (color, level) in [(Color::LightGrey, 0.8f32), (Color::DarkGrey, 0.2)] {
                let (rendered, _, _) = render_with(space, color);
                let Pixels::Sixteen(p) = &rendered.pixels else {
                    unreachable!()
                };
                let v = p[0] as f64 / 65535.0;
                let light = v.powf(gamma);
                let want = finish::decode(level) as f64;
                assert!(
                    (light - want).abs() < 1e-3,
                    "{space:?} {level}: {light} vs {want}"
                );
            }
        }
    }

    #[test]
    fn the_gamma_spaces_encode_with_their_gamma_and_their_profiles_say_so() {
        // The profile read back by lcms: a grey's luminance is the
        // value to the 563/256 (Adobe RGB) or the 461/256 (ProPhoto
        // RGB), and that is what a linear light recodes to, to within
        // 1/4096.
        use lcms2::{Intent, PixelFormat, Profile, Transform};
        for (space, gamma) in [
            (Space::AdobeRgb, ADOBE_RGB_GAMMA),
            (Space::ProPhotoRgb, PROPHOTO_GAMMA),
        ] {
            let profile = Profile::new_icc(&space.icc().unwrap()).unwrap();
            let xyz = Profile::new_xyz();
            let t: Transform<[f32; 3], [f64; 3]> = Transform::new(
                &profile,
                PixelFormat::RGB_FLT,
                &xyz,
                PixelFormat::XYZ_DBL,
                Intent::RelativeColorimetric,
            )
            .unwrap();
            let mut worst = 0f64;
            for lin in [0.0f32, 0.001, 0.01, 0.05, 0.18, 0.35, 0.6, 0.9, 1.0] {
                let e = space.recode(finish::encode(lin));
                let mut out = [[0f64; 3]];
                t.transform_pixels(&[[e; 3]], &mut out);
                let off = (out[0][1] - lin as f64).abs();
                worst = worst.max(off);
                assert!(off < 1.0 / 4096.0, "{space:?} {lin}: {out:?}");
                // And the curve itself.
                let want = (lin as f64).powf(1.0 / gamma);
                assert!(
                    (e as f64 - want).abs() < 1e-6,
                    "{space:?} {lin}: {e} vs {want}"
                );
            }
            eprintln!("{space:?} profile round trip, worst luminance error {worst:e}");
            // The finish's own view of the space is the sRGB curve.
            let view = Profile::new_icc(&space.finish_icc().unwrap()).unwrap();
            let t: Transform<[f32; 3], [f64; 3]> = Transform::new(
                &view,
                PixelFormat::RGB_FLT,
                &xyz,
                PixelFormat::XYZ_DBL,
                Intent::RelativeColorimetric,
            )
            .unwrap();
            let mut out = [[0f64; 3]];
            t.transform_pixels(&[[finish::encode(0.18); 3]], &mut out);
            assert!((out[0][1] - 0.18).abs() < 1.0 / 4096.0, "{space:?} {out:?}");
        }
    }

    /// The profile a written file carries, read as the format allows:
    /// the image crate reads none out of a TIFF, whose bytes hold it
    /// whole, so there it is looked for among them.
    pub(super) fn embedded(path: &Path, format: Format, want: &[u8]) -> Option<Vec<u8>> {
        match format {
            Format::Tiff | Format::Tiff8 => {
                let bytes = std::fs::read(path).unwrap();
                bytes
                    .windows(want.len())
                    .any(|b| b == want)
                    .then(|| want.to_vec())
            }
            Format::JpegXl => jxl_tests::open(&std::fs::read(path).unwrap()).1,
            _ => {
                let mut decoder = image::ImageReader::open(path)
                    .unwrap()
                    .into_decoder()
                    .unwrap();
                image::ImageDecoder::icc_profile(&mut decoder).unwrap()
            }
        }
    }

    /// With the switch off, a file in any space but sRGB still carries
    /// its profile, in every format: without it every viewer reads the
    /// values as sRGB's. An sRGB file goes without, but for a JPEG XL,
    /// which names its color always ([`jxl_tests`]).
    #[test]
    fn only_an_srgb_file_goes_without_its_profile() {
        let (w, h) = (8usize, 6usize);
        let image = WorkingImage {
            width: w,
            height: h,
            data: vec![0.2; w * h * 3],
        };
        let dir = scratch("embed-off");
        for space in Space::ALL.into_iter().chain(Space::GREY) {
            for format in Format::ALL.into_iter().filter(|f| *f != Format::JpegXl) {
                let settings = Settings {
                    format,
                    space: space.into(),
                    embed_profile: false,
                    ..Settings::default()
                };
                let rendered = render(
                    &image,
                    &greycard_edit::Edit::default(),
                    &greycard_edit::NoStores,
                    (w as u32, h as u32),
                    &settings,
                    &Default::default(),
                    1.0,
                    None,
                    finish::Source::SCENE,
                    None,
                    None,
                );
                let path = dir.join(format!("off.{}", format.extension()));
                write(&rendered, &settings, &path, None, &Origin::default()).unwrap();
                let wrote = settings.file_space();
                let icc = wrote.icc().unwrap();
                let what = format!("{} {}", space.name(), format.name());
                if wrote == Space::Srgb {
                    assert!(!settings.embeds_profile(), "{what}");
                    assert_eq!(embedded(&path, format, &icc), None, "{what}");
                    assert!(settings.describe().contains("without its profile"));
                } else {
                    assert!(settings.embeds_profile(), "{what}");
                    assert_eq!(embedded(&path, format, &icc), Some(icc), "{what}");
                    assert!(!settings.describe().contains("without its profile"));
                }
                // The stored switch is not rewritten.
                assert!(!settings.embed_profile);
            }
        }
        crate::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn an_adobe_rgb_jpeg_embeds_adobe_rgb() {
        use lcms2::{InfoType, Intent, Locale, PixelFormat, Profile, Transform};
        let (w, h) = (16, 12);
        let image = WorkingImage {
            width: w,
            height: h,
            data: vec![0.2; w * h * 3],
        };
        let settings = Settings {
            format: Format::Jpeg,
            space: Space::AdobeRgb.into(),
            ..Settings::default()
        };
        let rendered = render(
            &image,
            &greycard_edit::Edit::default(),
            &greycard_edit::NoStores,
            (w as u32, h as u32),
            &settings,
            &Default::default(),
            1.0,
            None,
            finish::Source::SCENE,
            None,
            None,
        );
        let dir = std::env::temp_dir().join(format!("greycard-adobe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.jpg");
        write(&rendered, &settings, &path, None, &Origin::default()).unwrap();
        let mut decoder = image::ImageReader::open(&path)
            .unwrap()
            .into_decoder()
            .unwrap();
        let icc = image::ImageDecoder::icc_profile(&mut decoder)
            .unwrap()
            .expect("a profile");
        assert_eq!(icc, Space::AdobeRgb.icc().unwrap());
        let profile = Profile::new_icc(&icc).unwrap();
        assert!(
            profile
                .info(InfoType::Description, Locale::none())
                .unwrap_or_default()
                .contains("Adobe RGB (compatible)")
        );
        // Its colorants, adapted to D50.
        let xyz = Profile::new_xyz();
        let t: Transform<[f32; 3], [f64; 3]> = Transform::new(
            &profile,
            PixelFormat::RGB_FLT,
            &xyz,
            PixelFormat::XYZ_DBL,
            Intent::RelativeColorimetric,
        )
        .unwrap();
        let mut out = [[0f64; 3]; 3];
        t.transform_pixels(
            &[[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            &mut out,
        );
        let want = [
            [0.6097, 0.3111, 0.0195],
            [0.2053, 0.6257, 0.0609],
            [0.1492, 0.0632, 0.7446],
        ];
        for (got, want) in out.iter().zip(want) {
            for k in 0..3 {
                assert!((got[k] - want[k]).abs() < 1e-3, "{out:?}");
            }
        }
        crate::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn output_sharpening_steepens_the_edges_and_leaves_the_flats() {
        // A soft vertical edge in a mid grey, blurred over a few
        // pixels, with a flat field beside it; downsized to half.
        let (w, h) = (256, 128);
        let mut data = Vec::with_capacity(w * h * 3);
        for _y in 0..h {
            for x in 0..w {
                let t = ((x as f32 - 128.0) / 6.0).tanh() * 0.5 + 0.5;
                let v = 0.1 + 0.4 * t;
                data.extend_from_slice(&[v, v * 0.8, v * 0.6]);
            }
        }
        let image = WorkingImage {
            width: w,
            height: h,
            data,
        };
        let edit = greycard_edit::Edit::default();
        let source = (w as u32, h as u32);
        let at = |level: Sharpen| {
            let settings = Settings {
                format: Format::Tiff,
                long_edge: Some(128),
                sharpen: level,
                ..Settings::default()
            };
            let rendered = render(
                &image,
                &edit,
                &greycard_edit::NoStores,
                source,
                &settings,
                &Default::default(),
                1.0,
                None,
                finish::Source::SCENE,
                None,
                None,
            );
            let Pixels::Sixteen(p) = rendered.pixels else {
                panic!("a TIFF is sixteen bits")
            };
            assert_eq!((rendered.width, rendered.height), (128, 64));
            p
        };
        let (off, low, standard, high) = (
            at(Sharpen::Off),
            at(Sharpen::Low),
            at(Sharpen::Standard),
            at(Sharpen::High),
        );
        // The steepest step along the middle row, in the green.
        let slope = |p: &[u16]| {
            let row = &p[32 * 128 * 3..33 * 128 * 3];
            (0..127)
                .map(|x| (row[x * 3 + 1] as i32 - row[(x + 1) * 3 + 1] as i32).abs())
                .max()
                .unwrap()
        };
        // On this edge, half a dozen pixels wide before the resize,
        // the levels steepen it by about one, three and six percent;
        // the point spread deconvolved is the resize's, so a wide edge
        // moves little and the pixel-level detail of a photograph
        // moves most.
        assert!(slope(&low) > slope(&off));
        assert!(slope(&standard) > slope(&low));
        assert!(slope(&high) > slope(&standard));
        // Far from the edge nothing moves, and color ratios hold on
        // the edge itself.
        for p in [&low, &standard, &high] {
            for x in [4usize, 120] {
                let i = (32 * 128 + x) * 3;
                assert!(
                    p[i].abs_diff(off[i]) <= 2,
                    "flat at {x}: {} vs {}",
                    p[i],
                    off[i]
                );
            }
            let i = (32 * 128 + 64) * 3;
            let ratio = |p: &[u16]| p[i + 1] as f32 / p[i] as f32;
            assert!((ratio(p) - ratio(&off)).abs() < 0.01);
        }
    }

    #[test]
    fn a_resize_keeps_the_light_and_a_tiff_keeps_the_bits() {
        let (w, h) = (64, 40);
        let mut data = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                let v = ((x + y) % 7) as f32 * 0.05;
                data.extend_from_slice(&[v, v * 0.5, 0.1]);
            }
        }
        let image = WorkingImage {
            width: w,
            height: h,
            data,
        };
        let mean = |img: &WorkingImage| img.data.iter().sum::<f32>() / img.data.len() as f32;
        let small = fit(&image, Some(32)).unwrap();
        assert_eq!((small.width, small.height), (32, 20));
        assert!((mean(&small) - mean(&image)).abs() < 2e-3);
        assert!(fit(&image, Some(64)).is_none(), "never enlarged");

        let edit = greycard_edit::Edit::default();
        let source = (image.width as u32, image.height as u32);
        let settings = Settings {
            format: Format::Tiff,
            long_edge: Some(32),
            space: Space::DisplayP3.into(),
            ..Settings::default()
        };
        let rendered = render(
            &image,
            &edit,
            &greycard_edit::NoStores,
            source,
            &settings,
            &Default::default(),
            1.0,
            None,
            finish::Source::SCENE,
            None,
            None,
        );
        let Pixels::Sixteen(p) = &rendered.pixels else {
            panic!("a TIFF is sixteen bits")
        };
        assert_eq!(p.len(), 32 * 20 * 3);
        let dir = std::env::temp_dir().join(format!("greycard-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.tif");
        write(&rendered, &settings, &path, None, &Origin::default()).unwrap();
        let back = image::open(&path).unwrap().into_rgb16();
        assert_eq!(back.as_raw(), p);
        // The JPEG carries the profile.
        let jpeg = Settings {
            format: Format::Jpeg,
            ..settings
        };
        let path = dir.join("t.jpg");
        write(
            &render(
                &image,
                &edit,
                &greycard_edit::NoStores,
                source,
                &jpeg,
                &Default::default(),
                1.0,
                None,
                finish::Source::SCENE,
                None,
                None,
            ),
            &jpeg,
            &path,
            None,
            &Origin::default(),
        )
        .unwrap();
        let mut decoder = image::ImageReader::open(&path)
            .unwrap()
            .into_decoder()
            .unwrap();
        let icc = image::ImageDecoder::icc_profile(&mut decoder)
            .unwrap()
            .expect("a profile");
        assert_eq!(icc, Space::DisplayP3.icc().unwrap());
        crate::testing::remove_dir_retry(&dir);
    }

    /// A smaller export keeps the light over one: a grey ramp to scene
    /// 1.9, exported at full size and at half under exposure -1.5,
    /// reads the same at each scene value, where the resize used to hold
    /// everything over one at one and the half-size export went flat
    /// past scene 1.0 (56856 from 1.14 to 1.80, against 58445 to 62871
    /// at full size).
    #[test]
    fn a_smaller_export_keeps_the_light_over_one() {
        let (w, h) = (240usize, 60usize);
        let mut image = WorkingImage::new(w, h);
        for (i, px) in image.data.chunks_mut(3).enumerate() {
            px.fill(1.9 * (i % w) as f32 / w as f32);
        }
        let mut edit = greycard_edit::Edit::default();
        edit.light.exposure = -1.5;
        let at = |long_edge| {
            let settings = Settings {
                format: Format::Tiff,
                sharpen: Sharpen::Off,
                long_edge,
                ..Settings::default()
            };
            let rendered = render(
                &image,
                &edit,
                &greycard_edit::NoStores,
                (w as u32, h as u32),
                &settings,
                &Default::default(),
                2.0,
                None,
                finish::Source::SCENE,
                None,
                None,
            );
            let Pixels::Sixteen(p) = rendered.pixels else {
                panic!("a TIFF is sixteen bits")
            };
            (rendered.width as usize, p)
        };
        let (fw, full) = at(None);
        let (hw, half) = at(Some(120));
        assert_eq!((fw, hw), (w, w / 2));
        let row = h / 4;
        let mut last = 0;
        for x in (70..115).step_by(5) {
            // Half-size pixel x covers full-size pixels 2x and 2x + 1.
            let small = half[(row / 2 * hw + x) * 3];
            let large = (u32::from(full[(row * fw + 2 * x) * 3])
                + u32::from(full[(row * fw + 2 * x + 1) * 3]))
                / 2;
            let scene = 1.9 * (2 * x + 1) as f32 / w as f32;
            assert!(small > last, "flat at scene {scene}: {small}");
            assert!(
                (i64::from(small) - i64::from(large)).abs() < 40,
                "scene {scene}: {small} at half, {large} at full"
            );
            last = small;
        }
    }

    /// The output sharpen's edge gain on a hard grey step, encoded 0.3
    /// to 0.7: what the sharpen adds to the step's span from its darkest
    /// to its lightest pixel near it, over the step, the same export with
    /// the output sharpen off taken away, so the resize's own ring is
    /// not counted. Sixteen bits, no sheet sharpening.
    fn edge_gain(
        image: &WorkingImage,
        output: greycard_edit::OutputSharpen,
        long_edge: Option<u32>,
    ) -> f32 {
        let span = |output| {
            let edit = greycard_edit::Edit {
                output_sharpen: output,
                ..Default::default()
            };
            let settings = Settings {
                format: Format::Tiff,
                sharpen: Sharpen::Off,
                long_edge,
                ..Settings::default()
            };
            let (w, h) = (image.width as u32, image.height as u32);
            let rendered = render(
                image,
                &edit,
                &greycard_edit::NoStores,
                (w, h),
                &settings,
                &Default::default(),
                f32::INFINITY,
                None,
                finish::Source::Display,
                None,
                None,
            );
            let Pixels::Sixteen(p) = rendered.pixels else {
                panic!("a TIFF is sixteen bits")
            };
            let (rw, rh) = (rendered.width as usize, rendered.height as usize);
            // The middle row, twenty pixels of this picture either side
            // of the step, past the widest blur's reach and the ring's.
            let row = &p[(rh / 2) * rw * 3..(rh / 2 + 1) * rw * 3];
            let near = (rw / 2 - 20..rw / 2 + 20).map(|x| f32::from(row[x * 3]) / 65535.0);
            let (lo, hi) = near.fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
            hi - lo
        };
        let off = greycard_edit::OutputSharpen {
            amount: 0.0,
            ..output
        };
        (span(output) - span(off)) / 0.4
    }

    /// A hard grey step across the middle of a frame 6144 wide, 3
    /// times 2048, so the step falls on a pixel's edge at 2048 too.
    fn hard_step() -> WorkingImage {
        let (w, h) = (6144usize, 24usize);
        let mut image = WorkingImage::new(w, h);
        let (dark, light) = (finish::decode(0.3), finish::decode(0.7));
        for (i, px) in image.data.chunks_mut(3).enumerate() {
            px.fill(if i % w < w / 2 { dark } else { light });
        }
        image
    }

    /// The radius is in the pixels of the picture made: an export at 2048
    /// of a frame 6144 wide gives a grating as much gain at a frequency
    /// of its own pixels as the full-size export of a frame 2048 wide
    /// gives the same grating, within a fifth of a percent (1e-4
    /// measured). The old radius, a third of a pixel there, gave radius
    /// 3 a gain of 1.43 at a period of 6 against the full size's 2.00,
    /// and radius 1 about none. A grating and not a step, because a
    /// step's own edge is not the same at the two sizes: Lanczos spreads
    /// a hard step over two of the smaller picture's pixels, and the
    /// sharpen reads that softer edge (the hard step's added span,
    /// printed: 0.21 at full size and 0.05 at 2048 at radius 0.5, 0.60
    /// and 0.30 at 1, 0.87 and 0.68 at 3; before, at 2048, 0.00, 0.00,
    /// and 0.30).
    #[test]
    fn the_same_radius_gives_the_same_edge_gain_at_any_size() {
        let image = hard_step();
        for radius in [0.5f32, 1.0, 2.0, 3.0] {
            let output = greycard_edit::OutputSharpen {
                amount: 1.0,
                radius,
                threshold: 0.0,
                ..Default::default()
            };
            let full = edge_gain(&image, output, None);
            let small = edge_gain(&image, output, Some(2048));
            eprintln!(
                "radius {radius}: a hard step's added span {full:.3} at full size, \
                 {small:.3} at 2048"
            );
            assert!(small > 0.04, "radius {radius}: {small} at 2048");
            for period in [4.0f32, 6.0, 12.0] {
                let a = grating_gain(2048, period, output, None);
                let b = grating_gain(6144, 3.0 * period, output, Some(2048));
                eprintln!("  period {period}: gain {a:.4} full size, {b:.4} at 2048");
                assert!(a > 1.02, "radius {radius}, period {period}: {a}");
                assert!(
                    (a - b).abs() < 2e-3 * a,
                    "radius {radius}, period {period}: {a} full size, {b} at 2048"
                );
            }
        }
    }

    /// The output sharpen's gain on a grey grating `period` pixels of a
    /// frame `w` wide, encoded 0.5 ± 0.15, exported at `long_edge`: the
    /// grating's amplitude at its own frequency in the export, sharpened
    /// over unsharpened, in the middle row's middle half.
    fn grating_gain(
        w: usize,
        period: f32,
        output: greycard_edit::OutputSharpen,
        long_edge: Option<u32>,
    ) -> f32 {
        let h = 12usize;
        let mut image = WorkingImage::new(w, h);
        for (i, px) in image.data.chunks_mut(3).enumerate() {
            let x = (i % w) as f32 + 0.5;
            let v = 0.5 + 0.15 * (std::f32::consts::TAU * x / period).sin();
            px.fill(finish::decode(v));
        }
        let amplitude = |output| {
            let edit = greycard_edit::Edit {
                output_sharpen: output,
                ..Default::default()
            };
            let settings = Settings {
                format: Format::Tiff,
                sharpen: Sharpen::Off,
                long_edge,
                ..Settings::default()
            };
            let rendered = render(
                &image,
                &edit,
                &greycard_edit::NoStores,
                (w as u32, h as u32),
                &settings,
                &Default::default(),
                f32::INFINITY,
                None,
                finish::Source::Display,
                None,
                None,
            );
            let Pixels::Sixteen(p) = rendered.pixels else {
                panic!("a TIFF is sixteen bits")
            };
            let (rw, rh) = (rendered.width as usize, rendered.height as usize);
            let out_period = period * rw as f32 / w as f32;
            let row = &p[(rh / 2) * rw * 3..(rh / 2 + 1) * rw * 3];
            let (mut re, mut im) = (0.0f64, 0.0f64);
            let (a, b) = (rw / 4, 3 * rw / 4);
            for x in a..b {
                let v = f64::from(row[x * 3]) / 65535.0;
                let t = std::f64::consts::TAU * (x as f64 + 0.5) / f64::from(out_period);
                re += v * t.cos();
                im += v * t.sin();
            }
            (2.0 * (re * re + im * im).sqrt() / (b - a) as f64) as f32
        };
        let off = greycard_edit::OutputSharpen {
            amount: 0.0,
            ..output
        };
        amplitude(output) / amplitude(off)
    }

    /// A mask with every section of a look moved, over a feathered
    /// linear shape, the picture's planes and guide made from it: the
    /// export, sixteen bits, at an opacity.
    fn opacity_render(
        image: &WorkingImage,
        look: &greycard_edit::Look,
        opacity: f32,
        enabled: bool,
    ) -> Vec<u16> {
        use greycard_edit::mask::{Component, Mask, Shape};
        let mut edit = greycard_edit::Edit::default();
        edit.adjustments.push(greycard_edit::Adjustment {
            id: 1,
            enabled,
            mask: Mask {
                components: vec![Component {
                    shape: Shape::Linear {
                        from: [0.2, 0.0],
                        to: [0.6, 0.0],
                        curvature: 0.0,
                    },
                    ..Component::default()
                }],
                invert: true,
                ..Default::default()
            },
            look: look.clone(),
            opacity,
            ..Default::default()
        });
        let (w, h) = (image.width, image.height);
        let wants = greycard_edit::DetailWants {
            texture: true,
            clarity: true,
            haze: true,
            structure: true,
            sharpen: false,
            sample: false,
        };
        let planes = crate::detail::DetailPlanes::make(image, None, 1.0, wants).unwrap();
        let bands = planes.to_image();
        let guide = finish::guide_plane(image);
        let shift = crate::testing::white_shift();
        let settings = Settings {
            format: Format::Tiff,
            ..Settings::default()
        };
        let rendered = render(
            image,
            &edit,
            &greycard_edit::NoStores,
            (w as u32, h as u32),
            &settings,
            &Default::default(),
            1.0,
            Some(&guide),
            finish::Source::SCENE,
            Some(&shift),
            Some((&bands, &planes.meta)),
        );
        let Pixels::Sixteen(p) = rendered.pixels else {
            panic!("a TIFF is sixteen bits")
        };
        p
    }

    /// A colored ramp with some texture, for the opacity checks.
    fn opacity_frame() -> WorkingImage {
        let (w, h) = (96usize, 48usize);
        let mut data = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                let v = 0.02 + 0.5 * x as f32 / w as f32;
                let t = if (x / 3 + y / 3) % 2 == 0 { 1.1 } else { 0.9 };
                let c = y as f32 / h as f32;
                data.extend_from_slice(&[v * t * (0.6 + c), v * t, v * t * (1.4 - c)]);
            }
        }
        WorkingImage {
            width: w,
            height: h,
            data,
        }
    }

    /// A mask's Opacity scales the weight its look goes on by, after
    /// the invert and the feather: at none the export is the mask
    /// switched off, to the bit, with every section of the look moved
    /// (Light, white balance, curves and grading, mixer, color, tint,
    /// Detail); at a share it is between, further from the picture
    /// without it the more there is; and on exposure alone each pixel
    /// moves one way as it rises.
    #[test]
    fn a_masks_opacity_scales_its_look() {
        use greycard_edit::grading::Wheel;
        let image = opacity_frame();
        let mut look = greycard_edit::Look::default();
        look.light.exposure = 0.8;
        look.light.tone.contrast = 1.3;
        look.light.tone.highlights = -0.5;
        look.light.tone.midtones = 0.4;
        look.light.tone.shadows = 0.6;
        look.light.tone.whites = 0.3;
        look.light.tone.blacks = -0.1;
        look.white_balance = greycard_edit::LocalWhite::Relative {
            mired: -40.0,
            tint: 0.004,
        };
        look.curves.parametric.lights = 0.3;
        look.grading.enabled = true;
        look.grading.shadows = Wheel {
            hue: 220.0,
            saturation: 0.5,
        };
        look.mixer.enabled = true;
        look.mixer.saturation[3] = 0.5;
        look.mixer.luminance[0] = -0.4;
        look.color.enabled = true;
        look.color.saturation = 0.4;
        look.color.vibrance = -0.3;
        look.tint.hue = 40.0;
        look.tint.amount = 0.3;
        look.detail = greycard_edit::Detail {
            enabled: true,
            texture: 0.6,
            clarity: 0.5,
            structure: -0.4,
            dehaze: 0.4,
            sharpen: 0.0,
            output_sharpen: 0.0,
            output_sharpen_radius: None,
            output_sharpen_threshold: None,
        };
        let off = opacity_render(&image, &look, 1.0, false);
        assert_eq!(opacity_render(&image, &look, 0.0, true), off, "none is off");
        let mean = |a: &[u16]| {
            a.iter()
                .zip(&off)
                .map(|(a, b)| (f64::from(*a) - f64::from(*b)).abs())
                .sum::<f64>()
                / a.len() as f64
        };
        let shares: Vec<f64> = [0.25, 0.5, 0.75, 1.0]
            .iter()
            .map(|&o| mean(&opacity_render(&image, &look, o, true)))
            .collect();
        assert!(shares[0] > 0.0, "{shares:?}");
        assert!(shares.windows(2).all(|p| p[0] < p[1]), "{shares:?}");
        // Exposure alone: every channel of every pixel walks one way.
        let mut lift = greycard_edit::Look::default();
        lift.light.exposure = 1.0;
        let steps: Vec<Vec<u16>> = [0.0, 0.3, 0.5, 0.8, 1.0]
            .iter()
            .map(|&o| opacity_render(&image, &lift, o, true))
            .collect();
        for p in steps.windows(2) {
            assert!(p[0].iter().zip(&p[1]).all(|(a, b)| a <= b));
        }
        assert!(steps[0] != steps[2] && steps[2] != steps[4]);
    }

    /// With the Detail section on, a range mask reads the picture from
    /// before it, handed beside the planes: a Dehaze that moves a ramp's
    /// lightness across a window's edges moves nothing of the window,
    /// at the picture's size and through a resize.
    #[test]
    fn the_range_masks_read_the_picture_from_before_the_detail_section() {
        use greycard_edit::mask::{Component, Mask, Shape};
        let (w, h) = (192usize, 96usize);
        // A grey ramp under a bluish haze, a little darker lower down.
        let mut data = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                let v = (0.03 + 0.6 * x as f32 / w as f32) * (1.0 - 0.2 * y as f32 / h as f32);
                data.extend_from_slice(&[v + 0.08, v + 0.09, v + 0.12]);
            }
        }
        let before = WorkingImage {
            width: w,
            height: h,
            data,
        };
        let mut after = before.clone();
        greycard_core::develop::dehaze::dehaze(
            &mut after,
            &greycard_core::develop::dehaze::DehazeOptions::new(0.6),
        );
        let (low, high) = (0.55, 0.75);
        let mut edit = greycard_edit::Edit::default();
        edit.detail.dehaze = 0.6;
        let mut adjustment = greycard_edit::Adjustment {
            id: 1,
            mask: Mask {
                components: vec![Component {
                    shape: Shape::Luminance {
                        low,
                        high,
                        low_feather: 0.0,
                        high_feather: 0.0,
                    },
                    ..Component::default()
                }],
                ..Default::default()
            },
            ..Default::default()
        };
        adjustment.look.light.exposure = -8.0;
        edit.adjustments.push(adjustment);
        assert!(edit.samples_before_detail());
        // Which pixels the window takes in, read off a picture.
        let window = |img: &WorkingImage| -> Vec<bool> {
            img.data
                .as_chunks::<3>()
                .0
                .iter()
                .map(|&px| {
                    let l = finish::sample(px, None, 0.0).lightness;
                    (low..=high).contains(&l)
                })
                .collect()
        };
        let moved = |a: &[bool], b: &[bool]| a.iter().zip(b).filter(|(a, b)| a != b).count();
        let (in_before, in_after) = (window(&before), window(&after));
        assert!(
            moved(&in_before, &in_after) > w * h / 20,
            "the dehaze moves the window: {}",
            moved(&in_before, &in_after)
        );
        let planes = crate::detail::DetailPlanes::with_sample(
            None,
            Some(std::sync::Arc::new(before.clone())),
            1.0,
        )
        .unwrap();
        assert!(!planes.has_bands() && planes.wants.sample);
        let bands = planes.to_image();
        for long_edge in [None, Some(96)] {
            let settings = Settings {
                format: Format::Png,
                long_edge,
                ..Settings::default()
            };
            let rendered = render(
                &after,
                &edit,
                &greycard_edit::NoStores,
                (w as u32, h as u32),
                &settings,
                &Default::default(),
                1.0,
                None,
                finish::Source::SCENE,
                None,
                Some((&bands, &planes.meta)),
            );
            let Pixels::Eight(p) = &rendered.pixels else {
                panic!("a PNG here is eight bits")
            };
            let dark: Vec<bool> = p
                .as_chunks::<3>()
                .0
                .iter()
                .map(|px| px.iter().all(|&v| v < 12))
                .collect();
            let fitted = |img: &WorkingImage| fit(img, long_edge).unwrap_or_else(|| img.clone());
            let (b, a) = (window(&fitted(&before)), window(&fitted(&after)));
            assert_eq!(dark.len(), b.len());
            assert!(b.iter().any(|&v| v) && b.iter().any(|&v| !v));
            assert_eq!(
                moved(&dark, &b),
                0,
                "at {long_edge:?}: the window before the dehaze"
            );
            assert!(moved(&dark, &a) > dark.len() / 20, "at {long_edge:?}");
        }
        // Refined, against the picture from before the dehaze, as the
        // develop makes it then: the same pixels within a little, and
        // against the one after, the dehaze's.
        let settings = Settings {
            format: Format::Png,
            long_edge: None,
            ..Settings::default()
        };
        let coverage = |edit: &greycard_edit::Edit, picture: Option<&WorkingImage>| {
            let guide = picture.map(|p| {
                finish::guide_plane(&after)
                    .with_picture(Some(std::sync::Arc::new(crate::refine::mask_picture(p))))
            });
            let rendered = render(
                &after,
                edit,
                &greycard_edit::NoStores,
                (w as u32, h as u32),
                &settings,
                &Default::default(),
                1.0,
                guide.as_ref(),
                finish::Source::SCENE,
                None,
                Some((&bands, &planes.meta)),
            );
            let Pixels::Eight(p) = &rendered.pixels else {
                panic!("a PNG here is eight bits")
            };
            p.as_chunks::<3>()
                .0
                .iter()
                .map(|px| px.iter().all(|&v| v < 12))
                .collect::<Vec<bool>>()
        };
        let unrefined = coverage(&edit, None);
        let mut refined = edit.clone();
        refined.adjustments[0].mask.refine = 0.05;
        let (before_detail, after_detail) = (
            coverage(&refined, Some(&before)),
            coverage(&refined, Some(&after)),
        );
        let share = |a: &[bool]| moved(a, &unrefined) as f32 / unrefined.len() as f32;
        eprintln!(
            "refined against unrefined, pixels apart: on the picture before the dehaze {:.4}, \
             after it {:.4}",
            share(&before_detail),
            share(&after_detail)
        );
        assert!(share(&before_detail) < 0.01);
        assert!(share(&after_detail) > 0.05);
    }

    #[test]
    fn every_format_carries_the_source_exif() {
        let (w, h) = (24usize, 16usize);
        let image = WorkingImage {
            width: w,
            height: h,
            data: vec![0.2; w * h * 3],
        };
        let metadata = RawMetadata {
            exif: Default::default(),
            model: "EOS R6m2".into(),
            make: "Canon".into(),
            lens: None,
            unique_image_id: None,
            rating: None,
        };
        let edit = greycard_edit::Edit::default();
        let source = (w as u32, h as u32);
        let dir = std::env::temp_dir().join(format!("greycard-exif-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let carries = |bytes: &[u8], what: &[u8]| bytes.windows(what.len()).any(|w| w == what);
        for format in Format::ALL {
            let settings = Settings {
                format,
                ..Settings::default()
            };
            let path = dir.join(format!("e.{}", format.extension()));
            let rendered = render(
                &image,
                &edit,
                &greycard_edit::NoStores,
                source,
                &settings,
                &Default::default(),
                1.0,
                None,
                finish::Source::SCENE,
                None,
                None,
            );
            let origin = Origin {
                source_name: Some("IMG_0001.CR3".into()),
                edit: Some(edit.to_json()),
                ..Default::default()
            };
            write(&rendered, &settings, &path, Some(&metadata), &origin).unwrap();
            let bytes = std::fs::read(&path).unwrap();
            // The export's own account, in the XMP, whatever the container.
            // The TIFF's packet lies in the file as it is (the image crate
            // sizes the tiff crate's buffers by the picture, and refuses a
            // packet longer than this small one's pixels; exiv2 reads it).
            let xmp = match format {
                // Its box is as it is in the file too.
                Format::Tiff | Format::Tiff8 | Format::JpegXl => bytes.clone(),
                _ => {
                    let mut decoder = image::ImageReader::open(&path)
                        .unwrap()
                        .into_decoder()
                        .unwrap();
                    image::ImageDecoder::xmp_metadata(&mut decoder)
                        .unwrap()
                        .expect("XMP")
                }
            };
            assert!(carries(
                &xmp,
                b"<greycard:Source>IMG_0001.CR3</greycard:Source>"
            ));
            assert!(carries(&xmp, b"<greycard:Edit>"), "{}", format.name());
            assert!(
                carries(&xmp, settings.describe().as_bytes()),
                "{}",
                format.name()
            );
            // The camera and the software, wherever the container keeps them.
            let exif = match format {
                Format::Tiff | Format::Tiff8 | Format::JpegXl => bytes,
                _ => {
                    let mut decoder = image::ImageReader::open(&path)
                        .unwrap()
                        .into_decoder()
                        .unwrap();
                    image::ImageDecoder::exif_metadata(&mut decoder)
                        .unwrap()
                        .expect("EXIF")
                }
            };
            assert!(carries(&exif, b"EOS R6m2"), "{}", format.name());
            assert!(carries(&exif, SOFTWARE.as_bytes()), "{}", format.name());
            // The picture still opens.
            let back = greycard_core::picture::decode_picture_path(&path).unwrap();
            let size = (back.image.width as u32, back.image.height as u32);
            assert_eq!(size, source);
        }
        crate::testing::remove_dir_retry(&dir);
    }

    /// The version 2 profile lcms reads as it read the version 4 one
    /// it replaced: every color of a grid lands on the same XYZ.
    #[test]
    fn the_version_two_profile_transforms_as_version_four_did() {
        use lcms2::{Intent, PixelFormat, Profile, Transform};
        let xyz = Profile::new_xyz();
        let transform = |profile: &Profile| -> Transform<[f32; 3], [f64; 3]> {
            Transform::new(
                profile,
                PixelFormat::RGB_FLT,
                &xyz,
                PixelFormat::XYZ_DBL,
                Intent::RelativeColorimetric,
            )
            .unwrap()
        };
        let steps = 12;
        let grid: Vec<[f32; 3]> = (0..=steps)
            .flat_map(|r| (0..=steps).flat_map(move |g| (0..=steps).map(move |b| [r, g, b])))
            .map(|c| c.map(|v| v as f32 / steps as f32))
            .collect();
        for space in Space::ALL {
            let old = Profile::new_icc(&space.v4_profile(false).unwrap().icc().unwrap()).unwrap();
            let new = Profile::new_icc(&space.icc().unwrap()).unwrap();
            let mut a = vec![[0f64; 3]; grid.len()];
            let mut b = a.clone();
            transform(&old).transform_pixels(&grid, &mut a);
            transform(&new).transform_pixels(&grid, &mut b);
            let worst = a
                .iter()
                .zip(&b)
                .flat_map(|(a, b)| (0..3).map(move |k| (a[k] - b[k]).abs()))
                .fold(0f64, f64::max);
            eprintln!("{}: worst XYZ difference {worst:e}", space.name());
            assert!(worst < 1e-3, "{}: {worst}", space.name());
        }
    }

    /// The shape Windows' photo viewer reads: version 2, `curv`
    /// curves, `desc` and `text` names, the space's own white, and
    /// nothing of version 4's.
    #[test]
    fn the_exported_profile_is_version_two() {
        for space in Space::ALL {
            let icc = space.icc().unwrap();
            let name = space.name();
            let u32_at = |at: usize| u32::from_be_bytes(icc[at..at + 4].try_into().unwrap());
            assert_eq!(u32_at(0) as usize, icc.len(), "{name}");
            assert_eq!(&icc[8..10], &[2, 0x10], "{name}: version 2.1");
            assert_eq!(&icc[12..16], b"mntr", "{name}");
            assert_eq!(&icc[36..40], b"acsp", "{name}");
            let tags: Vec<([u8; 4], &[u8])> = (0..u32_at(128) as usize)
                .map(|i| {
                    let at = 132 + i * 12;
                    let (offset, size) = (u32_at(at + 4) as usize, u32_at(at + 8) as usize);
                    (
                        icc[at..at + 4].try_into().unwrap(),
                        &icc[offset..offset + size],
                    )
                })
                .collect();
            let sigs: Vec<&[u8; 4]> = tags.iter().map(|(s, _)| s).collect();
            for want in [
                b"desc", b"cprt", b"wtpt", b"rXYZ", b"gXYZ", b"bXYZ", b"rTRC", b"gTRC", b"bTRC",
            ] {
                assert!(sigs.contains(&want), "{name}: no {want:?}");
            }
            assert_eq!(tags.len(), 9, "{name}: {sigs:?}");
            let tag = |sig: &[u8; 4]| tags.iter().find(|(s, _)| s == sig).unwrap().1;
            assert_eq!(&tag(b"desc")[0..4], b"desc", "{name}");
            assert_eq!(&tag(b"cprt")[0..4], b"text", "{name}");
            let trc = tag(b"rTRC");
            assert_eq!(&trc[0..4], b"curv", "{name}");
            assert_eq!(tag(b"gTRC"), trc);
            assert_eq!(tag(b"bTRC"), trc);
            let entries = u32::from_be_bytes(trc[8..12].try_into().unwrap());
            match space.gamma() {
                Some(g) => {
                    assert_eq!(entries, 1, "{name}");
                    let held = u16::from_be_bytes([trc[12], trc[13]]);
                    assert_eq!(f64::from(held), g * 256.0, "{name}");
                }
                None => assert_eq!(entries, 1024, "{name}"),
            }
            // The media white is the space's own: D65 but for
            // ProPhoto's D50, the connection space's.
            let white = if space == Space::ProPhotoRgb {
                [0.9642, 1.0, 0.8249]
            } else {
                [0.9505, 1.0, 1.089]
            };
            let wtpt = tag(b"wtpt");
            assert_eq!(&wtpt[0..4], b"XYZ ", "{name}");
            let xyz = [8, 12, 16].map(|at| {
                i32::from_be_bytes(wtpt[at..at + 4].try_into().unwrap()) as f64 / 65536.0
            });
            for (got, want) in xyz.iter().zip(white) {
                assert!((got - want).abs() < 1e-3, "{name}: {xyz:?}");
            }
            for v4 in [b"mluc", b"para", b"chad", b"chrm"] {
                assert!(!icc.windows(4).any(|w| w == v4), "{name}: {v4:?}");
            }
        }
    }

    /// Our own reader takes our own files: a picture under the
    /// version 2 profile reads back as it did under the version 4 one,
    /// through the single gamma and through the table.
    #[test]
    fn our_reader_reads_the_version_two_profile_as_version_four() {
        use image::ImageEncoder;
        use image::codecs::png::PngEncoder;
        let (w, h) = (64u32, 4u32);
        let samples: Vec<u16> = (0..w * h * 3)
            .map(|i| ((i * 2521) % 65536) as u16)
            .collect();
        let read = |icc: Vec<u8>| {
            let mut png = Vec::new();
            let mut enc = PngEncoder::new(&mut png);
            enc.set_icc_profile(icc).unwrap();
            let bytes: Vec<u8> = samples.iter().flat_map(|v| v.to_be_bytes()).collect();
            enc.write_image(&bytes, w, h, image::ExtendedColorType::Rgb16)
                .unwrap();
            greycard_core::picture::decode_picture(&png).unwrap()
        };
        for space in Space::ALL {
            let new = read(space.icc().unwrap());
            let old = read(space.v4_profile(false).unwrap().icc().unwrap());
            assert_eq!(new.space, old.space);
            let worst = new
                .image
                .data
                .iter()
                .zip(&old.image.data)
                .map(|(a, b)| (a - b).abs())
                .fold(0f32, f32::max);
            eprintln!("{}: worst reader difference {worst:e}", space.name());
            assert!(worst < 1e-4, "{}: {worst}", space.name());
        }
    }

    /// lcms writes the second of its making into a profile's header,
    /// so a profile built per export differed from one built a moment
    /// later whenever the clock ticked between them; the metadata test
    /// below failed that way on a slow runner, comparing the file's
    /// profile with a fresh one.
    #[test]
    fn a_spaces_profile_is_the_same_bytes_every_time() {
        for space in Space::ALL {
            let first = space.icc().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(1100));
            assert_eq!(first, space.icc().unwrap(), "{}", space.name());
        }
    }

    #[test]
    fn the_metadata_policy_leaves_out_what_it_says() {
        let (w, h) = (24usize, 16usize);
        let image = WorkingImage {
            width: w,
            height: h,
            data: vec![0.2; w * h * 3],
        };
        let metadata = RawMetadata {
            exif: Default::default(),
            model: "EOS R6m2".into(),
            make: "Canon".into(),
            lens: None,
            unique_image_id: None,
            rating: None,
        };
        let edit = greycard_edit::Edit::default();
        let dir = scratch("metadata");
        let carries = |bytes: &[u8], what: &[u8]| bytes.windows(what.len()).any(|w| w == what);
        let origin = Origin {
            source_name: Some("IMG_0001.CR3".into()),
            edit: Some(edit.to_json()),
            ..Default::default()
        };
        for (policy, format) in Metadata::ALL
            .into_iter()
            .flat_map(|p| Format::ALL.map(|f| (p, f)))
        {
            let settings = Settings {
                metadata: policy,
                format,
                ..Settings::default()
            };
            let rendered = render(
                &image,
                &edit,
                &greycard_edit::NoStores,
                (w as u32, h as u32),
                &settings,
                &Default::default(),
                1.0,
                None,
                finish::Source::SCENE,
                None,
                None,
            );
            let path = dir.join(format!("m-{}.{}", policy.name(), format.extension()));
            write(&rendered, &settings, &path, Some(&metadata), &origin).unwrap();
            // Whatever the container, the packets lie in the file
            // uncompressed, so the bytes say what is there.
            let bytes = std::fs::read(&path).unwrap();
            let camera = carries(&bytes, b"EOS R6m2");
            let source = carries(&bytes, b"<greycard:Source>");
            let recipe = carries(&bytes, b"<greycard:Edit>");
            let what = format!("{} {}", policy.name(), format.name());
            match policy {
                Metadata::All => assert!(camera && source && recipe, "{what}"),
                Metadata::NoEdit => assert!(camera && source && !recipe, "{what}"),
                Metadata::None => assert!(!camera && !source && !recipe, "{what}"),
            }
            // The profile is written whatever the policy.
            // A PNG's is compressed, so the decoder reads it; the image
            // crate reads none out of a TIFF, whose bytes hold it whole.
            let icc = settings.space.icc().unwrap();
            let profile = match format {
                Format::Tiff | Format::Tiff8 => carries(&bytes, &icc),
                // Named, not carried.
                Format::JpegXl => jxl_tests::open(&bytes).1.is_some(),
                _ => {
                    let mut decoder = image::ImageReader::open(&path)
                        .unwrap()
                        .into_decoder()
                        .unwrap();
                    image::ImageDecoder::icc_profile(&mut decoder).unwrap() == Some(icc)
                }
            };
            assert!(profile, "{what}");
        }
        crate::testing::remove_dir_retry(&dir);
    }

    /// The user's author and copyright, in every format and under every
    /// policy, read back by our own picture reader as the EXIF's
    /// `Artist` and `Copyright` and found in the XMP as `dc:creator` and
    /// `dc:rights`, over the camera's own. With none said, the camera's
    /// travel as before. Under None nothing, said or not.
    #[test]
    fn the_users_rights_are_in_every_format_under_every_policy() {
        let (w, h) = (24usize, 16usize);
        let image = WorkingImage {
            width: w,
            height: h,
            data: vec![0.2; w * h * 3],
        };
        let mut metadata = RawMetadata {
            exif: Default::default(),
            model: "EOS R6m2".into(),
            make: "Canon".into(),
            lens: None,
            unique_image_id: None,
            rating: None,
        };
        metadata.exif.artist = Some("Camera Owner".into());
        metadata.exif.copyright = Some("camera notice".into());
        let edit = greycard_edit::Edit::default();
        let dir = scratch("rights");
        let carries =
            |bytes: &[u8], what: &str| bytes.windows(what.len()).any(|w| w == what.as_bytes());
        let origin = Origin {
            source_name: Some("IMG_0001.CR3".into()),
            edit: Some(edit.to_json()),
            ..Default::default()
        };
        let mine = Rights::new("Zoë Ångström", "© 2026 Zoë Ångström");
        for (said, policy, format) in [false, true].into_iter().flat_map(|said| {
            Metadata::ALL
                .into_iter()
                .flat_map(move |p| Format::ALL.map(|f| (said, p, f)))
        }) {
            let settings = Settings {
                metadata: policy,
                format,
                rights: if said {
                    mine.clone()
                } else {
                    Rights::default()
                },
                ..Settings::default()
            };
            let rendered = render(
                &image,
                &edit,
                &greycard_edit::NoStores,
                (w as u32, h as u32),
                &settings,
                &Default::default(),
                1.0,
                None,
                finish::Source::SCENE,
                None,
                None,
            );
            let path = dir.join(format!("r-{said}-{}.{}", policy.name(), format.extension()));
            write(&rendered, &settings, &path, Some(&metadata), &origin).unwrap();
            let what = format!("{said} {} {}", policy.name(), format.name());
            let back = greycard_core::picture::decode_picture_path(&path)
                .unwrap_or_else(|e| panic!("{what}: {e}"));
            let (artist, copyright) = (
                back.metadata.exif.artist.as_deref(),
                back.metadata.exif.copyright.as_deref(),
            );
            let bytes = std::fs::read(&path).unwrap();
            let xmp = match format {
                // The TIFF's packet lies in the file as it is, and the
                // JPEG XL's.
                Format::Tiff | Format::Tiff8 | Format::JpegXl => bytes.clone(),
                _ => {
                    let mut decoder = image::ImageReader::open(&path)
                        .unwrap()
                        .into_decoder()
                        .unwrap();
                    image::ImageDecoder::xmp_metadata(&mut decoder)
                        .unwrap()
                        .unwrap_or_default()
                }
            };
            let dc = carries(&xmp, "<rdf:li>Zoë Ångström</rdf:li>")
                && carries(
                    &xmp,
                    "<rdf:li xml:lang=\"x-default\">© 2026 Zoë Ångström</rdf:li>",
                );
            match (said, policy) {
                (_, Metadata::None) => {
                    assert_eq!((artist, copyright), (None, None), "{what}");
                    assert!(!carries(&bytes, "Camera Owner") && !dc, "{what}");
                    assert!(!carries(&bytes, "Zoë Ångström"), "{what}");
                }
                (true, _) => {
                    assert_eq!(artist, Some("Zoë Ångström"), "{what}");
                    assert_eq!(copyright, Some("© 2026 Zoë Ångström"), "{what}");
                    assert!(dc, "{what}");
                    assert!(!carries(&bytes, "Camera Owner"), "{what}");
                }
                (false, _) => {
                    assert_eq!(artist, Some("Camera Owner"), "{what}");
                    assert_eq!(copyright, Some("camera notice"), "{what}");
                    assert!(!carries(&xmp, "dc:"), "{what}");
                }
            }
            // None keeps the camera out whatever the rights.
            if policy == Metadata::None {
                assert!(!carries(&bytes, "EOS R6m2"), "{what}");
                assert!(!carries(&bytes, "<greycard:Source>"), "{what}");
            }
            assert_eq!((back.image.width, back.image.height), (w, h), "{what}");
        }
        // With no source's tags at all, the rights alone.
        let settings = Settings {
            rights: mine.clone(),
            ..Settings::default()
        };
        let rendered = render(
            &image,
            &edit,
            &greycard_edit::NoStores,
            (w as u32, h as u32),
            &settings,
            &Default::default(),
            1.0,
            None,
            finish::Source::SCENE,
            None,
            None,
        );
        let path = dir.join("no-source.jpg");
        write(&rendered, &settings, &path, None, &origin).unwrap();
        let back = greycard_core::picture::decode_picture_path(&path).unwrap();
        assert_eq!(back.metadata.exif.artist.as_deref(), Some("Zoë Ångström"));
        // And under None, with no source either, nothing.
        let settings = Settings {
            metadata: Metadata::None,
            ..settings
        };
        let path = dir.join("no-source-none.jpg");
        write(&rendered, &settings, &path, None, &origin).unwrap();
        let back = greycard_core::picture::decode_picture_path(&path).unwrap();
        assert_eq!(back.metadata.exif.artist, None);
        crate::testing::remove_dir_retry(&dir);
    }

    /// An export under Metadata None in `format`, with the user's
    /// author and copyright said and a camera that names its own, from
    /// a source and from none: the file carries neither, no EXIF and
    /// no XMP at all.
    fn none_carries_no_rights(format: Format) {
        let (w, h) = (24usize, 16usize);
        let image = WorkingImage {
            width: w,
            height: h,
            data: vec![0.2; w * h * 3],
        };
        let mut metadata = RawMetadata {
            exif: Default::default(),
            model: "EOS R6m2".into(),
            make: "Canon".into(),
            lens: None,
            unique_image_id: None,
            rating: None,
        };
        metadata.exif.artist = Some("Camera Owner".into());
        metadata.exif.copyright = Some("camera notice".into());
        let edit = greycard_edit::Edit::default();
        let dir = scratch(&format!("none-rights-{}", format.extension()));
        let settings = Settings {
            metadata: Metadata::None,
            format,
            rights: Rights::new("Zoë Ångström", "© 2026 Zoë Ångström"),
            ..Settings::default()
        };
        let rendered = render(
            &image,
            &edit,
            &greycard_edit::NoStores,
            (w as u32, h as u32),
            &settings,
            &Default::default(),
            1.0,
            None,
            finish::Source::SCENE,
            None,
            None,
        );
        let carries =
            |bytes: &[u8], what: &str| bytes.windows(what.len()).any(|w| w == what.as_bytes());
        let origin = Origin {
            said: framed(),
            ..Origin::default()
        };
        for (i, source) in [Some(&metadata), None].into_iter().enumerate() {
            let path = dir.join(format!("none-{i}.{}", format.extension()));
            write(&rendered, &settings, &path, source, &origin).unwrap();
            let what = format!("{} from source {}", format.name(), source.is_some());
            let bytes = std::fs::read(&path).unwrap();
            for word in [
                "Zoë Ångström",
                "Camera Owner",
                "camera notice",
                "dc:creator",
                "dc:rights",
                "x:xmpmeta",
                "Fish",
                "Boats",
                "Bergen",
                "Bryggen",
                "Vestland",
                "Norge",
                "harbor",
                "subject",
                "Rating",
                "Purple",
            ] {
                assert!(!carries(&bytes, word), "{what}: {word}");
            }
            let back = greycard_core::picture::decode_picture_path(&path)
                .unwrap_or_else(|e| panic!("{what}: {e}"));
            assert_eq!(back.metadata.exif.artist, None, "{what}");
            assert_eq!(back.metadata.exif.copyright, None, "{what}");
            if !matches!(format, Format::Tiff | Format::Tiff8) {
                let mut decoder = image::ImageReader::open(&path)
                    .unwrap()
                    .into_decoder()
                    .unwrap();
                assert_eq!(
                    image::ImageDecoder::exif_metadata(&mut decoder).unwrap(),
                    None,
                    "{what}"
                );
                assert_eq!(
                    image::ImageDecoder::xmp_metadata(&mut decoder).unwrap(),
                    None,
                    "{what}"
                );
            }
        }
        crate::testing::remove_dir_retry(&dir);
    }

    /// A sidecar's position over the camera's in every format that
    /// carries EXIF, with a source and with none; and under Metadata
    /// None neither, the camera's nor the sidecar's.
    #[test]
    fn a_sidecar_position_is_carried_over_the_cameras_and_stripped_with_the_rest() {
        use ::rawler::exif::ExifGPS;
        use ::rawler::formats::tiff::Rational;
        let (w, h) = (24usize, 16usize);
        let image = WorkingImage {
            width: w,
            height: h,
            data: vec![0.2; w * h * 3],
        };
        let mut metadata = RawMetadata {
            exif: Default::default(),
            model: "EOS R6m2".into(),
            make: "Canon".into(),
            lens: None,
            unique_image_id: None,
            rating: None,
        };
        let whole = |d: u32| {
            [
                Rational::new(d, 1),
                Rational::new(0, 1),
                Rational::new(0, 1),
            ]
        };
        metadata.exif.gps = Some(ExifGPS {
            gps_latitude_ref: Some("N".into()),
            gps_latitude: Some(whole(10)),
            gps_longitude_ref: Some("E".into()),
            gps_longitude: Some(whole(20)),
            ..Default::default()
        });
        let edit = greycard_edit::Edit::default();
        let dir = scratch("sidecar-position");
        let origin = Origin {
            said: Rights::default().with_position(greycard_core::exif::Position::new(
                -41.2865,
                174.7762,
                Some(17.5),
            )),
            ..Origin::default()
        };
        let number = |r: Rational| f64::from(r.n) / f64::from(r.d);
        let degrees = |c: [Rational; 3]| number(c[0]) + number(c[1]) / 60.0 + number(c[2]) / 3600.0;
        for format in [
            Format::Jpeg,
            Format::Png,
            Format::Tiff,
            Format::Tiff8,
            Format::WebP,
        ] {
            for policy in Metadata::ALL {
                let settings = Settings {
                    format,
                    metadata: policy,
                    ..Settings::default()
                };
                let rendered = render(
                    &image,
                    &edit,
                    &greycard_edit::NoStores,
                    (w as u32, h as u32),
                    &settings,
                    &Default::default(),
                    1.0,
                    None,
                    finish::Source::SCENE,
                    None,
                    None,
                );
                for (i, source) in [Some(&metadata), None].into_iter().enumerate() {
                    let what = format!("{} {} source {}", format.name(), policy.name(), i == 0);
                    let path = dir.join(format!("p-{}-{i}.{}", policy.name(), format.extension()));
                    write(&rendered, &settings, &path, source, &origin).unwrap();
                    let gps = greycard_core::picture::decode_picture_path(&path)
                        .unwrap_or_else(|e| panic!("{what}: {e}"))
                        .metadata
                        .exif
                        .gps;
                    if policy == Metadata::None {
                        assert_eq!(gps, None, "{what}");
                        continue;
                    }
                    let gps = gps.unwrap_or_else(|| panic!("{what}: no GPS"));
                    assert_eq!(gps.gps_latitude_ref.as_deref(), Some("S"), "{what}");
                    assert_eq!(gps.gps_longitude_ref.as_deref(), Some("E"), "{what}");
                    let lat = degrees(gps.gps_latitude.unwrap());
                    let lon = degrees(gps.gps_longitude.unwrap());
                    assert!((lat - 41.2865).abs() < 1e-6, "{what}: {lat}");
                    assert!((lon - 174.7762).abs() < 1e-6, "{what}: {lon}");
                    assert_eq!(gps.gps_altitude.map(number), Some(17.5), "{what}");
                    assert_eq!(gps.gps_altitude_ref, Some(0), "{what}");
                }
            }
        }
        // With no sidecar position the camera's stands, as before.
        let settings = Settings {
            format: Format::Jpeg,
            ..Settings::default()
        };
        let rendered = render(
            &image,
            &edit,
            &greycard_edit::NoStores,
            (w as u32, h as u32),
            &settings,
            &Default::default(),
            1.0,
            None,
            finish::Source::SCENE,
            None,
            None,
        );
        let path = dir.join("camera.jpg");
        write(
            &rendered,
            &settings,
            &path,
            Some(&metadata),
            &Origin::default(),
        )
        .unwrap();
        let gps = greycard_core::picture::decode_picture_path(&path)
            .unwrap()
            .metadata
            .exif
            .gps
            .expect("the camera's GPS");
        assert_eq!(gps.gps_latitude.map(degrees), Some(10.0));
        crate::testing::remove_dir_retry(&dir);
    }

    /// A frame's words as hard as they come: XML's specials, quotes,
    /// non-Latin text, and a long caption of several lines.
    fn framed() -> Rights {
        Rights::default()
            .with_frame(
                "Fish & <chips> \"to go\"",
                &format!(
                    "Boats & nets at <dusk>;\nline two: 港の夕暮れ, Ελλάδα\n{}",
                    "and the long tail of it. ".repeat(30)
                ),
                ["Bryggen & quay", "Bergen", "Vestland", "Norge \"NO\""],
            )
            .with_keywords(["harbor & <quay>", "港の夕暮れ"])
            .with_marks(4, "Purple")
    }

    /// A JPEG of a frame with keywords carries them as `dc:subject`'s
    /// bag in the packet read back, and as `XPKeywords`; one with none
    /// carries no subject at all.
    #[test]
    fn a_jpeg_carries_the_frames_keywords() {
        let (w, h) = (24usize, 16usize);
        let image = WorkingImage {
            width: w,
            height: h,
            data: vec![0.2; w * h * 3],
        };
        let metadata = RawMetadata {
            exif: Default::default(),
            model: "EOS R6m2".into(),
            make: "Canon".into(),
            lens: None,
            unique_image_id: None,
            rating: None,
        };
        let edit = greycard_edit::Edit::default();
        let dir = scratch("frame-keywords");
        let settings = Settings {
            format: Format::Jpeg,
            ..Settings::default()
        };
        let rendered = render(
            &image,
            &edit,
            &greycard_edit::NoStores,
            (w as u32, h as u32),
            &settings,
            &Default::default(),
            1.0,
            None,
            finish::Source::SCENE,
            None,
            None,
        );
        let meta = |words: &[&str]| {
            let mut meta = greycard_edit::Meta::default();
            meta.set_keywords(words.iter().map(|w| w.to_string()).collect());
            said_of(&meta)
        };
        let packet_of = |said: Rights, name: &str| {
            let path = dir.join(name);
            let origin = Origin {
                said,
                ..Default::default()
            };
            write(&rendered, &settings, &path, Some(&metadata), &origin).unwrap();
            let mut decoder = image::ImageReader::open(&path)
                .unwrap()
                .into_decoder()
                .unwrap();
            let xmp = image::ImageDecoder::xmp_metadata(&mut decoder)
                .unwrap()
                .expect("a packet");
            let exif = image::ImageDecoder::exif_metadata(&mut decoder)
                .unwrap()
                .expect("an EXIF");
            (String::from_utf8(xmp).unwrap(), exif)
        };
        let (packet, exif) = packet_of(
            meta(&["Harbor & <quay>", "港の夕暮れ", "harbor & <QUAY>"]),
            "k.jpg",
        );
        let subject = packet
            .split_once("<dc:subject>")
            .and_then(|(_, rest)| rest.split_once("</dc:subject>"))
            .map(|(s, _)| s)
            .unwrap_or_else(|| panic!("no subject: {packet}"));
        let items: Vec<&str> = subject
            .split("<rdf:li>")
            .skip(1)
            .map(|li| li.split_once("</rdf:li>").unwrap().0)
            .collect();
        assert!(subject.contains("<rdf:Bag>"), "{packet}");
        assert_eq!(items, ["Harbor &amp; &lt;quay&gt;", "港の夕暮れ"]);
        let xp: Vec<u8> = "Harbor & <quay>;港の夕暮れ\0"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert!(exif.windows(xp.len()).any(|w| w == xp), "XPKeywords");

        let (packet, _) = packet_of(meta(&[]), "none.jpg");
        assert!(!packet.contains("subject"), "{packet}");

        // A path goes in as its flat words, every part, with
        // Lightroom's paths beside them in the XMP.
        let items_of = |packet: &str, prop: &str| -> Vec<String> {
            let (open, close) = (format!("<{prop}>"), format!("</{prop}>"));
            let inner = packet
                .split_once(open.as_str())
                .and_then(|(_, rest)| rest.split_once(close.as_str()))
                .map(|(s, _)| s)
                .unwrap_or_else(|| panic!("no {prop}: {packet}"));
            inner
                .split("<rdf:li>")
                .skip(1)
                .map(|li| li.split_once("</rdf:li>").unwrap().0.to_string())
                .collect()
        };
        let paths = meta(&["Places/Scotland/Skye", "Sea"]);
        let (packet, exif) = packet_of(paths.clone(), "paths.jpg");
        assert_eq!(
            items_of(&packet, "dc:subject"),
            ["Places", "Scotland", "Skye", "Sea"]
        );
        assert_eq!(
            items_of(&packet, "lr:hierarchicalSubject"),
            ["Places|Scotland|Skye", "Sea"]
        );
        assert!(packet.contains(r#"xmlns:lr="http://ns.adobe.com/lightroom/1.0/""#));
        let xp: Vec<u8> = "Places;Scotland;Skye;Sea\0"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert!(exif.windows(xp.len()).any(|w| w == xp), "XPKeywords");
        // Plain words make no paths.
        let (packet, _) = packet_of(meta(&["Sea", "Rocks"]), "plain.jpg");
        assert!(!packet.contains("hierarchicalSubject"), "{packet}");

        // And under no metadata, none of them.
        let bare = Settings {
            metadata: Metadata::None,
            ..settings.clone()
        };
        let path = dir.join("bare.jpg");
        let origin = Origin {
            said: paths,
            ..Default::default()
        };
        write(&rendered, &bare, &path, Some(&metadata), &origin).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        for word in [&b"hierarchicalSubject"[..], b"Scotland"] {
            assert!(!bytes.windows(word.len()).any(|w| w == word));
        }
        crate::testing::remove_dir_retry(&dir);
    }

    /// Each part of a frame's terms and its creator's contact is said as
    /// itself, none as another.
    #[test]
    fn a_frames_terms_and_contact_are_each_said_as_themselves() {
        let said = said_of(&greycard_edit::Meta {
            credit: greycard_edit::meta::Credit {
                usage_terms: "terms".into(),
                rights_url: "web".into(),
                email: "email".into(),
                website: "website".into(),
                phone: "phone".into(),
                address: "address".into(),
                contact_city: "city".into(),
                contact_region: "region".into(),
                contact_postcode: "postcode".into(),
                contact_country: "country".into(),
                data_mining: "mining".into(),
                ..Default::default()
            },
            ..Default::default()
        });
        let some = |text: &str| Some(text.to_string());
        let want = Rights {
            usage_terms: some("terms"),
            web_statement: some("web"),
            email: some("email"),
            website: some("website"),
            phone: some("phone"),
            address: some("address"),
            contact_city: some("city"),
            contact_region: some("region"),
            contact_postcode: some("postcode"),
            contact_country: some("country"),
            data_mining: some("mining"),
            ..Default::default()
        };
        assert_eq!(said, want);
    }

    /// A frame's stars and label as its meta holds them: the stars 1 to
    /// 5 and the label by the sidecar's own name; none for an unrated or
    /// unlabeled frame, and a reject not at all.
    #[test]
    fn a_frames_stars_and_label_are_said_as_the_sidecar_names_them() {
        use greycard_edit::meta::{Flag, Label};
        let of = |rating: u8, flag: Flag, label: Label| {
            let said = said_of(&greycard_edit::Meta {
                rating,
                flag,
                label,
                ..Default::default()
            });
            (said.rating, said.label)
        };
        assert_eq!(of(4, Flag::None, Label::None), (Some(4), None));
        assert_eq!(of(0, Flag::Pick, Label::None), (None, None));
        assert_eq!(of(0, Flag::Reject, Label::None), (None, None));
        assert_eq!(of(2, Flag::Reject, Label::None), (Some(2), None));
        assert_eq!(of(0, Flag::None, Label::Blue), (None, Some("Blue".into())));
        assert_eq!(
            of(5, Flag::None, Label::Yellow),
            (Some(5), Some("Yellow".into()))
        );
        for label in greycard_edit::meta::Label::ALL {
            let said = of(0, Flag::None, label).1;
            assert_eq!(said.is_none(), label == Label::None);
            if let Some(name) = said {
                assert_eq!(name, label.name());
            }
        }
    }

    /// A frame's position is said for its GPS directory; withheld, none
    /// is said and the camera's is left out; with neither, nothing is
    /// said of where.
    #[test]
    fn a_frames_position_is_said_or_withheld() {
        use greycard_edit::meta::{Place, Position};
        let here = Position::new(50.829612, -0.857104, Some(3.2));
        let placed = greycard_edit::Meta {
            position: here.map(Place::At),
            ..Default::default()
        };
        assert_eq!(said_of(&placed).position, here.map(Into::into));
        assert!(said_of(&placed).says_where());
        let withheld = said_of(&greycard_edit::Meta {
            position: Some(Place::Withheld),
            ..Default::default()
        });
        assert!(withheld.position.is_none() && withheld.position_withheld);
        assert!(withheld.says_where());
        assert!(!said_of(&greycard_edit::Meta::default()).says_where());
    }

    /// A frame's title, caption, and location in every format, under
    /// All and No edit, from a source and from none: in the XMP, escaped
    /// and in the standard places, and the caption in the EXIF too; the
    /// settings' author beside them.
    #[test]
    fn a_frames_words_are_in_every_format() {
        let (w, h) = (24usize, 16usize);
        let image = WorkingImage {
            width: w,
            height: h,
            data: vec![0.2; w * h * 3],
        };
        let metadata = RawMetadata {
            exif: Default::default(),
            model: "EOS R6m2".into(),
            make: "Canon".into(),
            lens: None,
            unique_image_id: None,
            rating: None,
        };
        let edit = greycard_edit::Edit::default();
        let dir = scratch("frame-words");
        let carries =
            |bytes: &[u8], what: &str| bytes.windows(what.len()).any(|w| w == what.as_bytes());
        let said = framed();
        let caption = said.caption.clone().unwrap();
        let origin = Origin {
            source_name: Some("IMG_0001.CR3".into()),
            edit: Some(edit.to_json()),
            said: said.clone(),
            ..Default::default()
        };
        let escaped = caption
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        for (policy, format, from) in [Metadata::All, Metadata::NoEdit]
            .into_iter()
            .flat_map(|p| Format::ALL.map(|f| (p, f)))
            .flat_map(|(p, f)| [(p, f, true), (p, f, false)])
        {
            let settings = Settings {
                metadata: policy,
                format,
                rights: Rights::new("Jo Doe", ""),
                ..Settings::default()
            };
            let rendered = render(
                &image,
                &edit,
                &greycard_edit::NoStores,
                (w as u32, h as u32),
                &settings,
                &Default::default(),
                1.0,
                None,
                finish::Source::SCENE,
                None,
                None,
            );
            let what = format!("{} {} from source {from}", policy.name(), format.name());
            let path = dir.join(format!("w-{}-{from}.{}", policy.name(), format.extension()));
            let source = from.then_some(&metadata);
            write(&rendered, &settings, &path, source, &origin).unwrap();
            let bytes = std::fs::read(&path).unwrap();
            for word in [
                "<dc:title>\n    <rdf:Alt>\n     <rdf:li xml:lang=\"x-default\">Fish &amp; &lt;chips&gt; \"to go\"</rdf:li>",
                &format!(
                    "<dc:description>\n    <rdf:Alt>\n     <rdf:li xml:lang=\"x-default\">{escaped}</rdf:li>"
                ),
                "<dc:subject>\n    <rdf:Bag>\n     <rdf:li>harbor &amp; &lt;quay&gt;</rdf:li>\n     <rdf:li>港の夕暮れ</rdf:li>\n    </rdf:Bag>",
                "<photoshop:City>Bergen</photoshop:City>",
                "<photoshop:State>Vestland</photoshop:State>",
                "<photoshop:Country>Norge \"NO\"</photoshop:Country>",
                "<Iptc4xmpCore:Location>Bryggen &amp; quay</Iptc4xmpCore:Location>",
                "xmlns:photoshop=\"http://ns.adobe.com/photoshop/1.0/\"",
                "xmlns:Iptc4xmpCore=\"http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/\"",
                "<rdf:li>Jo Doe</rdf:li>",
                "<xmp:Rating>4</xmp:Rating>",
                "<xmp:Label>Purple</xmp:Label>",
                // The EXIF's `ImageDescription`, as written.
                &caption,
            ] {
                assert!(carries(&bytes, word), "{what}: {word}");
            }
            let back = greycard_core::picture::decode_picture_path(&path)
                .unwrap_or_else(|e| panic!("{what}: {e}"));
            assert_eq!(
                back.metadata.exif.artist.as_deref(),
                Some("Jo Doe"),
                "{what}"
            );
        }
        crate::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_jpeg_under_none_carries_no_author_or_copyright() {
        none_carries_no_rights(Format::Jpeg);
    }

    #[test]
    fn a_png_under_none_carries_no_author_or_copyright() {
        none_carries_no_rights(Format::Png);
    }

    #[test]
    fn a_tiff_under_none_carries_no_author_or_copyright() {
        none_carries_no_rights(Format::Tiff);
    }

    #[test]
    fn a_webp_under_none_carries_no_author_or_copyright() {
        none_carries_no_rights(Format::WebP);
    }

    /// What `encode` gives is the file on the disk once landed, byte for
    /// byte, in every format, with its metadata in.
    #[test]
    fn what_is_encoded_is_the_file_landed() {
        let (w, h) = (9u32, 5u32);
        let eight: Vec<u8> = (0..w * h * 3).map(|i| (i * 7) as u8).collect();
        let sixteen: Vec<u16> = (0..w * h * 3).map(|i| (i * 1_009) as u16).collect();
        let metadata = RawMetadata {
            exif: Default::default(),
            model: "EOS R6m2".into(),
            make: "Canon".into(),
            lens: None,
            unique_image_id: None,
            rating: None,
        };
        let dir = scratch("seen");
        for format in [
            Format::Jpeg,
            Format::Png,
            Format::Tiff,
            Format::Tiff8,
            Format::WebP,
        ] {
            let pixels = match format {
                Format::Tiff => Pixels::Sixteen(sixteen.clone()),
                _ => Pixels::Eight(eight.clone()),
            };
            let rendered = Rendered {
                width: w,
                height: h,
                pixels,
                picture: None,
            };
            let settings = Settings {
                format,
                ..Settings::default()
            };
            let path = dir.join(format!("seen.{}", format.extension()));
            let seen = encode(&rendered, &settings, Some(&metadata), &Origin::default()).unwrap();
            land(&path, &seen, Onto::Any).unwrap();
            assert!(!seen.is_empty(), "{}", format.name());
            assert!(std::fs::read(&path).unwrap() == seen, "{}", format.name());
        }
    }

    /// A small grey-ramp JPEG exported to `path`.
    fn export_small(path: &Path) -> Result<()> {
        let rendered = Rendered {
            width: 4,
            height: 2,
            pixels: Pixels::Eight((0..24).map(|i| i * 9).collect()),
            picture: None,
        };
        write(
            &rendered,
            &Settings::default(),
            path,
            None,
            &Origin::default(),
        )
    }

    /// The names in `dir`, sorted.
    fn names_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// An export over an older one never writes into the older file: a
    /// second name of it (a hard link) still reads the old bytes whole
    /// after, so a write cut short could not have cut it. No temporary
    /// file is left.
    #[test]
    fn an_export_replaces_the_file_there_whole() {
        let dir = scratch("lands-whole");
        let (path, old) = (dir.join("a.jpg"), dir.join("old.jpg"));
        std::fs::write(&path, b"the export before").unwrap();
        std::fs::hard_link(&path, &old).unwrap();
        export_small(&path).unwrap();
        assert_eq!(std::fs::read(&old).unwrap(), b"the export before");
        image::open(&path).unwrap();
        assert_eq!(names_in(&dir), ["a.jpg", "old.jpg"]);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A file that came to the name first stays, where the export may
    /// replace nothing and where what it may replace is no longer there;
    /// and no temporary file is left. One it may replace is replaced, and
    /// a name let go meanwhile is taken.
    #[test]
    fn a_file_that_came_first_is_not_landed_on() {
        let dir = scratch("lands-second");
        let path = dir.join("a.jpg");
        std::fs::write(&path, b"theirs").unwrap();
        for onto in [Onto::Nothing, Onto::If(&|| false)] {
            let e = land(&path, b"ours", onto).unwrap_err();
            assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
            assert_eq!(std::fs::read(&path).unwrap(), b"theirs");
            assert_eq!(names_in(&dir), ["a.jpg"]);
        }
        land(&path, b"ours", Onto::If(&|| true)).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"ours");
        for onto in [Onto::Nothing, Onto::If(&|| false)] {
            std::fs::remove_file(&path).unwrap();
            land(&path, b"again", onto).unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), b"again");
        }
        assert_eq!(names_in(&dir), ["a.jpg"]);
        crate::testing::remove_dir_retry(&dir);
    }

    /// An export that cannot be put in place says so and leaves no
    /// temporary file.
    #[test]
    fn an_export_that_fails_leaves_nothing_behind() {
        let dir = scratch("lands-nowhere");
        std::fs::create_dir(dir.join("a.jpg")).unwrap();
        let e = export_small(&dir.join("a.jpg")).unwrap_err();
        assert!(format!("{e:#}").starts_with("writing "), "{e:#}");
        assert_eq!(names_in(&dir), ["a.jpg"]);
        assert!(export_small(&dir.join("gone").join("a.jpg")).is_err());
        assert_eq!(names_in(&dir), ["a.jpg"]);
        crate::testing::remove_dir_retry(&dir);
    }

    /// An export over a file keeps its permissions.
    #[cfg(unix)]
    #[test]
    fn an_export_keeps_the_files_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("lands-permitted");
        let path = dir.join("a.jpg");
        std::fs::write(&path, b"before").unwrap();
        let mode = std::fs::Permissions::from_mode(0o640);
        std::fs::set_permissions(&path, mode).unwrap();
        export_small(&path).unwrap();
        let kept = std::fs::metadata(&path).unwrap();
        assert_eq!(kept.permissions().mode() & 0o777, 0o640);
        crate::testing::remove_dir_retry(&dir);
    }

    /// Nothing is written through a link, to a file or to nothing: where
    /// the export may replace what is there the link itself goes, and
    /// where it may not the link stays.
    #[cfg(unix)]
    #[test]
    fn an_export_never_writes_through_a_link() {
        let dir = scratch("lands-linked");
        let away = dir.join("away");
        std::fs::create_dir(&away).unwrap();
        std::fs::write(away.join("there"), b"theirs").unwrap();
        let path = dir.join("a.jpg");
        for name in ["there", "nothing"] {
            std::os::unix::fs::symlink(away.join(name), &path).unwrap();
            for onto in [Onto::Nothing, Onto::If(&|| true)] {
                let e = land(&path, b"ours", onto).unwrap_err();
                assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists, "{name}");
                assert!(path.is_symlink(), "{name}");
            }
            export_small(&path).unwrap();
            assert!(!path.is_symlink(), "{name}");
            image::open(&path).unwrap();
            assert_eq!(names_in(&dir), ["a.jpg", "away"]);
            assert_eq!(names_in(&away), ["there"]);
            assert_eq!(std::fs::read(away.join("there")).unwrap(), b"theirs");
            std::fs::remove_file(&path).unwrap();
        }
        crate::testing::remove_dir_retry(&dir);
    }

    /// A name under `/dev` is the user's own word, and what it leads to
    /// is what is written: `/dev/stdout` is a link on Linux.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_export_to_a_device_goes_where_it_leads() {
        use std::os::fd::AsRawFd;
        let dir = scratch("lands-device");
        let file = std::fs::File::create(dir.join("out")).unwrap();
        let path = std::path::PathBuf::from(format!("/dev/fd/{}", file.as_raw_fd()));
        land(&path, b"ours", Onto::Any).unwrap();
        assert_eq!(std::fs::read(dir.join("out")).unwrap(), b"ours");
        crate::testing::remove_dir_retry(&dir);
    }

    /// A read-only file is refused and stays as it was, though a rename
    /// could replace it. Root may write one, so there it is not asked.
    #[test]
    fn an_export_over_a_read_only_file_is_refused() {
        let dir = scratch("lands-read-only");
        let path = dir.join("a.jpg");
        std::fs::write(&path, b"kept").unwrap();
        let writable = std::fs::metadata(&path).unwrap().permissions();
        let mut locked = writable.clone();
        locked.set_readonly(true);
        std::fs::set_permissions(&path, locked).unwrap();
        if std::fs::OpenOptions::new().write(true).open(&path).is_err() {
            assert!(export_small(&path).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), b"kept");
            assert_eq!(names_in(&dir), ["a.jpg"]);
        }
        std::fs::set_permissions(&path, writable).unwrap();
        crate::testing::remove_dir_retry(&dir);
    }

    /// A WebP is lossless: every 8-bit value comes back as written,
    /// beside the space's profile, the camera's EXIF, and the export's
    /// XMP, whatever the space.
    #[test]
    fn a_webp_reads_back_exact_with_its_profile_and_metadata() {
        let (w, h) = (37u32, 23u32);
        let pixels: Vec<u8> = (0..w * h * 3)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect();
        let rendered = Rendered {
            width: w,
            height: h,
            pixels: Pixels::Eight(pixels.clone()),
            picture: None,
        };
        let metadata = RawMetadata {
            exif: Default::default(),
            model: "EOS R6m2".into(),
            make: "Canon".into(),
            lens: None,
            unique_image_id: None,
            rating: None,
        };
        let origin = Origin {
            source_name: Some("IMG_0001.CR3".into()),
            edit: None,
            ..Default::default()
        };
        let dir = scratch("webp");
        let carries = |bytes: &[u8], what: &[u8]| bytes.windows(what.len()).any(|w| w == what);
        for space in Space::ALL {
            let settings = Settings {
                format: Format::WebP,
                space: space.into(),
                ..Settings::default()
            };
            let path = dir.join(format!("{}.webp", space.name()));
            write(&rendered, &settings, &path, Some(&metadata), &origin).unwrap();
            let mut decoder = image::ImageReader::open(&path)
                .unwrap()
                .into_decoder()
                .unwrap();
            let icc = image::ImageDecoder::icc_profile(&mut decoder).unwrap();
            assert_eq!(icc, Some(space.icc().unwrap()), "{}", space.name());
            let exif = image::ImageDecoder::exif_metadata(&mut decoder)
                .unwrap()
                .expect("EXIF");
            assert!(carries(&exif, b"EOS R6m2") && carries(&exif, SOFTWARE.as_bytes()));
            let xmp = image::ImageDecoder::xmp_metadata(&mut decoder)
                .unwrap()
                .expect("XMP");
            assert!(carries(&xmp, settings.describe().as_bytes()));
            let back = image::open(&path).unwrap().into_rgb8();
            assert_eq!(back.dimensions(), (w, h));
            assert!(back.into_raw() == pixels, "{}", space.name());
        }

        // `FocalLengthIn35mmFormat` from `Origin` rides into the exported JPEG.
        let jpeg_path = dir.join("focal35.jpg");
        let focal_origin = Origin {
            focal_length_35mm: Some(70),
            ..origin.clone()
        };
        let jpeg_settings = Settings {
            format: Format::Jpeg,
            ..Settings::default()
        };
        write(
            &rendered,
            &jpeg_settings,
            &jpeg_path,
            Some(&metadata),
            &focal_origin,
        )
        .unwrap();
        let mut decoder = image::ImageReader::open(&jpeg_path)
            .unwrap()
            .into_decoder()
            .unwrap();
        let exif = image::ImageDecoder::exif_metadata(&mut decoder)
            .unwrap()
            .expect("EXIF");
        use ::rawler::formats::tiff::reader::TiffReader;
        let tiff =
            ::rawler::formats::tiff::GenericTiffReader::new_with_buffer(&exif, 0, 0, None).unwrap();
        let exif_ifd = tiff
            .root_ifd()
            .get_sub_ifd(::rawler::tags::TiffCommonTag::ExifIFDPointer)
            .unwrap();
        assert_eq!(
            exif_ifd
                .get_entry(::rawler::tags::ExifTag::FocalLengthIn35mmFormat)
                .unwrap()
                .force_u16(0),
            70
        );
        // Without a source, nothing but the profile; without the
        // profile, nothing at all.
        let bare = Settings {
            format: Format::WebP,
            embed_profile: false,
            ..Settings::default()
        };
        let path = dir.join("bare.webp");
        write(&rendered, &bare, &path, None, &origin).unwrap();
        let mut decoder = image::ImageReader::open(&path)
            .unwrap()
            .into_decoder()
            .unwrap();
        assert_eq!(
            image::ImageDecoder::icc_profile(&mut decoder).unwrap(),
            None
        );
        assert_eq!(
            image::ImageDecoder::exif_metadata(&mut decoder).unwrap(),
            None
        );
        assert_eq!(
            image::ImageDecoder::xmp_metadata(&mut decoder).unwrap(),
            None
        );
        crate::testing::remove_dir_retry(&dir);
    }

    /// A side longer than WebP can hold is refused in the encoder's
    /// words, and no file is left; the longest one that fits is written.
    #[test]
    fn a_webp_too_long_a_side_is_refused_and_writes_nothing() {
        let dir = scratch("webp-limit");
        let settings = Settings {
            format: Format::WebP,
            ..Settings::default()
        };
        let line = |w: u32, h: u32| Rendered {
            width: w,
            height: h,
            pixels: Pixels::Eight(vec![128; (w * h * 3) as usize]),
            picture: None,
        };
        for (w, h) in [(WEBP_MAX_SIDE + 1, 1), (1, WEBP_MAX_SIDE + 1)] {
            let path = dir.join(format!("{w}x{h}.webp"));
            let err = write(&line(w, h), &settings, &path, None, &Origin::default()).unwrap_err();
            assert_eq!(format!("{err:#}"), "Invalid dimensions");
            assert!(!path.exists());
        }
        let path = dir.join("fits.webp");
        write(
            &line(WEBP_MAX_SIDE, 1),
            &settings,
            &path,
            None,
            &Origin::default(),
        )
        .unwrap();
        let back = image::open(&path).unwrap();
        assert_eq!((back.width(), back.height()), (WEBP_MAX_SIDE, 1));
        crate::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_watermark_moves_its_box_and_nothing_else() {
        let (w, h) = (900usize, 600usize);
        // A gradient, so "unchanged" is a real comparison.
        let mut data = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                data.extend_from_slice(&[x as f32 / w as f32, y as f32 / h as f32, 0.2]);
            }
        }
        let image = WorkingImage {
            width: w,
            height: h,
            data,
        };
        let dir = scratch("watermark-export");
        let png = crate::watermark::tests::bar_png(&dir, 30);
        let edit = greycard_edit::Edit::default();
        let plain = Settings {
            format: Format::Png,
            long_edge: Some(600),
            ..Settings::default()
        };
        let render_with = |settings: &Settings| {
            let mut r = render(
                &image,
                &edit,
                &greycard_edit::NoStores,
                (w as u32, h as u32),
                settings,
                &Default::default(),
                1.0,
                None,
                finish::Source::SCENE,
                None,
                None,
            );
            mark(&mut r, settings).unwrap();
            let Pixels::Eight(p) = r.pixels else {
                panic!("a PNG is eight bits")
            };
            (r.width, r.height, p)
        };
        let (pw, ph, base) = render_with(&plain);
        assert_eq!((pw, ph), (600, 400));
        use crate::watermark::{Kind, Mark, Position};
        let marks = [
            Mark {
                kind: Kind::Image { path: png },
                position: Position::TopLeft,
                size: 0.2,
                margin: 0.05,
                opacity: 0.5,
            },
            Mark {
                kind: Kind::Text {
                    text: "greycard".into(),
                    white: true,
                },
                position: Position::BottomRight,
                size: 0.3,
                margin: 0.05,
                opacity: 0.5,
            },
        ];
        // The boxes: 120 x 60 at 30, 30; and 180 wide, its right and
        // bottom 30 in.
        let boxes = [
            (30u32, 30u32, 150u32, 90u32),
            (600 - 30 - 181, 250, 571, 371),
        ];
        for (m, b) in marks.into_iter().zip(boxes) {
            let settings = Settings {
                watermark: Some(m),
                ..plain.clone()
            };
            let (_, _, marked) = render_with(&settings);
            let mut moved = 0;
            for y in 0..ph {
                for x in 0..pw {
                    let i = ((y * pw + x) * 3) as usize;
                    let inside = x >= b.0 && x < b.2 && y >= b.1 && y < b.3;
                    if marked[i..i + 3] != base[i..i + 3] {
                        assert!(inside, "moved at {x},{y} outside {b:?}");
                        moved += 1;
                    }
                }
            }
            assert!(moved > 500, "{moved}");
        }
        crate::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_border_goes_round_the_resized_picture_and_the_mark_over_both() {
        use crate::border::{Border, Color};
        let (w, h) = (900usize, 600usize);
        let mut data = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                data.extend_from_slice(&[x as f32 / w as f32, y as f32 / h as f32, 0.2]);
            }
        }
        let image = WorkingImage {
            width: w,
            height: h,
            data,
        };
        let edit = greycard_edit::Edit::default();
        let finished = |settings: &Settings| {
            let mut r = render(
                &image,
                &edit,
                &greycard_edit::NoStores,
                (w as u32, h as u32),
                settings,
                &Default::default(),
                1.0,
                None,
                finish::Source::SCENE,
                None,
                None,
            );
            border(&mut r, settings);
            mark(&mut r, settings).unwrap();
            r
        };
        let plain = Settings {
            format: Format::Tiff,
            long_edge: Some(600),
            ..Settings::default()
        };
        let framed = Settings {
            border: Some(Border {
                width: 0.05,
                color: Color::LightGrey,
            }),
            ..plain.clone()
        };
        let a = finished(&plain);
        let b = finished(&framed);
        // 5 % of the resized long edge, 600: 30 px a side.
        assert_eq!((a.width, a.height), (600, 400));
        assert_eq!((b.width, b.height), (660, 460));
        let (Pixels::Sixteen(pa), Pixels::Sixteen(pb)) = (&a.pixels, &b.pixels) else {
            panic!("a TIFF is sixteen bits")
        };
        for y in 0..460u32 {
            for x in 0..660u32 {
                let i = ((y * 660 + x) * 3) as usize;
                if (30..630).contains(&x) && (30..430).contains(&y) {
                    let j = (((y - 30) * 600 + x - 30) * 3) as usize;
                    assert_eq!(pb[i..i + 3], pa[j..j + 3], "({x}, {y})");
                } else {
                    assert_eq!(pb[i..i + 3], [52428; 3], "({x}, {y})");
                }
            }
        }
        assert!(framed.describe().contains("a light grey border 5 %"));

        // A mark at the bottom right sits its margin in from the file's
        // edges, border and all: a share of the file's long edge.
        let dir = scratch("border-mark");
        let marked = Settings {
            watermark: Some(crate::watermark::Mark {
                kind: crate::watermark::Kind::Image {
                    path: crate::watermark::tests::bar_png(&dir, 30),
                },
                position: crate::watermark::Position::BottomRight,
                size: 0.1,
                margin: 0.01,
                opacity: 1.0,
            }),
            ..framed.clone()
        };
        let m = finished(&marked);
        assert_eq!((m.width, m.height), (660, 460));
        let Pixels::Sixteen(pm) = &m.pixels else {
            panic!("a TIFF is sixteen bits")
        };
        // The mark is 66 by 33 with its right and bottom 7 px in, so
        // the middle of its bar lies in the band: white over grey.
        let i = (((460 - 7 - 16) * 660 + 660 - 7 - 33) * 3) as usize;
        assert_eq!(pm[i..i + 3], [65535; 3]);
        crate::testing::remove_dir_retry(&dir);
    }

    use greycard_core::output::Resolved;

    /// A directory of this test's own, removed when the guard drops.
    fn scratch(name: &str) -> greycard_core::testing::Scratch {
        greycard_core::testing::Scratch::new(name)
    }

    fn touch(path: &Path) {
        std::fs::write(path, b"x").unwrap();
    }

    #[test]
    fn the_policy_reads_back_by_name() {
        for p in OnExists::ALL {
            assert_eq!(OnExists::from_name(p.name()), Some(p));
        }
        // The command line says them in lower case.
        assert_eq!(OnExists::from_name("increment"), Some(OnExists::Increment));
        assert_eq!(OnExists::from_name("SKIP"), Some(OnExists::Skip));
        assert_eq!(
            OnExists::from_name(" overwrite "),
            Some(OnExists::Overwrite)
        );
        assert_eq!(OnExists::from_name("rename"), None);
        assert_eq!(OnExists::default(), OnExists::Increment);
    }

    #[test]
    fn a_free_name_is_the_first_one_free() {
        let dir = scratch("increment");
        let asked = dir.join("frame.jpg");
        // Nothing there: the name as asked, whatever the policy.
        for p in OnExists::ALL {
            assert_eq!(p.resolve(&asked), Resolved::Free(asked.clone()));
        }
        touch(&asked);
        assert_eq!(
            OnExists::Increment.resolve(&asked),
            Resolved::Renamed {
                path: dir.join("frame-1.jpg"),
                asked: asked.clone(),
            }
        );
        // With a -1 there already, the next free one.
        touch(&dir.join("frame-1.jpg"));
        touch(&dir.join("frame-2.jpg"));
        assert_eq!(
            OnExists::Increment.resolve(&asked).path(),
            Some(dir.join("frame-3.jpg").as_path())
        );
        // A name that ends in a dash and a number is never a counter:
        // a camera's `DSC-0042` clashes into `DSC-0042-1`, not the next
        // frame's `DSC-0043`, and `frame-1` into `frame-1-1`.
        let cam = dir.join("DSC-0042.jpg");
        touch(&cam);
        assert_eq!(
            OnExists::Increment.resolve(&cam).path(),
            Some(dir.join("DSC-0042-1.jpg").as_path())
        );
        assert_eq!(
            OnExists::Increment.resolve(&dir.join("frame-1.jpg")).path(),
            Some(dir.join("frame-1-1.jpg").as_path())
        );
        // An old ` (2)` is an ordinary name too.
        touch(&dir.join("old (2).jpg"));
        assert_eq!(
            OnExists::Increment.resolve(&dir.join("old (2).jpg")).path(),
            Some(dir.join("old (2)-1.jpg").as_path())
        );
        crate::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_numbered_name_still_fits_the_file_system() {
        let dir = scratch("increment-long");
        // A stem at the limit, with a multibyte character at the cut.
        let stem = format!("{}\u{e9}", "a".repeat(250));
        let asked = dir.join(format!("{stem}.jpg"));
        let free = greycard_core::output::numbered(&asked, 1);
        let name = free.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.len() <= 255, "{}", name.len());
        assert!(name.ends_with("-1.jpg"), "{name}");
        // It writes, and a second clash goes on to `-2` at the same length.
        touch(&free);
        assert!(free.exists());
        let again = OnExists::Increment.resolve(&free);
        assert!(again.path().is_some());
        let long = dir.join(format!("{}.jpg", "b".repeat(251)));
        touch(&long);
        let first = OnExists::Increment
            .resolve(&long)
            .path()
            .unwrap()
            .to_path_buf();
        assert!(first.file_name().unwrap().len() <= 255);
        touch(&first);
        let second = OnExists::Increment
            .resolve(&long)
            .path()
            .unwrap()
            .to_path_buf();
        assert!(second.file_name().unwrap().len() <= 255);
        assert_ne!(first, second);
        crate::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_dotted_stem_and_a_name_with_no_extension_keep_their_shape() {
        let dir = scratch("increment-stems");
        // The fallback export's own name has two dots in it.
        let dotted = dir.join("IMG_1234.greycard.jpg");
        touch(&dotted);
        assert_eq!(
            OnExists::Increment.resolve(&dotted).path(),
            Some(dir.join("IMG_1234.greycard-1.jpg").as_path())
        );
        let bare = dir.join("export");
        touch(&bare);
        assert_eq!(
            OnExists::Increment.resolve(&bare).path(),
            Some(dir.join("export-1").as_path())
        );
        // A dotfile's name is its stem, not its extension.
        let dotfile = dir.join(".keep");
        touch(&dotfile);
        assert_eq!(
            OnExists::Increment.resolve(&dotfile).path(),
            Some(dir.join(".keep-1").as_path())
        );
        crate::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn skip_writes_nothing_and_says_so() {
        let dir = scratch("skip");
        let asked = dir.join("frame.tif");
        touch(&asked);
        let resolved = OnExists::Skip.resolve(&asked);
        assert_eq!(resolved, Resolved::Skipped(asked.clone()));
        assert_eq!(resolved.path(), None);
        assert_eq!(resolved.asked(), asked.as_path());
        let note = resolved.note().expect("a skip says so");
        assert!(
            note.contains("skipped") && note.contains("frame.tif"),
            "{note}"
        );
        // Overwrite writes to the path asked for, and says that too.
        let over = OnExists::Overwrite.resolve(&asked);
        assert_eq!(over.path(), Some(asked.as_path()));
        assert!(over.note().is_some());
        // Nothing in the way is nothing to report.
        assert!(
            OnExists::Skip
                .resolve(&dir.join("new.tif"))
                .note()
                .is_none()
        );
        crate::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn overwrite_if_changed_skips_unchanged_and_replaces_changed_or_missing() {
        let dir = scratch("overwrite-if-changed");
        let asked = dir.join("frame.jpg");
        assert_eq!(
            OnExists::from_name("overwrite if changed"),
            Some(OnExists::OverwriteIfChanged)
        );
        assert_eq!(
            OnExists::from_name("overwrite-if-changed"),
            Some(OnExists::OverwriteIfChanged)
        );
        assert_eq!(
            OnExists::ALL,
            [
                OnExists::Increment,
                OnExists::Overwrite,
                OnExists::OverwriteIfChanged,
                OnExists::Skip,
            ]
        );
        assert_eq!(
            OnExists::OverwriteIfChanged.resolve_for(&asked, true),
            Resolved::Free(asked.clone())
        );
        assert_eq!(
            OnExists::OverwriteIfChanged.resolve_for(&asked, false),
            Resolved::Free(asked.clone())
        );
        touch(&asked);
        assert_eq!(
            OnExists::OverwriteIfChanged.resolve_for(&asked, true),
            Resolved::Skipped(asked.clone())
        );
        assert_eq!(
            OnExists::OverwriteIfChanged.resolve_for(&asked, false),
            Resolved::Replaced(asked.clone())
        );
        crate::testing::remove_dir_retry(&dir);
    }
}

#[cfg(test)]
mod dither_tests;
#[cfg(test)]
mod file_profile_tests;
#[cfg(test)]
mod grain_tests;
#[cfg(test)]
mod grey_tests;
#[cfg(test)]
mod jxl_tests;
#[cfg(test)]
mod output_sharpen_tests;
#[cfg(test)]
mod past_edge_tests;
#[cfg(test)]
mod prophoto_tests;
#[cfg(test)]
mod resolution_tests;
#[cfg(test)]
mod tiff8_tests;
#[cfg(test)]
mod vignette_tests;
