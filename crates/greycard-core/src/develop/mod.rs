//! The CPU reference pipeline: levels, white balance, demosaic, matrix.
//!
//! Each step is a public function so it can be tested alone and so a GPU
//! implementation has something to be checked against. [`develop`] runs
//! them in order into the working space; [`demosaic`] stops after the
//! demosaic and hands back camera-space RGB, which is what a linear DNG
//! stores.

pub mod amaze;
pub mod bad_pixels;
pub mod ca;
pub mod ca_xtrans;
pub mod clipcodes;
pub mod clumps;
pub(crate) mod cpu;
pub mod defringe;
pub mod dehaze;
pub mod denoise;
pub mod depth_edge;
pub mod dual;
pub mod effects;
pub mod foreground;
pub mod gain_map;
pub mod gain_table;
pub mod highlight_fill;
pub mod highlights;
pub mod hotpixels;
pub mod lens;
pub mod lens_blur;
pub mod local_contrast;
pub mod mimizan;
pub mod negative;
pub mod nlm;
pub mod noise;
pub mod profile;
pub mod rcd;
pub mod reduced;
pub mod refine_edge;
pub mod remap;
pub mod retouch;
pub mod segments;
pub mod sharpen;
pub mod sites;
pub(crate) mod sum;
pub mod vng4;
pub mod warp;
pub mod xtrans;

use std::borrow::Cow;
use std::sync::Arc;
use std::time::Instant;

use rayon::prelude::*;

use crate::color::{self, WhitePoint};
use crate::error::{Error, Result};
use crate::image::{CameraImage, WorkingImage};
use crate::opcodes::{BadPixels, MosaicOp, OpcodeList};
use crate::raw::{
    BlackDeltas, CfaPattern, Mosaic, Orientation, RawFrame, Rect, Samples, SensorLayout,
};

/// What to develop a frame with.
///
/// Not `Copy`: a camera profile carries a hue/saturation/value map,
/// which is a hundred kilobytes and is shared between the develops of
/// one file rather than copied into each.
#[derive(Debug, Clone, PartialEq)]
pub struct DevelopSettings {
    pub white_point: WhitePoint,
    /// The camera profile to develop with, in place of the frame's own
    /// calibrations: a DCP's matrix pair, its forward matrices and its
    /// hue/saturation/value map. `None` is the file's.
    pub profile: Option<Arc<color::Profile>>,
    /// Whether the profile's look table is applied after its map. On
    /// by default; an edit made before the table was applied turns it
    /// off to keep its picture.
    pub profile_look: bool,
    /// The stops the consumer's default develop brightens the picture
    /// by, its `BaselineExposure`: the look table is read that much and
    /// the profile's `BaselineExposureOffset` above the develop, where
    /// a default develop in DNG's pipeline would read it. Only where
    /// the table is read; the picture's brightness stays the consumer's.
    pub look_baseline: f32,
    pub demosaic: DemosaicMethod,
    pub highlights: HighlightMode,
    /// How [`HighlightMode::Segments`] forms and judges its segments.
    pub segments: segments::SegmentOptions,
    /// Lateral chromatic aberration correction before the demosaic; `None`
    /// leaves the mosaic as shot.
    pub chromatic_aberration: Option<ca::CaOptions>,
    /// The contrast threshold of the dual demosaics; ignored by the others.
    pub dual_contrast: dual::DualContrast,
    /// Profiled noise reduction after the demosaic, from a noise model
    /// measured on the frame; `None` leaves the noise.
    pub denoise: Option<denoise::DenoiseOptions>,
    /// Hot and dead photosite repair on the mosaic, against the noise
    /// measured on the frame; `None` leaves them. On by default: the
    /// repair takes a site only when the other colors round it sit at
    /// their background, which a glint or a catchlight never does.
    pub hot_pixels: Option<hotpixels::HotPixelOptions>,
    /// The orientation to show the frame in, in place of the tag the
    /// file carries. `None` is the file's own, which is what every
    /// path but the editor's wants; the editor passes the camera's
    /// tag with the frame's quarter turns composed onto it, for the
    /// frames a camera got wrong.
    pub orientation: Option<Orientation>,
    /// Whether the prepare reads the mosaic's clip codes
    /// ([`Prepared::clip_codes`]) for a learned highlight fill. Off by
    /// default: nothing else reads them, and nothing they are read
    /// for changes the picture.
    pub clip_codes: bool,
    /// The file's own `ProfileGainTableMap` applied in the move into
    /// the working space, its input read at these stops over the
    /// develop (the file's render's exposure: [`gain_table`]'s doc);
    /// `None` leaves the map off, as it is by default. A frame with no
    /// map has nothing to apply. With no [`profile`](Self::profile)
    /// chosen, the file's own hue map and look table go on with it, the
    /// look table read at these stops where they are over zero.
    pub gain_table: Option<f32>,
    /// Whether a DNG's own `GainMap` opcodes (`OpcodeList2` and
    /// `OpcodeList3`), its correction of the lens's shading, are
    /// applied. On by default; off leaves the vignetting as shot. The
    /// file's other opcodes run either way.
    pub file_shading: bool,
}

// The editor's thumbnail of a raw with no preview is a develop under
// these defaults, and the thumbnail cache keeps it on disk: a change
// here that changes that picture wants `THUMB_RECIPE` in
// greycard-ui's worker raised, or old thumbnails stay.
impl Default for DevelopSettings {
    fn default() -> Self {
        Self {
            white_point: WhitePoint::AsShot,
            profile: None,
            profile_look: true,
            look_baseline: 0.0,
            demosaic: DemosaicMethod::default(),
            highlights: HighlightMode::default(),
            segments: segments::SegmentOptions::default(),
            chromatic_aberration: Some(ca::CaOptions::default()),
            dual_contrast: dual::DualContrast::default(),
            denoise: None,
            hot_pixels: Some(hotpixels::HotPixelOptions::default()),
            orientation: None,
            clip_codes: false,
            gain_table: None,
            file_shading: true,
        }
    }
}

/// What to do with photosites the sensor saturated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum HighlightMode {
    /// Clip every channel at 1.0 after white balance: blown areas go to
    /// neutral white, and everything the brighter channels still held is
    /// lost with them.
    Clip,
    /// Reconstruct clipped photosites from the other channels before the
    /// demosaic (see [`highlights`]), then clip at the brightest channel's
    /// saturation. Output above 1.0 is real scene light for the consumer's
    /// tone mapping to roll off.
    #[default]
    InpaintOpposed,
    /// Inpaint opposed, then refine each clipped region with its own
    /// chrominance measured on its border (see [`segments`]).
    Segments,
}

impl HighlightMode {
    pub const ALL: &[HighlightMode] = &[
        HighlightMode::Clip,
        HighlightMode::InpaintOpposed,
        HighlightMode::Segments,
    ];

    pub fn name(self) -> &'static str {
        match self {
            HighlightMode::Clip => "clip",
            HighlightMode::InpaintOpposed => "opposed",
            HighlightMode::Segments => "segments",
        }
    }

    /// Whether the mode reconstructs at all.
    pub fn reconstructs(self) -> bool {
        !matches!(self, HighlightMode::Clip)
    }
}

impl std::str::FromStr for HighlightMode {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|m| m.name() == s)
            .ok_or_else(|| Error::Unsupported(format!("highlight mode {s:?}")))
    }
}

/// The demosaic algorithms the engine has. Every one is a CPU reference
/// with tests; the benchmark harness scores them against reference images.
///
/// Each is defined on a mosaic: bilinear on every RGB mosaic (Bayer,
/// X-Trans, and [`Mosaic::OtherRgb`]), the Markesteijn pair and
/// Mimizan on X-Trans alone, the rest on Bayer alone.
/// [`DemosaicMethod::for_pattern`] lists a mosaic's, and
/// [`demosaic_cfa_with`] refuses a method its mosaic does not take. A
/// develop asked for a method of the other mosaic (a setting carried
/// from another camera's frame) takes the mosaic's default instead, by
/// [`DemosaicMethod::for_mosaic`], the one place that decides it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum DemosaicMethod {
    /// The placeholder: soft, correct, works on any RGB pattern.
    Bilinear,
    /// Ratio Corrected Demosaicing, Bayer only. See [`rcd`]. Faster than
    /// AMaZE and smoother on noisy or strongly colored edges.
    Rcd,
    /// AMaZE, Bayer only: the best detail and the least aliasing of the
    /// single algorithms. See [`amaze`].
    Amaze,
    /// VNG4, Bayer only: dcraw's variable number of gradients with the two
    /// greens kept apart. Soft, and free of the maze that noise gives the
    /// sharper algorithms. See [`vng4`].
    Vng4,
    /// RCD where there is detail, VNG4 where there is only noise. See
    /// [`dual`].
    RcdVng4,
    /// AMaZE where there is detail, VNG4 where there is only noise, the
    /// default: with the threshold from the frame's measured noise it
    /// scores above AMaZE alone at every noise level, clean included
    /// (notes §13m), for about twice the time. See [`dual`].
    #[default]
    AmazeVng4,
    /// Markesteijn's X-Trans demosaic in one pass and four directions:
    /// about half the time of three. See [`xtrans`].
    Markesteijn1,
    /// Markesteijn's X-Trans demosaic in three passes and eight
    /// directions: the sharper. See [`xtrans`].
    Markesteijn3,
    /// Markesteijn's three passes where there is detail, bilinear where
    /// there is only noise, the X-Trans default: the colored strokes
    /// Markesteijn draws in flat noise gone, its edges kept. See
    /// [`dual::demosaic_markesteijn_bilinear`].
    Markesteijn3Bilinear,
    /// Dragan Bojovic's Mimizan, X-Trans only: luminance and color
    /// separated by their carriers under a prior searched on the frame
    /// itself, not interpolated. Many times the time of Markesteijn.
    /// See [`mimizan`].
    Mimizan,
    /// Mimizan where there is detail and three quarters bilinear where
    /// there is only noise, by the X-Trans blend's mask: Mimizan's
    /// detail, with flat noise even and less colored than the
    /// default's. Mimizan's time. See [`dual::blend_mimizan_bilinear`].
    MimizanBilinear,
}

impl DemosaicMethod {
    pub const ALL: &[DemosaicMethod] = &[
        DemosaicMethod::Bilinear,
        DemosaicMethod::Rcd,
        DemosaicMethod::Amaze,
        DemosaicMethod::Vng4,
        DemosaicMethod::RcdVng4,
        DemosaicMethod::AmazeVng4,
        DemosaicMethod::Markesteijn1,
        DemosaicMethod::Markesteijn3,
        DemosaicMethod::Markesteijn3Bilinear,
        DemosaicMethod::Mimizan,
        DemosaicMethod::MimizanBilinear,
    ];

    /// A Bayer mosaic's methods, the default first.
    const BAYER: &[DemosaicMethod] = &[
        DemosaicMethod::AmazeVng4,
        DemosaicMethod::RcdVng4,
        DemosaicMethod::Amaze,
        DemosaicMethod::Rcd,
        DemosaicMethod::Vng4,
        DemosaicMethod::Bilinear,
    ];

    /// An X-Trans mosaic's methods, the default first.
    const XTRANS: &[DemosaicMethod] = &[
        DemosaicMethod::Markesteijn3Bilinear,
        DemosaicMethod::Markesteijn3,
        DemosaicMethod::Markesteijn1,
        DemosaicMethod::MimizanBilinear,
        DemosaicMethod::Mimizan,
        DemosaicMethod::Bilinear,
    ];

    /// Another RGB mosaic's one method: bilinear, which reads each
    /// color's neighbors wherever the pattern puts them.
    const OTHER_RGB: &[DemosaicMethod] = &[DemosaicMethod::Bilinear];

    /// The methods defined on a `mosaic`, its default first; none for
    /// a mosaic the engine does not demosaic.
    pub fn for_kind(mosaic: Mosaic) -> &'static [DemosaicMethod] {
        match mosaic {
            Mosaic::XTrans => Self::XTRANS,
            Mosaic::Bayer => Self::BAYER,
            Mosaic::OtherRgb => Self::OTHER_RGB,
            Mosaic::Other => &[],
        }
    }

    /// [`DemosaicMethod::for_kind`] of `pattern`'s mosaic.
    pub fn for_pattern(pattern: &CfaPattern) -> &'static [DemosaicMethod] {
        Self::for_kind(pattern.mosaic())
    }

    /// The method a `mosaic` takes when nothing else is asked:
    /// AMaZE+VNG4 on Bayer, Markesteijn's three passes blended with
    /// bilinear on X-Trans.
    pub fn default_for_kind(mosaic: Mosaic) -> DemosaicMethod {
        Self::for_kind(mosaic).first().copied().unwrap_or_default()
    }

    /// [`DemosaicMethod::default_for_kind`] of `pattern`'s mosaic.
    pub fn default_for(pattern: &CfaPattern) -> DemosaicMethod {
        Self::default_for_kind(pattern.mosaic())
    }

    /// Whether this method is defined on a `mosaic`.
    pub fn takes_kind(self, mosaic: Mosaic) -> bool {
        Self::for_kind(mosaic).contains(&self)
    }

    /// Whether this method is defined on `pattern`'s mosaic.
    pub fn takes(self, pattern: &CfaPattern) -> bool {
        self.takes_kind(pattern.mosaic())
    }

    /// [`DemosaicMethod::for_mosaic`] by the mosaic's kind alone, for
    /// what is known of a file before its pixels are read.
    pub fn resolve(self, mosaic: Mosaic) -> DemosaicMethod {
        if self.takes_kind(mosaic) {
            self
        } else {
            Self::default_for_kind(mosaic)
        }
    }

    /// The method a develop asked for this one runs on `pattern`'s
    /// mosaic: this one where the mosaic takes it, else the mosaic's
    /// default. A Bayer method stored for an X-Trans frame (an older
    /// sidecar's default, a sync from another camera) and the reverse
    /// resolve here, and only here: the develop and the editor's menu
    /// both ask this.
    pub fn for_mosaic(self, pattern: &CfaPattern) -> DemosaicMethod {
        self.resolve(pattern.mosaic())
    }

    /// Whether this blends two demosaics by contrast (see [`dual`]).
    pub fn is_dual(self) -> bool {
        matches!(
            self,
            DemosaicMethod::RcdVng4
                | DemosaicMethod::AmazeVng4
                | DemosaicMethod::Markesteijn3Bilinear
                | DemosaicMethod::MimizanBilinear
        )
    }

    pub fn name(self) -> &'static str {
        match self {
            DemosaicMethod::Bilinear => "bilinear",
            DemosaicMethod::Rcd => "rcd",
            DemosaicMethod::Amaze => "amaze",
            DemosaicMethod::Vng4 => "vng4",
            DemosaicMethod::RcdVng4 => "rcd-vng4",
            DemosaicMethod::AmazeVng4 => "amaze-vng4",
            DemosaicMethod::Markesteijn1 => "markesteijn-1",
            DemosaicMethod::Markesteijn3 => "markesteijn-3",
            DemosaicMethod::Markesteijn3Bilinear => "markesteijn-3-bilinear",
            DemosaicMethod::Mimizan => "mimizan",
            DemosaicMethod::MimizanBilinear => "mimizan-bilinear",
        }
    }
}

impl std::str::FromStr for DemosaicMethod {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|m| m.name() == s)
            .ok_or_else(|| Error::Unsupported(format!("demosaic method {s:?}")))
    }
}

/// Demosaic CFA samples with the chosen method. `samples` are one per
/// pixel, levels normalized, white balance applied; `pattern` is RGB only.
/// Fails when the method does not handle the pattern. The dual methods
/// measure their contrast threshold; [`demosaic_cfa_with`] sets it.
pub fn demosaic_cfa(
    samples: &[f32],
    width: usize,
    height: usize,
    pattern: &CfaPattern,
    method: DemosaicMethod,
) -> Result<Vec<f32>> {
    demosaic_cfa_with(
        samples,
        width,
        height,
        pattern,
        method,
        dual::DualContrast::Auto,
    )
    .map(|(rgb, _)| rgb)
}

/// What is said about a mosaic this build cannot demosaic, in one
/// place, so the gate at the door and the demosaic's own backstop say
/// the same thing.
fn unsupported_mosaic(pattern: &CfaPattern) -> Error {
    Error::Unsupported(format!(
        "this build does not develop a {pattern} mosaic; it demosaics 2x2 Bayer and 6x6 X-Trans"
    ))
}

/// Whether the engine demosaics this pattern: 2x2 Bayer, X-Trans, or
/// another pattern of red, green, and blue ([`Mosaic::OtherRgb`]), which
/// bilinear alone takes.
pub fn demosaics(pattern: &CfaPattern) -> bool {
    pattern.mosaic() != Mosaic::Other
}

/// [`demosaic_cfa`] with the dual methods' contrast threshold chosen, and
/// what they decided returned alongside.
pub fn demosaic_cfa_with(
    samples: &[f32],
    width: usize,
    height: usize,
    pattern: &CfaPattern,
    method: DemosaicMethod,
    contrast: dual::DualContrast,
) -> Result<(Vec<f32>, Option<dual::DualStats>)> {
    demosaic_cfa_balanced(samples, width, height, pattern, method, contrast, None)
}

/// [`demosaic_cfa_with`] told the white balance `gains` the samples
/// carry. [`DemosaicMethod::Mimizan`] reads them as how much more noise
/// red and blue have than green; without them it takes one noise for
/// all three. The other methods do not read them.
pub fn demosaic_cfa_balanced(
    samples: &[f32],
    width: usize,
    height: usize,
    pattern: &CfaPattern,
    method: DemosaicMethod,
    contrast: dual::DualContrast,
    gains: Option<[f32; 3]>,
) -> Result<(Vec<f32>, Option<dual::DualStats>)> {
    let never = || false;
    demosaic_cfa_until(
        samples, width, height, pattern, method, contrast, gains, &never,
    )
    .map(|out| out.expect("never asked to give way"))
}

/// [`demosaic_cfa_balanced`], asking `give_way` part way through a
/// method slow enough to stop there, [`DemosaicMethod::Mimizan`] and
/// [`DemosaicMethod::MimizanBilinear`] alone:
/// None when it said yes. The others run through and never ask.
#[allow(clippy::too_many_arguments)]
fn demosaic_cfa_until(
    samples: &[f32],
    width: usize,
    height: usize,
    pattern: &CfaPattern,
    method: DemosaicMethod,
    contrast: dual::DualContrast,
    gains: Option<[f32; 3]>,
    give_way: &dyn Fn() -> bool,
) -> Result<Option<(Vec<f32>, Option<dual::DualStats>)>> {
    if !demosaics(pattern) {
        return Err(unsupported_mosaic(pattern));
    }
    // Each method on its own mosaic; a consumer resolves a choice from
    // the other one first ([`DemosaicMethod::for_mosaic`]).
    if !method.takes(pattern) {
        let kind = if pattern.is_xtrans() {
            "a Bayer"
        } else {
            "an X-Trans"
        };
        return Err(Error::Unsupported(format!(
            "{} is {kind} demosaic and this is a {pattern} mosaic",
            method.name()
        )));
    }
    let single = |rgb: Result<Vec<f32>>| rgb.map(|rgb| (rgb, None));
    let dual = |base| {
        dual::demosaic_dual(samples, width, height, pattern, base, contrast)
            .map(|(rgb, stats)| (rgb, Some(stats)))
    };
    match method {
        DemosaicMethod::Bilinear => Ok((demosaic_bilinear(samples, width, height, pattern), None)),
        DemosaicMethod::Rcd => single(rcd::demosaic_rcd(samples, width, height, pattern)),
        DemosaicMethod::Amaze => single(amaze::demosaic_amaze(samples, width, height, pattern)),
        DemosaicMethod::Vng4 => single(vng4::demosaic_vng4(samples, width, height, pattern)),
        DemosaicMethod::RcdVng4 => dual(DemosaicMethod::Rcd),
        DemosaicMethod::AmazeVng4 => dual(DemosaicMethod::Amaze),
        DemosaicMethod::Markesteijn1 => single(xtrans::demosaic_markesteijn(
            samples,
            width,
            height,
            pattern,
            xtrans::Passes::One,
        )),
        DemosaicMethod::Markesteijn3 => single(xtrans::demosaic_markesteijn(
            samples,
            width,
            height,
            pattern,
            xtrans::Passes::Three,
        )),
        DemosaicMethod::Markesteijn3Bilinear => {
            dual::demosaic_markesteijn_bilinear(samples, width, height, pattern, contrast)
                .map(|(rgb, stats)| (rgb, Some(stats)))
        }
        DemosaicMethod::Mimizan => {
            return mimizan::demosaic_mimizan_until(
                samples, width, height, pattern, gains, give_way,
            )
            .map(|rgb| rgb.map(|rgb| (rgb, None)));
        }
        DemosaicMethod::MimizanBilinear => {
            let Some(mut rgb) =
                mimizan::demosaic_mimizan_until(samples, width, height, pattern, gains, give_way)?
            else {
                return Ok(None);
            };
            let stats =
                dual::blend_mimizan_bilinear(&mut rgb, samples, width, height, pattern, contrast)?;
            Ok((rgb, Some(stats)))
        }
    }
    .map(Some)
}

/// A developed frame plus the white balance that was applied to it.
#[derive(Debug, Clone)]
pub struct Developed {
    pub image: WorkingImage,
    pub white_balance: rawcolor::WhiteBalance,
    /// What highlight reconstruction measured, when it ran.
    pub highlights: Option<highlights::HighlightStats>,
    /// What the segment pass of highlight reconstruction did, when it ran.
    pub segments: Option<segments::SegmentStats>,
    /// What chromatic aberration correction measured, when it ran.
    pub chromatic_aberration: Option<ca::CaStats>,
    /// What a dual demosaic decided, when one ran.
    pub dual: Option<dual::DualStats>,
    /// The noise measured on the frame, when denoising ran.
    pub noise: Option<noise::NoiseEstimate>,
    /// What the denoise did, when it ran.
    pub denoise: Option<denoise::DenoiseStats>,
    /// What the hot pixel repair did, when it ran.
    pub hot_pixels: Option<hotpixels::HotPixelStats>,
    /// The point spread the mosaic suggests, when it could be measured:
    /// what an automatic sharpen radius uses.
    pub sharpen_radius: Option<f32>,
    /// The working-space value at or above which a channel is taken as
    /// clipped: what a sharpen after the develop should leave alone.
    pub clip_level: f32,
    /// The demosaic that ran, resolved for the frame's mosaic; `None`
    /// for a frame with no mosaic.
    pub demosaic: Option<DemosaicMethod>,
}

/// A demosaiced frame in camera space plus the white balance it was
/// demosaiced under.
#[derive(Debug, Clone)]
pub struct Demosaiced {
    pub image: CameraImage,
    pub white_balance: rawcolor::WhiteBalance,
}

/// A frame made ready for the demosaic: levels, the noise measured,
/// hot pixels repaired, white balance gains applied, highlights
/// reconstructed, chromatic aberration corrected. What [`develop`] does
/// before the demosaic, held so a consumer can put its own demosaic and
/// denoise (a learned one, say) between [`prepare`] and [`finish`].
#[derive(Debug, Clone)]
pub struct Prepared {
    /// One sample per pixel for a CFA frame, interleaved RGB for a
    /// linear one, and for a monochrome one its plane three times;
    /// white balance applied.
    pub samples: Vec<f32>,
    pub width: usize,
    pub height: usize,
    /// The pattern as seen from the crop's origin; `None` for a linear
    /// frame.
    pub pattern: Option<CfaPattern>,
    /// The white balance gains the samples carry.
    pub gains: [f32; 3],
    pub white_balance: rawcolor::WhiteBalance,
    /// The noise measured on the frame before the gains, when it was.
    pub noise: Option<noise::NoiseEstimate>,
    /// 1.0, or the largest gain when highlights were reconstructed:
    /// times [`Prepared::headroom`], the value above which nothing is
    /// real; alone, the level a sharpen and the local contrast take as
    /// clipped ([`Developed::clip_level`]), which the headroom leaves.
    pub ceiling: f32,
    /// How far over the white the samples may still be real: the
    /// frame's [`Levels::headroom`](crate::raw::Levels::headroom) when
    /// highlights were reconstructed and clipped, else 1.0. The
    /// reconstruction's clips and the cut after it are this many times
    /// the gains.
    pub headroom: f32,
    /// Whether the samples were cut at the ceiling after the gains:
    /// every prepare but [`prepare_unclipped`]'s.
    pub clipped: bool,
    /// The mosaic the chromatic aberration correction is measured on,
    /// when it is not `samples`: the frame as it develops without its
    /// headroom, kept from the prepare until the correction lets it go
    /// ([`correct_prepared_ca`]). `None` for every frame whose headroom
    /// rebuilt nothing, and once the correction has run.
    pub ca_reference: Option<std::sync::Arc<CaReference>>,
    pub highlights: Option<highlights::HighlightStats>,
    pub segments: Option<segments::SegmentStats>,
    pub chromatic_aberration: Option<ca::CaStats>,
    pub hot_pixels: Option<hotpixels::HotPixelStats>,
    pub sharpen_radius: Option<f32>,
    /// The demosaic the frame takes: the settings' resolved for its
    /// mosaic ([`resolve_settings`]).
    pub demosaic: DemosaicMethod,
    /// The dual demosaic's threshold as the settings set it, which
    /// [`Prepared::denoise_options`] reads: a fixed one moves the share
    /// of the noise the demosaic keeps.
    pub dual_contrast: dual::DualContrast,
    /// The orientation the move into the working space shows the frame
    /// in: the settings' or the file's own tag.
    pub orientation: Orientation,
    /// A monochrome sensor's: its three channels are one plane, which
    /// the denoise takes as one ([`denoise::denoise_picture`]).
    pub monochrome: bool,
    /// Per cell, how many colors clipped, read before the highlight
    /// reconstruction ([`clipcodes::clip_codes`]): only when the
    /// settings ask ([`DevelopSettings::clip_codes`]) and the frame has
    /// a mosaic, else `None`. In the full-size mosaic's frame
    /// ([`clipcodes::ClipCodes`]): a binned develop carries them as they
    /// were, for its consumer to pool.
    pub clip_codes: Option<clipcodes::ClipCodes>,
    /// The file's gain table map and where this buffer sits in its
    /// image, for a file with one: applied in the move into the
    /// working space ([`finish`]) when the settings ask for it
    /// ([`DevelopSettings::gain_table`]). A bin of the buffer says so
    /// here.
    pub gain_table: Option<gain_table::PlacedGainTable>,
    /// The file's own profile ([`color::Profile::from_frame`]), for a
    /// file whose own render brings a hue map or a look table: applied
    /// in [`finish`] with the gain table map, when the settings ask for
    /// that render. None where the settings name a profile in its place:
    /// the file's own is not read then, and may have no usable matrix.
    pub own_profile: Option<Arc<color::Profile>>,
    /// The seconds each step of the prepare took, in the order they
    /// ran, for a consumer's log.
    pub seconds: Vec<(&'static str, f64)>,
}

/// A clock read at the end of each step of a prepare.
struct Laps {
    from: Instant,
    laps: Vec<(&'static str, f64)>,
}

impl Laps {
    fn start() -> Self {
        Self {
            from: Instant::now(),
            laps: Vec::new(),
        }
    }

    /// The step `name` ended now, and the next begins.
    fn lap(&mut self, name: &'static str) {
        let now = Instant::now();
        self.laps.push((name, (now - self.from).as_secs_f64()));
        self.from = now;
    }
}

impl Prepared {
    /// The noise model in the samples' units: measured before the
    /// gains, transformed for them. `None` when it was not measured.
    pub fn noise_model(&self) -> Option<noise::NoiseModel> {
        self.noise.map(|e| e.model.after_gains(self.gains))
    }

    /// The limit the file's gain maps hold each camera channel to
    /// ([`apply_dng_warps`]): the cut's level when the samples were
    /// cut, else each channel's own balanced clip, its gain, as
    /// [`demosaic`] holds them. Under the largest gain alone, a channel
    /// that saturated below it would not be held, and a map's gain
    /// under one would take it off its clip.
    pub fn warp_limit(&self) -> [f32; 3] {
        if self.clipped {
            [self.ceiling * self.headroom; 3]
        } else {
            self.gains
        }
    }

    /// `options` for the profiled denoise of this frame's demosaic: the
    /// share of the noise its pixels keep ([`denoise::kept_variance`]),
    /// all of it on a monochrome sensor or a frame with no mosaic.
    pub fn denoise_options(&self, options: &denoise::DenoiseOptions) -> denoise::DenoiseOptions {
        options.with_kept(kept_for(
            self.pattern.as_ref(),
            self.demosaic,
            self.dual_contrast,
            self.monochrome,
            self.noise.as_ref(),
        ))
    }
}

/// The share of the noise model's variance a pixel keeps after
/// `method` demosaics `pattern` at the dual threshold `contrast`: all
/// of it with no mosaic or on a monochrome sensor. Of a model raised
/// for clumps, less by what a photosite has of it, or the inverse would
/// correct for noise that is not there and lift the shadows.
fn kept_for(
    pattern: Option<&CfaPattern>,
    method: DemosaicMethod,
    contrast: dual::DualContrast,
    monochrome: bool,
    noise: Option<&noise::NoiseEstimate>,
) -> [f32; 3] {
    let kept = match pattern {
        Some(pattern) if !monochrome => denoise::kept_variance(pattern, method, contrast),
        _ => [1.0; 3],
    };
    let share = noise.map_or([1.0; 3], |n| n.share);
    std::array::from_fn(|c| kept[c] * share[c])
}

/// A lateral chromatic aberration correction with [`ca::correct_ca`]'s
/// contract, for a consumer that runs it elsewhere than this crate's
/// reference (on a GPU, say): given the balanced mosaic, its size, its
/// pattern and the options, the corrected mosaic and what was measured.
/// What it hands back must be the reference's answer to the tolerance
/// the consumer states, since the export develops on the reference. It
/// is handed X-Trans mosaics too, which the reference corrects in
/// [`ca_xtrans`]; one that has no version for them (the GPU's) runs the
/// reference's.
pub type CaCorrector<'a> = &'a dyn Fn(
    &[f32],
    usize,
    usize,
    &CfaPattern,
    &ca::CaOptions,
) -> Result<(Vec<f32>, ca::CaStats)>;

/// Everything [`develop`] does before the demosaic. With
/// `measure_noise` the frame's noise model is estimated (a consumer
/// that denoises wants it); [`develop`] measures it when its settings
/// need it.
pub fn prepare(
    frame: &RawFrame,
    settings: &DevelopSettings,
    measure_noise: bool,
) -> Result<Prepared> {
    prepare_with(frame, settings, measure_noise, None)
}

/// [`prepare`] with the chromatic aberration correction run by `ca`
/// in place of the reference's when one is given.
pub fn prepare_with(
    frame: &RawFrame,
    settings: &DevelopSettings,
    measure_noise: bool,
    ca: Option<CaCorrector<'_>>,
) -> Result<Prepared> {
    prepare_inner(frame, settings, measure_noise, ca, true, false)
}

/// [`prepare`] for a consumer that corrects the chromatic aberration
/// itself afterwards, with [`correct_prepared_ca`]: the settings' own
/// correction is left to it, and the mosaic the correction is measured
/// on ([`Prepared::ca_reference`]) is kept when it is not the samples.
pub fn prepare_before_ca(
    frame: &RawFrame,
    settings: &DevelopSettings,
    measure_noise: bool,
) -> Result<Prepared> {
    let settings = DevelopSettings {
        chromatic_aberration: None,
        ..settings.clone()
    };
    prepare_inner(frame, &settings, measure_noise, None, true, true)
}

/// [`prepare`] with nothing clipped after the gains: what a merge
/// reads, where a channel the sensor saturated must still read its
/// own clip after the gains are divided back out, and a red photosite
/// at half its range under a gain of two is not cut to the green's.
/// The ceiling is the largest gain, the most any channel can reach.
pub fn prepare_unclipped(
    frame: &RawFrame,
    settings: &DevelopSettings,
    measure_noise: bool,
) -> Result<Prepared> {
    prepare_inner(frame, settings, measure_noise, None, false, false)
}

fn prepare_inner(
    frame: &RawFrame,
    settings: &DevelopSettings,
    measure_noise: bool,
    ca: Option<CaCorrector<'_>>,
    clip: bool,
    ca_follows: bool,
) -> Result<Prepared> {
    let mut laps = Laps::start();
    let settings = &resolve_settings(frame, settings);
    // At the door, before the levels are normalized and the frame is
    // copied: preparing a 101 MP mosaic this build cannot demosaic
    // costs a gigabyte and several seconds to reach the same refusal.
    if let SensorLayout::Cfa(pattern) = &frame.layout
        && !demosaics(pattern)
    {
        return Err(unsupported_mosaic(pattern));
    }
    let white_balance = white_balance_for(frame, settings)?;
    let gains = white_balance.coefficients_f32();

    // Light between the white and the frame's saturation is kept only
    // where it is read as light: rebuilt and cut at the gains' ceiling
    // times it. Clip mode, a merge's unclipped read, and every frame
    // with no saturation over its white normalize at 1 as they did.
    let mut headroom = if clip && settings.highlights.reconstructs() {
        frame.levels.headroom()
    } else {
        1.0
    };
    // A frame with nothing where the develop without the headroom
    // flagged is that develop, to the bit, and pays for nothing more
    // than this look at its samples.
    if headroom > 1.0 && !reaches(frame, highlights::CLIP_MAGIC) {
        headroom = 1.0;
    }
    let (mut samples, width, height, pattern, noise, hot_pixels) = balanced_samples(
        frame,
        gains,
        measure_noise || wants_noise(settings),
        settings.hot_pixels,
        headroom,
        settings.file_shading,
        &mut laps,
    )?;

    // The mosaic's point spread, from its sharpest green pair, before
    // anything smooths it. Greens clip at their gain.
    let sharpen_radius = pattern.as_ref().and_then(|p| {
        sharpen::measure_radius(
            &samples,
            width,
            height,
            p,
            RADIUS_LOWER_LIMIT,
            gains[1] * CLIP_FRACTION,
        )
    });
    laps.lap("sharpen radius");

    // Read before opposed rewrites the clipped photosites, at its clips.
    let clip_codes = pattern
        .as_ref()
        .filter(|_| settings.clip_codes)
        .map(|p| clipcodes::clip_codes(&samples, width, height, p, gains, headroom));
    laps.lap("clip map");

    // A DNG whose warps correct each color has corrected its lateral
    // aberration itself: the warp after the demosaic is the authority.
    let file_corrects_ca = frame.dng.warps_each_color();
    if file_corrects_ca && settings.chromatic_aberration.is_some() {
        log::debug!("the CA correction left to the file's own warps");
    }
    let ca_runs = |pattern: &CfaPattern| {
        (ca_follows || settings.chromatic_aberration.is_some())
            && ca::corrects(pattern)
            && !file_corrects_ca
    };

    let mut stats = None;
    let mut segment_stats = None;
    let mut ceiling = 1.0f32;
    let mut ca_reference = None;
    if let Some(pattern) = &pattern
        && settings.highlights.reconstructs()
    {
        let rebuild = |samples: &[f32], clips: [f32; 3]| -> Result<Rebuilt> {
            let (reconstructed, s) =
                highlights::inpaint_opposed(samples, width, height, pattern, clips)?;
            // Nothing clipped, so nothing for the segments either: the
            // samples stand as they are.
            let Cow::Owned(mut reconstructed) = reconstructed else {
                let segments = settings.highlights == HighlightMode::Segments;
                return Ok((None, s, segments.then(Default::default)));
            };
            if settings.highlights == HighlightMode::Segments {
                let segments = segments::inpaint_segments(
                    samples,
                    &mut reconstructed,
                    width,
                    height,
                    pattern,
                    clips,
                    &settings.segments,
                )?;
                Ok((Some(reconstructed), s, Some(segments)))
            } else {
                Ok((Some(reconstructed), s, None))
            }
        };
        ceiling = gains.iter().copied().fold(1.0, f32::max);
        // The CA correction's fit is global: a tile over a blown edge
        // votes for the whole frame. Measured on the mosaic this frame
        // makes without its headroom (bit for bit the develop's before
        // it), the fit is the same, and only what the headroom touched
        // moves. That mosaic is these samples cut at their gains except
        // where it rebuilt, which is all that is kept of it.
        if headroom > 1.0 && ca_runs(pattern) {
            let clips = gains.map(|g| g * highlights::CLIP_MAGIC);
            let sites = if settings.highlights == HighlightMode::Segments {
                let unheaded = without_headroom(&samples, width, pattern, gains);
                let (rebuilt, _, _) = rebuild(&unheaded, clips)?;
                rebuilt.map_or_else(Vec::new, |mut rebuilt| {
                    clip_highlights(&mut rebuilt, ceiling);
                    (0..unheaded.len())
                        .filter(|&i| {
                            let c = pattern
                                .color_at(i / width, i % width)
                                .rgb_index()
                                .expect("balanced patterns are RGB");
                            unheaded[i] >= clips[c]
                        })
                        .map(|i| (i as u32, rebuilt[i]))
                        .collect()
                })
            } else {
                let (sites, _) =
                    highlights::opposed_sites(&samples, width, height, pattern, clips, gains)?;
                sites
                    .into_iter()
                    .map(|(i, v)| (i, v.min(ceiling)))
                    .collect::<Vec<_>>()
            };
            if !sites.is_empty() {
                ca_reference = Some(std::sync::Arc::new(CaReference { sites }));
            }
        }
        let clips = gains.map(|g| g * headroom * highlights::CLIP_MAGIC);
        let (rebuilt, s, segments) = rebuild(&samples, clips)?;
        if let Some(rebuilt) = rebuilt {
            samples = rebuilt;
        }
        segment_stats = segments;
        stats = Some(s);
    }
    if clip {
        clip_highlights(&mut samples, ceiling * headroom);
    } else {
        ceiling = gains.iter().copied().fold(1.0, f32::max);
    }
    laps.lap("highlights");

    let mut prepared = Prepared {
        samples,
        width,
        height,
        pattern,
        gains,
        white_balance,
        noise,
        ceiling,
        headroom,
        clipped: clip,
        ca_reference,
        highlights: stats,
        segments: segment_stats,
        chromatic_aberration: None,
        hot_pixels,
        sharpen_radius,
        demosaic: settings.demosaic,
        dual_contrast: settings.dual_contrast,
        orientation: settings.orientation.unwrap_or(frame.orientation),
        monochrome: frame.layout == SensorLayout::Monochrome,
        clip_codes,
        gain_table: gain_table::placed_of(frame),
        own_profile: match frame.dng.tables {
            Some(_) if settings.profile.is_none() && frame.own_render() => {
                Some(Arc::new(color::Profile::from_frame(frame)?))
            }
            _ => None,
        },
        seconds: Vec::new(),
    };
    if let (Some(pattern), Some(options)) = (&prepared.pattern, &settings.chromatic_aberration)
        && ca_runs(pattern)
    {
        let pattern = pattern.clone();
        let s = match ca {
            Some(correct) if prepared.ca_reference.is_none() => {
                let (corrected, s) = correct(&prepared.samples, width, height, &pattern, options)?;
                prepared.samples = corrected;
                s
            }
            _ => correct_prepared_ca(&mut prepared, options)?,
        };
        prepared.chromatic_aberration = Some(s);
        laps.lap("CA");
    }
    prepared.seconds = laps.laps;
    Ok(prepared)
}

/// A reconstruction's mosaic (none where nothing was clipped, and the
/// samples stand), what it measured, and what its segment pass did when
/// that was asked for.
type Rebuilt = (
    Option<Vec<f32>>,
    highlights::HighlightStats,
    Option<segments::SegmentStats>,
);

/// The CA correction of a prepared mosaic, as the develop makes it:
/// fitted on [`Prepared::ca_reference`] when there is one, which it
/// lets go, and applied to the samples; else [`ca::correct_ca`] on the
/// samples themselves. What a consumer that runs the CA after
/// [`prepare_before_ca`] calls, on the CPU, whenever a reference is
/// kept.
pub fn correct_prepared_ca(
    prepared: &mut Prepared,
    options: &ca::CaOptions,
) -> Result<ca::CaStats> {
    let Some(pattern) = prepared.pattern.clone() else {
        return Err(Error::Unsupported("a CA correction of no mosaic".into()));
    };
    let (w, h) = (prepared.width, prepared.height);
    // The noise the prepare measured, which the X-Trans correction's
    // guards read rather than measure again. The reference differs from
    // the samples only where they clipped, so it is the same noise.
    let noise = prepared.noise_model();
    match prepared.ca_reference.take() {
        Some(reference) => {
            let measured = reference.mosaic(&prepared.samples);
            drop(reference);
            if pattern.is_xtrans() {
                let (_, fit) =
                    ca::fit_ca_knowing(&measured, w, h, &pattern, options, noise.as_ref())?;
                prepared.samples = ca::apply_ca(&prepared.samples, w, h, &pattern, &fit)?;
                return Ok(fit.stats);
            }
            let (corrected, stats) =
                ca::fit_ca_carrying(&measured, &prepared.samples, w, h, &pattern, options)?;
            prepared.samples = corrected;
            Ok(stats)
        }
        None => {
            let (corrected, fit) =
                ca::fit_ca_knowing(&prepared.samples, w, h, &pattern, options, noise.as_ref())?;
            prepared.samples = corrected;
            Ok(fit.stats)
        }
    }
}

/// A balanced mosaic as it reads with no headroom: each photosite cut
/// at its gain, which is, to the bit, the gain times its level cut at
/// one.
fn without_headroom(
    samples: &[f32],
    width: usize,
    pattern: &CfaPattern,
    gains: [f32; 3],
) -> Vec<f32> {
    let mut out = samples.to_vec();
    out.par_chunks_mut(width).enumerate().for_each(|(y, row)| {
        for (x, v) in row.iter_mut().enumerate() {
            let c = pattern
                .color_at(y, x)
                .rgb_index()
                .expect("balanced patterns are RGB");
            *v = v.min(gains[c]);
        }
    });
    out
}

/// The mosaic a frame with headroom makes without it, where that
/// differs from what it makes with it: the photosites the develop
/// without it rebuilt, and what it rebuilt them to. Everywhere else
/// that mosaic is the samples as they are. What the CA correction is
/// measured on ([`Prepared::ca_reference`]).
#[derive(Debug, Clone, PartialEq)]
pub struct CaReference {
    /// Index and value, in index order.
    pub sites: Vec<(u32, f32)>,
}

impl CaReference {
    /// The whole mosaic: `samples` with the sites written in.
    pub fn mosaic(&self, samples: &[f32]) -> Vec<f32> {
        let mut out = samples.to_vec();
        for &(i, v) in &self.sites {
            out[i as usize] = v;
        }
        out
    }
}

/// Whether any sample of the frame's crop sits at or over `share` of
/// the way from its black to its white, judged at the lowest such level
/// over the level patterns' positions: never no where one does.
fn reaches(frame: &RawFrame, share: f32) -> bool {
    let Samples::U16(raw) = &frame.samples else {
        return true;
    };
    let (black, white) = (&frame.levels.black, &frame.levels.white);
    let mut lowest = f32::INFINITY;
    for y in 0..black.height * white.height {
        for x in 0..black.width * white.width {
            for c in 0..black.cpp.max(white.cpp) {
                let b = black.at(y, x, c % black.cpp);
                let w = white.at(y, x, c % white.cpp);
                lowest = lowest.min(b + share * (w - b));
            }
        }
    }
    if !lowest.is_finite() {
        return true;
    }
    let at = lowest.floor().max(0.0) as u16;
    let crop = frame.effective_crop();
    let cpp = frame.channels;
    (crop.y..crop.y + crop.height).into_par_iter().any(|y| {
        let row =
            &raw[(y * frame.width + crop.x) * cpp..(y * frame.width + crop.x + crop.width) * cpp];
        row.iter().any(|&v| v >= at)
    })
}

/// The engine's own demosaic and profiled denoise of a prepared frame:
/// interleaved camera RGB in the samples' units, and what the dual
/// demosaic and the denoise reported.
pub fn demosaic_prepared(
    prepared: &Prepared,
    settings: &DevelopSettings,
) -> Result<DemosaicedCamera> {
    demosaic_prepared_until(prepared, settings, &|| false)
        .map(|out| out.expect("never asked to give way"))
}

/// What [`demosaic_prepared`] makes: the camera RGB, and what the dual
/// demosaic and the denoise reported.
pub type DemosaicedCamera = (
    Vec<f32>,
    Option<dual::DualStats>,
    Option<denoise::DenoiseStats>,
);

/// [`demosaic_prepared`], asking `give_way` part way through a demosaic
/// slow enough to stop there ([`DemosaicMethod::Mimizan`], between its
/// bank's priors): None when it said yes, with nothing half made.
pub fn demosaic_prepared_until(
    prepared: &Prepared,
    settings: &DevelopSettings,
    give_way: &dyn Fn() -> bool,
) -> Result<Option<DemosaicedCamera>> {
    let (width, height) = (prepared.width, prepared.height);
    let (mut rgb, dual_stats) = match &prepared.pattern {
        Some(pattern) => {
            let made = demosaic_cfa_until(
                &prepared.samples,
                width,
                height,
                pattern,
                prepared.demosaic,
                dual_contrast(settings, prepared.noise.as_ref(), prepared.gains),
                Some(prepared.gains),
                give_way,
            )?;
            match made {
                Some(made) => made,
                None => return Ok(None),
            }
        }
        None => (prepared.samples.clone(), None),
    };
    let denoise_stats = match (&settings.denoise, prepared.noise_model()) {
        (Some(options), Some(model)) => Some(denoise::denoise_picture(
            &mut rgb,
            width,
            height,
            &model,
            &prepared.denoise_options(options),
            prepared.monochrome,
        )?),
        _ => None,
    };
    Ok(Some((rgb, dual_stats, denoise_stats)))
}

/// Everything [`develop`] does after the demosaic: the matrix into the
/// working space, the camera profile's map, and the orientation. `rgb`
/// is interleaved camera RGB of the prepared frame's size, in its
/// units.
///
/// The dehaze and the capture sharpen are not here: they read the
/// picture once it has stopped moving, after whatever geometry a
/// consumer puts on top ([`dehaze::dehaze`], [`sharpen::sharpen`]).
pub fn finish(
    prepared: Prepared,
    rgb: Vec<f32>,
    dual: Option<dual::DualStats>,
    denoise: Option<denoise::DenoiseStats>,
    settings: &DevelopSettings,
) -> Result<Developed> {
    let image = WorkingImage::from_data(prepared.width, prepared.height, rgb)?;
    let cols = prepared.white_balance.matrix_f32();
    // The file's own render brings its own profile's tables, unless a
    // profile is chosen in its place.
    let own = settings.gain_table.filter(|_| settings.profile.is_none());
    let profile = match own {
        Some(_) => &prepared.own_profile,
        None => &settings.profile,
    };
    // The profile's map, straight after the matrix it is defined
    // against, and before anything that moves a pixel: this is the
    // last of the camera's own color. A map that does nothing is not
    // run at all.
    let map = match profile {
        Some(profile) => profile
            .map_at_cct(prepared.white_balance.temp_tint.cct)?
            .filter(|map| !map.is_identity())
            .map(profile::MapStage::new)
            .transpose()?,
        None => None,
    };
    // The file's gain table map, where DNG puts it: after the profile's
    // map and before its look table, and at the pixel's place before
    // the turn, in the image the map is over.
    let gains = match (settings.gain_table, &prepared.gain_table) {
        (Some(stops), Some(at)) => {
            gain_table::GainStage::new((image.width, image.height), at, stops)
        }
        _ => None,
    };
    // Then its look table, where DNG puts it: after the map and before
    // the tone curve, which is the consumer's. DNG reads it after the
    // exposure, the file's BaselineExposure plus the profile's offset;
    // the consumer's baseline stands for the first. The file's own
    // render reads it at its own exposure, as its gain table map is
    // read; but one under zero is no gain in that render, it is a ramp
    // in the curve after the table (the consumer's, as the curve is).
    let look = match profile {
        Some(profile) if own.is_some() || settings.profile_look => match &profile.look {
            Some(look) if !look.is_identity() => {
                let offset = profile.baseline_exposure_offset.unwrap_or(0.0);
                let stops = match own {
                    Some(stops) => stops.max(0.0),
                    None => settings.look_baseline + offset,
                };
                Some(profile::MapStage::look((**look).clone(), stops)?)
            }
            _ => None,
        },
        _ => None,
    };
    // Each of them reads its own pixel alone, so all that are on go in
    // one pass, with the turn. A row goes through one stage and then
    // the next while it is in the cache.
    let image = if map.is_none() && gains.is_none() && look.is_none() {
        orient_matrixed(image, prepared.orientation, cols)
    } else {
        let matrix = |px| matrix_pixel(cols, px);
        orient_through(image, prepared.orientation, matrix, |run, px| {
            if let Some(map) = &map {
                map.run(px);
            }
            if let Some(gains) = &gains {
                gains.run(run, px);
            }
            if let Some(look) = &look {
                look.run(px);
            }
        })
    };
    let clip_level = prepared.ceiling * CLIP_FRACTION;
    Ok(Developed {
        image,
        white_balance: prepared.white_balance,
        highlights: prepared.highlights,
        segments: prepared.segments,
        chromatic_aberration: prepared.chromatic_aberration,
        dual,
        noise: prepared.noise,
        denoise,
        hot_pixels: prepared.hot_pixels,
        sharpen_radius: prepared.sharpen_radius,
        clip_level,
        demosaic: prepared.pattern.as_ref().map(|_| prepared.demosaic),
    })
}

/// Decode-independent development of a frame into the working space:
/// [`prepare`], [`demosaic_prepared`], [`finish`].
pub fn develop(frame: &RawFrame, settings: &DevelopSettings) -> Result<Developed> {
    develop_with(frame, settings, None)
}

/// [`develop`] with the chromatic aberration correction run by `ca`
/// in place of the reference's when one is given; see
/// [`CaCorrector`].
pub fn develop_with(
    frame: &RawFrame,
    settings: &DevelopSettings,
    ca: Option<CaCorrector<'_>>,
) -> Result<Developed> {
    let prepared = prepare_with(frame, settings, false, ca)?;
    let (mut rgb, dual, denoise) = demosaic_prepared(&prepared, settings)?;
    let limit = prepared.warp_limit();
    apply_dng_warps(
        frame,
        &mut rgb,
        (prepared.width, prepared.height),
        1,
        limit,
        settings.file_shading,
    );
    finish(prepared, rgb, dual, denoise, settings)
}

/// The frame's `OpcodeList3` corrections (gain maps and warps) on its
/// demosaiced camera RGB, binned by `bin`: the lens's shading and
/// distortion as the file corrects them, in file order, on the camera's
/// own geometry, before the move into the working space turns it.
/// `limit` caps gain map outputs per camera channel so clipped samples
/// stay clipped and neutral. Without `shading` the gain maps are left
/// out ([`DevelopSettings::file_shading`]) and the warps run alone.
pub fn apply_dng_warps(
    frame: &RawFrame,
    rgb: &mut Vec<f32>,
    (width, height): (usize, usize),
    bin: usize,
    limit: [f32; 3],
    shading: bool,
) {
    if let Some(area) = warp::area_of(frame) {
        let ops = warp::post_ops_of(frame);
        let ops = warp::shaded(&ops, shading);
        warp::apply_post_ops(rgb, width, height, area, bin, limit, &ops);
        log::debug!(
            "DNG OpcodeList3: {} opcode(s) applied",
            frame.dng.post.len()
        );
    }
}

/// Below this a sample is too dark to say how sharp the mosaic is:
/// RawTherapee's 1000 of 65535.
const RADIUS_LOWER_LIMIT: f32 = 1000.0 / 65535.0;
/// This close to the clip a value counts as clipped.
pub(crate) const CLIP_FRACTION: f32 = 0.98;

/// Demosaic a frame and stop before the color: camera-space RGB with no
/// white balance, no matrix and no orientation applied, a DNG's own warps
/// on it, since the linear DNG it is stored as carries no opcode list.
///
/// The gains are still applied before the demosaic, because demosaic
/// algorithms assume balanced channels, and divided out afterwards. Nothing
/// is clipped: a sample the sensor saturated comes out at 1.0 in its own
/// channel, which is the fact a consumer's highlight handling needs.
pub fn demosaic(frame: &RawFrame, settings: &DevelopSettings) -> Result<Demosaiced> {
    let settings = &resolve_settings(frame, settings);
    let white_balance = white_balance_for(frame, settings)?;
    let gains = white_balance.coefficients_f32();

    let (samples, width, height, pattern, noise, _) = balanced_samples(
        frame,
        gains,
        wants_noise(settings),
        settings.hot_pixels,
        1.0,
        settings.file_shading,
        &mut Laps::start(),
    )?;
    let mut rgb = match &pattern {
        Some(pattern) => {
            demosaic_cfa_balanced(
                &samples,
                width,
                height,
                pattern,
                settings.demosaic,
                dual_contrast(settings, noise.as_ref(), gains),
                Some(gains),
            )?
            .0
        }
        None => samples,
    };
    if let (Some(options), Some(estimate)) = (&settings.denoise, &noise) {
        denoise::denoise_picture(
            &mut rgb,
            width,
            height,
            &estimate.model.after_gains(gains),
            &options.with_kept(kept_for(
                pattern.as_ref(),
                settings.demosaic,
                settings.dual_contrast,
                frame.layout == SensorLayout::Monochrome,
                Some(estimate),
            )),
            frame.layout == SensorLayout::Monochrome,
        )?;
    }
    // A linear DNG carries no opcode list: the lens's warp goes in.
    apply_dng_warps(
        frame,
        &mut rgb,
        (width, height),
        1,
        gains,
        settings.file_shading,
    );
    apply_gains_rgb(&mut rgb, gains.map(|g| 1.0 / g));
    rgb.par_iter_mut().for_each(|s| *s = s.clamp(0.0, 1.0));

    let image = CameraImage::from_data(width, height, rgb)?;
    Ok(Demosaiced {
        image,
        white_balance,
    })
}

/// `settings` with the demosaic resolved for `frame`'s mosaic
/// ([`DemosaicMethod::for_mosaic`]): the one resolve of a develop, made
/// at its start, so everything after it (the noise it measures for a
/// dual demosaic, the demosaic) reads the method that runs. A method
/// that gives way is warned of, unless it is the engine's default,
/// which is what an edit stores when nobody chose (every X-Trans frame
/// under an edit from before X-Trans would warn otherwise).
pub fn resolve_settings(frame: &RawFrame, settings: &DevelopSettings) -> DevelopSettings {
    let mut resolved = settings.clone();
    if let SensorLayout::Cfa(pattern) = &frame.layout {
        let method = settings.demosaic.for_mosaic(pattern);
        if method != settings.demosaic && settings.demosaic != DemosaicMethod::default() {
            log::warn!(
                "{} is not a demosaic for a {pattern} mosaic; {}, its default",
                settings.demosaic.name(),
                method.name()
            );
        }
        resolved.demosaic = method;
        // Another RGB mosaic takes none of the steps that read a Bayer
        // or X-Trans layout. The noise measure, the hot pixels and the
        // CA correction already stand down by their own tests
        // ([`noise::measures`], [`hotpixels::repairs`], [`ca::corrects`]),
        // and with no noise measured the profiled denoise has no model
        // to run on; the highlight reconstruction is turned off here.
        if pattern.mosaic() == Mosaic::OtherRgb && resolved.highlights.reconstructs() {
            log::debug!("no highlight reconstruction on a {pattern} mosaic; clipped instead");
            resolved.highlights = HighlightMode::Clip;
        }
    }
    resolved
}

/// Whether the pipeline needs the frame's noise measured: for denoising,
/// or for a dual demosaic left to set its own threshold.
pub fn wants_noise(settings: &DevelopSettings) -> bool {
    settings.denoise.is_some()
        || settings.hot_pixels.is_some()
        || (settings.demosaic.is_dual() && settings.dual_contrast == dual::DualContrast::Auto)
}

/// The dual demosaic's threshold setting with `Auto` resolved to the
/// measured noise, transformed for the gains the RGB carries: what
/// [`demosaic_prepared`] hands the dual, for a device implementation to
/// hand its own. The noise before any raise for its clumps: the mask is
/// built of differences between pixels two apart, where what neighbors
/// of a color share cancels as it does in the measure.
pub fn dual_contrast(
    settings: &DevelopSettings,
    noise: Option<&noise::NoiseEstimate>,
    gains: [f32; 3],
) -> dual::DualContrast {
    match (settings.dual_contrast, noise) {
        (dual::DualContrast::Auto, Some(estimate)) => {
            dual::DualContrast::Noise(estimate.measured().after_gains(gains))
        }
        (contrast, _) => contrast,
    }
}

fn white_balance_for(
    frame: &RawFrame,
    settings: &DevelopSettings,
) -> Result<rawcolor::WhiteBalance> {
    frame.validate()?;
    let chosen;
    let profile = match &settings.profile {
        Some(profile) => &profile.camera,
        None => {
            chosen = color::profile_from_frame(frame)?;
            &chosen
        }
    };
    color::resolve_white_balance(frame, profile, settings.white_point)
}

/// Samples, width, height, the crop's pattern, the noise estimate, and
/// what the hot pixel repair did.
type BalancedSamples = (
    Vec<f32>,
    usize,
    usize,
    Option<CfaPattern>,
    Option<noise::NoiseEstimate>,
    Option<hotpixels::HotPixelStats>,
);

/// Levels normalized up to `top` ([`normalize_levels_to`]), cropped,
/// white balance gains applied in camera space.
///
/// Returns the samples, the crop's dimensions and, for a CFA frame, the
/// pattern as seen from the crop's origin. Linear frames come back
/// interleaved RGB with no pattern, and monochrome ones as three equal
/// channels. With `estimate_noise`, a Bayer or
/// X-Trans frame's noise is measured before the gains go on, and with
/// `hot_pixels` the defects are repaired against it. Each step's end is
/// read on `laps`.
fn balanced_samples(
    frame: &RawFrame,
    gains: [f32; 3],
    estimate_noise: bool,
    hot_pixels: Option<hotpixels::HotPixelOptions>,
    top: f32,
    shading: bool,
    laps: &mut Laps,
) -> Result<BalancedSamples> {
    let normalized = normalize_levels_to(frame, top);
    laps.lap("levels");
    let crop = frame.effective_crop();
    let (mut samples, width, height) = crop_samples(&normalized, frame.width, frame.channels, crop);
    drop(normalized);
    // Before anything reads a neighbor: one NaN among the samples is
    // spread by every pass that does.
    repair_nans(frame, &mut samples, (width, height), crop);
    laps.lap("crop");
    // A DNG's first two opcode lists go on the linear samples before
    // anything reads them, as the specification runs them: the noise
    // measured and every pass after see the mosaic the file meant.
    apply_dng_mosaic(frame, &mut samples, (width, height), crop, shading);
    laps.lap("DNG opcodes");

    let mut noise = None;
    let mut hot = None;
    let pattern = match &frame.layout {
        SensorLayout::Cfa(pattern) => {
            let pattern = pattern.shifted(crop.x, crop.y);
            if !pattern.is_rgb() {
                return Err(Error::Unsupported(format!(
                    "CFA with non-RGB filters: {pattern:?}"
                )));
            }
            // Past the white, the noise and the hot pixels read the
            // mosaic cut at one, as the develop without the headroom
            // does: the estimate is that develop's to the bit, and a
            // site it repairs takes that repair here.
            let wants_cut =
                top > 1.0 && (estimate_noise || hot_pixels.is_some()) && reaches(frame, 1.0);
            let mut cut: Option<Vec<f32>> =
                wants_cut.then(|| samples.par_iter().map(|v| v.min(1.0)).collect());
            if estimate_noise && noise::measures(&pattern) {
                let read: &[f32] = cut.as_deref().unwrap_or(&samples);
                noise = Some(noise::estimate_noise(read, width, height, &pattern)?);
            }
            laps.lap("noise");
            if let (Some(options), Some(estimate)) = (hot_pixels, &noise)
                && hotpixels::repairs(&pattern)
            {
                hot = Some(match cut.as_mut() {
                    Some(cut) => {
                        let stats = hotpixels::fix_hot_pixels(
                            cut,
                            width,
                            height,
                            &pattern,
                            &estimate.measured(),
                            &options,
                        )?;
                        take_repairs(&mut samples, cut);
                        stats
                    }
                    None => hotpixels::fix_hot_pixels(
                        &mut samples,
                        width,
                        height,
                        &pattern,
                        &estimate.measured(),
                        &options,
                    )?,
                });
            }
            drop(cut);
            laps.lap("hot pixels");
            apply_gains_cfa(&mut samples, width, &pattern, gains);
            laps.lap("white balance");
            Some(pattern)
        }
        SensorLayout::Linear => {
            // A linear file has no mosaic to measure. A merge of ours is
            // taken at its `NoiseProfile`, which it measured from its
            // frames; another maker's (a phone's, a denoised DNG's) says
            // something of its own pipeline and is left alone.
            if estimate_noise
                && frame.dng.merged.is_some()
                && let Some(model) = frame.dng.noise_profile
            {
                noise = Some(noise::NoiseEstimate::of(model, [0; 3], [0; 3]));
            }
            apply_gains_rgb(&mut samples, gains);
            laps.lap("white balance");
            None
        }
        SensorLayout::Monochrome => {
            // One plane, every photosite the same color: an RGGB
            // mosaic's same-color neighbors two apart are its neighbors
            // two apart, so the Bayer measure and repair read it as one.
            //
            // A merge of ours is taken at its `NoiseProfile` and left
            // unrepaired, as a linear merge is: its noise is the weighted
            // mean of several frames', and its photosites no one frame's.
            let plane = CfaPattern::rggb();
            let merged = frame.dng.merged.is_some();
            if estimate_noise && merged {
                noise = (frame.dng.noise_profile)
                    .map(|model| noise::NoiseEstimate::of(model, [0; 3], [0; 3]));
            } else if estimate_noise {
                noise = Some(noise::estimate_plane_noise(&samples, width, height)?);
            }
            laps.lap("noise");
            if let (Some(options), Some(estimate), false) = (hot_pixels, &noise, merged) {
                hot = Some(hotpixels::fix_hot_pixels(
                    &mut samples,
                    width,
                    height,
                    &plane,
                    &estimate.model,
                    &options,
                )?);
            }
            samples = samples.par_iter().flat_map_iter(|&v| [v; 3]).collect();
            apply_gains_rgb(&mut samples, gains);
            None
        }
    };
    Ok((samples, width, height, pattern, noise, hot))
}

/// The repairs made on `cut`, the samples cut at one, taken into the
/// samples: a site whose cut value moved takes it, every other keeps
/// its own, past one or not.
fn take_repairs(samples: &mut [f32], cut: &[f32]) {
    samples
        .par_iter_mut()
        .zip(cut.par_iter())
        .for_each(|(s, &c)| {
            if c.to_bits() != s.min(1.0).to_bits() {
                *s = c;
            }
        });
}

/// Make every NaN of the cropped, normalized samples again from its
/// same-color neighbors ([`bad_pixels::repair`]), and leave none: one
/// with no good neighbor in reach is black. Every other sample is left
/// to the bit. An infinity is one of those: the clamp has made it the
/// white or the black, and a stored positive one may be a clipped area,
/// as where a half float's white overflowed, which the highlights
/// rebuild as they do any other. Integer samples with finite blacks
/// make no NaN, and are not looked through.
fn repair_nans(frame: &RawFrame, samples: &mut [f32], (width, height): (usize, usize), crop: Rect) {
    let levels = &frame.levels;
    let finite = |v: &[f32]| v.iter().all(|v| v.is_finite());
    let finite_blacks = finite(&levels.black.values)
        && levels
            .black_deltas
            .as_ref()
            .is_none_or(|d| finite(&d.columns) && finite(&d.rows));
    if matches!(frame.samples, Samples::U16(_)) && finite_blacks {
        return;
    }
    let cpp = frame.channels;
    let found: usize = samples
        .par_chunks(width * cpp)
        .map(|row| row.iter().filter(|v| v.is_nan()).count())
        .sum();
    if found == 0 {
        return;
    }
    let mut made = 0;
    // With no good sample there is nothing to repair from.
    if found < samples.len() {
        if cpp == 1 {
            let pattern = match &frame.layout {
                SensorLayout::Cfa(pattern) => Some(pattern.shifted(crop.x, crop.y)),
                _ => None,
            };
            let bad: Vec<bool> = samples.par_iter().map(|v| v.is_nan()).collect();
            made = bad_pixels::repair(samples, width, height, pattern.as_ref(), &bad);
        } else {
            // A linear frame is a plane a channel, each read alone.
            for c in 0..cpp {
                let mut plane: Vec<f32> = samples.iter().skip(c).step_by(cpp).copied().collect();
                let bad: Vec<bool> = plane.iter().map(|v| v.is_nan()).collect();
                if !bad.contains(&true) {
                    continue;
                }
                made += bad_pixels::repair(&mut plane, width, height, None, &bad);
                for (s, v) in samples.iter_mut().skip(c).step_by(cpp).zip(plane) {
                    *s = v;
                }
            }
        }
    }
    samples.par_iter_mut().for_each(|s| {
        if s.is_nan() {
            *s = 0.0;
        }
    });
    log::warn!(
        "{found} of {} samples are NaN: {made} made again from their neighbors, the rest left black",
        samples.len()
    );
}

/// The frame's DNG opcodes of its first two lists on its cropped,
/// normalized samples, in their order. A crop that reaches outside the
/// area the second list is measured in (which no camera writes) leaves
/// that list undone, said in the log. Without `shading` its gain maps
/// are left out ([`DevelopSettings::file_shading`]).
fn apply_dng_mosaic(
    frame: &RawFrame,
    samples: &mut [f32],
    (width, height): (usize, usize),
    crop: Rect,
    shading: bool,
) {
    if frame.dng.mosaic.is_empty() {
        return;
    }
    let area = frame.dng.opcode_area.unwrap_or(Rect {
        x: 0,
        y: 0,
        width: frame.width,
        height: frame.height,
    });
    let inside = crop.x >= area.x && crop.y >= area.y;
    if !inside {
        log::warn!("DNG OpcodeList2 left undone: the crop {crop:?} is outside {area:?}");
    }
    let at = gain_map::MapPlacement {
        x: crop.x.saturating_sub(area.x),
        y: crop.y.saturating_sub(area.y),
        image_width: area.width,
        image_height: area.height,
    };
    let (mut maps, mut held, mut curves, mut moved, mut made) = (0, 0, 0, 0, 0);
    for op in &frame.dng.mosaic {
        match op {
            MosaicOp::GainMap(map) if inside && shading => {
                held += gain_map::apply_gain_maps(
                    samples,
                    width,
                    frame.channels,
                    at,
                    std::slice::from_ref(map),
                );
                maps += 1;
            }
            MosaicOp::Remap(map) if inside => {
                moved += remap::apply_remap(samples, width, frame.channels, at, map);
                curves += 1;
            }
            MosaicOp::BadPixels(OpcodeList::One, fix) => {
                made += fix_bad_pixels(
                    frame,
                    samples,
                    (width, height),
                    crop,
                    (crop.x, crop.y),
                    true,
                    fix,
                );
            }
            MosaicOp::BadPixels(_, fix) if inside => {
                made += fix_bad_pixels(
                    frame,
                    samples,
                    (width, height),
                    crop,
                    (at.x, at.y),
                    false,
                    fix,
                );
            }
            _ => {}
        }
    }
    log::debug!(
        "DNG mosaic opcodes: {maps} gain map(s), {held} of {} samples held at the white; {curves} sample map(s), {moved} samples moved; {made} bad photosite(s) made again",
        samples.len()
    );
}

/// One bad-pixel opcode on the cropped, normalized mosaic or monochrome
/// plane, its list's image placed so the crop's corner is at `at`: the
/// first list's (`stored`) constant against the file's stored values,
/// the second's against the values as they stand, scaled to 0..65535 as
/// the SDK's 16-bit stage holds them. Answers how many were made again;
/// a linear frame has none made, said in the log. A frame whose samples
/// a `LinearizationTable` changed has its first list's constants made
/// lists at decode, while the stored values are at hand.
fn fix_bad_pixels(
    frame: &RawFrame,
    samples: &mut [f32],
    (width, height): (usize, usize),
    crop: Rect,
    at: (usize, usize),
    stored: bool,
    fix: &BadPixels,
) -> usize {
    let pattern = match &frame.layout {
        SensorLayout::Cfa(pattern) => Some(pattern.shifted(crop.x, crop.y)),
        SensorLayout::Monochrome => None,
        SensorLayout::Linear => {
            log::warn!("DNG bad pixels left undone: the frame is linear");
            return 0;
        }
    };
    let mut bad = vec![false; width * height];
    match fix {
        BadPixels::List { .. } => bad_pixels::mark_listed(&mut bad, width, height, at.0, at.1, fix),
        BadPixels::Constant { value, .. } => {
            let value = *value as f32;
            let stored_at = |i: usize| -> f32 {
                let (cx, cy) = (crop.x + i % width, crop.y + i / width);
                match &frame.samples {
                    Samples::U16(v) => f32::from(v[cy * frame.width + cx]),
                    Samples::F32(v) => v[cy * frame.width + cx],
                }
            };
            for (i, b) in bad.iter_mut().enumerate() {
                let seen = if stored {
                    stored_at(i)
                } else {
                    (samples[i] * 65535.0).round()
                };
                *b = seen == value;
            }
        }
    }
    let made = bad_pixels::repair(samples, width, height, pattern.as_ref(), &bad);
    log::debug!(
        "DNG bad pixels (phase {}): {} marked, {made} made again",
        fix.phase(),
        bad.iter().filter(|b| **b).count()
    );
    made
}

/// Subtract black, divide by the range to white, clamp to 0..1.
///
/// Works on the full frame so level patterns index by sensor position.
/// Each pattern position's range runs from its own black to white. A
/// DNG's column and row differences go on the black of each sample, and
/// the range then runs from the highest black that position reaches over
/// the active area. The DNG specification and rawler scale a whole plane
/// by its one highest black; we keep a scale per pattern position, the
/// rule without differences carried over to them.
pub fn normalize_levels(frame: &RawFrame) -> Vec<f32> {
    normalize_levels_to(frame, 1.0)
}

/// [`normalize_levels`] clamped to `0..top` in place of `0..1`: a
/// sample over the white is kept up to `top` times it, every other
/// sample is what [`normalize_levels`] makes of it, to the bit. A
/// frame with black deltas, which no frame with headroom has, clamps
/// at one whatever `top` says.
pub fn normalize_levels_to(frame: &RawFrame, top: f32) -> Vec<f32> {
    if let Some(deltas) = &frame.levels.black_deltas {
        return normalize_with_deltas(frame, deltas);
    }
    let cpp = frame.channels;
    let width = frame.width;
    let black = &frame.levels.black;
    let white = &frame.levels.white;
    let mut out = frame.samples.to_f32();
    out.par_chunks_mut(width * cpp)
        .enumerate()
        .for_each(|(y, row)| {
            own_row(row, |row| {
                for (x, px) in row.chunks_exact_mut(cpp).enumerate() {
                    for (ch, s) in px.iter_mut().enumerate() {
                        let b = black.at(y, x, ch);
                        let range = (white.at(y, x, ch) - b).max(f32::EPSILON);
                        *s = ((*s - b) / range).clamp(0.0, top);
                    }
                }
            })
        });
    out
}

/// [`normalize_levels`] for a frame whose black has column and row
/// differences.
fn normalize_with_deltas(frame: &RawFrame, deltas: &BlackDeltas) -> Vec<f32> {
    let cpp = frame.channels;
    let width = frame.width;
    let black = &frame.levels.black;
    let white = &frame.levels.white;
    let columns: Vec<f32> = (0..width).map(|x| deltas.column(x)).collect();
    let column_ceilings = deltas.column_ceilings(black.width);
    let row_ceilings = deltas.row_ceilings(black.height);
    let mut out = frame.samples.to_f32();
    out.par_chunks_mut(width * cpp)
        .enumerate()
        .for_each(|(y, row)| {
            own_row(row, |row| {
                let row_delta = deltas.row(y);
                let row_ceiling = row_ceilings[y % black.height];
                for (x, px) in row.chunks_exact_mut(cpp).enumerate() {
                    let delta = columns[x] + row_delta;
                    let ceiling = column_ceilings[x % black.width] + row_ceiling;
                    for (ch, s) in px.iter_mut().enumerate() {
                        let b = black.at(y, x, ch);
                        let range = (white.at(y, x, ch) - b - ceiling).max(f32::EPSILON);
                        *s = ((*s - b - delta) / range).clamp(0.0, 1.0);
                    }
                }
            })
        });
    out
}

/// Copy `rect` out of an interleaved buffer. Returns the data and its
/// dimensions.
pub fn crop_samples(
    samples: &[f32],
    width: usize,
    cpp: usize,
    rect: Rect,
) -> (Vec<f32>, usize, usize) {
    let mut out = Vec::with_capacity(rect.width * rect.height * cpp);
    for y in rect.y..rect.y + rect.height {
        let start = (y * width + rect.x) * cpp;
        out.extend_from_slice(&samples[start..start + rect.width * cpp]);
    }
    (out, rect.width, rect.height)
}

/// Multiply each CFA sample by the gain for its filter color.
pub fn apply_gains_cfa(samples: &mut [f32], width: usize, pattern: &CfaPattern, gains: [f32; 3]) {
    samples
        .par_chunks_mut(width)
        .enumerate()
        .for_each(|(y, row)| {
            own_row(row, |row| {
                for (x, s) in row.iter_mut().enumerate() {
                    let c = pattern
                        .color_at(y, x)
                        .rgb_index()
                        .expect("RGB pattern checked by caller");
                    *s *= gains[c];
                }
            })
        });
}

/// Multiply interleaved RGB by per-channel gains.
pub fn apply_gains_rgb(samples: &mut [f32], gains: [f32; 3]) {
    samples.par_chunks_mut(3).for_each(|px| {
        for (s, g) in px.iter_mut().zip(gains) {
            *s *= g;
        }
    });
}

/// Clip white-balanced camera samples at `ceiling`.
///
/// A saturated sensor channel carries no information, and after gains it
/// sits above 1.0 while the others do not, which the matrix then turns into
/// magenta. Clipping at 1.0 here, in camera space, sends fully blown pixels
/// to neutral. After reconstruction the ceiling is the brightest channel's
/// saturation instead, since the clipped channels have been filled in.
pub fn clip_highlights(samples: &mut [f32], ceiling: f32) {
    samples.par_iter_mut().for_each(|s| *s = s.min(ceiling));
}

/// Bilinear demosaic: each missing color is the mean of that color's
/// samples in the 3x3 neighborhood. Edges use the neighbors that exist.
///
/// The placeholder demosaic. It is correct, general over any RGB pattern,
/// and soft; a proper algorithm (RCD, AMaZE) replaces it later, tested
/// against this on flat fields where they must agree.
pub fn demosaic_bilinear(
    samples: &[f32],
    width: usize,
    height: usize,
    pattern: &CfaPattern,
) -> Vec<f32> {
    let mut out = vec![0.0f32; width * height * 3];
    out.par_chunks_mut(width * 3)
        .enumerate()
        .for_each(|(y, row)| {
            for (x, px) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                *px = bilinear_pixel(samples, width, height, pattern, y, x);
            }
        });
    out
}

/// One pixel of [`demosaic_bilinear`], for algorithms that fill their
/// border with it without wanting the whole frame.
pub(crate) fn bilinear_pixel(
    samples: &[f32],
    width: usize,
    height: usize,
    pattern: &CfaPattern,
    y: usize,
    x: usize,
) -> [f32; 3] {
    let own = pattern
        .color_at(y, x)
        .rgb_index()
        .expect("RGB pattern checked by caller");
    let mut sum = [0.0f32; 3];
    let mut count = [0u32; 3];
    let y0 = y.saturating_sub(1);
    let y1 = (y + 1).min(height - 1);
    let x0 = x.saturating_sub(1);
    let x1 = (x + 1).min(width - 1);
    for ny in y0..=y1 {
        for nx in x0..=x1 {
            if ny == y && nx == x {
                continue;
            }
            let c = pattern
                .color_at(ny, nx)
                .rgb_index()
                .expect("RGB pattern checked by caller");
            sum[c] += samples[ny * width + nx];
            count[c] += 1;
        }
    }
    std::array::from_fn(|c| {
        if c == own {
            samples[y * width + x]
        } else if count[c] > 0 {
            sum[c] / count[c] as f32
        } else {
            wider_mean(samples, width, height, pattern, y, x, c)
        }
    })
}

/// The mean of color `c` in the 5x5 round (`y`, `x`), for a site whose
/// 3x3 holds none of it: never in a Bayer frame of two rows and columns
/// or more, but at a corner of an X-Trans frame, which can be all
/// green. Zero where the 5x5 holds none either.
fn wider_mean(
    samples: &[f32],
    width: usize,
    height: usize,
    pattern: &CfaPattern,
    y: usize,
    x: usize,
    c: usize,
) -> f32 {
    let mut sum = 0.0f32;
    let mut count = 0u32;
    for ny in y.saturating_sub(2)..=(y + 2).min(height - 1) {
        for nx in x.saturating_sub(2)..=(x + 2).min(width - 1) {
            if pattern.color_at(ny, nx).rgb_index() == Some(c) {
                sum += samples[ny * width + nx];
                count += 1;
            }
        }
    }
    if count > 0 { sum / count as f32 } else { 0.0 }
}

/// `f` run on `row`, with `row` handed across a call.
///
/// A row that comes out of rayon's `enumerate` or `zip` arrives inside
/// a tuple, and a reference loaded from memory carries no promise that
/// it is distinct from anything else: every write to the row then makes
/// the compiler read again whatever the loop reads through the
/// closure's captures, a level pattern's fields or a slice's length,
/// and can keep the loop from vectorizing. As the argument of a
/// function that is not inlined the row is `noalias`, and `f`, inlined
/// into it, is compiled knowing its writes touch nothing else.
///
/// The `#[inline(never)]` is what does the work, at least for the
/// blur: with `#[inline(always)]` the levels and the gains keep their
/// gain, since LLVM turns a `noalias` argument into scope metadata when
/// it inlines, but the blur goes back to what it was without this.
/// Measured with `#[inline(always)]` only (the blur 0.128 to 0.154 s
/// at one thread); plain `#[inline]` was not measured, so leave this.
///
/// Worth it only where a measurement says so; see the notes' section
/// on the tile-write audit (§165).
#[inline(never)]
pub(crate) fn own_row<T, R>(row: &mut [T], f: impl FnOnce(&mut [T]) -> R) -> R {
    f(row)
}

/// Apply a 3x3 matrix given as columns (`cols[c][r]`) to interleaved RGB.
pub fn apply_matrix(rgb: &mut [f32], cols: [[f32; 3]; 3]) {
    rgb.par_chunks_mut(3).for_each(|px| {
        let [r, g, b] = [px[0], px[1], px[2]];
        for (ch, out) in px.iter_mut().enumerate() {
            *out = cols[0][ch] * r + cols[1][ch] * g + cols[2][ch] * b;
        }
    });
}

/// One pixel through [`apply_matrix`]'s matrix, the same sums in the
/// same order.
#[inline]
fn matrix_pixel(cols: [[f32; 3]; 3], [r, g, b]: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|ch| cols[0][ch] * r + cols[1][ch] * g + cols[2][ch] * b)
}

/// Rotate or flip an image into display orientation.
pub fn orient(image: WorkingImage, orientation: Orientation) -> WorkingImage {
    if orientation == Orientation::Normal {
        return image;
    }
    orient_through(image, orientation, |px| px, |_, _| ())
}

/// [`apply_matrix`] then [`orient`], in one pass when there is a turn:
/// the matrix is the pixel's alone, so it goes in as the turn copies.
fn orient_matrixed(
    mut image: WorkingImage,
    orientation: Orientation,
    cols: [[f32; 3]; 3],
) -> WorkingImage {
    if orientation == Orientation::Normal {
        apply_matrix(&mut image.data, cols);
        return image;
    }
    orient_through(image, orientation, |px| matrix_pixel(cols, px), |_, _| ())
}

/// Where a run of pixels sits in a picture: its first pixel's column
/// and row, and the step from each pixel to the next.
#[derive(Clone, Copy)]
pub(crate) struct Run {
    x: usize,
    y: usize,
    step: (isize, isize),
}

impl Run {
    /// Row `y` from its left end.
    pub(crate) fn along_row(y: usize) -> Self {
        let step = (1, 0);
        Self { x: 0, y, step }
    }

    /// The column and row of the run's pixel `i`, which is in the
    /// picture.
    #[inline(always)]
    pub(crate) fn at(self, i: usize) -> (usize, usize) {
        let along = |from: usize, step: isize| from.wrapping_add_signed(step * i as isize);
        (along(self.x, self.step.0), along(self.y, self.step.1))
    }
}

/// [`orient`] with each pixel taken through `first` as it is copied, and
/// then `rest` run on the row it lands in; in place when there is no
/// turn. `rest` is also given where the row's pixels were before the
/// turn.
fn orient_through(
    mut image: WorkingImage,
    orientation: Orientation,
    first: impl Fn([f32; 3]) -> [f32; 3] + Sync,
    rest: impl Fn(Run, &mut [[f32; 3]]) + Sync,
) -> WorkingImage {
    let (w, h) = (image.width, image.height);
    if orientation == Orientation::Normal {
        image
            .data
            .par_chunks_mut(w.max(1) * 3)
            .enumerate()
            .for_each(|(y, row)| {
                let row = row.as_chunks_mut::<3>().0;
                for px in row.iter_mut() {
                    *px = first(*px);
                }
                rest(Run::along_row(y), row);
            });
        return image;
    }
    let swaps = matches!(
        orientation,
        Orientation::Transpose
            | Orientation::Rotate90
            | Orientation::Transverse
            | Orientation::Rotate270
    );
    let (ow, oh) = if swaps { (h, w) } else { (w, h) };
    // Source coordinates for each output pixel.
    let source = |ox: usize, oy: usize| -> (usize, usize) {
        match orientation {
            Orientation::Normal => (ox, oy),
            Orientation::FlipHorizontal => (w - 1 - ox, oy),
            Orientation::Rotate180 => (w - 1 - ox, h - 1 - oy),
            Orientation::FlipVertical => (ox, h - 1 - oy),
            Orientation::Transpose => (oy, ox),
            Orientation::Rotate90 => (oy, h - 1 - ox),
            Orientation::Transverse => (w - 1 - oy, h - 1 - ox),
            Orientation::Rotate270 => (w - 1 - oy, ox),
        }
    };
    let mut out = WorkingImage::new(ow, oh);
    out.data
        .par_chunks_mut(ow * 3)
        .enumerate()
        .for_each(|(oy, row)| {
            let row = row.as_chunks_mut::<3>().0;
            for (ox, px) in row.iter_mut().enumerate() {
                let (sx, sy) = source(ox, oy);
                let at = (sy * w + sx) * 3;
                *px = first([image.data[at], image.data[at + 1], image.data[at + 2]]);
            }
            let (x, y) = source(0, oy);
            let next = if ow > 1 { source(1, oy) } else { (x, y) };
            let step = (next.0 as isize - x as isize, next.1 as isize - y as isize);
            rest(Run { x, y, step }, row);
        });
    out
}

#[cfg(test)]
mod timing;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::color::tests::rec2020_camera_matrix;
    use crate::dcp::HueSatMap;
    use crate::raw::{Calibration, CfaColor, LevelPattern, Levels, Samples};

    /// A 4x4 RGGB frame: black 100, white 1100, sensor values chosen so the
    /// normalized red is 0.5, green 1.0 and blue 0.25 everywhere. The camera
    /// is Rec.2020 itself and the as-shot gains (2, 1, 4) balance it.
    pub(crate) fn flat_frame() -> RawFrame {
        let pattern = CfaPattern::rggb();
        let mut samples = Vec::new();
        for y in 0..4 {
            for x in 0..4 {
                samples.push(match pattern.color_at(y, x) {
                    CfaColor::Red => 600u16,
                    CfaColor::Green => 1100,
                    CfaColor::Blue => 350,
                    CfaColor::Other(_) => unreachable!(),
                });
            }
        }
        RawFrame {
            make: "Test".into(),
            model: "Cam".into(),
            other_names: Vec::new(),
            width: 4,
            height: 4,
            channels: 1,
            layout: SensorLayout::Cfa(pattern),
            samples: Samples::U16(samples),
            levels: Levels {
                black: LevelPattern::uniform(100.0, 1),
                white: LevelPattern::uniform(1100.0, 1),
                black_deltas: None,
                saturation: None,
            },
            as_shot_coefficients: Some([2.0, 1.0, 4.0]),
            calibrations: vec![Calibration {
                illuminant: 21,
                color_matrix: rec2020_camera_matrix(),
                forward_matrix: None,
            }],
            crop: None,
            orientation: Orientation::Normal,
            shot: Default::default(),
            dng: Default::default(),
        }
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    /// A monochrome sensor's frame as its DNG decodes: one channel,
    /// black 100, white 1100, no calibration, its photosites `at`.
    pub(crate) fn mono_frame(
        width: usize,
        height: usize,
        at: impl Fn(usize, usize) -> u16,
    ) -> RawFrame {
        let at = &at;
        RawFrame {
            make: "Test".into(),
            model: "Mono".into(),
            other_names: Vec::new(),
            width,
            height,
            channels: 1,
            layout: SensorLayout::Monochrome,
            samples: Samples::U16(
                (0..height)
                    .flat_map(|y| (0..width).map(move |x| at(y, x)))
                    .collect(),
            ),
            levels: Levels {
                black: LevelPattern::uniform(100.0, 1),
                white: LevelPattern::uniform(1100.0, 1),
                black_deltas: None,
                saturation: None,
            },
            as_shot_coefficients: Some([1.0; 3]),
            calibrations: Vec::new(),
            crop: None,
            orientation: Orientation::Normal,
            shot: Default::default(),
            dng: Default::default(),
        }
    }

    /// A monochrome frame develops to a neutral grey: three equal
    /// channels, each its photosite's normalized level, at the neutral
    /// white balance its as-shot is.
    #[test]
    fn a_monochrome_frame_develops_to_its_levels_in_grey() {
        let frame = mono_frame(8, 6, |y, x| 100 + ((y * 8 + x) * 17 % 1000) as u16);
        let developed = develop(&frame, &DevelopSettings::default()).unwrap();
        assert_eq!(developed.white_balance.coefficients_f32(), [1.0; 3]);
        assert!((developed.white_balance.temp_tint.cct - 6504.0).abs() < 10.0);
        assert_eq!(developed.demosaic, None);
        let levels = normalize_levels(&frame);
        for (px, want) in developed.image.pixels().zip(levels) {
            for v in px {
                assert!((v - want).abs() < 1e-6, "{px:?} for {want}");
            }
        }
        // The reduced develop has nothing to bin: the full one.
        let reduced =
            reduced::develop_reduced_by(&frame, &DevelopSettings::default(), None, 2).unwrap();
        assert_eq!(reduced.bin, 1);
        assert_eq!(reduced.developed.image.data, developed.image.data);
        // The camera space develop is the same plane, three times.
        let camera = demosaic(&frame, &DevelopSettings::default()).unwrap();
        for (a, b) in camera.image.data.iter().zip(&developed.image.data) {
            assert!((a - b).abs() < 1e-6);
        }
    }

    /// No white tints a monochrome frame: a 3000 K light with a tint,
    /// or a color camera's profile, and it develops grey at its levels,
    /// as at As shot. A color frame under the same white still moves.
    #[test]
    fn no_white_tints_a_monochrome_frame() {
        let frame = mono_frame(8, 6, |y, x| 150 + ((y * 8 + x) * 23 % 900) as u16);
        let warm = WhitePoint::TempTint(rawcolor::TempTint {
            cct: 3000.0,
            duv: 0.01,
        });
        let shot = develop(&frame, &DevelopSettings::default()).unwrap();
        let color_profile =
            std::sync::Arc::new(crate::color::Profile::from_frame(&flat_frame()).unwrap());
        for settings in [
            DevelopSettings {
                white_point: warm,
                ..Default::default()
            },
            DevelopSettings {
                white_point: WhitePoint::Coefficients([2.0, 1.0, 1.5]),
                profile: Some(color_profile.clone()),
                ..Default::default()
            },
        ] {
            let got = develop(&frame, &settings).unwrap();
            assert_eq!(got.white_balance.coefficients_f32(), [1.0; 3]);
            assert_eq!(got.image.data, shot.image.data);
        }
        let color = flat_frame();
        let at_shot = develop(&color, &DevelopSettings::default()).unwrap();
        let at_warm = develop(
            &color,
            &DevelopSettings {
                white_point: warm,
                ..Default::default()
            },
        )
        .unwrap();
        assert_ne!(at_warm.image.data, at_shot.image.data);
    }

    /// Its noise is measured on the plane, the same in each channel at
    /// a photosite's variance; the denoise takes it down and keeps the
    /// channels equal. A hot photosite is repaired against it.
    #[test]
    fn a_monochrome_frame_is_measured_denoised_and_repaired() {
        let (w, h, level, sigma) = (128, 128, 0.2f32, 0.01f32);
        let mut g = noise::tests::Gauss(11);
        let noisy: Vec<u16> = (0..w * h)
            .map(|_| (100.0 + 1000.0 * (level + sigma * g.next())).round() as u16)
            .collect();
        let mut frame = mono_frame(w, h, |y, x| noisy[y * w + x]);
        let Samples::U16(v) = &mut frame.samples else {
            unreachable!()
        };
        v[60 * w + 60] = 1100;

        let prepared = prepare(&frame, &DevelopSettings::default(), true).unwrap();
        let model = prepared.noise.unwrap().model;
        let photosite = sigma * sigma;
        for c in 0..3 {
            let got = model.variance(c, level);
            assert!(
                (got / photosite - 1.0).abs() < 0.2,
                "channel {c}: {got} for {photosite}"
            );
        }
        assert_eq!(model.a[0], model.a[1]);
        assert_eq!(prepared.hot_pixels.unwrap().hot, 1);
        let at = (60 * w + 60) * 3;
        assert!(prepared.samples[at] < level + 6.0 * sigma);

        let plain = develop(&frame, &DevelopSettings::default()).unwrap();
        let denoised = develop(
            &frame,
            &DevelopSettings {
                denoise: Some(denoise::DenoiseOptions::default()),
                ..Default::default()
            },
        )
        .unwrap();
        let spread = |image: &WorkingImage| {
            let n = (image.width * image.height) as f32;
            let mean = image.pixels().map(|p| p[1]).sum::<f32>() / n;
            (image.pixels().map(|p| (p[1] - mean).powi(2)).sum::<f32>() / n).sqrt()
        };
        assert!(denoised.denoise.is_some());
        assert!(
            spread(&denoised.image) < 0.5 * spread(&plain.image),
            "{} of {}",
            spread(&denoised.image),
            spread(&plain.image)
        );
        for px in denoised.image.pixels() {
            assert!((px[0] - px[1]).abs() < 1e-6 && (px[2] - px[1]).abs() < 1e-6);
        }
    }

    #[test]
    fn levels_normalize_per_position() {
        let frame = flat_frame();
        let n = normalize_levels(&frame);
        assert!(close(n[0], 0.5), "red {}", n[0]);
        assert!(close(n[1], 1.0), "green {}", n[1]);
        assert!(close(n[5], 0.25), "blue {}", n[5]);

        // A per-cell black pattern is honored.
        let mut frame = flat_frame();
        frame.levels.black = LevelPattern::new(2, 2, 1, vec![100.0, 100.0, 100.0, 300.0]).unwrap();
        let n = normalize_levels(&frame);
        assert!(
            close(n[5], 50.0 / 800.0),
            "blue with its own black {}",
            n[5]
        );
    }

    /// A frame of 9x7 samples counting up, with a 2x2 black pattern and
    /// differences along an active area that starts at (1, 2).
    fn delta_frame() -> RawFrame {
        let (width, height) = (9, 7);
        let mut frame = flat_frame();
        frame.width = width;
        frame.height = height;
        frame.samples = Samples::U16((0..width * height).map(|i| 400 + 7 * i as u16).collect());
        frame.levels.black = LevelPattern::new(2, 2, 1, vec![100.0, 110.0, 120.0, 130.0]).unwrap();
        frame.levels.black_deltas = Some(BlackDeltas {
            area: Rect {
                x: 1,
                y: 2,
                width: 7,
                height: 4,
            },
            columns: vec![1.5, -2.0, 3.0, 0.5, -1.0, 4.0, 2.5],
            rows: vec![-3.0, 6.0, 0.0, 2.0],
        });
        frame
    }

    #[test]
    fn black_deltas_go_on_each_sample_and_the_range_starts_at_their_highest() {
        let frame = delta_frame();
        let n = normalize_levels(&frame);
        let deltas = frame.levels.black_deltas.as_ref().unwrap();
        let Samples::U16(raw) = &frame.samples else {
            unreachable!()
        };
        // Per sample, written out: the black is the pattern's plus the
        // column's and the row's difference (zero outside the area); the
        // range runs from the highest black that pattern position takes
        // anywhere in the area.
        for y in 0..frame.height {
            for x in 0..frame.width {
                let column = if (1..8).contains(&x) {
                    deltas.columns[x - 1]
                } else {
                    0.0
                };
                let row = if (2..6).contains(&y) {
                    deltas.rows[y - 2]
                } else {
                    0.0
                };
                let pattern = frame.levels.black.at(y, x, 0);
                let highest_column = (1..8)
                    .filter(|c| c % 2 == x % 2)
                    .map(|c| deltas.columns[c - 1])
                    .fold(f32::MIN, f32::max);
                let highest_row = (2..6)
                    .filter(|r| r % 2 == y % 2)
                    .map(|r| deltas.rows[r - 2])
                    .fold(f32::MIN, f32::max);
                let black = pattern + column + row;
                assert_eq!(frame.levels.black_at(y, x, 0), black);
                let range = 1100.0 - pattern - highest_column - highest_row;
                let want = ((f32::from(raw[y * frame.width + x]) - black) / range).clamp(0.0, 1.0);
                let got = n[y * frame.width + x];
                assert!(close(got, want), "({x}, {y}): {got} != {want}");
            }
        }
    }

    #[test]
    fn zero_black_deltas_normalize_as_none() {
        let mut frame = delta_frame();
        let none = {
            let mut f = frame.clone();
            f.levels.black_deltas = None;
            normalize_levels(&f)
        };
        let d = frame.levels.black_deltas.as_mut().unwrap();
        d.columns
            .iter_mut()
            .chain(d.rows.iter_mut())
            .for_each(|v| *v = 0.0);
        assert_eq!(normalize_levels(&frame), none);
    }

    /// With a black of one value, the highest black of each position is
    /// the plane's, so the scale is the DNG specification's exactly:
    /// rawler's own mapping is the reference.
    #[test]
    fn black_deltas_map_as_rawler_maps_them_under_one_black() {
        use ::rawler::formats::tiff::SRational;
        use ::rawler::imgop::{Dim2, Point};
        use ::rawler::rawimage::{BlackLevel, WhiteLevel};
        let mut frame = delta_frame();
        frame.levels.black = LevelPattern::uniform(100.0, 1);
        let deltas = frame.levels.black_deltas.clone().unwrap();
        let rationals = |v: &[f32]| {
            v.iter()
                .map(|d| SRational::new((d * 2.0) as i32, 2))
                .collect::<Vec<_>>()
        };
        let black = BlackLevel::new(&[100u16], 1, 1, 1)
            .with_deltas(rationals(&deltas.columns), rationals(&deltas.rows));
        let area = ::rawler::imgop::Rect::new(
            Point::new(deltas.area.x, deltas.area.y),
            Dim2::new(deltas.area.width, deltas.area.height),
        );
        let Samples::U16(raw) = &frame.samples else {
            unreachable!()
        };
        let pixels = ::rawler::pixarray::PixU16::new_with(raw.clone(), frame.width, frame.height);
        let want = ::rawler::imgop::blacklevel::rescale(
            &pixels,
            &black,
            &WhiteLevel::new(vec![1100]),
            area,
            None,
        )
        .unwrap();
        let got = normalize_levels(&frame);
        for (i, (g, w)) in got.iter().zip(&want).enumerate() {
            assert!(close(*g, w.min(1.0)), "sample {i}: {g} != {w}");
        }
    }

    #[test]
    fn a_dngs_gain_maps_go_on_the_mosaic() {
        let settings = DevelopSettings {
            hot_pixels: None,
            chromatic_aberration: None,
            ..Default::default()
        };
        let plain = demosaic(&flat_frame(), &settings).unwrap();
        let mut frame = flat_frame();
        frame.dng.mosaic = vec![crate::opcodes::MosaicOp::GainMap(crate::opcodes::even_map(
            4,
            4,
            2,
            2,
            |_, _| 0.5,
        ))];
        let halved = demosaic(&frame, &settings).unwrap();
        for (a, b) in plain.image.data.iter().zip(&halved.image.data) {
            assert!(close(*a * 0.5, *b), "{a} halved is not {b}");
        }
        assert!(plain.image.data.iter().any(|v| *v > 0.1));
    }

    /// With the file's shading off (Vignetting Off) a DNG's gain maps,
    /// in either list, are left out and nothing else is: the frame
    /// develops, demosaics, and develops reduced to the bit as the same
    /// file with no map, its warp still run.
    #[test]
    fn a_dngs_shading_off_is_the_file_without_its_maps() {
        use crate::opcodes::{MosaicOp, PostOp, Warp, WarpPlane};
        let mut plain = flat_frame();
        if let Samples::U16(s) = &mut plain.samples {
            for v in s.iter_mut() {
                *v = 100 + (*v - 100) / 2;
            }
        }
        let mut lens = WarpPlane::identity();
        lens.radial[2] = 0.03;
        plain.dng.post = vec![PostOp::Warp(Warp {
            planes: vec![lens],
            center_x: 0.5,
            center_y: 0.5,
            reciprocal: false,
        })];
        let mut mapped = plain.clone();
        mapped.dng.mosaic = vec![MosaicOp::GainMap(crate::opcodes::even_map(
            4,
            4,
            2,
            2,
            |x, y| 0.6 + 0.1 * (x + y) as f32,
        ))];
        let mut post = crate::opcodes::even_map(4, 4, 2, 2, |x, _| 0.7 + 0.2 * x as f32);
        post.planes = 3;
        mapped.dng.post.insert(0, PostOp::GainMap(post));
        let on = DevelopSettings {
            hot_pixels: None,
            chromatic_aberration: None,
            ..Default::default()
        };
        let off = DevelopSettings {
            file_shading: false,
            ..on.clone()
        };
        let bits = |v: &[f32]| v.iter().map(|s| s.to_bits()).collect::<Vec<_>>();
        let develop_of = |f: &RawFrame, s: &DevelopSettings| develop(f, s).unwrap().image.data;
        assert_eq!(
            bits(&develop_of(&mapped, &off)),
            bits(&develop_of(&plain, &on))
        );
        assert_ne!(
            bits(&develop_of(&mapped, &on)),
            bits(&develop_of(&plain, &on)),
            "the maps act when on"
        );
        let demosaic_of = |f: &RawFrame, s: &DevelopSettings| demosaic(f, s).unwrap().image.data;
        assert_eq!(
            bits(&demosaic_of(&mapped, &off)),
            bits(&demosaic_of(&plain, &on))
        );
        let reduced_of = |f: &RawFrame, s: &DevelopSettings| {
            reduced::develop_reduced_by(f, s, None, 2)
                .unwrap()
                .developed
                .image
                .data
        };
        assert_eq!(
            bits(&reduced_of(&mapped, &off)),
            bits(&reduced_of(&plain, &on))
        );
        // The plain file has nothing for the switch to leave.
        assert_eq!(
            bits(&develop_of(&plain, &off)),
            bits(&develop_of(&plain, &on))
        );
    }

    /// `develop` applies `OpcodeList3` gain maps after demosaicing and
    /// clamps each channel at the develop's ceiling so a blown corner
    /// stays neutral even when the map's per-channel gains differ.
    #[test]
    fn a_dngs_post_gain_maps_go_on_the_develop() {
        let settings = DevelopSettings {
            highlights: HighlightMode::Clip,
            hot_pixels: None,
            chromatic_aberration: None,
            ..Default::default()
        };
        // The flat frame at half its level: every sample under the
        // white, since a clipped one is held at it (below).
        let mut frame = flat_frame();
        if let Samples::U16(s) = &mut frame.samples {
            for v in s.iter_mut() {
                *v = 100 + (*v - 100) / 2;
            }
        }
        let plain = develop(&frame, &settings).unwrap();
        let mut half = crate::opcodes::even_map(4, 4, 2, 2, |_, _| 0.5);
        half.planes = 3;
        frame.dng.post = vec![crate::opcodes::PostOp::GainMap(half)];
        let halved = develop(&frame, &settings).unwrap();
        for (a, b) in plain.image.data.iter().zip(&halved.image.data) {
            assert!(close(*a * 0.5, *b), "{a} halved is not {b}");
        }
        assert!(plain.image.data.iter().any(|v| *v > 0.1));

        // 24x24 frame: left half (x < 12) unclipped 0.5 grey, right half (x >= 12) blown white.
        let pattern = CfaPattern::rggb();
        let (w, h) = (24, 24);
        let mut samples = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                samples.push(if x >= 12 {
                    1100u16
                } else {
                    match pattern.color_at(y, x) {
                        CfaColor::Red => 350,
                        CfaColor::Green => 600,
                        CfaColor::Blue => 225,
                        CfaColor::Other(_) => unreachable!(),
                    }
                });
            }
        }
        let mut map = crate::opcodes::even_map(w as u32, h as u32, 1, 1, |_, _| 1.0);
        map.plane = 0;
        map.planes = 3;
        map.map_planes = 3;
        map.gains = vec![1.8, 1.4, 2.0];
        let mut blown = flat_frame();
        blown.width = w;
        blown.height = h;
        blown.samples = Samples::U16(samples);
        blown.dng.post = vec![crate::opcodes::PostOp::GainMap(map)];

        let px = |dev: &Developed, x: usize, y: usize| -> [f32; 3] {
            let i = (y * w + x) * 3;
            [
                dev.image.data[i],
                dev.image.data[i + 1],
                dev.image.data[i + 2],
            ]
        };

        for (mode, expected_clip) in [
            (HighlightMode::Clip, 1.0f32),
            (HighlightMode::InpaintOpposed, 4.0f32),
        ] {
            let dev = develop(
                &blown,
                &DevelopSettings {
                    highlights: mode,
                    hot_pixels: None,
                    chromatic_aberration: None,
                    ..Default::default()
                },
            )
            .unwrap();
            let mut expected_unclipped = vec![0.5 * 1.8, 0.5 * 1.4, 0.5 * 2.0];
            apply_matrix(&mut expected_unclipped, dev.white_balance.matrix_f32());
            let unclipped = px(&dev, 4, 12);
            assert!(
                close(unclipped[0], expected_unclipped[0])
                    && close(unclipped[1], expected_unclipped[1])
                    && close(unclipped[2], expected_unclipped[2]),
                "{mode:?} unclipped {unclipped:?} != {expected_unclipped:?}"
            );
            let corner = px(&dev, 23, 23);
            assert!(
                close(corner[0], expected_clip)
                    && close(corner[1], expected_clip)
                    && close(corner[2], expected_clip),
                "{mode:?} corner {corner:?} != {expected_clip}"
            );
        }

        // Gains under one hold a blown corner at its clip too, where
        // they still darken the grey beside it.
        let Some(crate::opcodes::PostOp::GainMap(map)) = blown.dng.post.first_mut() else {
            unreachable!()
        };
        map.gains = vec![0.8, 0.9, 0.95];
        let dev = develop(&blown, &settings).unwrap();
        let mut expected_unclipped = vec![0.5 * 0.8, 0.5 * 0.9, 0.5 * 0.95];
        apply_matrix(&mut expected_unclipped, dev.white_balance.matrix_f32());
        let unclipped = px(&dev, 4, 12);
        assert!(
            (0..3).all(|c| close(unclipped[c], expected_unclipped[c])),
            "unclipped {unclipped:?} != {expected_unclipped:?}"
        );
        let corner = px(&dev, 23, 23);
        assert!(corner.iter().all(|v| close(*v, 1.0)), "corner {corner:?}");
    }

    /// A merge's prepare is unclipped: its ceiling is the largest gain,
    /// where each channel clips at its own. The file's gain maps hold
    /// each channel at its own clip, as [`demosaic`] does, so a sample
    /// the sensor saturated stays at its clip under a gain below one;
    /// held at the largest gain, it would fall under its clip and read
    /// as unclipped. A clipped prepare holds all three at its cut.
    #[test]
    fn an_unclipped_prepare_holds_each_channel_at_its_own_clip() {
        let settings = DevelopSettings {
            highlights: HighlightMode::Clip,
            hot_pixels: None,
            chromatic_aberration: None,
            ..Default::default()
        };
        let mut frame = flat_frame();
        let mut map = crate::opcodes::even_map(4, 4, 1, 1, |_, _| 0.8);
        map.planes = 3;
        frame.dng.post = vec![crate::opcodes::PostOp::GainMap(map)];
        let prepared = prepare_unclipped(&frame, &settings, false).unwrap();
        assert!(!prepared.clipped);
        assert_eq!(prepared.gains, [2.0, 1.0, 4.0]);
        assert_eq!(prepared.ceiling, 4.0);
        assert_eq!(prepared.warp_limit(), prepared.gains);
        // Each channel saturated at its balanced clip, then a grey
        // under every clip.
        let mut rgb = vec![2.0, 1.0, 4.0, 0.5, 0.5, 0.5];
        apply_dng_warps(&frame, &mut rgb, (2, 1), 1, prepared.warp_limit(), true);
        assert_eq!(&rgb[..3], &[2.0, 1.0, 4.0], "the clips are held");
        assert!(rgb[3..].iter().all(|v| close(*v, 0.4)), "{rgb:?}");
        // The largest gain alone as the limit lets red and green fall.
        let mut loose = vec![2.0, 1.0, 4.0];
        apply_dng_warps(&frame, &mut loose, (1, 1), 1, [prepared.ceiling; 3], true);
        assert!(loose[0] < 2.0 && loose[1] < 1.0, "{loose:?}");

        let clipped = prepare(&frame, &settings, false).unwrap();
        assert!(clipped.clipped);
        assert_eq!(
            clipped.warp_limit(),
            [clipped.ceiling * clipped.headroom; 3]
        );
    }

    /// A DNG's sample maps go on the linear samples: a polynomial of
    /// half the sample develops as the frame at half its gain.
    #[test]
    fn a_dngs_sample_maps_go_on_the_mosaic() {
        use crate::opcodes::{Curve, MosaicOp, whole_remap};
        let settings = DevelopSettings {
            hot_pixels: None,
            chromatic_aberration: None,
            ..Default::default()
        };
        let plain = demosaic(&flat_frame(), &settings).unwrap();
        let mut frame = flat_frame();
        frame.dng.mosaic = vec![MosaicOp::Remap(whole_remap(
            0,
            1,
            Curve::Polynomial(vec![0.0, 0.5]),
        ))];
        let halved = demosaic(&frame, &settings).unwrap();
        for (a, b) in plain.image.data.iter().zip(&halved.image.data) {
            assert!(close(*a * 0.5, *b), "{a} halved is not {b}");
        }
        assert!(plain.image.data.iter().any(|v| *v > 0.1));
    }

    /// A linear frame's three sample maps reach their own planes: a
    /// Lightroom merge's case, one polynomial a plane, the second
    /// list's coordinates placed by the crop. A crop that starts
    /// before the list's area leaves them, said in the log.
    #[test]
    fn a_linear_frames_sample_maps_reach_their_planes() {
        use crate::opcodes::{Curve, MosaicOp, Remap};
        let settings = DevelopSettings {
            hot_pixels: None,
            chromatic_aberration: None,
            ..Default::default()
        };
        let mut frame = flat_frame();
        frame.layout = SensorLayout::Linear;
        frame.channels = 3;
        frame.levels = Levels {
            black: LevelPattern::uniform(0.0, 3),
            white: LevelPattern::uniform(1000.0, 3),
            black_deltas: None,
            saturation: None,
        };
        frame.samples = Samples::U16(vec![500; 4 * 4 * 3]);
        let plain = demosaic(&frame, &settings).unwrap();
        // Each plane its own curve, over the rows and columns from
        // (1, 1) of the list's image, which the crop starts at.
        let curve = |plane: u32, k: f64| {
            MosaicOp::Remap(Remap {
                top: 1,
                left: 1,
                bottom: u32::MAX,
                right: u32::MAX,
                plane,
                planes: 1,
                row_pitch: 1,
                col_pitch: 1,
                curve: Curve::Polynomial(vec![0.0, k]),
            })
        };
        frame.dng.mosaic = vec![curve(0, 0.5), curve(1, 1.0), curve(2, 2.0)];
        frame.dng.opcode_area = Some(Rect {
            x: 0,
            y: 0,
            width: 4,
            height: 4,
        });
        frame.crop = Some(Rect {
            x: 1,
            y: 1,
            width: 3,
            height: 3,
        });
        let mapped = demosaic(&frame, &settings).unwrap();
        assert_eq!(mapped.image.width, 3);
        let plain_px = &plain.image.data[..3];
        for px in mapped.image.data.chunks(3) {
            for (c, (m, p)) in px.iter().zip(plain_px).enumerate() {
                let k = [0.5, 1.0, 2.0][c];
                assert!(close(*m, (p * k).min(1.0)), "plane {c}: {m} != {p} * {k}");
            }
        }
        // The crop starts before the list's area: nothing applied.
        frame.dng.opcode_area = Some(Rect {
            x: 2,
            y: 2,
            width: 2,
            height: 2,
        });
        let left = demosaic(&frame, &settings).unwrap();
        for px in left.image.data.chunks(3) {
            for (m, p) in px.iter().zip(plain_px) {
                assert!(close(*m, *p), "{m} != {p}");
            }
        }
    }

    /// A DNG's bad photosites are made again on the mosaic: a listed
    /// blue stuck at the white and a red at the list's constant develop
    /// as the frame with none stuck. The second list's points are in
    /// the active area's coordinates.
    #[test]
    fn a_dngs_bad_pixels_are_made_again() {
        use crate::opcodes::{BadPixels, MosaicOp, OpcodeList};
        let settings = DevelopSettings {
            hot_pixels: None,
            chromatic_aberration: None,
            ..Default::default()
        };
        let plain = demosaic(&flat_frame(), &settings).unwrap();
        let mut frame = flat_frame();
        let Samples::U16(samples) = &mut frame.samples else {
            unreachable!()
        };
        samples[5] = 1100;
        samples[10] = 1099;
        let listed = |row, col| BadPixels::List {
            phase: 0,
            points: vec![[row, col]],
            rects: vec![],
        };
        frame.dng.mosaic = vec![MosaicOp::BadPixels(OpcodeList::One, listed(1, 1))];
        let one = demosaic(&frame, &settings).unwrap();
        assert_ne!(plain.image.data, one.image.data);
        frame.dng.mosaic.push(MosaicOp::BadPixels(
            OpcodeList::One,
            BadPixels::Constant {
                value: 1099,
                phase: 0,
            },
        ));
        let both = demosaic(&frame, &settings).unwrap();
        for (a, b) in plain.image.data.iter().zip(&both.image.data) {
            assert!(close(*a, *b), "{a} is not {b}");
        }

        // The same red listed in the second list, its area the right
        // half of the frame: the red at sensor row 2, column 2 is at
        // the area's column 0.
        frame.dng.opcode_area = Some(Rect {
            x: 2,
            y: 0,
            width: 2,
            height: 4,
        });
        frame.crop = frame.dng.opcode_area;
        frame.dng.mosaic = vec![MosaicOp::BadPixels(OpcodeList::Two, listed(2, 0))];
        let mut clean = flat_frame();
        clean.crop = frame.crop;
        let plain = demosaic(&clean, &settings).unwrap();
        let area = demosaic(&frame, &settings).unwrap();
        for (a, b) in plain.image.data.iter().zip(&area.image.data) {
            assert!(close(*a, *b), "{a} is not {b}");
        }
    }

    /// A monochrome frame's bad photosites are made again as a mosaic's
    /// are, each from the eight beside it: a listed one and one at the
    /// list's constant, a float's as an integer's, and the second list's
    /// in the active area's coordinates under a crop of odd origin.
    #[test]
    fn a_monochrome_dngs_bad_pixels_are_made_again() {
        use crate::opcodes::{BadPixels, MosaicOp, OpcodeList};
        let settings = DevelopSettings {
            hot_pixels: None,
            ..Default::default()
        };
        // Columns 0.1 apart, so the eight beside a photosite have its
        // own level for their median.
        let clean = mono_frame(8, 6, |_, x| 200 + 100 * x as u16);
        let stuck = |at: &[(usize, u16)]| {
            let mut frame = clean.clone();
            let Samples::U16(v) = &mut frame.samples else {
                unreachable!()
            };
            at.iter().for_each(|&(i, s)| v[i] = s);
            frame
        };
        let listed = |row, col| BadPixels::List {
            phase: 0,
            points: vec![[row, col]],
            rects: vec![],
        };
        let same = |frame: &RawFrame, want: &RawFrame| {
            let (a, b) = (develop(frame, &settings), develop(want, &settings));
            let (a, b) = (a.unwrap().image.data, b.unwrap().image.data);
            a.iter().zip(&b).all(|(a, b)| close(*a, *b))
        };
        let mut frame = stuck(&[(8 + 1, 1099), (3 * 8 + 4, 1100)]);
        frame.dng.mosaic = vec![MosaicOp::BadPixels(OpcodeList::One, listed(3, 4))];
        assert!(!same(&frame, &clean));
        frame.dng.mosaic.push(MosaicOp::BadPixels(
            OpcodeList::One,
            BadPixels::Constant {
                value: 1099,
                phase: 0,
            },
        ));
        assert!(same(&frame, &clean));
        let Samples::U16(v) = &frame.samples else {
            unreachable!()
        };
        frame.samples = Samples::F32(v.iter().map(|&s| f32::from(s)).collect());
        assert!(same(&frame, &clean));

        let area = Some(Rect {
            x: 1,
            y: 1,
            width: 6,
            height: 5,
        });
        let mut frame = stuck(&[(3 * 8 + 4, 1100)]);
        frame.dng.opcode_area = area;
        frame.crop = area;
        frame.dng.mosaic = vec![MosaicOp::BadPixels(OpcodeList::Two, listed(2, 3))];
        let mut want = clean.clone();
        want.crop = area;
        assert!(same(&frame, &want));
    }

    /// The second list runs in its file order: a constant before a gain
    /// map is tested on the values before the gain, so a stuck red at
    /// 0.8 is found by its 0.8 and made again before the map halves it.
    #[test]
    fn the_second_list_runs_in_its_order() {
        use crate::opcodes::{BadPixels, MosaicOp, OpcodeList, even_map};
        let settings = DevelopSettings {
            hot_pixels: None,
            chromatic_aberration: None,
            ..Default::default()
        };
        let half = MosaicOp::GainMap(even_map(4, 4, 2, 2, |_, _| 0.5));
        let mut clean = flat_frame();
        clean.dng.mosaic = vec![half.clone()];
        let plain = demosaic(&clean, &settings).unwrap();
        let mut frame = flat_frame();
        let Samples::U16(samples) = &mut frame.samples else {
            unreachable!()
        };
        samples[10] = 900; // (900 - 100) / 1000 = 0.8
        let constant = MosaicOp::BadPixels(
            OpcodeList::Two,
            BadPixels::Constant {
                value: (0.8f32 * 65535.0).round() as u32,
                phase: 0,
            },
        );
        frame.dng.mosaic = vec![constant.clone(), half.clone()];
        let ordered = demosaic(&frame, &settings).unwrap();
        for (a, b) in plain.image.data.iter().zip(&ordered.image.data) {
            assert!(close(*a, *b), "{a} is not {b}");
        }
        // After the map the stuck red is at 0.4 and the constant finds
        // nothing.
        frame.dng.mosaic = vec![half, constant];
        let after = demosaic(&frame, &settings).unwrap();
        assert_ne!(plain.image.data, after.image.data);
    }

    #[test]
    fn bilinear_on_a_flat_field_is_flat() {
        let frame = flat_frame();
        let n = normalize_levels(&frame);
        let rgb = demosaic_bilinear(&n, 4, 4, &CfaPattern::rggb());
        for px in rgb.as_chunks::<3>().0 {
            assert!(
                close(px[0], 0.5) && close(px[1], 1.0) && close(px[2], 0.25),
                "{px:?}"
            );
        }
    }

    #[test]
    fn crop_shifts_the_pattern_with_it() {
        let frame = flat_frame();
        let n = normalize_levels(&frame);
        let rect = Rect {
            x: 1,
            y: 1,
            width: 2,
            height: 2,
        };
        let (c, w, h) = crop_samples(&n, 4, 1, rect);
        assert_eq!((w, h), (2, 2));
        let pattern = CfaPattern::rggb().shifted(1, 1);
        assert_eq!(pattern.color_at(0, 0), CfaColor::Blue);
        let rgb = demosaic_bilinear(&c, w, h, &pattern);
        for px in rgb.as_chunks::<3>().0 {
            assert!(
                close(px[0], 0.5) && close(px[1], 1.0) && close(px[2], 0.25),
                "{px:?}"
            );
        }
    }

    #[test]
    fn matrix_applies_by_columns() {
        let mut rgb = vec![1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
        let cols = [[0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]];
        apply_matrix(&mut rgb, cols);
        assert_eq!(rgb, vec![0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
    }

    /// The matrix taken in with the turn is the matrix and then the
    /// turn, to the bit, for every tag.
    #[test]
    fn the_matrix_with_the_turn_is_the_matrix_then_the_turn() {
        let data: Vec<f32> = (0..3 * 5 * 3).map(|i| (i as f32 * 0.37).sin()).collect();
        let img = WorkingImage::from_data(5, 3, data).unwrap();
        let cols = [[0.9, 0.1, -0.05], [0.2, 1.1, 0.03], [-0.1, -0.2, 1.3]];
        for tag in (1..=8u16).map(|c| Orientation::from_exif(c).unwrap()) {
            let mut matrixed = img.clone();
            apply_matrix(&mut matrixed.data, cols);
            let apart = orient(matrixed, tag);
            let together = orient_matrixed(img.clone(), tag, cols);
            assert_eq!(
                (together.width, together.height),
                (apart.width, apart.height),
                "{tag:?}"
            );
            assert_eq!(together.data, apart.data, "{tag:?}");
        }
    }

    /// The move into the working space in one pass is the matrix, the
    /// profile's map, the gain table map, the look table, and the turn,
    /// each over the whole picture in that order, to the bit: with every
    /// choice of the three that may be off, for every tag. The picture is
    /// not square, so its two sides cannot stand for each other.
    #[test]
    fn the_move_in_one_pass_is_its_stages_in_order() {
        let shifted = |h, s, v| {
            let mut map = HueSatMap::identity(h, s, v);
            for (i, e) in map.data.iter_mut().enumerate() {
                *e = [(i % 7) as f32 - 3.0, 1.0 + (i % 5) as f32 * 0.02, 1.1];
            }
            map
        };
        let profile = |map: bool, look: bool| {
            let map = map.then(|| shifted(6, 4, 1));
            let mut dcp = crate::dcp::tests::test_dcp(map.clone(), map);
            dcp.look = look.then(|| shifted(6, 4, 3));
            std::sync::Arc::new(dcp.profile().unwrap())
        };
        let mut frame = flat_frame();
        frame.crop = Some(Rect {
            x: 0,
            y: 0,
            width: 4,
            height: 2,
        });
        frame.dng.gain_table = Some(std::sync::Arc::new(crate::gain_table::GainTableMap {
            points_v: 2,
            points_h: 2,
            points_n: 2,
            spacing_v: 1.0,
            spacing_h: 1.0,
            origin_v: 0.0,
            origin_h: 0.0,
            weights: [0.2, 0.3, 0.1, 0.1, 0.3],
            gamma: 1.0,
            gains: vec![1.0, 1.5, 2.0, 2.5, 3.0, 3.5, 5.0, 5.5],
        }));
        for on in 0..8 {
            let (map, gains, look) = (on & 1 != 0, on & 2 != 0, on & 4 != 0);
            let settings = DevelopSettings {
                profile: Some(profile(map, look)),
                profile_look: true,
                look_baseline: 0.3,
                gain_table: gains.then_some(0.4),
                ..Default::default()
            };
            for tag in (1..=8u16).map(|c| Orientation::from_exif(c).unwrap()) {
                let mut prepared = prepare(&frame, &settings, false).unwrap();
                prepared.orientation = tag;
                let (w, h) = (prepared.width, prepared.height);
                assert_ne!(w, h);
                let rgb: Vec<f32> = (0..w * h * 3)
                    .map(|i| (i as f32 * 0.37).sin() * 0.7 + 0.5)
                    .collect();

                let mut apart = WorkingImage::from_data(w, h, rgb.clone()).unwrap();
                apply_matrix(&mut apart.data, prepared.white_balance.matrix_f32());
                let the = settings.profile.as_ref().unwrap();
                let cct = prepared.white_balance.temp_tint.cct;
                let before = apart.data.clone();
                if map {
                    let map = the.map_at_cct(cct).unwrap().unwrap();
                    profile::MapStage::new(map).unwrap().apply(&mut apart);
                }
                if gains {
                    let at = prepared.gain_table.as_ref().unwrap();
                    gain_table::apply(&mut apart, at, 0.4);
                }
                if look {
                    let table = (**the.look.as_ref().unwrap()).clone();
                    let stops = 0.3 + the.baseline_exposure_offset.unwrap_or(0.0);
                    let stage = profile::MapStage::look(table, stops).unwrap();
                    stage.apply(&mut apart);
                }
                assert_eq!(
                    apart.data != before,
                    on != 0,
                    "stages {on:03b} do something"
                );
                let apart = orient(apart, tag);

                let together = finish(prepared, rgb, None, None, &settings).unwrap().image;
                assert_eq!(
                    (together.width, together.height),
                    (apart.width, apart.height),
                    "{on:03b} {tag:?}"
                );
                let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
                assert_eq!(bits(&together.data), bits(&apart.data), "{on:03b} {tag:?}");
            }
        }
    }

    /// A frame off a small linear DNG with its own render, and with
    /// `tables` on its IFD 0, its samples a spread of colors.
    fn frame_with_tables(tables: Option<(&HueSatMap, &HueSatMap)>) -> RawFrame {
        use crate::decode::Decoder;
        use crate::testing::own_render::{Linear, linear_dng_with, table_tags};
        let tags = tables.map_or(Vec::new(), |(map, look)| {
            table_tags(&[(21, map.clone())], Some(look))
        });
        let l = Linear {
            level: 9000,
            gain: Some(1.5),
            curve: true,
            baseline: Some(1.0),
        };
        let bytes = linear_dng_with(l, tags);
        let mut frame = crate::decode::RawlerDecoder.decode_bytes(&bytes).unwrap();
        let n = frame.samples.len() as u32;
        // From 4600 to 13500 of 65535: under white through a stop and a
        // gain of 1.5, and inside ProPhoto, so the DNG model's clips,
        // which the finish makes and not the develop, do nothing.
        frame.samples = Samples::U16((0..n).map(|i| (4600 + (i * 7919) % 8900) as u16).collect());
        frame
    }

    /// Two tables that move every color: a hue map with no value axis,
    /// and an sRGB encoded look table with one.
    fn own_tables() -> (HueSatMap, HueSatMap) {
        let stepped = |h, s, v| {
            let mut map = HueSatMap::identity(h, s, v);
            for (i, e) in map.data.iter_mut().enumerate() {
                *e = [
                    (i % 7) as f32 * 2.0 - 6.0,
                    0.7 + (i % 5) as f32 * 0.07,
                    0.98 - (i % 6) as f32 * 0.05,
                ];
            }
            map
        };
        let mut look = stepped(5, 4, 6);
        look.encoding = crate::dcp::Encoding::Srgb;
        (stepped(6, 4, 1), look)
    }

    /// The file's own render with its hue map and its look table is
    /// rawler's reference render of the same tables: the hue map, the
    /// gain table map, then the look table read at the file's exposure.
    /// An exposure under zero is no gain there but a ramp in the tone
    /// curve after the table, so the table is read as at none.
    #[test]
    fn the_files_own_tables_are_the_reference_renders() {
        use ::rawler::camera_profile as reference;
        use ::rawler::dng::profile_render::ProfileRender;
        use ::rawler::imgop::highlights::HighlightMode as Clip;
        let (map, look) = own_tables();
        let dims =
            |m: &HueSatMap| [m.hue_divisions, m.sat_divisions, m.val_divisions].map(|v| v as u32);
        let data = |m: &HueSatMap| m.data.iter().flatten().copied().collect::<Vec<f32>>();
        let profile = reference::CameraProfile {
            hue_sat_map_dims: Some(dims(&map)),
            hue_sat_map_data: [Some(data(&map)), None, None],
            look_table_dims: Some(dims(&look)),
            look_table_data: Some(data(&look)),
            look_table_encoding: Some(1),
            ..Default::default()
        };
        let gains = reference::GainTableMap {
            points: [1, 1, 1],
            spacing: [1.0, 1.0],
            origin: [0.0, 0.0],
            input_weights: [0.0, 0.0, 0.0, 0.0, 1.0],
            gamma: 1.0,
            gain_min: 1.0,
            gain_max: 1.0,
            gains: reference::GainData::F32(vec![1.5]),
        };
        let (with, without) = (
            frame_with_tables(Some((&map, &look))),
            frame_with_tables(None),
        );
        assert!(with.own_render() && with.dng.tables.is_some());
        let (to, from) = color::prophoto_matrices();
        for stops in [1.0f32, 0.0, -1.0] {
            let bare = develop(&without, &DevelopSettings::default())
                .unwrap()
                .image;
            let settings = DevelopSettings {
                gain_table: Some(stops),
                // The embedded profile's edits have no DCP's table on.
                profile_look: false,
                look_baseline: 5.0,
                ..Default::default()
            };
            let ours = develop(&with, &settings).unwrap().image;
            let mut render = ProfileRender::new(
                Some((&profile, 0)),
                Some(&gains),
                stops,
                None,
                Clip::Clip,
                None,
            )
            .unwrap();
            // The ramp under zero, which is the finish's here.
            render.tone_curve = None;
            let gain = render.exposure_gain();
            let mut moved = 0.0f32;
            for (i, (bare, ours)) in bare
                .data
                .as_chunks::<3>()
                .0
                .iter()
                .zip(ours.data.as_chunks::<3>().0)
                .enumerate()
            {
                let p = color::apply3(&to, *bare).map(|v| v * gain);
                let want = render.apply_pixel(p, 0.5, 0.5).map(|v| v / gain);
                let want = color::apply3(&from, want);
                for c in 0..3 {
                    assert!(
                        (ours[c] - want[c]).abs() < 2e-5,
                        "{stops} stops, pixel {i}: {ours:?} is not {want:?}"
                    );
                    moved = moved.max((ours[c] - bare[c] * 1.5).abs());
                }
            }
            assert!(moved > 0.01, "the tables moved nothing: {moved}");
        }
    }

    /// The tables are the file's own render's alone. With that render
    /// off, or a profile chosen in its place, a file with them develops
    /// as one without, to the bit; and one without them has nothing
    /// more to apply under its render than its gain table map.
    #[test]
    fn a_files_tables_go_on_with_its_own_render_alone() {
        let (map, look) = own_tables();
        let (with, without) = (
            frame_with_tables(Some((&map, &look))),
            frame_with_tables(None),
        );
        let bits = |frame: &RawFrame, settings: &DevelopSettings| -> Vec<u32> {
            let image = develop(frame, settings).unwrap().image;
            image.data.iter().map(|v| v.to_bits()).collect()
        };
        let off = DevelopSettings::default();
        let on = DevelopSettings {
            gain_table: Some(1.0),
            ..Default::default()
        };
        let dcp = crate::dcp::tests::test_dcp(Some(look.clone()), None);
        let chosen = DevelopSettings {
            profile: Some(Arc::new(dcp.profile().unwrap())),
            ..on.clone()
        };
        assert_eq!(bits(&with, &off), bits(&without, &off));
        assert_eq!(bits(&with, &chosen), bits(&without, &chosen));
        assert_ne!(bits(&with, &on), bits(&without, &on));
        // Nor is the file's own profile read under a chosen one: with no
        // matrix of its own, the file develops by the chosen one's.
        let mut bare = with.clone();
        bare.calibrations.clear();
        assert_eq!(bits(&bare, &chosen), bits(&with, &chosen));

        // Without tables: the matrix, then the map's gains.
        let prepared = prepare(&without, &on, false).unwrap();
        assert!(prepared.own_profile.is_none());
        let mut apart = develop(&without, &off).unwrap().image;
        gain_table::apply(&mut apart, prepared.gain_table.as_ref().unwrap(), 1.0);
        let apart: Vec<u32> = apart.data.iter().map(|v| v.to_bits()).collect();
        assert_eq!(bits(&without, &on), apart);
    }

    #[test]
    fn orientation_rotates_clockwise_for_rotate90() {
        // 2 wide, 1 tall: [A B]
        let img = WorkingImage::from_data(2, 1, vec![1.0, 1.0, 1.0, 2.0, 2.0, 2.0]).unwrap();
        let r = orient(img.clone(), Orientation::Rotate90);
        assert_eq!((r.width, r.height), (1, 2));
        assert_eq!(
            r.pixel(0, 0)[0],
            1.0,
            "A ends up on top after a clockwise turn"
        );
        assert_eq!(r.pixel(0, 1)[0], 2.0);
        let r = orient(img.clone(), Orientation::Rotate270);
        assert_eq!(
            r.pixel(0, 0)[0],
            2.0,
            "B ends up on top after a counter-clockwise turn"
        );
        let r = orient(img.clone(), Orientation::Rotate180);
        assert_eq!(r.pixel(0, 0)[0], 2.0);
        let r = orient(img.clone(), Orientation::FlipHorizontal);
        assert_eq!(r.pixel(0, 0)[0], 2.0);
        let t = orient(img, Orientation::Transpose);
        assert_eq!((t.width, t.height), (1, 2));
        assert_eq!(t.pixel(0, 1)[0], 2.0);
    }

    /// A quarter turn on top of the tag turns the picture exactly as
    /// the tag that already means that would have: `Orientation::turned`
    /// against `orient` itself, for every tag and every turn.
    #[test]
    fn a_turn_on_top_of_the_tag_is_the_tag_that_means_it() {
        // 3 x 2, every pixel its own value, so nothing but the right
        // mapping can pass.
        let data: Vec<f32> = (0..6).flat_map(|i| [i as f32, 0.0, 0.0]).collect();
        let img = WorkingImage::from_data(3, 2, data).unwrap();
        for tag in (1..=8u16).map(|c| Orientation::from_exif(c).unwrap()) {
            let shown = orient(img.clone(), tag);
            for q in 0..4i32 {
                let turn = Orientation::from_exif(match q.rem_euclid(4) {
                    0 => 1,
                    1 => 6,
                    2 => 3,
                    _ => 8,
                })
                .unwrap();
                let twice = orient(shown.clone(), turn);
                let once = orient(img.clone(), tag.turned(q));
                assert_eq!(
                    (twice.width, twice.height),
                    (once.width, once.height),
                    "{tag:?} + {q}"
                );
                assert_eq!(twice.data, once.data, "{tag:?} + {q}");
            }
        }
    }

    /// The editor's turn: a develop with the orientation override is
    /// the develop of the same frame with the camera's tag moved on
    /// by hand.
    #[test]
    fn the_orientation_override_develops_as_a_frame_with_that_tag_would() {
        for tag in (1..=8u16).map(|c| Orientation::from_exif(c).unwrap()) {
            for q in 0..4i32 {
                let mut frame = flat_frame();
                frame.orientation = tag;
                let turned = develop(
                    &frame,
                    &DevelopSettings {
                        orientation: Some(tag.turned(q)),
                        ..Default::default()
                    },
                )
                .unwrap();
                let mut by_hand = flat_frame();
                by_hand.orientation = tag.turned(q);
                let plain = develop(&by_hand, &DevelopSettings::default()).unwrap();
                assert_eq!(
                    (turned.image.width, turned.image.height),
                    (plain.image.width, plain.image.height),
                    "{tag:?} + {q}"
                );
                assert_eq!(turned.image.data, plain.image.data, "{tag:?} + {q}");
            }
        }
    }

    /// The file's gain table map in the develop: off unless asked, a
    /// gain of its grid where the picture sits before any turn, so each
    /// orientation develops the map turned with the picture, a crop
    /// reads it where it sits, and a bin at its blocks' middles.
    #[test]
    fn the_gain_table_map_follows_the_picture() {
        use crate::gain_table::GainTableMap;
        let mut frame = flat_frame();
        // A ramp across and down, so a map read in the wrong place, or
        // turned wrong, reads another gain.
        frame.dng.gain_table = Some(std::sync::Arc::new(GainTableMap {
            points_v: 2,
            points_h: 2,
            points_n: 1,
            spacing_v: 1.0,
            spacing_h: 1.0,
            origin_v: 0.0,
            origin_h: 0.0,
            weights: [0.0; 5],
            gamma: 1.0,
            gains: vec![1.0, 2.0, 3.0, 5.0],
        }));
        let plain = develop(&frame, &DevelopSettings::default()).unwrap().image;
        let with = |o: Option<Orientation>| {
            let settings = DevelopSettings {
                gain_table: Some(0.4),
                orientation: o,
                ..Default::default()
            };
            develop(&frame, &settings).unwrap().image
        };
        let mapped = with(None);
        assert_ne!(mapped.data, plain.data);
        let (w, h) = (mapped.width, mapped.height);
        for y in 0..h {
            for x in 0..w {
                let (u, v) = ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
                let gain = frame.dng.gain_table.as_ref().unwrap().gain([0.0; 3], u, v);
                let i = (y * w + x) * 3;
                assert!((mapped.data[i] - plain.data[i] * gain).abs() < 1e-5);
            }
        }
        for tag in (1..=8u16).map(|c| Orientation::from_exif(c).unwrap()) {
            assert_eq!(
                with(Some(tag)).data,
                orient(mapped.clone(), tag).data,
                "{tag:?}"
            );
        }
        // A crop inside the image the map is over reads it there.
        let mut cropped = frame.clone();
        cropped.crop = Some(Rect {
            x: 2,
            y: 0,
            width: 2,
            height: 4,
        });
        let settings = DevelopSettings {
            gain_table: Some(0.4),
            ..Default::default()
        };
        let part = develop(&cropped, &settings).unwrap().image;
        for y in 0..part.height {
            for x in 0..part.width {
                let (i, j) = ((y * part.width + x) * 3, (y * w + x + 2) * 3);
                assert!((part.data[i] - mapped.data[j]).abs() < 1e-5);
            }
        }
        // Binned by 2: each pixel at its block's middle.
        let binned = reduced::develop_reduced_by(&frame, &settings, None, 2).unwrap();
        let image = &binned.developed.image;
        assert_eq!((image.width, image.height), (2, 2));
        let unmapped = reduced::develop_reduced_by(&frame, &DevelopSettings::default(), None, 2)
            .unwrap()
            .developed
            .image;
        for y in 0..2 {
            for x in 0..2 {
                let (u, v) = ((x as f32 + 0.5) / 2.0, (y as f32 + 0.5) / 2.0);
                let gain = frame.dng.gain_table.as_ref().unwrap().gain([0.0; 3], u, v);
                let i = (y * 2 + x) * 3;
                assert!((image.data[i] - unmapped.data[i] * gain).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn develop_balances_and_lands_in_the_working_space() {
        // The camera is Rec.2020 itself, so with as-shot gains (2, 1, 4) the
        // flat field balances to (1, 1, 1) and the matrix is the identity.
        let frame = flat_frame();
        let out = develop(&frame, &DevelopSettings::default()).unwrap();
        assert_eq!((out.image.width, out.image.height), (4, 4));
        for px in out.image.pixels() {
            for (i, v) in px.iter().enumerate() {
                assert!((v - 1.0).abs() < 2e-2, "channel {i} = {v}");
            }
        }
        let g = out.white_balance.coefficients_f32();
        assert!(
            close(g[0], 2.0) && close(g[1], 1.0) && close(g[2], 4.0),
            "{g:?}"
        );
    }

    #[test]
    fn demosaic_returns_camera_native_values() {
        let frame = flat_frame();
        let out = demosaic(&frame, &DevelopSettings::default()).unwrap();
        assert_eq!((out.image.width, out.image.height), (4, 4));
        for px in out.image.pixels() {
            assert!(
                close(px[0], 0.5) && close(px[1], 1.0) && close(px[2], 0.25),
                "{px:?}"
            );
        }
        // Saturated samples stay at 1.0 in their own channel rather than at
        // 1/gain: the clipping fact survives for the consumer.
        let mut frame = flat_frame();
        frame.samples = Samples::U16(vec![1100; 16]);
        let out = demosaic(&frame, &DevelopSettings::default()).unwrap();
        for px in out.image.pixels() {
            assert!(px.iter().all(|v| close(*v, 1.0)), "{px:?}");
        }
    }

    /// A mosaic no demosaic takes (here one with no blue in it) goes no
    /// further than the door, and what it is refused with is a
    /// sentence, not a pattern dump.
    #[test]
    fn a_mosaic_of_neither_layout_is_refused_in_words() {
        use CfaColor::{Green as G, Red as R};
        let pattern = CfaPattern::new(3, 3, vec![G, R, G, R, G, R, G, R, G]).unwrap();
        assert_eq!(pattern.mosaic(), Mosaic::Other);
        let mut frame = flat_frame();
        frame.width = 12;
        frame.height = 12;
        frame.samples = Samples::U16(vec![600; 144]);
        frame.layout = SensorLayout::Cfa(pattern.clone());
        for method in DemosaicMethod::ALL {
            let settings = DevelopSettings {
                demosaic: *method,
                ..Default::default()
            };
            let complaint = develop(&frame, &settings).unwrap_err().to_string();
            assert!(
                complaint.contains("3x3 GRGRGRGRG"),
                "{method:?}: {complaint}"
            );
            assert!(
                complaint.contains("does not develop"),
                "{method:?}: {complaint}"
            );
            assert!(!complaint.contains("CfaColor"), "{method:?}: {complaint}");
        }
        // The refusal comes from the door, not from the demosaic:
        // `prepare` never reaches one, so its failing is the proof
        // that nothing was normalized, cropped or reconstructed first.
        let early = prepare(&frame, &DevelopSettings::default(), true)
            .unwrap_err()
            .to_string();
        assert_eq!(
            early,
            "unsupported: this build does not develop a 3x3 GRGRGRGRG mosaic; \
             it demosaics 2x2 Bayer and 6x6 X-Trans"
        );
        // The demosaic keeps the same words for a consumer that comes
        // straight to it.
        let samples = vec![0.5f32; 144];
        let late = demosaic_cfa(&samples, 12, 12, &pattern, DemosaicMethod::Bilinear)
            .unwrap_err()
            .to_string();
        assert_eq!(late, early);
        // And the sites that say "2x2 Bayer" name an X-Trans pattern the
        // short way when they are reached on their own.
        let complaint = rcd::demosaic_rcd(&samples, 12, 12, &CfaPattern::xtrans())
            .unwrap_err()
            .to_string();
        assert_eq!(
            complaint,
            "unsupported: RCD needs a 2x2 Bayer pattern, got 6x6 (X-Trans)"
        );
    }

    /// The 4x2 RGBGBGRG a DNG converter writes for a Super CCD body,
    /// Fujifilm's S100FS (issue 556).
    fn super_ccd_pattern() -> CfaPattern {
        use CfaColor::{Blue as B, Green as G, Red as R};
        CfaPattern::new(4, 2, vec![R, G, B, G, B, G, R, G]).unwrap()
    }

    /// [`flat_frame`]'s field on the 4x2 pattern, `width` by `height`.
    fn super_ccd_frame(width: usize, height: usize) -> RawFrame {
        let pattern = super_ccd_pattern();
        let samples = (0..height)
            .flat_map(|y| (0..width).map(move |x| (y, x)))
            .map(|(y, x)| match pattern.color_at(y, x) {
                CfaColor::Red => 600u16,
                CfaColor::Green => 1100,
                CfaColor::Blue => 350,
                CfaColor::Other(_) => unreachable!(),
            })
            .collect();
        let mut frame = flat_frame();
        frame.width = width;
        frame.height = height;
        frame.samples = Samples::U16(samples);
        frame.layout = SensorLayout::Cfa(pattern);
        frame
    }

    /// Another pattern of the three colors is its own kind of mosaic,
    /// which bilinear alone takes; a method asked of it resolves there.
    /// A pattern missing a color is still no mosaic of ours.
    #[test]
    fn a_super_ccd_pattern_takes_bilinear_alone() {
        let pattern = super_ccd_pattern();
        assert_eq!(pattern.mosaic(), Mosaic::OtherRgb);
        assert!(demosaics(&pattern));
        assert_eq!(
            DemosaicMethod::for_pattern(&pattern),
            &[DemosaicMethod::Bilinear]
        );
        assert_eq!(
            DemosaicMethod::default_for(&pattern),
            DemosaicMethod::Bilinear
        );
        for method in DemosaicMethod::ALL {
            assert_eq!(method.for_mosaic(&pattern), DemosaicMethod::Bilinear);
            assert_eq!(
                method.takes(&pattern),
                *method == DemosaicMethod::Bilinear,
                "{method:?}"
            );
        }
        // Bayer and X-Trans keep their own kinds at every phase.
        assert_eq!(CfaPattern::rggb().shifted(1, 0).mosaic(), Mosaic::Bayer);
        assert_eq!(CfaPattern::xtrans().shifted(2, 3).mosaic(), Mosaic::XTrans);
        // Every phase of the 4x2 is the same kind.
        for dy in 0..2 {
            for dx in 0..4 {
                assert_eq!(pattern.shifted(dx, dy).mosaic(), Mosaic::OtherRgb);
            }
        }
        use CfaColor::{Blue as B, Green as G, Other as O, Red as R};
        let no_blue = CfaPattern::new(4, 2, vec![R, G, R, G, G, R, G, R]).unwrap();
        assert_eq!(no_blue.mosaic(), Mosaic::Other);
        let emerald = CfaPattern::new(2, 2, vec![R, G, O(3), B]).unwrap();
        assert_eq!(emerald.mosaic(), Mosaic::Other);
        assert!(!demosaics(&no_blue) && !demosaics(&emerald));
    }

    /// A flat field on the 4x2 develops flat, whatever demosaic the
    /// settings name: the camera's values out of the demosaic, and the
    /// balanced field in the working space, as on Bayer.
    #[test]
    fn a_super_ccd_mosaic_develops_flat_through_bilinear() {
        let frame = super_ccd_frame(16, 8);
        for method in DemosaicMethod::ALL {
            let settings = DevelopSettings {
                demosaic: *method,
                ..Default::default()
            };
            let out = demosaic(&frame, &settings).unwrap();
            assert_eq!((out.image.width, out.image.height), (16, 8));
            for px in out.image.pixels() {
                assert!(
                    close(px[0], 0.5) && close(px[1], 1.0) && close(px[2], 0.25),
                    "{method:?}: {px:?}"
                );
            }
            let out = develop(&frame, &settings).unwrap();
            for px in out.image.pixels() {
                for (i, v) in px.iter().enumerate() {
                    assert!((v - 1.0).abs() < 2e-2, "{method:?}: channel {i} = {v}");
                }
            }
        }
    }

    /// The steps that read a Bayer or X-Trans layout stand down on the
    /// 4x2, asked for or not: no noise measured (so no profiled denoise),
    /// no hot pixels, no CA correction, no highlight reconstruction.
    #[test]
    fn a_super_ccd_mosaic_takes_none_of_the_layout_steps() {
        let mut frame = super_ccd_frame(64, 32);
        // A blown corner, which the reconstruction would rebuild.
        if let Samples::U16(samples) = &mut frame.samples {
            samples[..8].fill(1100);
        }
        for highlights in HighlightMode::ALL {
            let settings = DevelopSettings {
                highlights: *highlights,
                hot_pixels: Some(hotpixels::HotPixelOptions::default()),
                chromatic_aberration: Some(ca::CaOptions::default()),
                denoise: Some(denoise::DenoiseOptions::default()),
                ..Default::default()
            };
            assert_eq!(
                resolve_settings(&frame, &settings).highlights,
                HighlightMode::Clip
            );
            let prepared = prepare(&frame, &settings, true).unwrap();
            assert_eq!(prepared.demosaic, DemosaicMethod::Bilinear);
            assert!(prepared.highlights.is_none(), "{highlights:?}");
            assert!(prepared.segments.is_none(), "{highlights:?}");
            assert!(prepared.noise.is_none(), "{highlights:?}");
            assert!(prepared.hot_pixels.is_none(), "{highlights:?}");
            assert!(prepared.chromatic_aberration.is_none(), "{highlights:?}");
            assert!(prepared.samples.iter().all(|&v| v <= 1.0));
            develop(&frame, &settings).unwrap();
        }
        // And a Bayer frame keeps its reconstruction.
        let settings = DevelopSettings::default();
        assert_eq!(
            resolve_settings(&flat_frame(), &settings).highlights,
            HighlightMode::InpaintOpposed
        );
    }

    /// A pattern by its letters, `width` across.
    fn letters(width: usize, rows: &str) -> CfaPattern {
        let colors: Vec<CfaColor> = rows
            .chars()
            .map(|c| match c {
                'R' => CfaColor::Red,
                'G' => CfaColor::Green,
                'B' => CfaColor::Blue,
                _ => CfaColor::Other(3),
            })
            .collect();
        CfaPattern::new(width, colors.len() / width, colors).unwrap()
    }

    /// Bilinear on a flat field of `pattern`, `width` by `height`, at
    /// every phase: whether every pixel came out the field's color
    /// (none of it the 0 the fill writes for a color it cannot find).
    fn bilinear_fills_flat(pattern: &CfaPattern, width: usize, height: usize) -> bool {
        let want = [0.5f32, 1.0, 0.25];
        (0..pattern.height).all(|dy| {
            (0..pattern.width).all(|dx| {
                let p = pattern.shifted(dx, dy);
                let samples: Vec<f32> = (0..height)
                    .flat_map(|y| (0..width).map(move |x| (y, x)))
                    .map(|(y, x)| want[p.color_at(y, x).rgb_index().unwrap()])
                    .collect();
                demosaic_bilinear(&samples, width, height, &p)
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .all(|px| (0..3).all(|c| close(px[c], want[c])))
            })
        })
    }

    /// Another RGB pattern is taken only where bilinear gives every
    /// site every color, at every phase and up to a frame's corner:
    /// every 3x3 window of it holds all three. One with a color past
    /// the fill's 5x5 reach, or one past it only at a frame's edge,
    /// is refused at the door in the words a mosaic of no kind gets.
    #[test]
    fn another_rgb_pattern_is_taken_only_where_bilinear_fills_it() {
        // Taken: the Super CCD 4x2, the smallest stripes, a 3x3, and a
        // 16x16 repeat of the 4x2, at every phase and down to frames of
        // three sites a side.
        let big = {
            let small = super_ccd_pattern();
            let colors = (0..16)
                .flat_map(|y| (0..16).map(move |x| (y, x)))
                .map(|(y, x)| small.color_at(y, x))
                .collect();
            CfaPattern::new(16, 16, colors).unwrap()
        };
        for pattern in [
            super_ccd_pattern(),
            letters(3, "RGB"),
            letters(1, "RGB"),
            letters(3, "GRGBGBGRG"),
            big,
        ] {
            assert_eq!(pattern.mosaic(), Mosaic::OtherRgb, "{pattern}");
            assert!(demosaics(&pattern), "{pattern}");
            for (w, h) in [(3, 3), (7, 5), (17, 18)] {
                assert!(bilinear_fills_flat(&pattern, w, h), "{pattern} {w}x{h}");
            }
        }
        // Refused: blue and red past the 5x5 of the sites between them;
        // a 4x1 RGBG, red within two sites of each but not inside a
        // frame that starts on its second column, which bilinear would
        // leave black there; a 16x16 with one blue; and patterns too
        // small to hold the three colors.
        let one_blue = {
            let mut colors = vec![CfaColor::Green; 256];
            colors[0] = CfaColor::Blue;
            colors[1] = CfaColor::Red;
            CfaPattern::new(16, 16, colors).unwrap()
        };
        let stripes = letters(4, "RGBG");
        assert!(!bilinear_fills_flat(&stripes, 8, 4));
        for pattern in [
            letters(8, "RGBGGGGG"),
            stripes,
            letters(6, "RGBGGG"),
            one_blue,
            letters(2, "RG"),
            letters(1, "G"),
        ] {
            assert_eq!(pattern.mosaic(), Mosaic::Other, "{pattern}");
            let mut frame = super_ccd_frame(16, 8);
            frame.layout = SensorLayout::Cfa(pattern.clone());
            let refused = develop(&frame, &DevelopSettings::default())
                .unwrap_err()
                .to_string();
            assert_eq!(
                refused,
                format!(
                    "unsupported: this build does not develop a {pattern} mosaic; \
                     it demosaics 2x2 Bayer and 6x6 X-Trans"
                )
            );
        }
    }

    /// Staggered photosites (a DNG's `CFALayout` other than 1) are no
    /// mosaic of ours, whatever their colors: the 4x2 and a Bayer
    /// pattern both refused at the door as a mosaic of no kind, never
    /// developed as if they sat on a square grid. A crop keeps the
    /// stagger.
    #[test]
    fn a_staggered_mosaic_is_refused() {
        let staggered = super_ccd_pattern().with_stagger(true);
        assert_eq!(staggered.mosaic(), Mosaic::Other);
        assert_eq!(staggered.shifted(1, 1).mosaic(), Mosaic::Other);
        assert!(!demosaics(&staggered));
        assert!(DemosaicMethod::for_pattern(&staggered).is_empty());
        let bayer = CfaPattern::rggb().with_stagger(true);
        assert!(!rcd::is_bayer(&bayer));
        assert_eq!(bayer.mosaic(), Mosaic::Other);
        for pattern in [staggered, bayer] {
            let mut frame = super_ccd_frame(16, 8);
            frame.layout = SensorLayout::Cfa(pattern.clone());
            let refused = develop(&frame, &DevelopSettings::default())
                .unwrap_err()
                .to_string();
            assert!(
                refused.starts_with("unsupported: this build does not develop a "),
                "{refused}"
            );
        }
    }

    /// An X-Trans frame, cropped off its pattern's phase, under the
    /// default settings and every method.
    pub(crate) fn xtrans_frame() -> RawFrame {
        let pattern = CfaPattern::xtrans();
        let (w, h) = (80, 70);
        let samples = (0..h)
            .flat_map(|y| (0..w).map(move |x| (y, x)))
            .map(|(y, x)| match pattern.color_at(y, x) {
                CfaColor::Red => 350u16,
                CfaColor::Green => 600,
                CfaColor::Blue => 225,
                CfaColor::Other(_) => unreachable!(),
            })
            .collect();
        RawFrame {
            width: w,
            height: h,
            layout: SensorLayout::Cfa(pattern),
            samples: Samples::U16(samples),
            crop: Some(Rect {
                x: 5,
                y: 7,
                width: 70,
                height: 60,
            }),
            ..flat_frame()
        }
    }

    /// A float frame of a soft picture, on the mosaic, the linear planes,
    /// or the monochrome plane `layout` says, cropped off the pattern's
    /// phase: black 100, white 1100.
    fn float_frame(layout: SensorLayout) -> RawFrame {
        let (w, h) = (96usize, 84usize);
        let channels = if layout == SensorLayout::Linear { 3 } else { 1 };
        let samples = (0..w * h * channels)
            .map(|i| {
                let (x, y) = ((i / channels) % w, i / channels / w);
                let color = match &layout {
                    SensorLayout::Cfa(pattern) => pattern.color_at(y, x).rgb_index().unwrap(),
                    SensorLayout::Linear => i % 3,
                    SensorLayout::Monochrome => 1,
                };
                let light = 0.5 + 0.1 * (x as f32 / 17.0).sin() + 0.1 * (y as f32 / 13.0).cos();
                // A little grain, so the noise has something to measure.
                let grain = ((i * 7919 % 101) as f32 - 50.0) / 50.0;
                100.0 + 1000.0 * light * [0.45, 0.9, 0.3][color] + grain
            })
            .collect();
        RawFrame {
            width: w,
            height: h,
            channels,
            layout,
            samples: Samples::F32(samples),
            levels: Levels {
                black: LevelPattern::uniform(100.0, channels),
                white: LevelPattern::uniform(1100.0, channels),
                black_deltas: None,
                saturation: None,
            },
            crop: Some(Rect {
                x: 5,
                y: 7,
                width: 84,
                height: 72,
            }),
            ..flat_frame()
        }
    }

    fn float_layouts() -> [SensorLayout; 4] {
        [
            SensorLayout::Cfa(CfaPattern::rggb()),
            SensorLayout::Cfa(CfaPattern::xtrans()),
            SensorLayout::Linear,
            SensorLayout::Monochrome,
        ]
    }

    /// `frame` with `value` stored at each of `at`, a frame's (x, y), in
    /// every channel.
    fn with_stored(frame: &RawFrame, at: &[(usize, usize)], value: f32) -> RawFrame {
        let mut frame = frame.clone();
        let (w, cpp) = (frame.width, frame.channels);
        let Samples::F32(v) = &mut frame.samples else {
            unreachable!()
        };
        for &(x, y) in at {
            v[(y * w + x) * cpp..][..cpp].fill(value);
        }
        frame
    }

    /// One photosite, one at the crop's corner, two side by side, and a
    /// 3x3 block.
    fn defects() -> Vec<(usize, usize)> {
        let mut at = vec![(30, 30), (5, 7), (60, 20), (61, 20)];
        at.extend((0..9).map(|i| (50 + i % 3, 55 + i / 3)));
        at
    }

    /// A NaN in a float raw is made again from its same-color neighbors
    /// before anything spreads it, on a mosaic, on a linear frame's
    /// planes, and on a monochrome one, with the hot pixel repair on or
    /// off: every other sample is the clean frame's to the bit, and the
    /// picture is the clean one's.
    #[test]
    fn a_float_raws_nan_photosites_are_repaired() {
        for layout in float_layouts() {
            let clean = float_frame(layout.clone());
            let bare = DevelopSettings {
                hot_pixels: None,
                chromatic_aberration: None,
                ..DevelopSettings::default()
            };
            let want = prepare(&clean, &bare, false).unwrap();
            let picture = develop(&clean, &DevelopSettings::default()).unwrap().image;
            let frame = with_stored(&clean, &defects(), f32::NAN);
            let got = prepare(&frame, &bare, false).unwrap();
            let cpp = got.samples.len() / (got.width * got.height);
            for (i, (g, w)) in got.samples.iter().zip(&want.samples).enumerate() {
                let at = (5 + i / cpp % got.width, 7 + i / cpp / got.width);
                if defects().contains(&at) {
                    assert!((g - w).abs() < 0.08, "{layout:?}: {g} for {w} at {at:?}");
                } else {
                    assert_eq!(g.to_bits(), w.to_bits(), "{layout:?} at {at:?}");
                }
            }
            let got = develop(&frame, &DevelopSettings::default()).unwrap().image;
            let worst = got
                .data
                .iter()
                .zip(&picture.data)
                .map(|(a, b)| {
                    if a.is_finite() {
                        (a - b).abs()
                    } else {
                        f32::MAX
                    }
                })
                .fold(0f32, f32::max);
            assert!(worst < 0.08, "{layout:?}: {worst} off the clean picture");
        }
    }

    /// A photosite is made of its own color wherever the crop starts on
    /// the pattern, at the edges, in the corners, and in a whole bad row
    /// or column: with each color flat, the repair is that color to the
    /// bit.
    #[test]
    fn a_nan_takes_its_own_color_at_every_phase() {
        let (w, h) = (40usize, 38usize);
        for (pattern, phases) in [(CfaPattern::rggb(), 2), (CfaPattern::xtrans(), 6)] {
            for phase in 0..phases * phases {
                let crop = Rect {
                    x: phase % phases,
                    y: phase / phases,
                    width: 31,
                    height: 29,
                };
                let light = |x: usize, y: usize| {
                    [300.0, 700.0, 500.0][pattern.color_at(y, x).rgb_index().unwrap()]
                };
                let mut frame = RawFrame {
                    width: w,
                    height: h,
                    layout: SensorLayout::Cfa(pattern.clone()),
                    samples: Samples::F32((0..w * h).map(|i| light(i % w, i / w)).collect()),
                    crop: Some(crop),
                    ..float_frame(SensorLayout::Cfa(pattern.clone()))
                };
                let bare = DevelopSettings {
                    hot_pixels: None,
                    chromatic_aberration: None,
                    highlights: HighlightMode::Clip,
                    ..DevelopSettings::default()
                };
                let want = prepare(&frame, &bare, false).unwrap().samples;
                let (right, bottom) = (crop.x + crop.width - 1, crop.y + crop.height - 1);
                let mut at = vec![(right, bottom), (right, crop.y), (crop.x, bottom)];
                at.extend((0..w).flat_map(|x| [(x, crop.y), (x, 15)]));
                at.extend((0..h).map(|y| (12, y)));
                let Samples::F32(v) = &mut frame.samples else {
                    unreachable!()
                };
                for (x, y) in at {
                    v[y * w + x] = f32::NAN;
                }
                let got = prepare(&frame, &bare, false).unwrap().samples;
                assert!(got == want, "{pattern} from {crop:?}");
            }
        }
    }

    /// A sample far past the white is the white, an infinity too, and
    /// one far below the black the black: a blown area stored so is
    /// rebuilt as any clipped one is, its edge not made of the darker
    /// light around it.
    #[test]
    fn an_infinity_is_a_clipped_sample() {
        for layout in float_layouts() {
            let clean = float_frame(layout);
            let blown: Vec<_> = (0..400).map(|i| (30 + i % 20, 30 + i / 20)).collect();
            for at in [vec![(30, 30)], defects(), blown] {
                let develop = |v| {
                    let frame = with_stored(&clean, &at, v);
                    develop(&frame, &DevelopSettings::default())
                        .unwrap()
                        .image
                        .data
                };
                let white = develop(1100.0);
                assert!(white.iter().all(|v| v.is_finite()));
                assert!(develop(f32::MAX) == white && develop(f32::INFINITY) == white);
                assert!(develop(f32::NEG_INFINITY) == develop(100.0));
            }
        }
    }

    /// A file with nothing to repair from opens: all NaN black, and with
    /// a whole color of a mosaic NaN, the picture is finite. A black
    /// level that is no finite number is a black frame.
    #[test]
    fn a_broken_float_raw_opens() {
        for layout in float_layouts() {
            let clean = float_frame(layout.clone());
            let all: Vec<_> = (0..84).flat_map(|y| (0..96).map(move |x| (x, y))).collect();
            for (value, black) in [
                (f32::NAN, true),
                (f32::NEG_INFINITY, true),
                (f32::INFINITY, false),
            ] {
                let frame = with_stored(&clean, &all, value);
                let data = develop(&frame, &DevelopSettings::default())
                    .unwrap()
                    .image
                    .data;
                assert!(data.iter().all(|v| v.is_finite()), "{value} {layout:?}");
                assert!(
                    !black || data.iter().all(|v| *v == 0.0),
                    "{value} {layout:?}"
                );
            }
            if let SensorLayout::Cfa(pattern) = &layout {
                let red: Vec<_> = all
                    .iter()
                    .copied()
                    .filter(|&(x, y)| pattern.color_at(y, x) == CfaColor::Red)
                    .collect();
                let frame = with_stored(&clean, &red, f32::NAN);
                let data = develop(&frame, &DevelopSettings::default())
                    .unwrap()
                    .image
                    .data;
                assert!(data.iter().all(|v| v.is_finite()));
            }
            for black in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                let mut frame = clean.clone();
                frame.samples = Samples::U16(vec![600; frame.samples.len()]);
                let whole = Rect {
                    x: 0,
                    y: 0,
                    width: frame.width,
                    height: frame.height,
                };
                let mut deltas = frame.clone();
                deltas.levels.black_deltas = Some(BlackDeltas {
                    area: whole,
                    columns: vec![black; whole.width],
                    rows: vec![0.0; whole.height],
                });
                frame.levels.black = LevelPattern::uniform(black, frame.channels);
                for frame in [frame, deltas] {
                    let data = develop(&frame, &DevelopSettings::default())
                        .unwrap()
                        .image
                        .data;
                    assert!(data.iter().all(|v| *v == 0.0), "{black} {layout:?}");
                }
            }
        }
    }

    /// Each mosaic lists its own methods, its default first, and every
    /// method of the engine belongs to one of them.
    #[test]
    fn each_mosaic_lists_its_own_methods() {
        let bayer = CfaPattern::rggb();
        let xtrans = CfaPattern::xtrans().shifted(2, 5);
        assert_eq!(
            DemosaicMethod::default_for(&bayer),
            DemosaicMethod::AmazeVng4
        );
        assert_eq!(
            DemosaicMethod::default_for(&xtrans),
            DemosaicMethod::Markesteijn3Bilinear
        );
        assert_eq!(
            DemosaicMethod::for_pattern(&xtrans),
            &[
                DemosaicMethod::Markesteijn3Bilinear,
                DemosaicMethod::Markesteijn3,
                DemosaicMethod::Markesteijn1,
                DemosaicMethod::MimizanBilinear,
                DemosaicMethod::Mimizan,
                DemosaicMethod::Bilinear
            ]
        );
        assert_eq!(DemosaicMethod::for_pattern(&bayer).len(), 6);
        for method in DemosaicMethod::ALL {
            assert!(method.takes(&bayer) || method.takes(&xtrans), "{method:?}");
            assert_eq!(method.name().parse::<DemosaicMethod>().unwrap(), *method);
        }
        use CfaColor::{Blue as B, Green as G, Red as R};
        let other_rgb = CfaPattern::new(3, 3, vec![G, R, G, B, G, B, G, R, G]).unwrap();
        assert_eq!(
            DemosaicMethod::for_pattern(&other_rgb),
            &[DemosaicMethod::Bilinear]
        );
        let neither = CfaPattern::new(3, 3, vec![G, R, G, R, G, R, G, R, G]).unwrap();
        assert!(DemosaicMethod::for_pattern(&neither).is_empty());
    }

    /// A method of the other mosaic resolves to the mosaic's default; a
    /// method the mosaic takes is kept.
    #[test]
    fn a_method_of_the_other_mosaic_resolves_to_the_default() {
        let bayer = CfaPattern::rggb().shifted(1, 0);
        let xtrans = CfaPattern::xtrans();
        use DemosaicMethod::*;
        assert_eq!(Amaze.for_mosaic(&xtrans), Markesteijn3Bilinear);
        assert_eq!(AmazeVng4.for_mosaic(&xtrans), Markesteijn3Bilinear);
        assert_eq!(Markesteijn3.for_mosaic(&xtrans), Markesteijn3);
        assert_eq!(Markesteijn3Bilinear.for_mosaic(&bayer), AmazeVng4);
        assert_eq!(Markesteijn1.for_mosaic(&bayer), AmazeVng4);
        assert_eq!(Markesteijn3.for_mosaic(&bayer), AmazeVng4);
        assert_eq!(Markesteijn1.for_mosaic(&xtrans), Markesteijn1);
        assert_eq!(Mimizan.for_mosaic(&xtrans), Mimizan);
        assert_eq!(Mimizan.for_mosaic(&bayer), AmazeVng4);
        assert_eq!(MimizanBilinear.for_mosaic(&xtrans), MimizanBilinear);
        assert_eq!(MimizanBilinear.for_mosaic(&bayer), AmazeVng4);
        assert_eq!(Rcd.for_mosaic(&bayer), Rcd);
        assert_eq!(Bilinear.for_mosaic(&xtrans), Bilinear);
        assert_eq!(Bilinear.for_mosaic(&bayer), Bilinear);
    }

    /// Mimizan blended with bilinear is Mimizan, then its blend, a floor
    /// of Mimizan kept, to the bit, and reports it; asked to give way it
    /// gives way, as Mimizan does.
    #[test]
    fn mimizan_bilinear_is_mimizan_then_the_blend() {
        let (w, h) = (72, 60);
        let pattern = CfaPattern::xtrans().shifted(2, 1);
        let mut seed = 0x9E3779B97F4A7C15u64;
        let samples: Vec<f32> = (0..w * h)
            .map(|i| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let edge = if i % w < w / 2 { 0.15 } else { 0.5 };
                edge + 0.02 * ((seed >> 40) as f32 / (1u64 << 24) as f32 - 0.5)
            })
            .collect();
        let contrast = dual::DualContrast::Fixed(0.3);
        let gains = Some([1.8, 1.0, 1.5]);
        let (got, stats) = demosaic_cfa_balanced(
            &samples,
            w,
            h,
            &pattern,
            DemosaicMethod::MimizanBilinear,
            contrast,
            gains,
        )
        .unwrap();
        let mut want = mimizan::demosaic_mimizan(&samples, w, h, &pattern, gains).unwrap();
        let blended =
            dual::blend_mimizan_bilinear(&mut want, &samples, w, h, &pattern, contrast).unwrap();
        assert!(
            got.iter()
                .zip(&want)
                .all(|(a, b)| a.to_bits() == b.to_bits())
        );
        assert_eq!(stats, Some(blended));
        assert!(blended.flat_fraction > 0.0, "{blended:?}");
        let gave_way = demosaic_cfa_until(
            &samples,
            w,
            h,
            &pattern,
            DemosaicMethod::MimizanBilinear,
            contrast,
            gains,
            &|| true,
        )
        .unwrap();
        assert!(gave_way.is_none());
    }

    /// The demosaic itself refuses a method of the other mosaic, in
    /// words, both ways; bilinear takes both.
    #[test]
    fn a_method_of_the_other_mosaic_is_refused_by_the_demosaic() {
        let samples = vec![0.5f32; 48 * 48];
        let xtrans = CfaPattern::xtrans();
        let bayer = CfaPattern::rggb();
        let err = demosaic_cfa(&samples, 48, 48, &xtrans, DemosaicMethod::Amaze)
            .unwrap_err()
            .to_string();
        assert_eq!(
            err,
            "unsupported: amaze is a Bayer demosaic and this is a 6x6 (X-Trans) mosaic"
        );
        let err = demosaic_cfa(&samples, 48, 48, &bayer, DemosaicMethod::Markesteijn3)
            .unwrap_err()
            .to_string();
        assert_eq!(
            err,
            "unsupported: markesteijn-3 is an X-Trans demosaic and this is a 2x2 RGGB mosaic"
        );
        for pattern in [&xtrans, &bayer] {
            assert!(demosaic_cfa(&samples, 48, 48, pattern, DemosaicMethod::Bilinear).is_ok());
            let default = DemosaicMethod::default_for(pattern);
            assert!(demosaic_cfa(&samples, 48, 48, pattern, default).is_ok());
        }
    }

    /// The profiled denoise on X-Trans: the noise is measured on the
    /// mosaic, the denoise after the demosaic reads that model, and the
    /// develop comes out quieter for it.
    #[test]
    fn an_xtrans_frame_is_measured_and_denoised() {
        let pattern = CfaPattern::xtrans().shifted(2, 3);
        let (w, h) = (192, 160);
        let level = [0.25f32, 0.4, 0.2];
        let sigma = 0.01f32;
        let mut g = noise::tests::Gauss(3);
        let mut samples = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let c = pattern.color_at(y, x).rgb_index().unwrap();
                let v = (level[c] + sigma * g.next()).clamp(0.0, 1.0);
                samples.push((v * 16383.0).round() as u16);
            }
        }
        let frame = RawFrame {
            width: w,
            height: h,
            layout: SensorLayout::Cfa(pattern),
            samples: Samples::U16(samples),
            levels: Levels {
                black: LevelPattern::uniform(0.0, 1),
                white: LevelPattern::uniform(16383.0, 1),
                black_deltas: None,
                saturation: None,
            },
            crop: None,
            ..flat_frame()
        };
        let spread = |d: &Developed| {
            let px: Vec<[f32; 3]> = d.image.pixels().copied().collect();
            let inner: Vec<f32> = (0..px.len())
                .filter(|i| (8..h - 8).contains(&(i / w)) && (8..w - 8).contains(&(i % w)))
                .map(|i| px[i][1])
                .collect();
            let mean = inner.iter().sum::<f32>() / inner.len() as f32;
            (inner.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / inner.len() as f32).sqrt()
        };
        let plain = develop(&frame, &DevelopSettings::default()).unwrap();
        let denoised = develop(
            &frame,
            &DevelopSettings {
                denoise: Some(denoise::DenoiseOptions::default()),
                ..Default::default()
            },
        )
        .unwrap();
        let estimate = denoised.noise.expect("the noise was measured");
        for (c, &at) in level.iter().enumerate() {
            let got = estimate.model.sigma(c, at);
            assert!((got / sigma - 1.0).abs() < 0.2, "channel {c}: {got}");
        }
        assert!(denoised.denoise.is_some_and(|s| s.scales > 0));
        let (before, after) = (spread(&plain), spread(&denoised));
        assert!(after < 0.5 * before, "{before} -> {after}");
    }

    /// Every stage before the demosaic runs on X-Trans, the demosaic is
    /// an X-Trans one or bilinear, and a flat grey comes out flat and
    /// grey whatever the method. The frame is flat and clean, so no
    /// stage finds anything to do. Only a blend reports what it decided:
    /// the default, and every Bayer method, which resolves to it.
    #[test]
    fn an_xtrans_frame_develops_under_every_method() {
        let frame = xtrans_frame();
        for method in DemosaicMethod::ALL {
            let settings = DevelopSettings {
                demosaic: *method,
                denoise: Some(denoise::DenoiseOptions::default()),
                ..Default::default()
            };
            let d = develop(&frame, &settings).unwrap();
            assert_eq!((d.image.width, d.image.height), (70, 60));
            let ca = d.chromatic_aberration.expect("the CA correction ran");
            assert!(!ca.corrected, "{method:?}: {ca:?}");
            assert_eq!(
                d.hot_pixels,
                Some(hotpixels::HotPixelStats::default()),
                "{method:?}"
            );
            assert!(
                d.noise.is_some_and(|n| n.model.is_silent()),
                "{method:?}: {:?}",
                d.noise
            );
            assert!(d.denoise.is_some_and(|s| s.scales == 0), "{method:?}");
            let ran = d.demosaic.expect("a mosaic");
            assert_eq!(ran, method.for_mosaic(&CfaPattern::xtrans()));
            assert_eq!(d.dual.is_some(), ran.is_dual(), "{method:?}");
            let first = d.image.pixels().next().unwrap();
            for px in d.image.pixels() {
                for c in 0..3 {
                    assert!(close(px[c], first[c]), "{method:?}: {px:?} vs {first:?}");
                }
            }
        }
        // The prepared frame carries the pattern from the crop's origin.
        let prepared = prepare(&frame, &DevelopSettings::default(), true).unwrap();
        assert_eq!(prepared.pattern, Some(CfaPattern::xtrans().shifted(5, 7)));
        assert!(prepared.noise.is_some());
        // The camera-space demosaic takes it too.
        let out = demosaic(&frame, &DevelopSettings::default()).unwrap();
        for px in out.image.pixels() {
            assert!(
                close(px[0], 0.25) && close(px[1], 0.5) && close(px[2], 0.125),
                "{px:?}"
            );
        }
    }

    #[test]
    fn blown_pixels_come_out_neutral() {
        let mut frame = flat_frame();
        frame.samples = Samples::U16(vec![1100; 16]);
        let clip = DevelopSettings {
            highlights: HighlightMode::Clip,
            ..Default::default()
        };
        let out = develop(&frame, &clip).unwrap();
        for px in out.image.pixels() {
            for v in px {
                assert!((v - 1.0).abs() < 2e-2, "{px:?}");
            }
        }
        // Reconstructed, a fully blown field is neutral too, at the
        // brightest channel's ceiling rather than at 1.0.
        let out = develop(&frame, &DevelopSettings::default()).unwrap();
        let stats = out.highlights.unwrap();
        assert_eq!(stats.clipped, 16, "{stats:?}");
        for px in out.image.pixels() {
            for v in px {
                assert!((v - 4.0).abs() < 5e-2, "{px:?} {stats:?}");
            }
        }
    }

    /// A DCP for the test frame's camera, with the map it is given.
    fn dcp_settings(map: Option<crate::dcp::HueSatMap>) -> DevelopSettings {
        let profile = crate::dcp::tests::test_dcp(map, None).profile().unwrap();
        DevelopSettings {
            profile: Some(Arc::new(profile)),
            ..Default::default()
        }
    }

    #[test]
    fn a_profile_with_an_identity_map_develops_the_same_picture() {
        let frame = flat_frame();
        let plain = develop(&frame, &DevelopSettings::default()).unwrap();

        // The DCP carries the frame's own matrices, so only the map
        // can change anything, and an identity map does not.
        let settings = dcp_settings(Some(crate::dcp::HueSatMap::identity(6, 3, 1)));
        let profiled = develop(&frame, &settings).unwrap();
        for (a, b) in plain.image.data.iter().zip(&profiled.image.data) {
            assert!((a - b).abs() < 1e-5, "{a} became {b}");
        }
        // And the gains it solved are the same ones.
        assert_eq!(
            plain.white_balance.coefficients_f32(),
            profiled.white_balance.coefficients_f32()
        );
    }

    #[test]
    fn a_map_that_darkens_darkens_the_develop() {
        let frame = flat_frame();
        let plain = develop(&frame, &DevelopSettings::default()).unwrap();
        let mut map = crate::dcp::HueSatMap::identity(6, 3, 1);
        for e in &mut map.data {
            e[2] = 0.5;
        }
        let profiled = develop(&frame, &dcp_settings(Some(map))).unwrap();
        for (a, b) in plain.image.data.iter().zip(&profiled.image.data) {
            assert!((a * 0.5 - b).abs() < 1e-5, "{a} became {b}");
        }
    }

    /// A DCP's look table goes on after its map, and the develop's
    /// switch takes it off again: an edit made before the table was
    /// applied keeps its picture.
    #[test]
    fn a_look_table_goes_on_unless_the_develop_says_not() {
        let frame = flat_frame();
        let plain = develop(&frame, &DevelopSettings::default()).unwrap();
        let mut dcp = crate::dcp::tests::test_dcp(None, None);
        let mut look = crate::dcp::HueSatMap::identity(6, 3, 1);
        for e in &mut look.data {
            e[2] = 0.5;
        }
        dcp.look = Some(look);
        let mut settings = DevelopSettings {
            profile: Some(Arc::new(dcp.profile().unwrap())),
            ..Default::default()
        };
        let looked = develop(&frame, &settings).unwrap();
        for (a, b) in plain.image.data.iter().zip(&looked.image.data) {
            assert!((a * 0.5 - b).abs() < 1e-5, "{a} became {b}");
        }
        settings.profile_look = false;
        let without = develop(&frame, &settings).unwrap();
        for (a, b) in plain.image.data.iter().zip(&without.image.data) {
            assert!((a - b).abs() < 1e-5, "{a} became {b}");
        }
    }

    /// The look table is read at the consumer's baseline plus the
    /// profile's offset: the test profile's -0.25 stops undone by a
    /// baseline of 0.25 reads it where a profile with no offset and no
    /// baseline does, and three stops down reads it elsewhere.
    #[test]
    fn a_look_table_is_read_at_the_baseline_and_the_offset() {
        let frame = flat_frame();
        // A linear table whose value scale climbs from 1 to 2 over the
        // value axis, so where it is read shows.
        let mut look = crate::dcp::HueSatMap::identity(6, 3, 5);
        for (i, e) in look.data.iter_mut().enumerate() {
            e[2] = 1.0 + (i / 18) as f32 / 4.0;
        }
        let with = |offset: Option<f32>, baseline: f32| {
            let mut dcp = crate::dcp::tests::test_dcp(None, None);
            dcp.baseline_exposure_offset = offset;
            dcp.look = Some(look.clone());
            let settings = DevelopSettings {
                profile: Some(Arc::new(dcp.profile().unwrap())),
                look_baseline: baseline,
                ..Default::default()
            };
            develop(&frame, &settings).unwrap().image.data
        };
        let level = with(None, 0.0);
        for (a, b) in level.iter().zip(&with(Some(-0.25), 0.25)) {
            assert!((a - b).abs() < 1e-5, "{a} against {b}");
        }
        let down = with(Some(-0.25), -2.75);
        assert!(
            level.iter().zip(&down).any(|(a, b)| (a - b).abs() > 1e-3),
            "three stops down read the table at the same place"
        );
    }

    /// A profile's offset that is not a number, or is far past any
    /// real one, cannot make the look table's scale infinite or zero:
    /// the develop through it stays finite. A table with an entry that
    /// is not a number is refused when the file is read.
    #[test]
    fn a_hostile_offset_or_table_cannot_poison_the_develop() {
        let frame = flat_frame();
        let mut look = crate::dcp::HueSatMap::identity(6, 3, 5);
        for e in &mut look.data {
            e[1] = 1.5;
            e[2] = 0.8;
        }
        for offset in [
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            128.0,
            -128.0,
            1e30,
        ] {
            let mut dcp = crate::dcp::tests::test_dcp(None, None);
            dcp.baseline_exposure_offset = Some(offset);
            dcp.look = Some(look.clone());
            // Through the file too, where the reader holds it.
            let back = crate::dcp::Dcp::from_bytes(&dcp.to_bytes()).unwrap();
            assert!(
                back.baseline_exposure_offset
                    .is_none_or(|o| o.abs() <= crate::dcp::MAX_OFFSET_STOPS),
                "{offset} read as {:?}",
                back.baseline_exposure_offset
            );
            for dcp in [dcp, back] {
                let settings = DevelopSettings {
                    profile: Some(Arc::new(dcp.profile().unwrap())),
                    ..Default::default()
                };
                let out = develop(&frame, &settings).unwrap();
                assert!(
                    out.image.data.iter().all(|v| v.is_finite()),
                    "an offset of {offset} made a pixel that is not a number"
                );
            }
        }
        // A look table with an entry that is not a number is dropped
        // alone: the profile reads, its map with it, and develops
        // finite. A hue map with one refuses the file.
        let mut nan = look.clone();
        nan.data[7][0] = f32::NAN;
        let mut map = crate::dcp::HueSatMap::identity(6, 3, 1);
        for e in &mut map.data {
            e[2] = 0.5;
        }
        let mut dcp = crate::dcp::tests::test_dcp(Some(map), None);
        dcp.look = Some(nan.clone());
        let back = crate::dcp::Dcp::from_bytes(&dcp.to_bytes()).unwrap();
        assert!(back.look.is_none());
        assert!(back.primary.hue_sat_map.is_some());
        for dcp in [dcp, back] {
            let profile = dcp.profile().unwrap();
            assert!(profile.look.is_none() && profile.maps.is_some());
            let settings = DevelopSettings {
                profile: Some(Arc::new(profile)),
                ..Default::default()
            };
            let out = develop(&frame, &settings).unwrap();
            assert!(out.image.data.iter().all(|v| v.is_finite()));
        }
        let dcp = crate::dcp::tests::test_dcp(Some(nan), None);
        assert!(crate::dcp::Dcp::from_bytes(&dcp.to_bytes()).is_err());

        // A consumer's baseline past any real one, or not a number,
        // reads the table at a finite scale.
        for baseline in [f32::NAN, f32::INFINITY, -f32::INFINITY, 1e30, -1e30] {
            let mut dcp = crate::dcp::tests::test_dcp(None, None);
            dcp.look = Some(look.clone());
            let settings = DevelopSettings {
                profile: Some(Arc::new(dcp.profile().unwrap())),
                look_baseline: baseline,
                ..Default::default()
            };
            let out = develop(&frame, &settings).unwrap();
            assert!(
                out.image.data.iter().all(|v| v.is_finite()),
                "a baseline of {baseline} made a pixel that is not a number"
            );
        }
    }

    /// A white balance read through one profile and applied through
    /// another is not the same white balance.
    ///
    /// This is what a neutral dropper does: it turns the camera gains
    /// that would neutralize the pixel under the pointer into a
    /// temperature and a tint for the panel, and the develop turns
    /// them back into gains. Both directions have to go through the
    /// profile the picture is developed with, or the patch that was
    /// clicked does not come out neutral. The consumer's dropper is
    /// wired that way; this pins the arithmetic under it.
    #[test]
    fn a_neutral_read_through_one_profile_is_not_another_profiles_neutral() {
        let frame = flat_frame();
        let embedded = crate::color::profile_from_frame(&frame).unwrap();

        // A profile for a camera whose sensitivities are not the
        // frame's: the same matrices, skewed.
        let mut dcp = crate::dcp::tests::test_dcp(None, None);
        for (i, v) in dcp.primary.color_matrix.iter_mut().enumerate() {
            *v *= 1.0 + (i % 3) as f64 * 0.15;
        }
        dcp.secondary = None;
        let chosen = dcp.profile().unwrap();

        // The gains a picked neutral would give, as a temperature and
        // tint through the chosen profile.
        let picked = [1.3f64, 1.0, 1.7];
        let read =
            color::resolve_white_balance(&frame, &chosen.camera, WhitePoint::Coefficients(picked))
                .unwrap();

        // Developed through the same profile, that temperature asks
        // for the gains that were picked.
        let back = color::resolve_white_balance(
            &frame,
            &chosen.camera,
            WhitePoint::TempTint(read.temp_tint),
        )
        .unwrap();
        let picked_normalized = {
            let g = read.coefficients_f32();
            [g[0], g[1], g[2]]
        };
        for (i, g) in back.coefficients_f32().iter().enumerate() {
            assert!(
                (g - picked_normalized[i]).abs() < 1e-3,
                "gain {i}: {g} is not {}",
                picked_normalized[i]
            );
        }

        // Developed through the file's own, it asks for other gains,
        // and the patch would not be neutral.
        let wrong =
            color::resolve_white_balance(&frame, &embedded, WhitePoint::TempTint(read.temp_tint))
                .unwrap();
        let off = wrong
            .coefficients_f32()
            .iter()
            .zip(picked_normalized)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(off > 0.01, "the two profiles agreed too well: {off}");
    }

    #[test]
    fn develop_honors_the_crop() {
        let mut frame = flat_frame();
        frame.crop = Some(Rect {
            x: 1,
            y: 0,
            width: 2,
            height: 3,
        });
        let out = develop(&frame, &DevelopSettings::default()).unwrap();
        assert_eq!((out.image.width, out.image.height), (2, 3));
    }

    /// The 14-bit top a headroom frame's channels clip at, as Canon's.
    const TOP: f32 = 16383.0;

    /// A Bayer frame of `w` by `h` whose photosite `(x, y)` of color `c`
    /// reads `light(x, y, c)` times the range from `black` to `white`
    /// over the black, clipped at [`TOP`] as an ADC clips; the
    /// saturation level, when asked for, where the decoder puts it.
    pub(crate) fn lit_frame(
        w: usize,
        h: usize,
        black: f32,
        white: f32,
        saturated: bool,
        light: impl Fn(usize, usize, usize) -> f32,
    ) -> RawFrame {
        let pattern = CfaPattern::rggb();
        let mut samples = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let c = pattern.color_at(y, x).rgb_index().unwrap();
                let v = black + light(x, y, c) * (white - black);
                samples.push(v.round().clamp(0.0, TOP) as u16);
            }
        }
        let mut frame = flat_frame();
        frame.width = w;
        frame.height = h;
        frame.samples = Samples::U16(samples);
        frame.levels = Levels {
            black: LevelPattern::uniform(black, 1),
            white: LevelPattern::uniform(white, 1),
            black_deltas: None,
            saturation: saturated.then_some(black + 0.955 * (TOP - black)),
        };
        frame
    }

    /// The levels each case is tried at: Canon's ISO 100, its ISO 125
    /// and up at the low black, and at the black of high ISO.
    pub(crate) const CANON_LEVELS: [(f32, f32); 3] =
        [(512.0, 14008.0), (512.0, 14888.0), (2048.0, 14888.0)];

    #[test]
    fn the_headroom_is_the_saturation_over_the_white_from_the_black() {
        let mut levels = lit_frame(4, 4, 512.0, 14008.0, true, |_, _, _| 0.5).levels;
        let want = (0.955 * (TOP - 512.0)) / (14008.0 - 512.0);
        assert_eq!(levels.headroom(), want);
        assert!((levels.headroom() - 1.1231).abs() < 1e-3);
        // The least over the pattern's positions.
        levels.black = LevelPattern::new(2, 2, 1, vec![510.0, 512.0, 512.0, 514.0]).unwrap();
        let least = (levels.saturation.unwrap() - 510.0) / (14008.0 - 510.0);
        assert_eq!(levels.headroom(), least);
        // None, none over the white, and black deltas: none at all.
        levels.saturation = None;
        assert_eq!(levels.headroom(), 1.0);
        levels.saturation = Some(14008.0);
        assert_eq!(levels.headroom(), 1.0);
        levels.saturation = Some(16000.0);
        levels.black_deltas = Some(BlackDeltas {
            area: Rect {
                x: 0,
                y: 0,
                width: 4,
                height: 4,
            },
            columns: vec![0.0; 4],
            rows: vec![0.0; 4],
        });
        assert_eq!(levels.headroom(), 1.0);
    }

    /// Every sample to the white normalizes as it did, to the bit; one
    /// over it is kept to the top asked for and cut there.
    #[test]
    fn normalizing_to_a_top_keeps_what_is_over_the_white_and_nothing_else() {
        for (black, white) in CANON_LEVELS {
            // Every level from under the black to the ADC's top.
            let n = 16384usize;
            let mut frame = lit_frame(128, 128, black, white, true, |_, _, _| 0.0);
            frame.samples = Samples::U16((0..n).map(|v| v as u16).collect());
            let top = frame.levels.headroom();
            let plain = normalize_levels(&frame);
            let kept = normalize_levels_to(&frame, top);
            for (v, (p, k)) in plain.iter().zip(&kept).enumerate() {
                if v as f32 <= white {
                    assert_eq!(p.to_bits(), k.to_bits(), "{v} at {black}/{white}");
                } else {
                    assert_eq!(*p, 1.0);
                    let want = ((v as f32 - black) / (white - black)).min(top);
                    assert_eq!(*k, want, "{v} at {black}/{white}");
                }
            }
            assert_eq!(kept[n - 1], top);
            assert_eq!(normalize_levels_to(&frame, 1.0), plain);
        }
    }

    /// A ramp through the white and the saturation, with each channel
    /// clipping at its own light: what a blown sky's edge reads.
    pub(crate) fn ramp_light(w: usize) -> impl Fn(usize, usize, usize) -> f32 {
        move |x, y, c| {
            // Under the white on the left, past the top on the right,
            // a little texture so nothing is flat.
            let along = x as f32 / w as f32;
            let base = 0.3 + 1.3 * along + 0.01 * ((x * 7 + y * 13) % 5) as f32;
            base * [0.55, 1.0, 0.3][c]
        }
    }

    /// Clip mode, a merge's unclipped read, and the camera-space
    /// demosaic never take the headroom: a frame with a saturation level
    /// develops in them as it does without one, to the bit.
    #[test]
    fn clip_mode_and_the_merges_read_as_without_the_headroom() {
        for (black, white) in CANON_LEVELS {
            let with = lit_frame(96, 64, black, white, true, ramp_light(96));
            let without = Levels {
                saturation: None,
                ..with.levels.clone()
            };
            let without = RawFrame {
                levels: without,
                ..with.clone()
            };
            let clip = DevelopSettings {
                highlights: HighlightMode::Clip,
                ..Default::default()
            };
            let a = develop(&with, &clip).unwrap();
            let b = develop(&without, &clip).unwrap();
            assert_eq!(a.image.data, b.image.data, "clip at {black}/{white}");
            let a = prepare_unclipped(&with, &DevelopSettings::default(), true).unwrap();
            let b = prepare_unclipped(&without, &DevelopSettings::default(), true).unwrap();
            assert_eq!(a.samples, b.samples);
            assert_eq!((a.ceiling, a.headroom), (b.ceiling, 1.0));
            let a = demosaic(&with, &DevelopSettings::default()).unwrap();
            let b = demosaic(&without, &DevelopSettings::default()).unwrap();
            assert_eq!(a.image.data, b.image.data);
        }
    }

    /// The clip codes are read only when the settings ask, change
    /// nothing else the prepare makes, and are the codes of the balanced
    /// mosaic before opposed: with headroom, at its clips, so a
    /// photosite read as light past the white is not clipped.
    #[test]
    fn clip_codes_are_read_only_when_asked_and_change_nothing() {
        let off = DevelopSettings {
            hot_pixels: None,
            ..Default::default()
        };
        let on = DevelopSettings {
            clip_codes: true,
            ..off.clone()
        };
        for (black, white) in CANON_LEVELS {
            // Sides no cell divides, and a ramp on which every color
            // clips somewhere, each at its own light.
            let (w, h) = (97, 63);
            let ramp = ramp_light(w);
            let light = |x, y, c| ramp(x, y, 1) * [1.0, 1.1, 0.9][c];
            let with = lit_frame(w, h, black, white, true, light);
            let without = RawFrame {
                levels: Levels {
                    saturation: None,
                    ..with.levels.clone()
                },
                ..with.clone()
            };
            let mut seen = Vec::new();
            for frame in [&without, &with] {
                let a = prepare(frame, &off, false).unwrap();
                let b = prepare(frame, &on, false).unwrap();
                assert!(a.clip_codes.is_none());
                let bits = |s: &[f32]| s.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
                assert_eq!(bits(&a.samples), bits(&b.samples));
                assert_eq!(
                    (a.gains, a.ceiling, a.headroom),
                    (b.gains, b.ceiling, b.headroom)
                );
                let pattern = b.pattern.clone().unwrap();
                let mut balanced = normalize_levels_to(frame, b.headroom);
                apply_gains_cfa(&mut balanced, w, &pattern, b.gains);
                let want = clipcodes::clip_codes(&balanced, w, h, &pattern, b.gains, b.headroom);
                let codes = b.clip_codes.unwrap();
                assert_eq!(codes, want);
                assert!(codes.codes.contains(&3) && codes.codes.contains(&1));
                seen.push((b.headroom, codes));
            }
            // The headroom raises the clip: fewer clipped colors, never
            // more, and the clips over the ceiling are the same.
            let (old, new) = (&seen[0].1, &seen[1].1);
            assert!(seen[1].0 > 1.0);
            assert_eq!(old.clips, new.clips);
            assert!(old.codes.iter().zip(&new.codes).all(|(o, n)| n <= o));
            assert!(old.codes.iter().zip(&new.codes).any(|(o, n)| n < o));
            // Develops with them asked for are the develops without.
            let a = develop(&with, &off).unwrap();
            let b = develop(&with, &on).unwrap();
            assert_eq!(a.image.data, b.image.data);
        }
    }

    /// A frame with no mosaic, linear or monochrome, has no cells and
    /// so no codes.
    #[test]
    fn a_frame_with_no_mosaic_has_no_clip_codes() {
        let on = DevelopSettings {
            clip_codes: true,
            ..Default::default()
        };
        let mono = mono_frame(6, 4, |_, _| 1100);
        assert!(prepare(&mono, &on, false).unwrap().clip_codes.is_none());
        let mut linear = flat_frame();
        linear.layout = SensorLayout::Linear;
        linear.channels = 3;
        linear.levels = Levels {
            black: LevelPattern::uniform(0.0, 3),
            white: LevelPattern::uniform(1000.0, 3),
            black_deltas: None,
            saturation: None,
        };
        linear.samples = Samples::U16(vec![1000; 4 * 4 * 3]);
        assert!(prepare(&linear, &on, false).unwrap().clip_codes.is_none());
        // And a mosaic has them.
        let codes = prepare(&flat_frame(), &on, false)
            .unwrap()
            .clip_codes
            .unwrap();
        assert_eq!((codes.cells_wide, codes.cells_high), (2, 2));
    }

    /// With highlights rebuilt, a photosite between the white and the
    /// saturation is read as light and not rebuilt; every pixel out of
    /// the demosaic's reach of what the develop flagged before develops
    /// to the bit as it did, and the clip level the sharpen reads is
    /// the same.
    #[test]
    fn the_headroom_changes_only_what_was_clipped() {
        for (black, white) in CANON_LEVELS {
            let (w, h) = (160, 96);
            let with = lit_frame(w, h, black, white, true, ramp_light(w));
            let without = RawFrame {
                levels: Levels {
                    saturation: None,
                    ..with.levels.clone()
                },
                ..with.clone()
            };
            let settings = DevelopSettings::default();
            let old = prepare(&without, &settings, false).unwrap();
            let new = prepare(&with, &settings, false).unwrap();
            let headroom = with.levels.headroom();
            assert_eq!((old.headroom, new.headroom), (1.0, headroom));
            assert_eq!(old.ceiling, new.ceiling);
            // What the old develop flagged, by position.
            let clips = old.gains.map(|g| g * highlights::CLIP_MAGIC);
            let pattern = old.pattern.clone().unwrap();
            let color = |x: usize, y: usize| pattern.color_at(y, x).rgb_index().unwrap();
            let raw = match &with.samples {
                Samples::U16(v) => v.clone(),
                Samples::F32(_) => unreachable!(),
            };
            let mut flagged = vec![false; w * h];
            let mut kept = 0;
            for y in 0..h {
                for x in 0..w {
                    let i = y * w + x;
                    let c = color(x, y);
                    flagged[i] = old.samples[i] >= clips[c] * (1.0 - 1e-6);
                    // Over the white and under the new clip: read as
                    // light, its own value times its gain.
                    let n = (f32::from(raw[i]) - black) / (white - black);
                    if n > 1.0 && n * new.gains[c] < clips[c] * headroom {
                        assert_eq!(new.samples[i], n * new.gains[c], "{x},{y}");
                        kept += 1;
                    }
                    if !flagged[i] {
                        assert_eq!(new.samples[i].to_bits(), old.samples[i].to_bits());
                    }
                }
            }
            assert!(kept > 100, "{kept} photosites read past the white");
            let a = develop(&without, &settings).unwrap();
            let b = develop(&with, &settings).unwrap();
            assert_eq!(a.clip_level, b.clip_level);
            // How far from the nearest photosite flagged before a pixel
            // moved: the default dual demosaic's reach (AMaZE's
            // neighborhood, the blend's contrast, and its blur of
            // seven taps), never the picture at large.
            let flagged_at: Vec<(isize, isize)> = (0..w * h)
                .filter(|&i| flagged[i])
                .map(|i| ((i % w) as isize, (i / w) as isize))
                .collect();
            let distance = |x: usize, y: usize| {
                flagged_at
                    .iter()
                    .map(|&(fx, fy)| (fx - x as isize).abs().max((fy - y as isize).abs()))
                    .min()
                    .unwrap_or(isize::MAX)
            };
            let (mut same, mut moved, mut farthest) = (0, 0, 0);
            for y in 0..h {
                for x in 0..w {
                    let i = (y * w + x) * 3;
                    if a.image.data[i..i + 3] == b.image.data[i..i + 3] {
                        same += 1;
                    } else {
                        moved += 1;
                        farthest = farthest.max(distance(x, y));
                    }
                }
            }
            assert!(farthest <= 12, "a pixel {farthest} from the old clip moved");
            assert!(same > w * h / 3 && moved > 100, "{same} {moved}");
        }
    }

    /// A frame with nothing at or over the old clip develops to the
    /// bit as it did under every default, the CA correction's fit and
    /// the hot pixel repair included.
    #[test]
    fn a_frame_under_the_old_clip_develops_as_it_did() {
        let (w, h) = (320, 288);
        let with = lit_frame(w, h, 512.0, 14008.0, true, |x, y, c| {
            let edge = if (x / 24 + y / 24) % 2 == 0 {
                0.2
            } else {
                0.95
            };
            edge * [0.6, 1.0, 0.45][c] + 0.002 * ((x * 3 + y * 5) % 7) as f32
        });
        let without = RawFrame {
            levels: Levels {
                saturation: None,
                ..with.levels.clone()
            },
            ..with.clone()
        };
        let settings = DevelopSettings::default();
        let a = develop(&without, &settings).unwrap();
        let b = develop(&with, &settings).unwrap();
        assert!(b.chromatic_aberration.is_some());
        assert_eq!(a.image.data, b.image.data);
        // Nothing rebuilt: no reference is kept.
        let p = prepare_before_ca(&with, &settings, false).unwrap();
        assert!(p.ca_reference.is_none());
    }

    /// With the CA correction on, a frame blown past its white has the
    /// correction measured on the mosaic it makes without the headroom:
    /// the fit is the old develop's, and every pixel away from what it
    /// flagged develops to the bit as it did. A consumer that runs the
    /// CA itself after [`prepare_before_ca`] makes the same mosaic.
    #[test]
    fn the_ca_is_measured_as_without_the_headroom() {
        let (w, h) = (640, 480);
        // Squares of shade and light, the light past the white on the
        // right, red a touch larger than green as a lens leaves it.
        let with = lit_frame(w, h, 512.0, 14008.0, true, |x, y, c| {
            let k = [1.004, 1.0, 0.996][c];
            let (fx, fy) = (
                320.0 + (x as f32 - 320.0) * k,
                240.0 + (y as f32 - 240.0) * k,
            );
            let lit = (fx as usize / 20 + fy as usize / 20) % 2 == 1;
            let level = if lit { 0.4 + 1.1 * fx / w as f32 } else { 0.15 };
            level * [0.55, 1.0, 0.3][c]
        });
        let without = RawFrame {
            levels: Levels {
                saturation: None,
                ..with.levels.clone()
            },
            ..with.clone()
        };
        let settings = DevelopSettings::default();
        let old = prepare(&without, &settings, false).unwrap();
        let new = prepare(&with, &settings, false).unwrap();
        assert_eq!(old.chromatic_aberration, new.chromatic_aberration);
        assert!(new.chromatic_aberration.is_some_and(|s| s.corrected));
        assert!(new.ca_reference.is_none(), "let go once it ran");
        let mut later = prepare_before_ca(&with, &settings, false).unwrap();
        assert!(later.ca_reference.is_some());
        let s = correct_prepared_ca(&mut later, settings.chromatic_aberration.as_ref().unwrap())
            .unwrap();
        assert_eq!(Some(s), new.chromatic_aberration);
        assert_eq!(later.samples, new.samples);
        // Away from what the old develop flagged, the bit.
        let clips = old.gains.map(|g| g * highlights::CLIP_MAGIC);
        let pattern = old.pattern.clone().unwrap();
        let a = develop(&without, &settings).unwrap();
        let b = develop(&with, &settings).unwrap();
        let raw = match &with.samples {
            Samples::U16(v) => v.clone(),
            Samples::F32(_) => unreachable!(),
        };
        let flagged: Vec<bool> = (0..w * h)
            .map(|i| {
                let c = pattern.color_at(i / w, i % w).rgb_index().unwrap();
                let n = ((f32::from(raw[i]) - 512.0) / (14008.0 - 512.0)).min(1.0);
                n * old.gains[c] >= clips[c]
            })
            .collect();
        assert!(flagged.iter().any(|&f| f));
        // Within 20 of a flagged photosite, each way: the demosaic's 16,
        // and the pixels the resample's shift reads past them.
        const REACH: usize = 20;
        let rows: Vec<bool> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                (x.saturating_sub(REACH)..(x + REACH + 1).min(w)).any(|xx| flagged[y * w + xx])
            })
            .collect();
        let near = |x: usize, y: usize| {
            (y.saturating_sub(REACH)..(y + REACH + 1).min(h)).any(|yy| rows[yy * w + x])
        };
        let mut moved = 0;
        for i in 0..w * h {
            if a.image.data[i * 3..i * 3 + 3] != b.image.data[i * 3..i * 3 + 3] {
                moved += 1;
                assert!(near(i % w, i / w), "{},{} moved", i % w, i / w);
            }
        }
        assert!(moved > 0);
    }

    /// A frame with headroom and its twin without, as the develop
    /// before the headroom read it.
    fn and_without(with: &RawFrame) -> RawFrame {
        RawFrame {
            levels: Levels {
                saturation: None,
                ..with.levels.clone()
            },
            ..with.clone()
        }
    }

    /// A grain of its own at each photosite, -1 to 1.
    fn grain(x: usize, y: usize) -> f32 {
        let n = (x as u32).wrapping_mul(0x9e37_79b9) ^ (y as u32).wrapping_mul(0x85eb_ca6b);
        let n = (n ^ (n >> 15)).wrapping_mul(0x2c1b_3c6d);
        ((n >> 8) & 0xffff) as f32 / 32768.0 - 1.0
    }

    /// The noise estimate reads what the develop without the headroom
    /// read, to the bit: a grainy grey sprinkled with photosites past
    /// the white, each in the two-photosite surround of the blocks
    /// round it, measures as its twin does.
    #[test]
    fn the_noise_is_measured_as_without_the_headroom() {
        for (black, white) in CANON_LEVELS {
            // One row of blocks, rows 2 to 17; the two rows each side
            // are no block's, and every block reads them.
            let (w, h) = (512, 20);
            let with = lit_frame(w, h, black, white, true, |x, y, c| {
                if !(2..18).contains(&y) && x % 3 == 0 {
                    1.12
                } else {
                    (0.45 + 0.02 * grain(x, y)) * [0.6, 1.0, 0.5][c]
                }
            });
            let settings = DevelopSettings {
                hot_pixels: None,
                ..Default::default()
            };
            let old = prepare(&and_without(&with), &settings, true).unwrap();
            let new = prepare(&with, &settings, true).unwrap();
            assert!(new.headroom > 1.0);
            let (a, b) = (old.noise.unwrap(), new.noise.unwrap());
            assert!(a.blocks.iter().all(|&n| n > 0), "{a:?}");
            assert_eq!(format!("{a:?}"), format!("{b:?}"), "at {black}/{white}");
        }
    }

    /// A hot photosite past the white is repaired as the develop
    /// without the headroom repaired it: decided on the mosaic cut at
    /// one, and the same value written.
    #[test]
    fn a_hot_pixel_past_the_white_is_repaired_as_without_the_headroom() {
        let (w, h) = (96, 96);
        let with = lit_frame(w, h, 512.0, 14008.0, true, |x, y, c| {
            if (x, y) == (40, 40) {
                1.13
            } else {
                (0.1 + 0.004 * grain(x, y)) * [0.6, 1.0, 0.5][c]
            }
        });
        let settings = DevelopSettings::default();
        let old = prepare(&and_without(&with), &settings, false).unwrap();
        let new = prepare(&with, &settings, false).unwrap();
        assert!(new.headroom > 1.0);
        assert!(
            old.hot_pixels.is_some_and(|s| s.hot > 0),
            "{:?}",
            old.hot_pixels
        );
        assert_eq!(old.hot_pixels, new.hot_pixels);
        let i = 40 * w + 40;
        assert!(old.samples[i] < 0.5, "repaired: {}", old.samples[i]);
        assert_eq!(old.samples[i].to_bits(), new.samples[i].to_bits());
        assert_eq!(old.samples, new.samples);
    }

    /// A frame of clumped noise (`clumps`), with hot photosites from
    /// faint to plain, and with `past` one past the white.
    fn clumped_frame(past: bool) -> RawFrame {
        use clumps::tests::{LOUD, SIZE, clump_by, plain};
        let pattern = CfaPattern::rggb();
        let truth = plain();
        let white = noise::tests::noisy(&truth, &pattern, SIZE.0, &LOUD, 31);
        let mut cfa = clump_by(&white, &truth, &pattern, [1.0; 3]);
        for (k, i) in (40 * SIZE.0 + 40..cfa.len()).step_by(4099).enumerate() {
            cfa[i] += 0.1 + 0.02 * (k % 20) as f32;
        }
        if past {
            cfa[20 * SIZE.0 + 20] = 1.13;
        }
        lit_frame(SIZE.0, SIZE.1, 512.0, 14008.0, true, |x, y, _| {
            cfa[y * SIZE.0 + x]
        })
    }

    /// The hot-pixel repair of a frame whose level was raised for clumps
    /// goes by the level as measured, on the mosaic and on its cut.
    #[test]
    fn the_hot_pixel_repair_takes_no_raise() {
        for past in [false, true] {
            let frame = clumped_frame(past);
            let settings = DevelopSettings {
                chromatic_aberration: None,
                ..Default::default()
            };
            let options = settings.hot_pixels.expect("on by default");
            let p = prepare(&frame, &settings, true).unwrap();
            assert_eq!(p.headroom > 1.0, past);
            let estimate = p.noise.unwrap();
            assert!(estimate.raised.iter().all(|&r| r > 1.2), "{estimate:?}");
            let by = |model: &noise::NoiseModel| {
                let mut read: Vec<f32> = normalize_levels(&frame);
                read.iter_mut().for_each(|v| *v = v.min(1.0));
                let pattern = CfaPattern::rggb();
                hotpixels::fix_hot_pixels(
                    &mut read,
                    frame.width,
                    frame.height,
                    &pattern,
                    model,
                    &options,
                )
                .unwrap()
            };
            let measured = by(&estimate.measured());
            assert_ne!(measured, by(&estimate.model), "no test");
            assert_eq!(p.hot_pixels, Some(measured));
        }
    }

    /// The profiled denoise of a frame raised for clumps is told what a
    /// photosite has of the raised level. It leaves less color noise than
    /// at the level as measured, and the picture as light as it was.
    #[test]
    fn a_clumped_frame_is_denoised_further_and_no_lighter() {
        let settings = DevelopSettings {
            chromatic_aberration: None,
            hot_pixels: None,
            ..Default::default()
        };
        let p = prepare(&clumped_frame(false), &settings, true).unwrap();
        let estimate = p.noise.unwrap();
        let mut as_measured = p.clone();
        as_measured.noise = Some(noise::NoiseEstimate::of(
            estimate.measured(),
            estimate.blocks,
            estimate.bins,
        ));
        let options = denoise::DenoiseOptions::default();
        let (kept, all) = (
            p.denoise_options(&options).kept,
            as_measured.denoise_options(&options).kept,
        );
        for c in 0..3 {
            assert!(estimate.share[c] < 0.95, "{estimate:?}");
            assert_eq!(kept[c], all[c] * estimate.share[c]);
        }
        let rgb = demosaic_prepared(&p, &settings).unwrap().0;
        let run = |p: &Prepared| {
            let mut out = rgb.clone();
            let model = p.noise_model().unwrap();
            let options = p.denoise_options(&options);
            denoise::denoise_picture(&mut out, p.width, p.height, &model, &options, false).unwrap();
            // Red less green, and blue less green, over blocks of 4: how
            // they differ from the block 16 to the right. And the means.
            let block = |x: usize, y: usize, c: usize| -> f64 {
                let site = |k: usize| out[((y + k / 4) * p.width + x + k % 4) * 3 + c];
                (0..16).map(|k| f64::from(site(k))).sum::<f64>() / 16.0
            };
            let (mut color, mut n) = (0.0, 0.0);
            for y in (64..p.height - 64).step_by(16) {
                for x in (64..p.width - 80).step_by(16) {
                    for c in [0, 2] {
                        let at = |x| block(x, y, c) - block(x, y, 1);
                        color += (at(x) - at(x + 16)).powi(2);
                        n += 1.0;
                    }
                }
            }
            let mean = [0, 1, 2].map(|c| {
                let of = out.as_chunks::<3>().0.iter().map(|px| f64::from(px[c]));
                of.sum::<f64>() / (p.width * p.height) as f64
            });
            ((color / n).sqrt(), mean)
        };
        let ((was, before), (now, after)) = (run(&as_measured), run(&p));
        println!("color {was:.5} to {now:.5}, means {before:.5?} to {after:.5?}");
        assert!(now < was * 0.85, "{was} to {now}");
        for c in 0..3 {
            assert!((after[c] / before[c] - 1.0).abs() < 0.005, "{c}");
        }
    }

    /// A Canon frame with nothing at the develop's old flag takes no
    /// headroom at all: the same prepared mosaic to the bit, its
    /// headroom one.
    #[test]
    fn an_unblown_frame_takes_no_headroom() {
        let with = lit_frame(64, 64, 512.0, 14008.0, true, |x, y, c| {
            (0.9 + 0.08 * grain(x, y)) * [0.6, 1.0, 0.5][c]
        });
        let settings = DevelopSettings::default();
        let old = prepare(&and_without(&with), &settings, true).unwrap();
        let new = prepare(&with, &settings, true).unwrap();
        assert_eq!(new.headroom, 1.0);
        assert_eq!(old.samples, new.samples);
        assert_eq!(format!("{:?}", old.noise), format!("{:?}", new.noise));
    }

    /// A field every channel of which reached the ADC's top is rebuilt
    /// neutral, at the brightest gain times the headroom: as bright as
    /// the recovered edge round it can be, and no cast.
    #[test]
    fn a_field_blown_past_the_saturation_stays_neutral() {
        for (black, white) in CANON_LEVELS {
            let frame = lit_frame(8, 8, black, white, true, |_, _, _| 2.0);
            let out = develop(&frame, &DevelopSettings::default()).unwrap();
            let headroom = frame.levels.headroom();
            assert_eq!(out.highlights.unwrap().clipped, 64);
            for px in out.image.pixels() {
                for v in px {
                    assert!((v - 4.0 * headroom).abs() < 5e-2 * headroom, "{px:?}");
                }
            }
        }
    }

    /// A grey bright enough to take green past the white and under the
    /// saturation, red and blue under theirs: green is light, nothing
    /// is rebuilt, and the grey comes out grey where without the
    /// headroom green was flagged and rebuilt.
    #[test]
    fn a_channel_over_the_white_and_under_the_saturation_is_read() {
        for (black, white) in CANON_LEVELS {
            let gains = [2.0, 1.0, 4.0];
            // Halfway from the white to where opposed now flags.
            let headroom = lit_frame(2, 2, black, white, true, |_, _, _| 0.0)
                .levels
                .headroom();
            let level = 1.0 + 0.5 * (headroom * highlights::CLIP_MAGIC - 1.0);
            let with = lit_frame(16, 16, black, white, true, |_, _, c| level / gains[c]);
            let out = develop(&with, &DevelopSettings::default()).unwrap();
            assert_eq!(out.highlights.unwrap().clipped, 0);
            for px in out.image.pixels() {
                let spread = px.iter().copied().fold(0.0f32, f32::max)
                    - px.iter().copied().fold(f32::INFINITY, f32::min);
                assert!(spread < 2e-3 * level, "{px:?}");
            }
            let without = RawFrame {
                levels: Levels {
                    saturation: None,
                    ..with.levels.clone()
                },
                ..with.clone()
            };
            let old = develop(&without, &DevelopSettings::default()).unwrap();
            assert!(old.highlights.unwrap().clipped > 0);
        }
    }
}
