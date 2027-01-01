//! DCP camera profiles: the file, its tags, and the hue/saturation/value
//! map that is the accurate half of one.
//!
//! A DCP is a TIFF whose magic number is `RC` (0x4352) instead of 42 and
//! whose single IFD holds DNG's profile tags: the matrix pair, the
//! forward matrices, a hue/saturation/value map per illuminant, a look
//! table, a tone curve and a baseline exposure offset. rawler's TIFF
//! reader refuses that magic and then goes looking for the sub-IFDs and
//! image data a profile does not have, so the reader here is our own:
//! one flat IFD, the handful of types DNG uses, bounds checked.
//!
//! What this module does not do is decide how a profile is rendered.
//! The matrices, the map, and the look table go to the profile stage
//! ([`crate::develop::profile`]): an Adobe "Camera ..." profile carries
//! its character in the look table, often with no map at all, so a
//! profile without it is the bare matrix. The tone curve is Adobe's
//! rendering of the whole picture, so it is parsed, kept here, and
//! applied by nothing here: a consumer may render with it in place of its
//! own ([`crate::tone_curve`] reads it as Adobe does), and
//! [`DcpInfo::tone_curve`] says from the header alone whether there is
//! one to render with.
//!
//! The map's interpolation, the illuminant weighting and the encoding
//! follow the DNG 1.7.1.0 specification. RawTherapee's
//! `rtengine/dcp.cc` (GPL-3.0-or-later; Jacques Desmis, Oliver Duis and
//! the RawTherapee developers) was read alongside it for what real
//! files carry and where the specification is quiet, but no code was
//! copied: what follows was written from the specification.

use std::path::Path;
use std::sync::Arc;

use rawcolor::{Calibration, CalibrationIlluminant, CameraProfile, Mat3};

use crate::color::Profile;
use crate::error::{Error, Result};
use crate::tone_curve::ToneCurve;

/// The magic number in a DCP's header, where a TIFF carries 42.
const MAGIC: u16 = 0x4352;

/// Tags, DNG's numbering.
mod tag {
    pub const UNIQUE_CAMERA_MODEL: u16 = 50708;
    pub const COLOR_MATRIX_1: u16 = 50721;
    pub const COLOR_MATRIX_2: u16 = 50722;
    pub const CALIBRATION_ILLUMINANT_1: u16 = 50778;
    pub const CALIBRATION_ILLUMINANT_2: u16 = 50779;
    pub const PROFILE_CALIBRATION_SIGNATURE: u16 = 50932;
    pub const PROFILE_NAME: u16 = 50936;
    pub const PROFILE_HUE_SAT_MAP_DIMS: u16 = 50937;
    pub const PROFILE_HUE_SAT_MAP_DATA_1: u16 = 50938;
    pub const PROFILE_HUE_SAT_MAP_DATA_2: u16 = 50939;
    pub const PROFILE_TONE_CURVE: u16 = 50940;
    pub const PROFILE_EMBED_POLICY: u16 = 50941;
    pub const PROFILE_COPYRIGHT: u16 = 50942;
    pub const FORWARD_MATRIX_1: u16 = 50964;
    pub const FORWARD_MATRIX_2: u16 = 50965;
    pub const PROFILE_LOOK_TABLE_DIMS: u16 = 50981;
    pub const PROFILE_LOOK_TABLE_DATA: u16 = 50982;
    pub const PROFILE_HUE_SAT_MAP_ENCODING: u16 = 51107;
    pub const PROFILE_LOOK_TABLE_ENCODING: u16 = 51108;
    pub const BASELINE_EXPOSURE_OFFSET: u16 = 51109;
}

/// Nothing sane is this large; a file that claims to be is refused
/// before it is read.
const MAX_FILE: u64 = 128 << 20;

/// What a profile says about being carried into a converted file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EmbedPolicy {
    /// 0: embed it wherever it goes.
    #[default]
    AllowCopying,
    /// 1: embed it, but it may not be moved on to another file.
    EmbedIfUsed,
    /// 2: do not embed it.
    EmbedNever,
    /// 3: no restriction at all.
    NoRestrictions,
    /// Anything else the file says.
    Other(u32),
}

impl EmbedPolicy {
    fn from_code(code: u32) -> Self {
        match code {
            0 => EmbedPolicy::AllowCopying,
            1 => EmbedPolicy::EmbedIfUsed,
            2 => EmbedPolicy::EmbedNever,
            3 => EmbedPolicy::NoRestrictions,
            other => EmbedPolicy::Other(other),
        }
    }

    fn code(self) -> u32 {
        match self {
            EmbedPolicy::AllowCopying => 0,
            EmbedPolicy::EmbedIfUsed => 1,
            EmbedPolicy::EmbedNever => 2,
            EmbedPolicy::NoRestrictions => 3,
            EmbedPolicy::Other(code) => code,
        }
    }
}

/// How a table's values are encoded: what curve the RGB is on before it
/// becomes HSV.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Encoding {
    /// 0: linear ProPhoto.
    #[default]
    Linear,
    /// 1: sRGB's transfer curve over ProPhoto's primaries.
    Srgb,
}

impl Encoding {
    fn from_code(code: u32) -> Self {
        match code {
            1 => Encoding::Srgb,
            _ => Encoding::Linear,
        }
    }
}

/// A hue/saturation/value map: a lattice of (hue shift in degrees,
/// saturation scale, value scale) over HSV of ProPhoto.
///
/// Hue wraps over `hue_divisions` steps of 360 degrees; saturation and
/// value run 0 to 1 over `sat_divisions - 1` and `val_divisions - 1`
/// steps and clamp outside. A `val_divisions` of 1 is a two dimensional
/// map, which acts the same at every value.
///
/// Equal entry by entry as numbers, a NaN equal to a NaN, so a map
/// holding one is still equal to itself and a profile carrying it
/// still finds the base it made (§706).
#[derive(Debug, Clone)]
pub struct HueSatMap {
    pub hue_divisions: usize,
    pub sat_divisions: usize,
    pub val_divisions: usize,
    pub encoding: Encoding,
    /// Value slowest, then hue, saturation fastest.
    pub data: Vec<[f32; 3]>,
}

impl PartialEq for HueSatMap {
    fn eq(&self, other: &Self) -> bool {
        let same = |a: f32, b: f32| a == b || (a.is_nan() && b.is_nan());
        self.hue_divisions == other.hue_divisions
            && self.sat_divisions == other.sat_divisions
            && self.val_divisions == other.val_divisions
            && self.encoding == other.encoding
            && self.data.len() == other.data.len()
            && self
                .data
                .iter()
                .zip(&other.data)
                .all(|(a, b)| a.iter().zip(b).all(|(a, b)| same(*a, *b)))
    }
}

/// The most nodes an axis of a table may have.
///
/// Real profiles use 90 hues and 30 saturations; dcamprof's largest
/// are 90x30x30. The cap is here so a file that claims four million
/// nodes an axis is turned away rather than overflowing the product of
/// the three, and it is far above anything a profile has reason to
/// carry.
pub const MAX_DIVISIONS: usize = 1024;

impl HueSatMap {
    /// A map of these dimensions that changes nothing.
    ///
    /// Panics above [`MAX_DIVISIONS`] on an axis: this is for building
    /// a map in hand, and a dimension that large is a mistake in the
    /// calling code, not in a file. A map read from a file goes
    /// through [`Dcp::from_bytes`], which refuses it instead.
    pub fn identity(hue_divisions: usize, sat_divisions: usize, val_divisions: usize) -> Self {
        assert!(
            hue_divisions <= MAX_DIVISIONS
                && sat_divisions <= MAX_DIVISIONS
                && val_divisions <= MAX_DIVISIONS,
            "a hue/sat map axis may have at most {MAX_DIVISIONS} nodes"
        );
        Self {
            hue_divisions,
            sat_divisions,
            val_divisions,
            encoding: Encoding::Linear,
            data: vec![[0.0, 1.0, 1.0]; hue_divisions * sat_divisions * val_divisions],
        }
    }

    fn check(&self) -> Result<()> {
        if self.hue_divisions == 0 || self.sat_divisions < 2 || self.val_divisions == 0 {
            return Err(Error::Profile(format!(
                "hue/sat map dimensions {}x{}x{} are not usable",
                self.hue_divisions, self.sat_divisions, self.val_divisions
            )));
        }
        if self.hue_divisions > MAX_DIVISIONS
            || self.sat_divisions > MAX_DIVISIONS
            || self.val_divisions > MAX_DIVISIONS
        {
            return Err(Error::Profile(format!(
                "hue/sat map dimensions {}x{}x{} are past the {MAX_DIVISIONS} a table may have \
                 on an axis",
                self.hue_divisions, self.sat_divisions, self.val_divisions
            )));
        }
        // Checked, not because the cap above leaves room to overflow,
        // but so that the multiply cannot be the thing that decides.
        let want = self
            .hue_divisions
            .checked_mul(self.sat_divisions)
            .and_then(|n| n.checked_mul(self.val_divisions))
            .ok_or_else(|| {
                Error::Profile(format!(
                    "hue/sat map dimensions {}x{}x{} do not multiply",
                    self.hue_divisions, self.sat_divisions, self.val_divisions
                ))
            })?;
        if self.data.len() != want {
            return Err(Error::Profile(format!(
                "hue/sat map of {}x{}x{} carries {} entries, not {want}",
                self.hue_divisions,
                self.sat_divisions,
                self.val_divisions,
                self.data.len()
            )));
        }
        Ok(())
    }

    /// Whether the map leaves every color alone.
    pub fn is_identity(&self) -> bool {
        self.data
            .iter()
            .all(|e| e[0] == 0.0 && e[1] == 1.0 && e[2] == 1.0)
    }

    /// The entry for a color: hue in degrees, saturation and value in 0
    /// to 1, trilinear between the lattice's nodes and wrapping in hue.
    pub fn lookup(&self, hue: f32, sat: f32, val: f32) -> [f32; 3] {
        let divisions = self.hue_divisions;
        let h = wrap_degrees(hue) * (divisions as f32 / 360.0);
        let floor = h.floor();
        // Below `divisions` but where the scale rounds a hue a hair
        // under 360 up to it: the modulo only then.
        let mut h0 = floor as usize;
        if h0 >= divisions {
            h0 %= divisions;
        }
        let h1 = if h0 + 1 == divisions { 0 } else { h0 + 1 };
        let hf = h - floor;

        let (s0, s1, sf) = span(sat, self.sat_divisions);
        let (v0, v1, vf) = span(val, self.val_divisions);

        // Each corner read once, all three channels with it.
        let plane = |v: usize| -> [f32; 3] {
            let a = (v * divisions + h0) * self.sat_divisions;
            let b = (v * divisions + h1) * self.sat_divisions;
            let (a0, b0, a1, b1) = (
                self.data[a + s0],
                self.data[b + s0],
                self.data[a + s1],
                self.data[b + s1],
            );
            std::array::from_fn(|c| {
                let lo = lerp(a0[c], b0[c], hf);
                let hi = lerp(a1[c], b1[c], hf);
                lerp(lo, hi, sf)
            })
        };
        let near = plane(v0);
        if v1 == v0 {
            near
        } else {
            let far = plane(v1);
            std::array::from_fn(|c| lerp(near[c], far[c], vf))
        }
    }

    /// `weight` of `self` and the rest of `other`, entry by entry: how
    /// DNG blends the two illuminants' maps, by the same weight the
    /// matrices are blended with.
    pub fn blend(&self, other: &HueSatMap, weight: f32) -> Result<HueSatMap> {
        if self.hue_divisions != other.hue_divisions
            || self.sat_divisions != other.sat_divisions
            || self.val_divisions != other.val_divisions
        {
            return Err(Error::Profile(
                "the two illuminants' hue/sat maps have different dimensions".into(),
            ));
        }
        let w = weight.clamp(0.0, 1.0);
        Ok(HueSatMap {
            data: self
                .data
                .iter()
                .zip(&other.data)
                .map(|(a, b)| std::array::from_fn(|c| b[c] + (a[c] - b[c]) * w))
                .collect(),
            ..self.clone()
        })
    }
}

/// `x.rem_euclid(360.0)`, to the bit, without the call to `fmodf` it
/// makes for a hue within a turn of the circle, which is every hue a
/// map reads but one already far out.
///
/// Within a turn the remainder is `x` itself (`fmod` is exact), and
/// `x - 360` and `x + 360` round as `rem_euclid`'s own sum does: the
/// first is exact (Sterbenz), the second is the sum `rem_euclid`
/// makes. The ends are left to it, where a zero's sign is at stake.
#[inline]
pub(crate) fn wrap_degrees(x: f32) -> f32 {
    if (0.0..360.0).contains(&x) {
        x
    } else if (360.0..720.0).contains(&x) {
        x - 360.0
    } else if x > -360.0 && x < 0.0 {
        x + 360.0
    } else {
        x.rem_euclid(360.0)
    }
}

/// Where a value sits between two nodes of a 0-to-1 axis, clamped.
#[inline]
fn span(v: f32, divisions: usize) -> (usize, usize, f32) {
    if divisions < 2 {
        return (0, 0, 0.0);
    }
    let scaled = v.clamp(0.0, 1.0) * (divisions - 1) as f32;
    let i = (scaled.floor() as usize).min(divisions - 2);
    (i, i + 1, scaled - i as f32)
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Both illuminants' maps. `secondary` is absent when the file carries
/// one map, which then acts at every temperature.
#[derive(Debug, Clone, PartialEq)]
pub struct HueSatMaps {
    pub primary: HueSatMap,
    pub secondary: Option<HueSatMap>,
}

/// The look table: the same lattice as a hue/sat map, one for every
/// illuminant, applied after the map (see [`crate::develop::profile`]).
pub type LookTable = HueSatMap;

/// The tables a DNG's own profile carries on IFD 0, each read and
/// checked as a DCP's are ([`embedded_table`]).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DngTables {
    /// `ProfileHueSatMapData1` and `ProfileHueSatMapData2`, in that
    /// order, each with the EXIF code of the `CalibrationIlluminant` of
    /// its number.
    pub maps: Vec<(u16, HueSatMap)>,
    /// `ProfileLookTableData`.
    pub look: Option<Arc<LookTable>>,
}

impl DngTables {
    /// The maps beside the calibrations `camera` is made of: each goes
    /// with the matrix of its illuminant, whichever order the file has
    /// them in. A lone map acts at every temperature, as does the first
    /// where neither calibration has one of its own (an illuminant the
    /// file does not name).
    pub fn maps_for(&self, camera: &CameraProfile) -> Option<HueSatMaps> {
        let of = |illuminant: CalibrationIlluminant| {
            self.maps
                .iter()
                .find(|(code, _)| CalibrationIlluminant::from_exif_code(*code) == Some(illuminant))
                .map(|(_, map)| map.clone())
        };
        let warm = of(camera.primary.illuminant);
        let cool = camera.secondary.as_ref().and_then(|c| of(c.illuminant));
        let (primary, secondary) = match (warm, cool) {
            (Some(warm), cool) => (warm, cool),
            (None, Some(cool)) => (cool, None),
            (None, None) => (self.maps.first()?.1.clone(), None),
        };
        Some(HueSatMaps { primary, secondary })
    }
}

/// One illuminant's worth of a DCP.
#[derive(Debug, Clone, PartialEq)]
pub struct DcpCalibration {
    /// The EXIF LightSource code the file gives.
    pub illuminant: u16,
    /// `ColorMatrix`, row major: XYZ (D50) to camera.
    pub color_matrix: [f64; 9],
    /// `ForwardMatrix`, row major: white-balanced camera to XYZ (D50).
    pub forward_matrix: Option<[f64; 9]>,
    pub hue_sat_map: Option<HueSatMap>,
}

/// What a profile says about itself: everything but its tables.
///
/// What a listing of the profile directory needs, and all it reads.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DcpInfo {
    pub name: Option<String>,
    pub unique_camera_model: Option<String>,
    pub copyright: Option<String>,
    pub embed_policy: EmbedPolicy,
    /// Whether the profile carries a tone curve a consumer can render
    /// with: what [`Profile::tone_curve`] would be `Some` for.
    pub tone_curve: bool,
}

/// A camera profile as a DCP file holds it.
#[derive(Debug, Clone, PartialEq)]
pub struct Dcp {
    pub name: Option<String>,
    /// `UniqueCameraModel`: which camera the profile was made for.
    pub unique_camera_model: Option<String>,
    /// `ProfileCopyright`: shown beside the profile's name, so a
    /// profile whose license says something says it.
    pub copyright: Option<String>,
    /// `ProfileCalibrationSignature`: whose calibration the profile
    /// expects a file's `CameraCalibration` matrices to be. Read and
    /// used by nothing: the engine builds no `CameraCalibration` of its
    /// own and leaves a file's alone, so there is nothing to match
    /// against. It is kept because a reader that does honor it would
    /// want it, and because dropping a tag on the way through
    /// [`Dcp::to_bytes`] would be a lie.
    pub calibration_signature: Option<String>,
    /// `ProfileEmbedPolicy`: what the profile's maker allows a
    /// converter to do with it. Read and honored by nothing, because
    /// nothing here embeds a profile in anything yet; the linear DNG
    /// writer carries the file's own tags and no profile. It becomes
    /// load bearing the day an export embeds one.
    pub embed_policy: EmbedPolicy,
    /// The lower-temperature calibration.
    pub primary: DcpCalibration,
    /// The higher-temperature calibration, when the profile has two.
    pub secondary: Option<DcpCalibration>,
    /// `BaselineExposureOffset`, stops. Read and reported; nothing here
    /// applies it.
    pub baseline_exposure_offset: Option<f32>,
    /// The look table, which the profile stage applies after the map.
    pub look: Option<LookTable>,
    /// `ProfileToneCurve` as (input, output) pairs, kept apart as a look.
    pub tone_curve: Option<Vec<[f32; 2]>>,
}

impl Dcp {
    /// Read a DCP from a file.
    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        use std::io::Read;
        let path = path.as_ref();
        let (file, len) = open_profile(path).map_err(|e| at_path(path, e))?;
        let mut bytes = Vec::with_capacity(len as usize);
        file.take(len).read_to_end(&mut bytes)?;
        Self::from_bytes(&bytes).map_err(|e| at_path(path, e))
    }

    /// Read a DCP from its bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let ifd = Ifd::parse(bytes)?;

        let dims = ifd.u32s(tag::PROFILE_HUE_SAT_MAP_DIMS)?;
        let map_encoding = ifd
            .u32s(tag::PROFILE_HUE_SAT_MAP_ENCODING)?
            .and_then(|v| v.first().copied())
            .map_or(Encoding::Linear, Encoding::from_code);
        let map = |tag| -> Result<Option<HueSatMap>> {
            let Some(data) = ifd.floats(tag)? else {
                return Ok(None);
            };
            let Some(dims) = &dims else {
                return Err(Error::Profile(
                    "a hue/sat map without ProfileHueSatMapDims".into(),
                ));
            };
            Ok(Some(table(dims, data, map_encoding)?))
        };

        let matrix = |tag| -> Result<Option<[f64; 9]>> {
            match ifd.floats(tag)? {
                None => Ok(None),
                Some(v) if v.len() == 9 => Ok(Some(std::array::from_fn(|i| v[i] as f64))),
                Some(v) => Err(Error::Profile(format!(
                    "tag {tag} is a matrix of {} values, not 9",
                    v.len()
                ))),
            }
        };

        let illuminant = |tag| -> Result<Option<u16>> {
            Ok(ifd
                .u32s(tag)?
                .and_then(|v| v.first().copied())
                .map(|v| v as u16))
        };

        let one = matrix(tag::COLOR_MATRIX_1)?.ok_or_else(|| {
            Error::Profile("no ColorMatrix1: this is not a usable camera profile".into())
        })?;
        let first = DcpCalibration {
            illuminant: illuminant(tag::CALIBRATION_ILLUMINANT_1)?.unwrap_or(0),
            color_matrix: one,
            forward_matrix: matrix(tag::FORWARD_MATRIX_1)?,
            hue_sat_map: map(tag::PROFILE_HUE_SAT_MAP_DATA_1)?,
        };
        let second = match matrix(tag::COLOR_MATRIX_2)? {
            None => None,
            Some(m) => Some(DcpCalibration {
                illuminant: illuminant(tag::CALIBRATION_ILLUMINANT_2)?.unwrap_or(0),
                color_matrix: m,
                forward_matrix: matrix(tag::FORWARD_MATRIX_2)?,
                hue_sat_map: map(tag::PROFILE_HUE_SAT_MAP_DATA_2)?,
            }),
        };

        // The pair in DNG's order, the cooler illuminant second, so the
        // weighting and the maps line up with what rawcolor does with
        // them.
        let (primary, secondary) = match second {
            Some(second) if cct_of(second.illuminant) < cct_of(first.illuminant) => {
                (second, Some(first))
            }
            second => (first, second),
        };

        let look = match (
            ifd.u32s(tag::PROFILE_LOOK_TABLE_DIMS)?,
            ifd.floats(tag::PROFILE_LOOK_TABLE_DATA)?,
        ) {
            (Some(dims), Some(data)) => {
                let encoding = ifd
                    .u32s(tag::PROFILE_LOOK_TABLE_ENCODING)?
                    .and_then(|v| v.first().copied())
                    .map_or(Encoding::Linear, Encoding::from_code);
                // A look table with an entry that is not a number, or
                // is past the cap, is dropped alone, not the profile
                // with it: such a file read and rendered before the
                // table was applied, and an edit naming it keeps its
                // matrices and its map.
                if data.iter().all(|v| usable_entry(*v)) {
                    Some(table(&dims, data, encoding)?)
                } else {
                    log::warn!(
                        "a look table carries an entry that is not a finite number within \
                         {MAX_TABLE_ENTRY}; the profile is read without it"
                    );
                    None
                }
            }
            _ => None,
        };

        let tone_curve = curve_points(&ifd)?;

        Ok(Dcp {
            name: ifd.ascii(tag::PROFILE_NAME)?,
            unique_camera_model: ifd.ascii(tag::UNIQUE_CAMERA_MODEL)?,
            copyright: ifd.ascii(tag::PROFILE_COPYRIGHT)?,
            calibration_signature: ifd.ascii(tag::PROFILE_CALIBRATION_SIGNATURE)?,
            embed_policy: ifd
                .u32s(tag::PROFILE_EMBED_POLICY)?
                .and_then(|v| v.first().copied())
                .map_or(EmbedPolicy::default(), EmbedPolicy::from_code),
            primary,
            secondary,
            baseline_exposure_offset: ifd
                .floats(tag::BASELINE_EXPOSURE_OFFSET)?
                .and_then(|v| v.first().copied())
                .and_then(sane_offset),
            look,
            tone_curve,
        })
    }

    /// What to call it: its `ProfileName`, else the camera it names.
    pub fn title(&self) -> Option<&str> {
        self.name
            .as_deref()
            .or(self.unique_camera_model.as_deref())
            .filter(|s| !s.is_empty())
    }

    /// What a profile says about itself, without reading its tables.
    ///
    /// A directory of profiles is listed with this, thousands of files
    /// for a copy of Adobe's: only the header, the directory, and the
    /// few values it answers with are read from the disk, never the
    /// hue map and the look table, a megabyte of floats in a profile
    /// that carries a 90x30x30 look. Reading a profile in full is for
    /// the one that is chosen. What it answers is
    /// [`Dcp::info_from_bytes`]'s on the whole file, errors included.
    pub fn info(path: impl AsRef<Path>) -> Result<DcpInfo> {
        let path = path.as_ref();
        Self::info_sparse(path).map_err(|e| at_path(path, e))
    }

    fn info_sparse(path: &Path) -> Result<DcpInfo> {
        use std::io::{Read, Seek, SeekFrom};
        /// Read whole up to this, and as the first piece past it: the
        /// header and, in every file seen, the directory.
        const HEAD: usize = 4096;
        let (mut file, len) = open_profile(path)?;
        let len = len as usize;
        if len <= HEAD {
            let mut bytes = Vec::with_capacity(len);
            (&mut file).take(len as u64).read_to_end(&mut bytes)?;
            return Self::info_from_bytes(&bytes);
        }
        // The file's length in zeros, which the allocator hands over
        // untouched, with only the pieces the answer reads filled in:
        // the parse then checks every offset against the real length
        // and reads the same bytes it would from the whole file.
        let mut bytes = vec![0u8; len];
        let mut fill = |bytes: &mut [u8], from: usize, to: usize| -> Result<()> {
            let to = to.min(len);
            if from < to {
                file.seek(SeekFrom::Start(from as u64))?;
                file.read_exact(&mut bytes[from..to])?;
            }
            Ok(())
        };
        fill(&mut bytes, 0, HEAD)?;
        let little = &bytes[0..2] == b"II";
        let u32_at = |b: &[u8], at: usize| {
            let v = [b[at], b[at + 1], b[at + 2], b[at + 3]];
            if little {
                u32::from_le_bytes(v)
            } else {
                u32::from_be_bytes(v)
            }
        };
        let start = u32_at(&bytes, 4) as usize;
        // The count, wherever it is: past the first block, or across
        // its end.
        if start.saturating_add(2) > HEAD {
            fill(&mut bytes, start, start.saturating_add(2))?;
        }
        if start.saturating_add(2) <= len {
            let b = [bytes[start], bytes[start + 1]];
            let count = if little {
                u16::from_le_bytes(b)
            } else {
                u16::from_be_bytes(b)
            } as usize;
            fill(&mut bytes, start + 2, start + 2 + count * 12)?;
        }
        // The values the answer reads, where the directory says.
        let wanted: Vec<(usize, usize)> = {
            let ifd = Ifd::parse(&bytes)?;
            [
                tag::PROFILE_NAME,
                tag::UNIQUE_CAMERA_MODEL,
                tag::PROFILE_COPYRIGHT,
                tag::PROFILE_EMBED_POLICY,
                tag::PROFILE_TONE_CURVE,
            ]
            .into_iter()
            .filter(|&t| t != tag::PROFILE_TONE_CURVE || !curve_too_long(&ifd))
            .filter_map(|t| ifd.entry(t))
            .map(|e| (e.offset, e.offset + type_size(e.kind) * e.count))
            .collect()
        };
        for (from, to) in wanted {
            fill(&mut bytes, from, to)?;
        }
        Self::info_from_bytes(&bytes)
    }

    /// [`Dcp::info`] from bytes already in hand.
    pub fn info_from_bytes(bytes: &[u8]) -> Result<DcpInfo> {
        let ifd = Ifd::parse(bytes)?;
        // Enough of a check to keep a file that is not a profile out of
        // a listing, without decoding the matrix itself.
        if ifd.entry(tag::COLOR_MATRIX_1).is_none() {
            return Err(Error::Profile(
                "no ColorMatrix1: this is not a usable camera profile".into(),
            ));
        }
        Ok(DcpInfo {
            name: ifd.ascii(tag::PROFILE_NAME)?,
            unique_camera_model: ifd.ascii(tag::UNIQUE_CAMERA_MODEL)?,
            copyright: ifd.ascii(tag::PROFILE_COPYRIGHT)?,
            embed_policy: ifd
                .u32s(tag::PROFILE_EMBED_POLICY)?
                .and_then(|v| v.first().copied())
                .map_or(EmbedPolicy::default(), EmbedPolicy::from_code),
            // A curve that will not read is no curve: the full read
            // refuses such a file, so nothing would render with it.
            tone_curve: curve_points(&ifd)
                .ok()
                .flatten()
                .is_some_and(|p| ToneCurve::new(&p).is_some()),
        })
    }

    /// The engine's profile: the matrix pair, the forward matrices, the
    /// map, the look table, and the tone curve when it is one Adobe
    /// would render with ([`ToneCurve::new`]; one that is not is
    /// dropped alone, with a warning).
    ///
    /// A calibration this build cannot use — an illuminant code it does
    /// not know, a matrix that does not invert — is dropped and the
    /// other one carries the profile, as `color::profile_from_frame`
    /// does with a file's own calibrations. Only a profile with none
    /// left is refused.
    pub fn profile(&self) -> Result<Profile> {
        let build = |c: &DcpCalibration| -> Option<Calibration> {
            let illuminant = CalibrationIlluminant::from_exif_code(c.illuminant)?;
            let mut calibration = Calibration::new(illuminant, mat3(&c.color_matrix)?);
            // A forward matrix that will not invert is dropped on its
            // own: the color matrix alone still develops the picture.
            if let Some(forward) = c.forward_matrix.as_ref().and_then(mat3) {
                calibration = calibration.with_forward_matrix(forward);
            }
            Some(calibration)
        };

        let usable: Vec<(&DcpCalibration, Calibration)> = std::iter::once(&self.primary)
            .chain(self.secondary.as_ref())
            .filter_map(|c| build(c).map(|k| (c, k)))
            .collect();
        let (camera, dropped) = match usable.as_slice() {
            [] => {
                return Err(Error::Profile(format!(
                    "no usable calibration: illuminant {} is not one this build knows, or its \
                     matrix does not invert",
                    self.primary.illuminant
                )));
            }
            [(_, one)] => (CameraProfile::single(*one), self.secondary.is_some()),
            [(_, warm), (_, cool)] => (CameraProfile::dual(*warm, *cool), false),
            _ => unreachable!("a DCP carries at most two calibrations"),
        };
        if dropped {
            log::warn!(
                "{}: one calibration was dropped, its illuminant or its matrix being unusable",
                self.title().unwrap_or("camera profile")
            );
        }

        // The maps of the calibrations that survived, in the order the
        // matrices ended up in.
        let mut maps = usable.iter().filter_map(|(c, _)| c.hue_sat_map.as_ref());
        let maps = maps.next().map(|primary| HueSatMaps {
            primary: primary.clone(),
            // A profile with one map has it act at every temperature,
            // which is what DNG says and what a dropped calibration
            // leaves behind.
            secondary: maps.next().cloned(),
        });

        Ok(Profile {
            camera,
            name: self.title().map(str::to_string),
            unique_camera_model: self.unique_camera_model.clone(),
            copyright: self.copyright.clone(),
            embed_policy: self.embed_policy,
            baseline_exposure_offset: self.baseline_exposure_offset.and_then(sane_offset),
            maps: maps.map(Arc::new),
            look: self
                .look
                .clone()
                .filter(|l| l.data.iter().flatten().all(|v| usable_entry(*v)))
                .map(Arc::new),
            tone_curve: self.tone_curve.as_deref().and_then(|points| {
                let curve = ToneCurve::new(points);
                if curve.is_none() {
                    log::warn!(
                        "{}: its tone curve is not one to render with (a point outside 0..1, \
                         or an input not above the one before it); the profile is read \
                         without it",
                        self.title().unwrap_or("camera profile")
                    );
                }
                curve.map(Arc::new)
            }),
        })
    }

    /// The file's bytes: what [`Dcp::from_bytes`] reads, written back.
    ///
    /// Little endian, one IFD, the tags in order. It is here so the
    /// reader can be tested against files this build makes, and for the
    /// profile maker a chart shot will want (notes §78).
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut w = IfdWriter::default();
        if let Some(s) = &self.unique_camera_model {
            w.ascii(tag::UNIQUE_CAMERA_MODEL, s);
        }
        w.srationals(tag::COLOR_MATRIX_1, &self.primary.color_matrix);
        w.short(tag::CALIBRATION_ILLUMINANT_1, self.primary.illuminant);
        if let Some(c) = &self.secondary {
            w.srationals(tag::COLOR_MATRIX_2, &c.color_matrix);
            w.short(tag::CALIBRATION_ILLUMINANT_2, c.illuminant);
        }
        if let Some(s) = &self.calibration_signature {
            w.ascii(tag::PROFILE_CALIBRATION_SIGNATURE, s);
        }
        if let Some(s) = &self.name {
            w.ascii(tag::PROFILE_NAME, s);
        }
        // Data2 without Data1 is not a file anyone else reads: Adobe's
        // reader hands back nothing at all when the first table is
        // missing. A profile carrying only the cooler illuminant's map
        // writes it as Data1, which is the single-map form, and is how
        // this build reads such a file back in.
        let secondary_map = self.secondary.as_ref().and_then(|c| c.hue_sat_map.as_ref());
        let (first, second) = match (&self.primary.hue_sat_map, secondary_map) {
            (Some(first), second) => (Some(first), second),
            (None, second) => (second, None),
        };
        if let Some(m) = first {
            w.longs(tag::PROFILE_HUE_SAT_MAP_DIMS, &dims(m));
            w.longs(
                tag::PROFILE_HUE_SAT_MAP_ENCODING,
                &[u32::from(m.encoding == Encoding::Srgb)],
            );
            w.floats(tag::PROFILE_HUE_SAT_MAP_DATA_1, &flat(m));
        }
        if let Some(m) = second {
            w.floats(tag::PROFILE_HUE_SAT_MAP_DATA_2, &flat(m));
        }
        if let Some(c) = &self.tone_curve {
            let points: Vec<f32> = c.iter().flatten().copied().collect();
            w.floats(tag::PROFILE_TONE_CURVE, &points);
        }
        w.longs(tag::PROFILE_EMBED_POLICY, &[self.embed_policy.code()]);
        if let Some(s) = &self.copyright {
            w.ascii(tag::PROFILE_COPYRIGHT, s);
        }
        if let Some(m) = &self.primary.forward_matrix {
            w.srationals(tag::FORWARD_MATRIX_1, m);
        }
        if let Some(m) = self
            .secondary
            .as_ref()
            .and_then(|c| c.forward_matrix.as_ref())
        {
            w.srationals(tag::FORWARD_MATRIX_2, m);
        }
        if let Some(look) = &self.look {
            w.longs(tag::PROFILE_LOOK_TABLE_DIMS, &dims(look));
            w.floats(tag::PROFILE_LOOK_TABLE_DATA, &flat(look));
            w.longs(
                tag::PROFILE_LOOK_TABLE_ENCODING,
                &[u32::from(look.encoding == Encoding::Srgb)],
            );
        }
        if let Some(offset) = self.baseline_exposure_offset {
            w.srationals(tag::BASELINE_EXPOSURE_OFFSET, &[offset as f64]);
        }
        w.finish()
    }
}

/// `ProfileToneCurve` as pairs, when the file has one: an odd count, or
/// fewer than two pairs, is not a curve and refuses the file. One of
/// more than [`crate::tone_curve::MAX_POINTS`] pairs is passed over
/// unread, as if absent, so a hostile count costs nothing.
fn curve_points(ifd: &Ifd) -> Result<Option<Vec<[f32; 2]>>> {
    if curve_too_long(ifd) {
        return Ok(None);
    }
    match ifd.floats(tag::PROFILE_TONE_CURVE)? {
        None => Ok(None),
        Some(v) if v.len() >= 4 && v.len() % 2 == 0 => Ok(Some(v.as_chunks::<2>().0.to_vec())),
        Some(v) => Err(Error::Profile(format!(
            "ProfileToneCurve of {} values is not a list of pairs",
            v.len()
        ))),
    }
}

/// Whether the file's `ProfileToneCurve` holds more points than any
/// curve is let have.
fn curve_too_long(ifd: &Ifd) -> bool {
    ifd.entry(tag::PROFILE_TONE_CURVE)
        .is_some_and(|e| e.count > 2 * crate::tone_curve::MAX_POINTS)
}

/// A profile file opened for reading, with its length: a regular file
/// (after any link), no larger than [`MAX_FILE`]. A device, a pipe, or
/// a folder named like a profile is refused before it is opened, as
/// reading one would never end or never start.
fn open_profile(path: &Path) -> Result<(std::fs::File, u64)> {
    let meta = std::fs::metadata(path)?;
    if !meta.is_file() {
        return Err(Error::Profile("not a regular file".into()));
    }
    let len = meta.len();
    if len > MAX_FILE {
        return Err(Error::Profile(format!(
            "{len} bytes is too large for a camera profile"
        )));
    }
    Ok((std::fs::File::open(path)?, len))
}

/// A profile's complaint with the file it came from in front of it.
fn at_path(path: &Path, e: Error) -> Error {
    match e {
        Error::Profile(msg) => Error::Profile(format!("{}: {msg}", path.display())),
        other => other,
    }
}

fn dims(map: &HueSatMap) -> [u32; 3] {
    [
        map.hue_divisions as u32,
        map.sat_divisions as u32,
        map.val_divisions as u32,
    ]
}

fn flat(map: &HueSatMap) -> Vec<f32> {
    map.data.iter().flatten().copied().collect()
}

/// The most stops a profile's `BaselineExposureOffset` may ask for,
/// either way. Adobe's are under a stop; the look table is read this
/// far up or down, and a value past it is a broken or hostile file.
pub const MAX_OFFSET_STOPS: f32 = 10.0;

/// A `BaselineExposureOffset` the develop can use: one that is not a
/// number is dropped, as if the tag were not there, and one past
/// [`MAX_OFFSET_STOPS`] is held there, so the scale it becomes is
/// finite and not zero.
pub fn sane_offset(stops: f32) -> Option<f32> {
    stops
        .is_finite()
        .then(|| stops.clamp(-MAX_OFFSET_STOPS, MAX_OFFSET_STOPS))
}

/// The largest an entry of a table may be, either way: a hue shift in
/// degrees, a saturation or a value scale. Adobe's are a few hundred
/// degrees and scales under 5. A file's 1e30 is finite, but the
/// interpolation between it and its neighbor overflows, and a value
/// scale that large throws a pixel to infinity; under this cap the
/// stage's arithmetic stays finite for any pixel the develop holds.
pub const MAX_TABLE_ENTRY: f32 = 1.0e6;

/// Whether a table entry is one the stage can use: a finite number no
/// larger than [`MAX_TABLE_ENTRY`].
fn usable_entry(v: f32) -> bool {
    v.abs() <= MAX_TABLE_ENTRY
}

/// A table of a DNG's own profile from its tags' values, held to what a
/// DCP's is: three dimensions within [`MAX_DIVISIONS`], as many entries
/// as they ask, each finite and within [`MAX_TABLE_ENTRY`]. `encoding`
/// is the encoding tag's code, linear without one.
pub(crate) fn embedded_table(
    dims: &[u32],
    data: &[f32],
    encoding: Option<u32>,
) -> Result<HueSatMap> {
    let encoding = encoding.map_or(Encoding::Linear, Encoding::from_code);
    table(dims, data.to_vec(), encoding)
}

/// A lattice from its dimensions and its data.
fn table(dims: &[u32], data: Vec<f32>, encoding: Encoding) -> Result<HueSatMap> {
    if dims.len() != 3 {
        return Err(Error::Profile(format!(
            "a table's dimensions came as {} values, not 3",
            dims.len()
        )));
    }
    if !data.len().is_multiple_of(3) {
        return Err(Error::Profile(format!(
            "a table of {} values is not a list of triples",
            data.len()
        )));
    }
    // An entry that is not a number would make every pixel that reads
    // it one, and so would one past the cap; a hue map's refuses the
    // file, and the develop falls back to the frame's own calibrations
    // as for any profile that will not read. A look table's is caught
    // before here and dropped alone.
    if !data.iter().all(|v| usable_entry(*v)) {
        return Err(Error::Profile(format!(
            "a table carries an entry that is not a finite number within {MAX_TABLE_ENTRY}"
        )));
    }
    let map = HueSatMap {
        hue_divisions: dims[0] as usize,
        sat_divisions: dims[1] as usize,
        val_divisions: dims[2] as usize,
        encoding,
        data: data.as_chunks::<3>().0.to_vec(),
    };
    map.check()?;
    Ok(map)
}

/// A temperature for an illuminant code, for ordering the pair. An
/// unknown code sorts warm, where a missing tag's zero belongs.
fn cct_of(code: u16) -> f64 {
    CalibrationIlluminant::from_exif_code(code).map_or(0.0, |i| i.cct())
}

/// A DCP's matrix, when every entry is a number and it inverts. A
/// float matrix may carry a NaN or an infinity, which the inverse's
/// determinant test lets through, and which would develop a picture of
/// NaNs from a profile unequal even to itself.
fn mat3(flat: &[f64; 9]) -> Option<Mat3> {
    if !flat.iter().all(|v| v.is_finite()) {
        return None;
    }
    let m = Mat3::new(std::array::from_fn(|r| {
        std::array::from_fn(|c| flat[r * 3 + c])
    }));
    m.inverse().map(|_| m)
}

/// One flat IFD, read in place: every entry's tag, type, count and
/// where its bytes are.
struct Ifd<'a> {
    bytes: &'a [u8],
    little: bool,
    entries: Vec<Entry>,
}

#[derive(Clone, Copy)]
struct Entry {
    tag: u16,
    kind: u16,
    count: usize,
    /// Where the value's bytes start in the file.
    offset: usize,
}

/// Bytes per value of each TIFF type this reader knows; 0 for the ones
/// it does not.
fn type_size(kind: u16) -> usize {
    match kind {
        1 | 2 | 6 | 7 => 1,
        3 | 8 => 2,
        4 | 9 | 11 => 4,
        5 | 10 | 12 => 8,
        _ => 0,
    }
}

impl<'a> Ifd<'a> {
    fn parse(bytes: &'a [u8]) -> Result<Self> {
        if bytes.len() < 8 {
            return Err(Error::Profile(
                "the file is too short to be a camera profile".into(),
            ));
        }
        let little = match &bytes[0..2] {
            b"II" => true,
            b"MM" => false,
            _ => {
                return Err(Error::Profile(
                    "not a camera profile: it does not begin with a TIFF byte order mark".into(),
                ));
            }
        };
        let u16_at = |at: usize| -> u16 {
            let b = [bytes[at], bytes[at + 1]];
            if little {
                u16::from_le_bytes(b)
            } else {
                u16::from_be_bytes(b)
            }
        };
        let u32_at = |at: usize| -> u32 {
            let b = [bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]];
            if little {
                u32::from_le_bytes(b)
            } else {
                u32::from_be_bytes(b)
            }
        };
        let magic = u16_at(2);
        if magic != MAGIC {
            return Err(Error::Profile(format!(
                "not a camera profile: its magic number is {magic}, not {MAGIC}; a DNG or a TIFF \
                 is not a DCP"
            )));
        }
        // Every offset the file gives is checked against the file's own
        // length before it is read, and added to with `checked_add`, so
        // that a 32-bit build cannot be talked round the check.
        let start = u32_at(4) as usize;
        if start.checked_add(2).is_none_or(|end| end > bytes.len()) {
            return Err(Error::Profile(
                "the profile's directory is past the end of the file".into(),
            ));
        }
        let count = u16_at(start) as usize;
        if count == 0 {
            return Err(Error::Profile("the profile's directory is empty".into()));
        }
        if count
            .checked_mul(12)
            .and_then(|n| n.checked_add(start + 2))
            .is_none_or(|end| end > bytes.len())
        {
            return Err(Error::Profile(format!(
                "the profile claims {count} tags, which do not fit in {} bytes",
                bytes.len()
            )));
        }
        let mut entries = Vec::with_capacity(count);
        for i in 0..count {
            let at = start + 2 + i * 12;
            let tag = u16_at(at);
            let kind = u16_at(at + 2);
            let count = u32_at(at + 4) as usize;
            let size = type_size(kind);
            // A type this reader does not know is left alone; its
            // length is unknown, so it cannot even be bounds checked.
            if size == 0 {
                continue;
            }
            let len = size.saturating_mul(count);
            let offset = if len <= 4 {
                at + 8
            } else {
                u32_at(at + 8) as usize
            };
            if offset.saturating_add(len) > bytes.len() {
                return Err(Error::Profile(format!(
                    "tag {tag} points past the end of the file"
                )));
            }
            entries.push(Entry {
                tag,
                kind,
                count,
                offset,
            });
        }
        Ok(Ifd {
            bytes,
            little,
            entries,
        })
    }

    fn entry(&self, tag: u16) -> Option<&Entry> {
        self.entries.iter().find(|e| e.tag == tag)
    }

    fn u16_at(&self, at: usize) -> u16 {
        let b = [self.bytes[at], self.bytes[at + 1]];
        if self.little {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        }
    }

    fn u32_at(&self, at: usize) -> u32 {
        let b = [
            self.bytes[at],
            self.bytes[at + 1],
            self.bytes[at + 2],
            self.bytes[at + 3],
        ];
        if self.little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        }
    }

    fn i32_at(&self, at: usize) -> i32 {
        self.u32_at(at) as i32
    }

    fn f64_at(&self, at: usize) -> f64 {
        let (hi, lo) = if self.little {
            (self.u32_at(at + 4), self.u32_at(at))
        } else {
            (self.u32_at(at), self.u32_at(at + 4))
        };
        f64::from_bits(((hi as u64) << 32) | lo as u64)
    }

    /// An ASCII tag, without its terminator.
    fn ascii(&self, tag: u16) -> Result<Option<String>> {
        let Some(e) = self.entry(tag) else {
            return Ok(None);
        };
        if e.kind != 2 {
            return Err(Error::Profile(format!("tag {tag} is not text")));
        }
        let raw = &self.bytes[e.offset..e.offset + e.count];
        let raw = raw.split(|b| *b == 0).next().unwrap_or(raw);
        Ok(Some(String::from_utf8_lossy(raw).into_owned()))
    }

    /// An integer tag, whatever integer type it is stored in.
    fn u32s(&self, tag: u16) -> Result<Option<Vec<u32>>> {
        let Some(e) = self.entry(tag) else {
            return Ok(None);
        };
        let size = type_size(e.kind);
        let values = (0..e.count)
            .map(|i| {
                let at = e.offset + i * size;
                match e.kind {
                    1 | 6 | 7 => Ok(self.bytes[at] as u32),
                    3 | 8 => Ok(self.u16_at(at) as u32),
                    4 | 9 => Ok(self.u32_at(at)),
                    _ => Err(Error::Profile(format!("tag {tag} is not a number"))),
                }
            })
            .collect::<Result<Vec<u32>>>()?;
        Ok(Some(values))
    }

    /// A real-valued tag: float, double, or either rational.
    fn floats(&self, tag: u16) -> Result<Option<Vec<f32>>> {
        let Some(e) = self.entry(tag) else {
            return Ok(None);
        };
        let size = type_size(e.kind);
        let values = (0..e.count)
            .map(|i| {
                let at = e.offset + i * size;
                match e.kind {
                    11 => Ok(f32::from_bits(self.u32_at(at))),
                    12 => Ok(self.f64_at(at) as f32),
                    5 => {
                        let d = self.u32_at(at + 4);
                        Ok(if d == 0 {
                            0.0
                        } else {
                            self.u32_at(at) as f32 / d as f32
                        })
                    }
                    10 => {
                        let d = self.i32_at(at + 4);
                        Ok(if d == 0 {
                            0.0
                        } else {
                            self.i32_at(at) as f32 / d as f32
                        })
                    }
                    3 | 8 => Ok(self.u16_at(at) as f32),
                    4 | 9 => Ok(self.u32_at(at) as f32),
                    _ => Err(Error::Profile(format!(
                        "tag {tag} is of type {}, which is not a number",
                        e.kind
                    ))),
                }
            })
            .collect::<Result<Vec<f32>>>()?;
        Ok(Some(values))
    }
}

/// The other direction: tags in, a little-endian DCP out.
#[derive(Default)]
struct IfdWriter {
    /// Tag, type, count, and the value's bytes.
    entries: Vec<(u16, u16, u32, Vec<u8>)>,
}

impl IfdWriter {
    fn push(&mut self, tag: u16, kind: u16, count: usize, bytes: Vec<u8>) {
        self.entries.push((tag, kind, count as u32, bytes));
    }

    fn ascii(&mut self, tag: u16, value: &str) {
        let mut bytes = value.as_bytes().to_vec();
        bytes.push(0);
        let count = bytes.len();
        self.push(tag, 2, count, bytes);
    }

    fn short(&mut self, tag: u16, value: u16) {
        self.push(tag, 3, 1, value.to_le_bytes().to_vec());
    }

    fn longs(&mut self, tag: u16, values: &[u32]) {
        let bytes = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        self.push(tag, 4, values.len(), bytes);
    }

    fn floats(&mut self, tag: u16, values: &[f32]) {
        let bytes = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        self.push(tag, 11, values.len(), bytes);
    }

    /// Reals as SRATIONAL over 10000, which is what DNG matrices use.
    fn srationals(&mut self, tag: u16, values: &[f64]) {
        let mut bytes = Vec::with_capacity(values.len() * 8);
        for v in values {
            bytes.extend(((v * 10_000.0).round() as i32).to_le_bytes());
            bytes.extend(10_000i32.to_le_bytes());
        }
        self.push(tag, 10, values.len(), bytes);
    }

    fn finish(mut self) -> Vec<u8> {
        self.entries.sort_by_key(|e| e.0);
        let count = self.entries.len();
        let heap_start = 8 + 2 + count * 12 + 4;
        let mut out = Vec::new();
        out.extend(b"II");
        out.extend(MAGIC.to_le_bytes());
        out.extend(8u32.to_le_bytes());
        out.extend((count as u16).to_le_bytes());
        let mut heap: Vec<u8> = Vec::new();
        for (tag, kind, n, bytes) in &self.entries {
            out.extend(tag.to_le_bytes());
            out.extend(kind.to_le_bytes());
            out.extend(n.to_le_bytes());
            if bytes.len() <= 4 {
                let mut inline = bytes.clone();
                inline.resize(4, 0);
                out.extend(inline);
            } else {
                out.extend(((heap_start + heap.len()) as u32).to_le_bytes());
                heap.extend(bytes);
                // Values start on an even offset, as TIFF asks.
                if heap.len() % 2 == 1 {
                    heap.push(0);
                }
            }
        }
        out.extend(0u32.to_le_bytes());
        out.extend(heap);
        out
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::color::tests::rec2020_camera_matrix;

    const STANDARD_A: u16 = 17;
    const D65: u16 = 21;

    /// The Rec.2020 camera of the color tests, as a DCP's matrix.
    pub(crate) fn rec2020_matrix() -> [f64; 9] {
        let flat = rec2020_camera_matrix();
        std::array::from_fn(|i| flat[i] as f64)
    }

    /// A dual-illuminant profile for that camera, with `map1` and
    /// `map2` if they are given.
    pub(crate) fn test_dcp(map1: Option<HueSatMap>, map2: Option<HueSatMap>) -> Dcp {
        Dcp {
            name: Some("Test Profile".into()),
            unique_camera_model: Some("Test Cam".into()),
            copyright: Some("public domain".into()),
            calibration_signature: None,
            embed_policy: EmbedPolicy::AllowCopying,
            primary: DcpCalibration {
                illuminant: STANDARD_A,
                color_matrix: rec2020_matrix(),
                forward_matrix: None,
                hue_sat_map: map1,
            },
            secondary: Some(DcpCalibration {
                illuminant: D65,
                color_matrix: rec2020_matrix(),
                forward_matrix: None,
                hue_sat_map: map2,
            }),
            baseline_exposure_offset: Some(-0.25),
            look: None,
            tone_curve: None,
        }
    }

    /// The wrap without `fmodf` is `rem_euclid` to the bit: at the
    /// edges of each of its arms, a hair either side of them, both
    /// zeros, the far values left to `rem_euclid`, and a sweep.
    #[test]
    fn the_quick_wrap_is_rem_euclid() {
        let mut xs = vec![f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e9, -1e9];
        for edge in [-720.0f32, -360.0, 0.0, 360.0, 720.0] {
            xs.extend([edge, -edge, edge.next_up(), edge.next_down()]);
            xs.extend([edge + 1e-5, edge - 1e-5]);
        }
        xs.extend([-0.0, -1e-30, 1e-30, -f32::MIN_POSITIVE]);
        let mut x = -1500.0f32;
        while x < 1500.0 {
            xs.push(x);
            x += 0.0137;
        }
        for x in xs {
            let (quick, slow) = (wrap_degrees(x), x.rem_euclid(360.0));
            assert!(
                quick.to_bits() == slow.to_bits() || (quick.is_nan() && slow.is_nan()),
                "{x:e}: {quick:e} against {slow:e}"
            );
        }
    }

    /// A 4x2x1 map whose entries are all different, so an
    /// interpolation that reads the wrong node shows.
    pub(crate) fn stepped_map() -> HueSatMap {
        let mut map = HueSatMap::identity(4, 2, 1);
        for (i, e) in map.data.iter_mut().enumerate() {
            *e = [i as f32, 1.0 + i as f32 * 0.1, 1.0 + i as f32 * 0.01];
        }
        map
    }

    /// A matrix with a NaN or an infinity in it is no matrix: the
    /// calibration it leads is dropped as one that does not invert, a
    /// forward matrix alone, and with none left the profile is refused.
    #[test]
    fn a_matrix_that_is_not_all_numbers_is_dropped() {
        for bad in [f64::NAN, f64::INFINITY] {
            let mut dcp = test_dcp(None, None);
            dcp.primary.color_matrix[4] = bad;
            let profile = dcp.profile().expect("the secondary stays");
            assert!(profile == dcp.profile().unwrap(), "equal to itself");

            let mut dcp = test_dcp(None, None);
            dcp.primary.forward_matrix = Some({
                let mut m = rec2020_matrix();
                m[0] = bad;
                m
            });
            assert_eq!(
                dcp.profile().unwrap(),
                test_dcp(None, None).profile().unwrap(),
                "the forward matrix dropped alone"
            );

            let mut dcp = test_dcp(None, None);
            dcp.primary.color_matrix[0] = bad;
            dcp.secondary.as_mut().unwrap().color_matrix[8] = bad;
            assert!(dcp.profile().is_err());
        }
    }

    #[test]
    fn a_profile_survives_the_round_trip_through_a_file() {
        let mut dcp = test_dcp(Some(stepped_map()), Some(HueSatMap::identity(4, 2, 1)));
        dcp.primary.forward_matrix = Some(rec2020_matrix());
        dcp.secondary.as_mut().unwrap().forward_matrix = Some(rec2020_matrix());
        dcp.tone_curve = Some(vec![[0.0, 0.0], [0.5, 0.6], [1.0, 1.0]]);
        dcp.look = Some({
            let mut look = HueSatMap::identity(2, 2, 2);
            look.encoding = Encoding::Srgb;
            look.data[3] = [10.0, 0.5, 0.9];
            look
        });
        let back = Dcp::from_bytes(&dcp.to_bytes()).unwrap();

        assert_eq!(back.name.as_deref(), Some("Test Profile"));
        assert_eq!(back.unique_camera_model.as_deref(), Some("Test Cam"));
        assert_eq!(back.copyright.as_deref(), Some("public domain"));
        assert_eq!(back.embed_policy, EmbedPolicy::AllowCopying);
        assert_eq!(back.primary.illuminant, STANDARD_A);
        assert_eq!(back.secondary.as_ref().unwrap().illuminant, D65);
        assert_eq!(back.look, dcp.look);
        assert_eq!(back.tone_curve, dcp.tone_curve);
        assert_eq!(
            back.baseline_exposure_offset, dcp.baseline_exposure_offset,
            "the baseline exposure offset is read, and applied by nothing"
        );
        assert_eq!(back.primary.hue_sat_map, dcp.primary.hue_sat_map);
        // The matrices go through SRATIONAL over 10000, so they come
        // back to four decimals, not bit for bit.
        for (a, b) in back
            .primary
            .color_matrix
            .iter()
            .zip(&dcp.primary.color_matrix)
        {
            assert!((a - b).abs() < 1e-4, "{a} is not {b}");
        }
        assert!(back.primary.forward_matrix.is_some());
        assert!(back.secondary.unwrap().forward_matrix.is_some());
    }

    #[test]
    fn the_pair_comes_back_in_temperature_order_whichever_way_it_was_written() {
        let mut dcp = test_dcp(None, None);
        dcp.primary.illuminant = D65;
        dcp.secondary.as_mut().unwrap().illuminant = STANDARD_A;
        let back = Dcp::from_bytes(&dcp.to_bytes()).unwrap();
        assert_eq!(back.primary.illuminant, STANDARD_A);
        assert_eq!(back.secondary.unwrap().illuminant, D65);
    }

    #[test]
    fn what_is_not_a_dcp_says_so() {
        // A TIFF, which is what a DNG is: right byte order, wrong magic.
        let mut tiff = vec![b'I', b'I'];
        tiff.extend(42u16.to_le_bytes());
        tiff.extend(8u32.to_le_bytes());
        tiff.extend([0u8; 16]);
        let msg = Dcp::from_bytes(&tiff).unwrap_err().to_string();
        assert!(msg.contains("not a camera profile"), "{msg}");
        assert!(msg.contains("magic number"), "{msg}");

        let msg = Dcp::from_bytes(b"this is a text file, not a profile at all")
            .unwrap_err()
            .to_string();
        assert!(msg.contains("byte order mark"), "{msg}");

        let msg = Dcp::from_bytes(b"II").unwrap_err().to_string();
        assert!(msg.contains("too short"), "{msg}");

        // A DCP with a directory but no color matrix.
        let mut bare = IfdWriter::default();
        bare.ascii(tag::PROFILE_NAME, "nothing in here");
        let msg = Dcp::from_bytes(&bare.finish()).unwrap_err().to_string();
        assert!(msg.contains("ColorMatrix1"), "{msg}");

        // A file whose tag points past its own end.
        let mut broken = test_dcp(Some(stepped_map()), None).to_bytes();
        broken.truncate(broken.len() - 32);
        let msg = Dcp::from_bytes(&broken).unwrap_err().to_string();
        assert!(msg.contains("past the end"), "{msg}");
    }

    #[test]
    fn a_map_reads_its_own_nodes_and_interpolates_between_them() {
        let map = stepped_map();
        // At a node: hue 0 is index 0, saturation 0 the first of the
        // pair, so the first entry.
        assert_eq!(map.lookup(0.0, 0.0, 0.5), [0.0, 1.0, 1.0]);
        // Saturation 1 is the second entry of the same hue.
        assert_eq!(map.lookup(0.0, 1.0, 0.5), [1.0, 1.1, 1.01]);
        // Hue 90 is the next hue's pair.
        assert_eq!(map.lookup(90.0, 0.0, 0.5), [2.0, 1.2, 1.02]);
        // Halfway between two hue nodes, at a saturation node: the
        // mean of the two.
        let mid = map.lookup(45.0, 0.0, 0.5);
        assert!((mid[0] - 1.0).abs() < 1e-6, "{mid:?}");
        assert!((mid[1] - 1.1).abs() < 1e-6, "{mid:?}");
        // And in both axes at once: a quarter of the way in hue,
        // three quarters in saturation.
        let both = map.lookup(22.5, 0.75, 0.5);
        let want: [f32; 3] = std::array::from_fn(|c| {
            let lo = map.data[0][c] + (map.data[2][c] - map.data[0][c]) * 0.25;
            let hi = map.data[1][c] + (map.data[3][c] - map.data[1][c]) * 0.25;
            lo + (hi - lo) * 0.75
        });
        for (got, want) in both.iter().zip(want) {
            assert!((got - want).abs() < 1e-5, "{both:?} is not {want:?}");
        }
        // Hue wraps: 350 degrees is most of the way from the last
        // node back to the first.
        let wrapped = map.lookup(350.0, 0.0, 0.5);
        let t = 350.0 * 4.0 / 360.0 - 3.0;
        let want = map.data[6][0] + (map.data[0][0] - map.data[6][0]) * t;
        assert!(
            (wrapped[0] - want).abs() < 1e-5,
            "{wrapped:?} is not {want}"
        );
        // Saturation and value clamp outside 0..1 rather than wrap.
        assert_eq!(map.lookup(0.0, 3.0, 9.0), map.lookup(0.0, 1.0, 1.0));
        assert_eq!(map.lookup(0.0, -1.0, -1.0), map.lookup(0.0, 0.0, 0.0));
    }

    #[test]
    fn a_three_dimensional_map_interpolates_in_value_too() {
        let mut map = HueSatMap::identity(2, 2, 3);
        for (i, e) in map.data.iter_mut().enumerate() {
            e[2] = i as f32;
        }
        // Value 0 is the first slice, 1 the last, 0.5 the middle one.
        assert_eq!(map.lookup(0.0, 0.0, 0.0)[2], 0.0);
        assert_eq!(map.lookup(0.0, 0.0, 0.5)[2], 4.0);
        assert_eq!(map.lookup(0.0, 0.0, 1.0)[2], 8.0);
        // And a quarter of the way is halfway into the first pair.
        assert!((map.lookup(0.0, 0.0, 0.25)[2] - 2.0).abs() < 1e-5);
    }

    #[test]
    fn the_illuminants_are_weighted_as_the_matrices_are() {
        let warm = stepped_map();
        let cool = HueSatMap::identity(4, 2, 1);
        let profile = test_dcp(Some(warm.clone()), Some(cool.clone()))
            .profile()
            .unwrap();

        // The illuminants' own temperatures, which are what the
        // weighting is built on: about 2856 K and 6504 K.
        let warm_cct = profile.camera.primary.illuminant.cct();
        let cool_cct = profile.camera.secondary.unwrap().illuminant.cct();
        assert!((warm_cct - 2856.0).abs() < 20.0, "{warm_cct}");
        assert!((cool_cct - 6504.0).abs() < 20.0, "{cool_cct}");

        // At or below the warm illuminant, the warm map alone.
        assert_eq!(profile.map_at_cct(2000.0).unwrap().unwrap(), warm);
        assert_eq!(profile.map_at_cct(warm_cct).unwrap().unwrap(), warm);
        // At or above the cool one, the cool map alone.
        assert_eq!(profile.map_at_cct(cool_cct).unwrap().unwrap(), cool);
        assert_eq!(profile.map_at_cct(20000.0).unwrap().unwrap(), cool);

        // Between them, DNG's blend in reciprocal temperature: the
        // midpoint in mired is half of each.
        let mired = (1.0 / warm_cct + 1.0 / cool_cct) / 2.0;
        let between = profile.map_at_cct(1.0 / mired).unwrap().unwrap();
        for (i, e) in between.data.iter().enumerate() {
            let want: [f32; 3] = std::array::from_fn(|c| (warm.data[i][c] + cool.data[i][c]) / 2.0);
            for c in 0..3 {
                assert!((e[c] - want[c]).abs() < 1e-5, "{e:?} is not {want:?}");
            }
        }
    }

    /// A DNG's maps go with the matrices of their illuminants,
    /// whichever comes first in the file: a Galaxy's first is D65. One
    /// alone acts at every temperature, whichever it is, and so does the
    /// first where the file names no illuminant we know.
    #[test]
    fn a_dngs_maps_go_with_their_illuminants() {
        let warm = stepped_map();
        let cool = HueSatMap::identity(4, 2, 1);
        let camera = test_dcp(None, None).profile().unwrap().camera;
        let maps_for = |maps: &[(u16, &HueSatMap)]| {
            let maps = maps.iter().map(|&(code, m)| (code, m.clone())).collect();
            DngTables { maps, look: None }.maps_for(&camera)
        };
        let pair = Some(HueSatMaps {
            primary: warm.clone(),
            secondary: Some(cool.clone()),
        });
        assert_eq!(maps_for(&[(STANDARD_A, &warm), (D65, &cool)]), pair);
        assert_eq!(maps_for(&[(D65, &cool), (STANDARD_A, &warm)]), pair);
        let alone = Some(HueSatMaps {
            primary: warm.clone(),
            secondary: None,
        });
        for code in [STANDARD_A, D65, 0] {
            assert_eq!(maps_for(&[(code, &warm)]), alone, "{code}");
        }
        assert_eq!(maps_for(&[(0, &warm), (0, &cool)]), alone);
        assert_eq!(maps_for(&[]), None);
    }

    #[test]
    fn one_map_acts_at_every_temperature() {
        let map = stepped_map();
        let profile = test_dcp(Some(map.clone()), None).profile().unwrap();
        assert_eq!(profile.map_at_cct(2000.0).unwrap().unwrap(), map);
        assert_eq!(profile.map_at_cct(9000.0).unwrap().unwrap(), map);

        // Written against the cool illuminant alone, it still acts.
        let profile = test_dcp(None, Some(map.clone())).profile().unwrap();
        assert_eq!(profile.map_at_cct(2000.0).unwrap().unwrap(), map);
    }

    /// A file whose dimensions would overflow their own product, or
    /// simply claim more nodes than any profile has, is turned away
    /// rather than indexed outside its data.
    #[test]
    fn a_table_too_large_to_be_real_is_refused() {
        let dcp = test_dcp(Some(stepped_map()), None);
        let mut bytes = dcp.to_bytes();
        // Rewrite ProfileHueSatMapDims in place: 4194304 on each axis
        // is 2^66 entries, which a usize does not hold.
        let huge = 4_194_304u32;
        let dims = bytes
            .windows(2)
            .position(|w| w == tag::PROFILE_HUE_SAT_MAP_DIMS.to_le_bytes())
            .expect("the dims tag is in the file");
        let at = u32::from_le_bytes(bytes[dims + 8..dims + 12].try_into().unwrap()) as usize;
        for i in 0..3 {
            bytes[at + i * 4..at + i * 4 + 4].copy_from_slice(&huge.to_le_bytes());
        }
        let msg = Dcp::from_bytes(&bytes).unwrap_err().to_string();
        assert!(msg.contains("past the"), "{msg}");
        assert!(msg.contains(&MAX_DIVISIONS.to_string()), "{msg}");

        // And one just past the cap, which multiplies perfectly well
        // and is still not a profile anyone made.
        let past = (MAX_DIVISIONS + 1) as u32;
        bytes[at..at + 4].copy_from_slice(&past.to_le_bytes());
        bytes[at + 4..at + 8].copy_from_slice(&2u32.to_le_bytes());
        bytes[at + 8..at + 12].copy_from_slice(&1u32.to_le_bytes());
        let msg = Dcp::from_bytes(&bytes).unwrap_err().to_string();
        assert!(msg.contains("past the"), "{msg}");

        // Back inside the cap, the same file fails on its size alone,
        // which is the check that would have been indexing past the
        // data had the dimensions got through.
        bytes[at..at + 4].copy_from_slice(&64u32.to_le_bytes());
        let msg = Dcp::from_bytes(&bytes).unwrap_err().to_string();
        assert!(msg.contains("entries, not"), "{msg}");
    }

    /// The same cap, for a map built in hand rather than read.
    #[test]
    #[should_panic(expected = "at most")]
    fn an_identity_map_past_the_cap_is_a_mistake_in_the_caller() {
        HueSatMap::identity(MAX_DIVISIONS + 1, 2, 1);
    }

    /// A calibration this build cannot use is dropped, not the profile.
    #[test]
    fn an_unusable_calibration_is_dropped_and_the_other_carries_on() {
        // An illuminant code nothing knows on the cool side.
        let mut dcp = test_dcp(Some(stepped_map()), Some(HueSatMap::identity(4, 2, 1)));
        dcp.secondary.as_mut().unwrap().illuminant = 250;
        let profile = dcp.profile().unwrap();
        assert!(profile.camera.secondary.is_none(), "one calibration left");
        assert_eq!(
            profile.camera.primary.illuminant,
            CalibrationIlluminant::StandardA
        );
        // The map that survives is the surviving calibration's, and it
        // acts at every temperature.
        assert_eq!(profile.map_at_cct(2000.0).unwrap().unwrap(), stepped_map());
        assert_eq!(profile.map_at_cct(9000.0).unwrap().unwrap(), stepped_map());

        // A matrix that does not invert, on the warm side this time:
        // the cool calibration and its map carry the profile.
        let cool = HueSatMap::identity(4, 2, 1);
        let mut dcp = test_dcp(Some(stepped_map()), Some(cool.clone()));
        dcp.primary.color_matrix = [1.0; 9];
        let profile = dcp.profile().unwrap();
        assert!(profile.camera.secondary.is_none());
        assert_eq!(
            profile.camera.primary.illuminant,
            CalibrationIlluminant::D65
        );
        assert_eq!(profile.map_at_cct(5000.0).unwrap().unwrap(), cool);

        // Neither usable is no profile at all.
        let mut dcp = test_dcp(None, None);
        dcp.primary.illuminant = 250;
        dcp.secondary.as_mut().unwrap().color_matrix = [1.0; 9];
        let msg = dcp.profile().unwrap_err().to_string();
        assert!(msg.contains("no usable calibration"), "{msg}");
    }

    /// A profile whose only map belongs to the cool illuminant writes
    /// it as Data1, which is the single-map form every reader knows.
    #[test]
    fn a_lone_second_map_is_written_as_the_first() {
        let map = stepped_map();
        let bytes = test_dcp(None, Some(map.clone())).to_bytes();
        let back = Dcp::from_bytes(&bytes).unwrap();
        assert_eq!(back.primary.hue_sat_map.as_ref(), Some(&map));
        assert!(
            back.secondary
                .as_ref()
                .is_none_or(|c| c.hue_sat_map.is_none())
        );
        // It still acts at every temperature, which is what it meant.
        let profile = back.profile().unwrap();
        assert_eq!(profile.map_at_cct(2000.0).unwrap().unwrap(), map);
        assert_eq!(profile.map_at_cct(9000.0).unwrap().unwrap(), map);
    }

    /// The listing reads a profile's name and camera without touching
    /// its tables.
    #[test]
    fn the_header_reads_on_its_own() {
        let mut dcp = test_dcp(Some(stepped_map()), None);
        dcp.look = Some(HueSatMap::identity(4, 2, 2));
        let info = Dcp::info_from_bytes(&dcp.to_bytes()).unwrap();
        assert_eq!(info.name.as_deref(), Some("Test Profile"));
        assert_eq!(info.unique_camera_model.as_deref(), Some("Test Cam"));
        assert_eq!(info.copyright.as_deref(), Some("public domain"));
        assert_eq!(info.embed_policy, EmbedPolicy::AllowCopying);
        assert!(!info.tone_curve);
        // A curve to render with, and one Adobe would not render with.
        dcp.tone_curve = Some(vec![[0.0, 0.0], [0.4, 0.55], [1.0, 1.0]]);
        assert!(Dcp::info_from_bytes(&dcp.to_bytes()).unwrap().tone_curve);
        assert!(dcp.profile().unwrap().tone_curve.is_some());
        dcp.tone_curve = Some(vec![[0.0, 0.0], [0.4, 1.5], [1.0, 1.0]]);
        assert!(!Dcp::info_from_bytes(&dcp.to_bytes()).unwrap().tone_curve);
        assert!(dcp.profile().unwrap().tone_curve.is_none());
        // Points bunched at the floats' limit: the two reads agree, and a
        // curve made of them is all finite numbers in 0..1.
        dcp.tone_curve = Some(vec![[0.0, 0.0], [1e-45, 1.0], [3e-45, 0.0], [1.0, 1.0]]);
        let curve = dcp.profile().unwrap().tone_curve;
        assert_eq!(
            Dcp::info_from_bytes(&dcp.to_bytes()).unwrap().tone_curve,
            curve.is_some()
        );
        assert!(curve.is_none_or(|c| c.table().iter().all(|v| (0.0..=1.0).contains(v))));
        // Past the cap: passed over unread by both reads.
        dcp.tone_curve = Some(
            (0..=crate::tone_curve::MAX_POINTS)
                .map(|i| {
                    let v = i as f32 / crate::tone_curve::MAX_POINTS as f32;
                    [v, v]
                })
                .collect(),
        );
        let bytes = dcp.to_bytes();
        assert!(!Dcp::info_from_bytes(&bytes).unwrap().tone_curve);
        assert!(Dcp::from_bytes(&bytes).unwrap().tone_curve.is_none());

        // And it turns away what a full read would have.
        let mut bare = IfdWriter::default();
        bare.ascii(tag::PROFILE_NAME, "nothing in here");
        let msg = Dcp::info_from_bytes(&bare.finish())
            .unwrap_err()
            .to_string();
        assert!(msg.contains("ColorMatrix1"), "{msg}");
    }

    /// A directory starting at the first block's last bytes, or just
    /// past it, a long one included, reads as the whole file does.
    #[test]
    fn a_directory_across_the_first_block_reads_as_the_whole_file() {
        let dir = std::env::temp_dir().join(format!("greycard-dcp-edge-{}", std::process::id()));
        crate::testing::remove_dir_retry(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // A profile with its directory at 8 and its values after it,
        // as the writer lays it out, then `extra` tags this reader
        // passes over, so a directory can be made of any size.
        let laid = |extra: u16| {
            let dcp = test_dcp(None, None);
            let mut w = IfdWriter::default();
            for t in 0..extra {
                w.short(60000 + t, 1);
            }
            let mut plain = dcp.to_bytes();
            if extra > 0 {
                // The profile's own tags, then the extra ones.
                let ifd = Ifd::parse(&plain).unwrap();
                let tags: Vec<(u16, u16, u32, Vec<u8>)> = ifd
                    .entries
                    .iter()
                    .map(|e| {
                        let len = type_size(e.kind) * e.count;
                        (
                            e.tag,
                            e.kind,
                            e.count as u32,
                            plain[e.offset..e.offset + len].to_vec(),
                        )
                    })
                    .collect();
                w.entries.extend(tags);
                plain = w.finish();
            }
            plain
        };
        for (at, extra) in [(4094usize, 0u16), (4095, 0), (4096, 0), (4095, 300)] {
            let front = laid(extra);
            assert!(front.len() < at, "{} bytes", front.len());
            let count = u16::from_le_bytes([front[8], front[9]]) as usize;
            assert!(extra == 0 || count > 256);
            // The directory copied to `at`, the header pointing there.
            let mut moved = front.clone();
            moved.resize(at, 0);
            moved.extend_from_slice(&front[8..8 + 2 + count * 12 + 4]);
            moved[4..8].copy_from_slice(&(at as u32).to_le_bytes());
            let path = dir.join(format!("at-{at}-{extra}.dcp"));
            std::fs::write(&path, &moved).unwrap();
            let whole = Dcp::info_from_bytes(&moved).unwrap();
            assert_eq!(Dcp::info(&path).unwrap(), whole, "at {at}, {count} tags");
        }
        crate::testing::remove_dir_retry(&dir);
    }

    /// A file named like a profile that is no regular file, a link to
    /// a device or a pipe, is refused at once, never read without end.
    #[cfg(unix)]
    #[test]
    fn a_profile_that_is_no_regular_file_is_refused() {
        let dir = std::env::temp_dir().join(format!("greycard-dcp-dev-{}", std::process::id()));
        crate::testing::remove_dir_retry(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let zero = dir.join("zero.dcp");
        std::os::unix::fs::symlink("/dev/zero", &zero).unwrap();
        let fifo = dir.join("pipe.dcp");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .is_ok_and(|s| s.success());
        for path in std::iter::once(&zero).chain(made.then_some(&fifo)) {
            assert!(Dcp::info(path).is_err(), "{}", path.display());
            assert!(Dcp::load(path).is_err(), "{}", path.display());
        }
        crate::testing::remove_dir_retry(&dir);
    }

    /// The header read from a file reads only pieces of it, and answers
    /// what the whole file's bytes answer: a directory at the front or
    /// moved to the end, values far past the first block, a file cut
    /// short, and one that is no profile.
    #[test]
    fn the_header_read_from_a_file_answers_as_the_whole_file() {
        let dir = std::env::temp_dir().join(format!("greycard-dcp-info-{}", std::process::id()));
        crate::testing::remove_dir_retry(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut dcp = test_dcp(Some(stepped_map()), None);
        // A table big enough that the copyright, written after it, is
        // well past the first block.
        dcp.look = Some(HueSatMap::identity(36, 8, 8));
        // And a long curve, written after the maps, so its values are
        // past the first block too.
        dcp.tone_curve = Some(
            (0..=600)
                .map(|i| {
                    let x = i as f32 / 600.0;
                    [x, x.sqrt()]
                })
                .collect(),
        );
        let front = dcp.to_bytes();
        assert!(front.len() > 4 * 4096);
        // The same file with its directory copied to the end and the
        // header pointing there.
        let count = u16::from_le_bytes([front[8], front[9]]) as usize;
        let mut back = front.clone();
        let at = back.len() as u32;
        back.extend_from_slice(&front[8..8 + 2 + count * 12 + 4]);
        back[4..8].copy_from_slice(&at.to_le_bytes());
        let mut short = front.clone();
        short.truncate(front.len() / 2);
        let mut junk = vec![7u8; 10_000];
        junk[..4].copy_from_slice(b"II\x52\x43");
        for (name, bytes) in [
            ("front", &front),
            ("back", &back),
            ("short", &short),
            ("junk", &junk),
        ] {
            let path = dir.join(format!("{name}.dcp"));
            std::fs::write(&path, bytes).unwrap();
            let whole = Dcp::info_from_bytes(bytes);
            let read = Dcp::info(&path);
            match (&whole, &read) {
                (Ok(a), Ok(b)) => assert_eq!(a, b, "{name}"),
                (Err(_), Err(_)) => {}
                _ => panic!("{name}: {whole:?} against {read:?}"),
            }
        }
        let info = Dcp::info(dir.join("back.dcp")).unwrap();
        assert_eq!(info.copyright.as_deref(), Some("public domain"));
        assert!(info.tone_curve);
        assert_eq!(info.unique_camera_model.as_deref(), Some("Test Cam"));
        crate::testing::remove_dir_retry(&dir);
    }

    /// Found by fuzzing: a look table entry of 1e30 is finite, but the
    /// value scale threw a pixel to infinity and the HSV turn back made
    /// it NaN. Past the cap, a look table is dropped alone and a map
    /// refuses the file, as for an entry that is not a number.
    #[test]
    fn fuzz_a_table_entry_past_the_cap_is_not_read() {
        let mut look = HueSatMap::identity(2, 2, 2);
        look.data[1][2] = 1.0e30;
        let mut dcp = test_dcp(Some(stepped_map()), None);
        dcp.look = Some(look);
        let back = Dcp::from_bytes(&dcp.to_bytes()).unwrap();
        assert!(back.look.is_none(), "the look table is dropped");
        assert_eq!(back.primary.hue_sat_map, Some(stepped_map()));
        // And the engine's profile drops one built in hand.
        assert!(dcp.profile().unwrap().look.is_none());

        let mut map = stepped_map();
        map.data[0][0] = -1.0e30;
        let msg = Dcp::from_bytes(&test_dcp(Some(map), None).to_bytes())
            .unwrap_err()
            .to_string();
        assert!(msg.contains("finite number within"), "{msg}");

        // At the cap itself, both read, and the stage stays finite.
        let mut look = HueSatMap::identity(2, 2, 2);
        look.data[1] = [MAX_TABLE_ENTRY, MAX_TABLE_ENTRY, MAX_TABLE_ENTRY];
        let mut map = stepped_map();
        map.data[0] = [-MAX_TABLE_ENTRY, -MAX_TABLE_ENTRY, -MAX_TABLE_ENTRY];
        let mut dcp = test_dcp(Some(map), None);
        dcp.look = Some(look);
        crate::testing::dcp::check(&dcp.to_bytes());
        assert!(Dcp::from_bytes(&dcp.to_bytes()).unwrap().look.is_some());
    }

    #[test]
    fn a_profile_with_no_map_asks_for_none() {
        let profile = test_dcp(None, None).profile().unwrap();
        assert!(profile.map_at_cct(5000.0).unwrap().is_none());
        assert_eq!(profile.name.as_deref(), Some("Test Profile"));
        assert_eq!(profile.baseline_exposure_offset, Some(-0.25));
    }

    /// A real Adobe or RawTherapee profile, when one is pointed at:
    /// `GREYCARD_DCP=/path/to/camera.dcp cargo test -- --ignored`.
    /// None is committed; RawTherapee's are under `rtdata/dcpprofiles`.
    #[test]
    #[ignore = "needs GREYCARD_DCP pointing at a DCP file"]
    fn a_real_profile_reads() {
        let path = std::env::var("GREYCARD_DCP").expect("GREYCARD_DCP");
        let dcp = Dcp::load(&path).unwrap();
        println!(
            "{path}: name {:?}, camera {:?}, copyright {:?}, policy {:?}, offset {:?}",
            dcp.name,
            dcp.unique_camera_model,
            dcp.copyright,
            dcp.embed_policy,
            dcp.baseline_exposure_offset
        );
        if let Some(m) = &dcp.primary.hue_sat_map {
            println!(
                "  map {}x{}x{}, encoding {:?}",
                m.hue_divisions, m.sat_divisions, m.val_divisions, m.encoding
            );
        }
        if let Some(l) = &dcp.look {
            println!(
                "  look {}x{}x{}, encoding {:?}",
                l.hue_divisions, l.sat_divisions, l.val_divisions, l.encoding
            );
        }
        println!(
            "  tone curve points: {:?}",
            dcp.tone_curve.as_ref().map(Vec::len)
        );
        let profile = dcp.profile().unwrap();
        assert!(profile.camera.secondary.is_some(), "a real DCP is dual");
        // The file reads the same after being written back.
        let again = Dcp::from_bytes(&dcp.to_bytes()).unwrap();
        assert_eq!(again.primary.hue_sat_map, dcp.primary.hue_sat_map);
        assert_eq!(again.look, dcp.look);
    }
}
