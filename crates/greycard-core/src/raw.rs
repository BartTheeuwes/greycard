//! The decoder boundary: what a RAW file is once the container format is out
//! of the way.
//!
//! A [`RawFrame`] is sensor samples plus everything needed to interpret them.
//! Nothing here is developed: no levels applied, no white balance, no
//! demosaic, no matrix. That is the point of the boundary. A decoder backend
//! (see [`crate::decode`]) produces this; the engine does the rest.

use crate::error::{Error, Result};

/// One color filter of a color filter array.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CfaColor {
    Red,
    Green,
    Blue,
    /// Emerald, cyan, magenta, yellow, white: anything a 3x3 matrix does not
    /// model. Carries the backend's own code for diagnostics.
    Other(u8),
}

impl CfaColor {
    /// Index of this color in an RGB triple, if it has one.
    pub fn rgb_index(self) -> Option<usize> {
        match self {
            CfaColor::Red => Some(0),
            CfaColor::Green => Some(1),
            CfaColor::Blue => Some(2),
            CfaColor::Other(_) => None,
        }
    }
}

/// A repeating color filter pattern, row-major.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CfaPattern {
    pub width: usize,
    pub height: usize,
    pub colors: Vec<CfaColor>,
    /// The photosites sit staggered, every other row or column half a
    /// site off the grid (a DNG `CFALayout` other than 1, a Super CCD
    /// body's): the colors still index the stored samples, but no
    /// demosaic of ours reads such a mosaic, so it is
    /// [`Mosaic::Other`] whatever its colors.
    pub staggered: bool,
}

impl CfaPattern {
    pub fn new(width: usize, height: usize, colors: Vec<CfaColor>) -> Result<Self> {
        if width == 0 || height == 0 || colors.len() != width * height {
            return Err(Error::Unsupported(format!(
                "CFA pattern {width}x{height} with {} entries",
                colors.len()
            )));
        }
        Ok(Self {
            width,
            height,
            colors,
            staggered: false,
        })
    }

    /// The pattern with its photosites staggered, or not
    /// ([`Self::staggered`]).
    pub fn with_stagger(self, staggered: bool) -> Self {
        Self { staggered, ..self }
    }

    /// The common 2x2 Bayer layout.
    pub fn rggb() -> Self {
        use CfaColor::*;
        Self {
            width: 2,
            height: 2,
            colors: vec![Red, Green, Green, Blue],
            staggered: false,
        }
    }

    /// Color of the filter over sensor position (`row`, `col`).
    #[inline]
    pub fn color_at(&self, row: usize, col: usize) -> CfaColor {
        self.colors[(row % self.height) * self.width + (col % self.width)]
    }

    /// The pattern as seen from an origin moved right by `dx` and down by
    /// `dy`, for use after cropping.
    pub fn shifted(&self, dx: usize, dy: usize) -> Self {
        let colors = (0..self.height)
            .flat_map(|r| (0..self.width).map(move |c| (r, c)))
            .map(|(r, c)| self.color_at(r + dy, c + dx))
            .collect();
        Self {
            width: self.width,
            height: self.height,
            colors,
            staggered: self.staggered,
        }
    }

    /// True when every filter is red, green or blue.
    pub fn is_rgb(&self) -> bool {
        self.colors.iter().all(|c| c.rgb_index().is_some())
    }

    /// Fujifilm's 6x6 X-Trans layout as seen from its own origin: four
    /// 3x3 blocks, each green at the corners and the center, the two
    /// other colors on its edges, swapped from one block to the next.
    pub fn xtrans() -> Self {
        use CfaColor::{Blue as B, Green as G, Red as R};
        Self {
            width: 6,
            height: 6,
            colors: vec![
                G, B, G, G, R, G, //
                R, G, R, B, G, B, //
                G, B, G, G, R, G, //
                G, R, G, G, B, G, //
                B, G, B, R, G, R, //
                G, R, G, G, B, G, //
            ],
            staggered: false,
        }
    }

    /// True for the X-Trans layout at any of its 36 phases. Every
    /// X-Trans camera has the one layout; a crop, or a camera that
    /// reads its sensor from another corner, only moves its origin
    /// (a mirror or a transpose of it is one of the shifts too).
    pub fn is_xtrans(&self) -> bool {
        if self.width != 6 || self.height != 6 {
            return false;
        }
        let xtrans = Self::xtrans();
        (0..6).any(|dy| (0..6).any(|dx| xtrans.shifted(dx, dy) == *self))
    }
}

/// The pattern as a person would name it: `2x2 RGGB`, or `6x6
/// (X-Trans)` for Fujifilm's layout. A `{:?}` of a 36-entry pattern is
/// no use in a message a user reads; a six-by-six pattern that is not
/// X-Trans is spelled out, since that is the one worth reading.
impl std::fmt::Display for CfaPattern {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}x{}", self.width, self.height)?;
        if self.is_xtrans() {
            return write!(f, " (X-Trans)");
        }
        f.write_str(" ")?;
        for color in &self.colors {
            f.write_str(match color {
                CfaColor::Red => "R",
                CfaColor::Green => "G",
                CfaColor::Blue => "B",
                CfaColor::Other(_) => "?",
            })?;
        }
        Ok(())
    }
}

/// The kind of mosaic a pattern is, which is what decides the demosaics
/// a frame takes: small and `Copy`, for what is read of a file without
/// its pixels (`decode::Stance`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mosaic {
    /// A 2x2 Bayer pattern at any phase.
    Bayer,
    /// Fujifilm's 6x6 X-Trans at any phase.
    XTrans,
    /// Any other pattern of red, green, and blue filters alone, on a
    /// square grid, that bilinear fills: every 3x3 window of it holds
    /// all three colors ([`CfaPattern::bilinear_fills`]), like the 4x2
    /// RGBGBGRG a converter writes for a Super CCD body. Bilinear is
    /// the one demosaic that takes it, and the steps that read a Bayer
    /// or X-Trans layout stand down.
    OtherRgb,
    /// Any other pattern, a staggered one included: no demosaic of the
    /// engine's takes it.
    Other,
}

impl CfaPattern {
    /// The kind of mosaic this is.
    pub fn mosaic(&self) -> Mosaic {
        if self.staggered {
            Mosaic::Other
        } else if self.is_xtrans() {
            Mosaic::XTrans
        } else if crate::develop::rcd::is_bayer(self) {
            Mosaic::Bayer
        } else if self.bilinear_fills() {
            Mosaic::OtherRgb
        } else {
            Mosaic::Other
        }
    }

    /// True when every filter is red, green, or blue and every 3x3
    /// window of the repeating pattern holds all three: what the
    /// bilinear demosaic needs to give every site every color.
    ///
    /// The fill reads a site's 3x3, then its 5x5, and writes 0 where a
    /// color has no sample in either. At a frame's corner the 5x5 is
    /// cut to the quadrant inside the frame, a 3x3 with the site at
    /// its corner, and a crop puts any phase of the pattern there, so
    /// a 5x5 round every site is not enough: a 4x1 RGBG has red within
    /// two sites of each, but the frame that starts on its second
    /// column has none in its first 3x3 corner. Each 3x3 window is
    /// such a quadrant of its corner site, so every window holding
    /// all three is the rule, and it serves every frame of three
    /// sites a side or more.
    pub fn bilinear_fills(&self) -> bool {
        self.is_rgb()
            && (0..self.height).all(|y| {
                (0..self.width).all(|x| {
                    let mut seen = [false; 3];
                    for dy in 0..3 {
                        for dx in 0..3 {
                            if let Some(c) = self.color_at(y + dy, x + dx).rgb_index() {
                                seen[c] = true;
                            }
                        }
                    }
                    seen == [true; 3]
                })
            })
    }
}

/// How the samples in a frame are laid out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SensorLayout {
    /// One sample per pixel, color given by the pattern.
    Cfa(CfaPattern),
    /// Three interleaved camera-RGB samples per pixel, already demosaiced
    /// (linear DNG, some medium format backs, sRAW).
    Linear,
    /// One sample per pixel, no color: a monochrome sensor's (DNG's
    /// LinearRaw with one sample a pixel). Developed as three equal
    /// channels.
    Monochrome,
}

/// A black or white level that repeats over the sensor.
///
/// DNG lets black level vary per CFA position (`BlackLevelRepeatDim`) and per
/// component. `values` is row-major over the repeat, `cpp` entries per cell.
#[derive(Debug, Clone, PartialEq)]
pub struct LevelPattern {
    pub width: usize,
    pub height: usize,
    pub cpp: usize,
    pub values: Vec<f32>,
}

impl LevelPattern {
    pub fn new(width: usize, height: usize, cpp: usize, values: Vec<f32>) -> Result<Self> {
        if width == 0 || height == 0 || cpp == 0 || values.len() != width * height * cpp {
            return Err(Error::Unsupported(format!(
                "level pattern {width}x{height}x{cpp} with {} values",
                values.len()
            )));
        }
        Ok(Self {
            width,
            height,
            cpp,
            values,
        })
    }

    /// The same level everywhere.
    pub fn uniform(value: f32, cpp: usize) -> Self {
        Self {
            width: 1,
            height: 1,
            cpp,
            values: vec![value; cpp],
        }
    }

    #[inline]
    pub fn at(&self, row: usize, col: usize, channel: usize) -> f32 {
        let cell = (row % self.height) * self.width + (col % self.width);
        self.values[cell * self.cpp + channel]
    }

    /// The pattern as seen from an origin moved right by `dx` and down by
    /// `dy`, for use after cropping.
    pub fn shifted(&self, dx: usize, dy: usize) -> Self {
        let mut values = Vec::with_capacity(self.values.len());
        for r in 0..self.height {
            for c in 0..self.width {
                for ch in 0..self.cpp {
                    values.push(self.at(r + dy, c + dx, ch));
                }
            }
        }
        Self {
            width: self.width,
            height: self.height,
            cpp: self.cpp,
            values,
        }
    }
}

/// Sensor black and white levels in the units of the samples.
#[derive(Debug, Clone, PartialEq)]
pub struct Levels {
    pub black: LevelPattern,
    pub white: LevelPattern,
    /// What a DNG adds to `black` along the columns and rows of its
    /// active area; `None` for every other raw, and for a DNG with no
    /// such tags.
    pub black_deltas: Option<BlackDeltas>,
    /// Where the sensor stops being trusted, in the units of the
    /// samples, when that is above `white`: the white stays the
    /// exposure scale (a sample at it is 1.0), and what lies between
    /// it and this level is real light the highlight reconstruction
    /// reads ([`Levels::headroom`]). `None`, the white: every camera
    /// but the few whose declared white sits under their clip
    /// (`decode`'s table).
    pub saturation: Option<f32>,
}

impl Levels {
    /// The black of a sample: the pattern's, plus its column's and its
    /// row's difference when the frame has them.
    #[inline]
    pub fn black_at(&self, row: usize, col: usize, channel: usize) -> f32 {
        let pattern = self.black.at(row, col, channel);
        match &self.black_deltas {
            Some(d) => pattern + d.column(col) + d.row(row),
            None => pattern,
        }
    }

    /// How far over 1.0 a normalized sample may still be real: the
    /// saturation level over the white, both from the black, at the
    /// position where that is least; 1.0 with no saturation level, a
    /// black with deltas, or a saturation not above every white.
    pub fn headroom(&self) -> f32 {
        let Some(saturation) = self.saturation else {
            return 1.0;
        };
        if self.black_deltas.is_some() {
            return 1.0;
        }
        let (black, white) = (&self.black, &self.white);
        // Every pairing of the two patterns' cells and channels.
        let (w, h) = (black.width * white.width, black.height * white.height);
        let cpp = black.cpp.max(white.cpp);
        let mut least = f32::INFINITY;
        for y in 0..h {
            for x in 0..w {
                for c in 0..cpp {
                    let b = black.at(y, x, c % black.cpp);
                    let top = white.at(y, x, c % white.cpp);
                    let range = top - b;
                    if !(range > 0.0 && saturation > top) {
                        return 1.0;
                    }
                    least = least.min((saturation - b) / range);
                }
            }
        }
        if least.is_finite() {
            least.max(1.0)
        } else {
            1.0
        }
    }
}

/// A DNG's `BlackLevelDeltaH` and `BlackLevelDeltaV`: a difference for
/// each column and each row of `area`, added to the black pattern's
/// value of every sample in that column or row. A column or row outside
/// `area` has none. Only DNGs carry them; no camera's own format has a
/// word for them.
#[derive(Debug, Clone, PartialEq)]
pub struct BlackDeltas {
    /// The DNG's active area, which the differences are counted from;
    /// the whole frame when the file names none.
    pub area: Rect,
    /// One per column of `area`, or none.
    pub columns: Vec<f32>,
    /// One per row of `area`, or none.
    pub rows: Vec<f32>,
}

impl BlackDeltas {
    /// The difference of sensor column `col`.
    #[inline]
    pub fn column(&self, col: usize) -> f32 {
        col.checked_sub(self.area.x)
            .and_then(|i| self.columns.get(i))
            .copied()
            .unwrap_or(0.0)
    }

    /// The difference of sensor row `row`.
    #[inline]
    pub fn row(&self, row: usize) -> f32 {
        row.checked_sub(self.area.y)
            .and_then(|i| self.rows.get(i))
            .copied()
            .unwrap_or(0.0)
    }

    /// The largest difference of the columns at each position of a
    /// pattern `width` wide, by sensor column modulo `width`; zero at a
    /// position no column of the area reaches.
    pub fn column_ceilings(&self, width: usize) -> Vec<f32> {
        ceilings(&self.columns, self.area.x, width)
    }

    /// [`BlackDeltas::column_ceilings`] for the rows.
    pub fn row_ceilings(&self, height: usize) -> Vec<f32> {
        ceilings(&self.rows, self.area.y, height)
    }
}

/// The largest of `deltas`, which start at sensor position `start`, at
/// each position modulo `period`.
fn ceilings(deltas: &[f32], start: usize, period: usize) -> Vec<f32> {
    let mut max: Vec<Option<f32>> = vec![None; period.max(1)];
    for (i, &d) in deltas.iter().enumerate() {
        let m = &mut max[(start + i) % period.max(1)];
        *m = Some(m.map_or(d, |m| m.max(d)));
    }
    max.into_iter().map(|m| m.unwrap_or(0.0)).collect()
}

/// One illuminant's color calibration, as the file carries it.
///
/// Matrices are row-major `f32` with three columns (XYZ) and one row per
/// camera channel, as in DNG `ColorMatrix`. Nothing is interpreted here;
/// [`crate::color`] turns these into a profile.
#[derive(Debug, Clone, PartialEq)]
pub struct Calibration {
    /// EXIF `LightSource` code (17 = A, 21 = D65, ...).
    pub illuminant: u16,
    /// XYZ to camera.
    pub color_matrix: Vec<f32>,
    /// White-balanced camera to XYZ (D50), if the file has one.
    pub forward_matrix: Option<Vec<f32>>,
}

/// An axis-aligned region of the sensor in sample coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

/// The camera's frame: the part of the picture the photographer framed
/// in camera (an aspect ratio chosen on the body) when the raw keeps
/// more of the sensor than that, as Olympus and OM System bodies keep
/// the whole 4:3 sensor. `area` is the sensor's valid area, the region
/// a develop is cut to (the frame's crop), and `frame` the part of it
/// framed, both in sensor samples; `orientation` the file's own tag,
/// which the camera's preview is shown turned by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CameraFrame {
    pub area: Rect,
    pub frame: Rect,
    pub orientation: Orientation,
}

impl CameraFrame {
    /// The frame as fractions of the area, `[x, y, w, h]`: of the
    /// picture a develop makes before the orientation turns it, and of
    /// the camera's preview, which shows the same area.
    pub fn fractions(&self) -> [f32; 4] {
        let (aw, ah) = (self.area.width as f32, self.area.height as f32);
        [
            (self.frame.x as f32 - self.area.x as f32) / aw,
            (self.frame.y as f32 - self.area.y as f32) / ah,
            self.frame.width as f32 / aw,
            self.frame.height as f32 / ah,
        ]
    }

    /// [`CameraFrame::fractions`] on the picture as `orientation`
    /// shows it, `orient`'s turn taken through the rectangle.
    pub fn oriented(&self, orientation: Orientation) -> [f32; 4] {
        orient_fractions(self.fractions(), orientation)
    }

    /// [`CameraFrame::fractions`] on the camera's preview, which the
    /// file's own tag turns: the cut of the camera's picture as the
    /// thumbnails, the loupe and the stand-in show it.
    pub fn shown(&self) -> [f32; 4] {
        self.oriented(self.orientation)
    }

    /// Whether a develop of `size` (the decoder's crop, before the tag
    /// turns it, `None` where it will not say) may be of this frame's
    /// area, as the decode requires before it takes the frame: a frame
    /// read from the note alone is refused where the decoder says
    /// another size.
    pub fn develops_at(&self, size: Option<(u32, u32)>) -> bool {
        size.is_none_or(|s| s == (self.area.width as u32, self.area.height as u32))
    }

    /// The whole area's size as the tag turns it: what the develop of
    /// the frame is, before an edit's geometry.
    pub fn shown_area(&self) -> (u32, u32) {
        let (w, h) = (self.area.width as u32, self.area.height as u32);
        match self.orientation {
            Orientation::Transpose
            | Orientation::Rotate90
            | Orientation::Transverse
            | Orientation::Rotate270 => (h, w),
            _ => (w, h),
        }
    }

    /// Whether a picture `w` by `h`, as the tag turns it, is of the
    /// whole area: its shape the area's, within a hundredth. A camera
    /// JPEG beside the raw, or a preview a body embeds already cut to
    /// its frame, is not.
    pub fn shows_whole_area(&self, w: u32, h: u32) -> bool {
        let (aw, ah) = self.shown_area();
        let (aw, ah) = (f64::from(aw), f64::from(ah));
        w > 0
            && h > 0
            && ah > 0.0
            && ((f64::from(w) / f64::from(h)) / (aw / ah) - 1.0).abs() <= 0.01
    }

    /// The camera's picture as the tag turns it, `w` by `h` with
    /// `channels` bytes a pixel, cut to the frame ([`CameraFrame::shown`]),
    /// each edge on the nearest whole pixel: what the thumbnails, the
    /// loupe and the stand-in show of a frame with no edit. A picture
    /// not of the whole area ([`CameraFrame::shows_whole_area`]) is the
    /// camera's cut already, and comes back as it is.
    pub fn cut_shown(&self, w: u32, h: u32, pixels: &[u8], channels: usize) -> (u32, u32, Vec<u8>) {
        if !self.shows_whole_area(w, h) {
            return (w, h, pixels.to_vec());
        }
        let [x, y, fw, fh] = self.shown();
        let edge = |v: f32, n: u32| ((v * n as f32).round().max(0.0) as u32).min(n);
        let (x0, x1) = (edge(x, w), edge(x + fw, w).max(edge(x, w) + 1).min(w));
        let (y0, y1) = (edge(y, h), edge(y + fh, h).max(edge(y, h) + 1).min(h));
        if x1 <= x0 || y1 <= y0 || pixels.len() < (w * h) as usize * channels {
            return (w, h, pixels.to_vec());
        }
        let row = w as usize * channels;
        let mut out = Vec::with_capacity(((x1 - x0) * (y1 - y0)) as usize * channels);
        for yy in y0..y1 {
            let at = yy as usize * row;
            out.extend_from_slice(
                &pixels[at + x0 as usize * channels..at + x1 as usize * channels],
            );
        }
        (x1 - x0, y1 - y0, out)
    }

    /// The fact as the index keeps it: the area's and the frame's
    /// numbers and the tag's, space-separated.
    pub fn to_text(&self) -> String {
        let (a, f) = (self.area, self.frame);
        format!(
            "{} {} {} {} {} {} {} {} {}",
            a.x,
            a.y,
            a.width,
            a.height,
            f.x,
            f.y,
            f.width,
            f.height,
            self.orientation.to_exif()
        )
    }

    /// [`CameraFrame::to_text`] read back; `None` for text that is not
    /// nine numbers, a frame of nothing, or a tag past the eight.
    pub fn from_text(text: &str) -> Option<Self> {
        let n: Vec<usize> = text
            .split_whitespace()
            .map(|t| t.parse().ok())
            .collect::<Option<_>>()?;
        let [ax, ay, aw, ah, fx, fy, fw, fh, o] = n[..] else {
            return None;
        };
        let orientation = Orientation::from_exif(u16::try_from(o).ok()?)?;
        (aw > 0 && ah > 0 && fw > 0 && fh > 0).then_some(CameraFrame {
            area: Rect {
                x: ax,
                y: ay,
                width: aw,
                height: ah,
            },
            frame: Rect {
                x: fx,
                y: fy,
                width: fw,
                height: fh,
            },
            orientation,
        })
    }
}

/// A rectangle as fractions of a picture, `[x, y, w, h]`, on the same
/// picture as `orientation` turns it.
fn orient_fractions([x, y, w, h]: [f32; 4], orientation: Orientation) -> [f32; 4] {
    let at = |u: f32, v: f32| match orientation {
        Orientation::Normal => (u, v),
        Orientation::FlipHorizontal => (1.0 - u, v),
        Orientation::Rotate180 => (1.0 - u, 1.0 - v),
        Orientation::FlipVertical => (u, 1.0 - v),
        Orientation::Transpose => (v, u),
        Orientation::Rotate90 => (1.0 - v, u),
        Orientation::Transverse => (1.0 - v, 1.0 - u),
        Orientation::Rotate270 => (v, 1.0 - u),
    };
    let (a, b) = (at(x, y), at(x + w, y + h));
    let (x0, y0) = (a.0.min(b.0), a.1.min(b.1));
    [x0, y0, a.0.max(b.0) - x0, a.1.max(b.1) - y0]
}

/// Where the camera focused: the AF area it found the picture sharp
/// in, as fractions `[x, y, w, h]` of the area a develop is cut to
/// (the decoder's crop), before the orientation turns it. Where the
/// subject was when focus was taken, which is not where it is after a
/// focus and recompose.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FocusPoint {
    pub area: [f32; 4],
    /// The shape of the picture the camera placed the point on, its
    /// width over its height before the orientation: a picture of
    /// another shape (a camera JPEG shot at 16:9 beside a 3:2 raw) is
    /// not the one the fractions are of.
    pub aspect: f32,
}

impl FocusPoint {
    /// [`FocusPoint::aspect`] on the picture as `orientation` shows it.
    pub fn oriented_aspect(&self, orientation: Orientation) -> f32 {
        use Orientation::*;
        match orientation {
            Transpose | Rotate90 | Transverse | Rotate270 => 1.0 / self.aspect,
            Normal | FlipHorizontal | Rotate180 | FlipVertical => self.aspect,
        }
    }

    /// The area on the picture as `orientation` shows it.
    pub fn oriented(&self, orientation: Orientation) -> [f32; 4] {
        orient_fractions(self.area, orientation)
    }

    /// The area's center on the picture as `orientation` shows it.
    pub fn center(&self, orientation: Orientation) -> (f32, f32) {
        let [x, y, w, h] = self.oriented(orientation);
        (x + w / 2.0, y + h / 2.0)
    }
}

/// Orientation the image should be shown in, from the file's metadata.
/// Variants follow the EXIF `Orientation` tag in tag order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Orientation {
    #[default]
    Normal,
    FlipHorizontal,
    Rotate180,
    FlipVertical,
    Transpose,
    Rotate90,
    Transverse,
    Rotate270,
}

impl Orientation {
    /// From the EXIF `Orientation` tag's value, 1 to 8; none for
    /// anything else. The enum is declared in tag order.
    pub fn from_exif(code: u16) -> Option<Self> {
        Some(match code {
            1 => Self::Normal,
            2 => Self::FlipHorizontal,
            3 => Self::Rotate180,
            4 => Self::FlipVertical,
            5 => Self::Transpose,
            6 => Self::Rotate90,
            7 => Self::Transverse,
            8 => Self::Rotate270,
            _ => return None,
        })
    }

    /// The EXIF `Orientation` tag's value for this, 1 to 8.
    pub fn to_exif(self) -> u16 {
        self as u16 + 1
    }

    /// This orientation with `quarters` more quarter turns clockwise
    /// on the screen after it.
    ///
    /// The eight tags are the square's eight symmetries, and every
    /// one of them is a quarter turn or three after an optional
    /// mirror: a turn on top only moves which quarter, and never
    /// whether the picture is mirrored. So the four with no mirror
    /// (1, 6, 3, 8 in tag order, which is Normal, Rotate90,
    /// Rotate180, Rotate270) are a cycle, the four with one
    /// (2, 7, 4, 5: FlipHorizontal, Transverse, FlipVertical,
    /// Transpose) are the other, and a turn steps along whichever
    /// cycle the tag is in.
    pub fn turned(self, quarters: i32) -> Self {
        use Orientation::*;
        // Which cycle this tag is in, and where in it.
        let (mirrored, at) = match self {
            Normal => (false, 0),
            Rotate90 => (false, 1),
            Rotate180 => (false, 2),
            Rotate270 => (false, 3),
            FlipHorizontal => (true, 0),
            Transverse => (true, 1),
            FlipVertical => (true, 2),
            Transpose => (true, 3),
        };
        match (mirrored, (at + quarters).rem_euclid(4)) {
            (false, 0) => Normal,
            (false, 1) => Rotate90,
            (false, 2) => Rotate180,
            (false, _) => Rotate270,
            (true, 0) => FlipHorizontal,
            (true, 1) => Transverse,
            (true, 2) => FlipVertical,
            (true, _) => Transpose,
        }
    }

    /// The quarter turns clockwise that take `from` to this, when
    /// there are any: none when the two are mirrored differently,
    /// which no quarter turn can undo.
    pub fn turns_from(self, from: Orientation) -> Option<u8> {
        (0..4u8).find(|q| from.turned(i32::from(*q)) == self)
    }
}

/// Sensor samples in whatever width the file stores them.
#[derive(Debug, Clone, PartialEq)]
pub enum Samples {
    U16(Vec<u16>),
    F32(Vec<f32>),
}

impl Samples {
    pub fn len(&self) -> usize {
        match self {
            Samples::U16(v) => v.len(),
            Samples::F32(v) => v.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Copy the samples out as `f32`.
    pub fn to_f32(&self) -> Vec<f32> {
        match self {
            Samples::U16(v) => v.iter().map(|&s| s as f32).collect(),
            Samples::F32(v) => v.clone(),
        }
    }
}

/// A decoded but undeveloped image.
#[derive(Debug, Clone, PartialEq)]
pub struct RawFrame {
    pub make: String,
    pub model: String,
    /// The other names the same body is sold under (an EOS 850D is
    /// also an EOS Rebel T8i and an EOS Kiss X10i), as the decoder's
    /// table of cameras gives them, and its own as the EXIF spells it
    /// where that is another name (a DC-G9 II is a DC-G9M2 there);
    /// empty for a body with one name.
    pub other_names: Vec<String>,
    /// Full sensor dimensions of `samples`.
    pub width: usize,
    pub height: usize,
    /// Samples per pixel: 1 for CFA and monochrome, 3 for linear.
    pub channels: usize,
    pub layout: SensorLayout,
    pub samples: Samples,
    pub levels: Levels,
    /// Camera white balance gains, RGB, normalized so green is 1. `None`
    /// when the file does not record them.
    pub as_shot_coefficients: Option<[f64; 3]>,
    /// Every calibration the file carries, in no particular order.
    pub calibrations: Vec<Calibration>,
    /// The region the camera considers the picture; the rest is masked
    /// pixels and border. `None` means the whole frame.
    pub crop: Option<Rect>,
    pub orientation: Orientation,
    /// What the file says the frame was shot at, for a consumer that
    /// corrects the lens, expects a noise level, or tells the user.
    /// The engine reads none of it: it measures the noise it acts on
    /// from the frame itself.
    pub shot: Shot,
    /// What a DNG's own tags ask of its develop; empty for every other
    /// raw, and for a DNG that asks nothing.
    pub dng: DngTags,
}

/// What a DNG says about rendering its samples beyond the levels and the
/// calibrations: tags another format has no word for. The default asks
/// nothing.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DngTags {
    /// `BaselineExposure`, in stops: how far the samples sit under the
    /// exposure their maker means them shown at. A phone that merges a
    /// burst keeps its highlights by storing the merge darker, and says
    /// here by how much. Carried, and applied by nothing here: how
    /// bright a scene is shown is the consumer's tone mapping (see
    /// `greycard_edit::baseline` for the rule a new edit opens by).
    /// `None` when the file has none, which is not the same as a zero.
    pub baseline_exposure: Option<f32>,
    /// The opcodes of `OpcodeList1` and `OpcodeList2` the develop runs,
    /// the first's then the second's, each in its file order: bad-pixel
    /// lists (the first's in sensor samples, the second's in the active
    /// area's) and the second's gain maps, on the linear mosaic before
    /// the demosaic.
    pub mosaic: Vec<crate::opcodes::MosaicOp>,
    /// `OpcodeList3`'s gain maps and rectilinear warps, in file order,
    /// run on the demosaiced camera RGB of the active area.
    pub post: Vec<crate::opcodes::PostOp>,
    /// The image `OpcodeList2`'s and `OpcodeList3`'s coordinates are
    /// measured in, in sensor samples: the DNG's `ActiveArea`, or the
    /// whole frame when `None`.
    pub opcode_area: Option<Rect>,
    /// `NoiseProfile`'s first pair, as the noise model of every
    /// channel in the file's normalized levels: what a linear file
    /// with no mosaic to measure says of its own noise.
    pub noise_profile: Option<crate::develop::noise::NoiseModel>,
    /// What a merge of ours says of itself, from our `DNGPrivateData`;
    /// none for every other file.
    pub merged: Option<crate::merge::Tag>,
    /// Written by greycard, as its `Software` tag says (a merge, a
    /// linear DNG of a develop, the denoise cache): its
    /// `BaselineExposure` is ours (a merge's headroom, a source's tag
    /// carried under it), not the maker's word for the camera. Read
    /// only for a file that carries the tag.
    pub ours: bool,
    /// The file's `ProfileGainTableMap2`, or else its raw image's
    /// `ProfileGainTableMap`: a phone's local tone mapping, over the
    /// image `opcode_area` names. Part of the file's own render
    /// ([`RawFrame::own_render`]); none for a map that will not read
    /// (said in the log).
    pub gain_table: Option<std::sync::Arc<crate::gain_table::GainTableMap>>,
    /// The `ProfileToneCurve` of the file's own profile (IFD 0): the
    /// curve its maker renders it with. The embedded profile carries it
    /// (`color::Profile::from_frame`).
    pub tone_curve: Option<std::sync::Arc<crate::tone_curve::ToneCurve>>,
    /// The hue map and the look table of the file's own profile (IFD
    /// 0): its maker's color, which the file's own render applies
    /// ([`RawFrame::own_render`]). None for a file with neither, or
    /// whose tables will not read (said in the log).
    pub tables: Option<std::sync::Arc<crate::dcp::DngTables>>,
}

/// What greycard's DNG writer puts first in the `Software` tag of every
/// file it writes (`dng::LinearDngOptions::software` and the default).
pub const OUR_SOFTWARE: &str = "greycard";

/// The one rule for a file's own render, which the decode's frame
/// ([`RawFrame::own_render`]) and the header probe a new edit starts
/// from both follow: a gain table map, and the file neither one we
/// wrote nor a merge of ours.
pub fn offers_own_render(map: bool, ours: bool, merged: bool) -> bool {
    map && !ours && !merged
}

/// The one rule for a DNG's `BaselineExposure` as its maker's word for
/// the camera, which the decode's frame and the header read a new edit
/// starts from both follow: the tag, in stops, held to ten either way,
/// and none for a file without it, one we wrote, or a merge of ours,
/// whose tag is our headroom.
pub fn makers_baseline(tag: Option<f32>, ours: bool, merged: bool) -> Option<f32> {
    tag.filter(|s| s.is_finite() && !ours && !merged)
        .map(|s| s.clamp(-10.0, 10.0))
}

/// Whether a `Software` tag is greycard's ([`OUR_SOFTWARE`] first).
pub fn is_ours(software: &str) -> bool {
    software
        .trim_start()
        .get(..OUR_SOFTWARE.len())
        .is_some_and(|s| s.eq_ignore_ascii_case(OUR_SOFTWARE))
}

impl DngTags {
    /// `OpcodeList3`'s rectilinear warps, in order.
    pub fn warps(&self) -> impl Iterator<Item = &crate::opcodes::Warp> {
        crate::opcodes::warps_of(&self.post)
    }

    /// Whether the file carries any `GainMap` opcode (mosaic or
    /// post-demosaic) to correct its own lens shading.
    pub fn has_gain_maps(&self) -> bool {
        crate::opcodes::gain_maps_of(&self.mosaic).next().is_some()
            || self
                .post
                .iter()
                .any(|op| matches!(op, crate::opcodes::PostOp::GainMap(_)))
    }

    /// Whether the file's warps move each color by its own set: its own
    /// correction of the lateral chromatic aberration.
    pub fn warps_each_color(&self) -> bool {
        self.warps().any(|w| w.planes.len() > 1)
    }
}

/// A file's `Make` and `Model` as the camera wrote them ("NIKON
/// CORPORATION", "NIKON Z 8"), less the padding after them. Either is
/// empty where the file has none.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CameraTags {
    pub make: String,
    pub model: String,
}

impl CameraTags {
    /// The two tags less the spaces and NULs that pad them, nothing
    /// else of them changed; none when both are blank.
    pub fn new(make: &str, model: &str) -> Option<CameraTags> {
        let unpadded = |s: &str| s.trim_end_matches([' ', '\0']).to_string();
        let tags = CameraTags {
            make: unpadded(make),
            model: unpadded(model),
        };
        (tags != CameraTags::default()).then_some(tags)
    }
}

/// What the file says about the taking: the lens, and what the camera
/// and the lens were set to. Every field is optional, since every one
/// is a tag a camera may leave out.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Shot {
    /// The body as the file's own `Make` and `Model` spell it, for the
    /// files we write; none for a picture, whose `make` and `model`
    /// are the file's already. Everything that matches a body by name
    /// reads the frame's tidied ones ([`RawFrame::make`]).
    pub camera: Option<CameraTags>,
    pub lens_make: Option<String>,
    /// The lens name greycard displays and matches against lensfun, from
    /// EXIF `LensModel` or the decoder's lens database.
    pub lens_model: Option<String>,
    /// The decoder's lens database's name for the lens, where it is
    /// another than `lens_model`: only for finding a lens profile,
    /// tried before `lens_model`, never shown or exported.
    pub decoder_lens_model: Option<String>,
    /// Focal length, millimeters.
    pub focal_length: Option<f32>,
    /// The aperture, as an f-number.
    pub f_number: Option<f32>,
    /// The focus distance, meters, when the file records one.
    pub focus_distance: Option<f32>,
    /// The ISO speed the file records.
    pub iso: Option<u32>,
    /// The shutter, in seconds.
    pub exposure_time: Option<f32>,
    /// The part of the picture the camera framed, when it framed less
    /// than the raw keeps (an aspect ratio chosen on the body).
    pub camera_frame: Option<CameraFrame>,
    /// Where the camera focused, when it says and focused itself.
    pub focus_point: Option<FocusPoint>,
    /// The stops the camera exposed the raw under the brightness its
    /// own rendering is meant at, by a dynamic-range setting whose
    /// amount the file states (a Fujifilm frame's DR200 and DR400;
    /// `decode::style::exposure_lift_stream`): `Some(0.0)` for DR100,
    /// none where the file does not say. What a new edit's baseline
    /// adds (`greycard_edit::baseline::seeded`).
    pub exposure_lift: Option<f32>,
    /// The picture's pixels a photosite, along a side: a frame the
    /// camera merged from several shifted ones into more pixels than
    /// its sensor has (an Olympus or OM System High Res Shot, about
    /// 1.57 hand-held and 2 on a tripod). None for every other frame,
    /// whose pixels are its photosites ([`Shot::pixels_per_site()`]).
    /// What a radius set in the sensor's pixels is multiplied by.
    pub pixels_per_site: Option<f32>,
    /// A picture another program merged from several frames, as its
    /// DNG says: a transparency mask, or its XMP packet's
    /// `aux:IsMergedPanorama` (`decode::transparency::dng_merged`). It
    /// is in no one frame's geometry, so the lens profile its lens
    /// names is not picked for it by itself (`greycard_lens::picked_correction`);
    /// one picked by hand still is. Our own merges say so in their tag.
    pub merged: bool,
    /// The gains the camera itself would use for each of its white
    /// balance presets, where its maker note says; empty for the rest.
    pub camera_whites: CameraWhites,
}

/// A camera's own white balance presets: the gains it keeps for each
/// light, red, green, and blue with green at 1, on the scale of
/// [`RawFrame::as_shot_coefficients`]. Bodies of one model differ a
/// little, each calibrated by its maker. None for a preset the file does
/// not carry.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CameraWhites {
    pub daylight: Option<[f64; 3]>,
    pub cloudy: Option<[f64; 3]>,
    pub shade: Option<[f64; 3]>,
    pub tungsten: Option<[f64; 3]>,
    pub fluorescent: Option<[f64; 3]>,
    pub flash: Option<[f64; 3]>,
}

impl CameraWhites {
    /// The six, in the order of the fields.
    pub fn each(&self) -> [Option<[f64; 3]>; 6] {
        [
            self.daylight,
            self.cloudy,
            self.shade,
            self.tungsten,
            self.fluorescent,
            self.flash,
        ]
    }
}

/// What the frame was shot at, in words, for a display to show: the
/// body and its lens, then the exposure triangle. Each is what the
/// file said, with whatever it left out left out, so either can come
/// back empty.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ShotSummary {
    /// "Canon EOS R5 · RF50mm F1.2 L USM".
    pub camera: String,
    /// "50 mm · f/1.2 · 1/250 s · ISO 400".
    pub exposure: String,
}

/// How the camera was set to take the frame, beyond the exposure: the
/// compensation, and the EXIF tags' own numbers for a display to put in
/// words.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Taking {
    /// The exposure compensation, in stops.
    pub bias: Option<f64>,
    /// `ExposureProgram`: 1 manual, 2 program, 3 aperture priority,
    /// 4 shutter priority, 5 creative, 6 action, 7 portrait,
    /// 8 landscape.
    pub program: Option<u16>,
    /// `MeteringMode`: 1 average, 2 center-weighted, 3 spot,
    /// 4 multi-spot, 5 pattern, 6 partial.
    pub metering: Option<u16>,
    /// `Flash`: its lowest bit says the flash fired.
    pub flash: Option<u16>,
    /// `WhiteBalance`: 0 auto, 1 set by hand.
    pub white_balance: Option<u16>,
    /// `LightSource`: the light a white balance was set for.
    pub light_source: Option<u16>,
}

impl Taking {
    /// Whether the flash fired; `None` where the file does not say.
    pub fn flash_fired(&self) -> Option<bool> {
        self.flash.map(|f| f & 1 != 0)
    }
}

/// The pixels a photosite of a frame whose valid area is `area` (width,
/// height) from a sensor of `sites` photosites: the merge's scale when
/// the area is larger than the sensor by one ratio on both sides, to a
/// hundredth, held to [`MOST_PIXELS_PER_SITE`] (a tripod's merge a
/// hundredth over twice the table's sensor, from a few pixels more of
/// border than the table counts, is 2). None for an
/// area of the sensor's size (a single frame, or a stack the camera
/// merged into the sensor's own pixels: Live ND, HDR, a focus stack),
/// and for one that is not plausibly the sensor's merge.
pub fn merged_pixels_per_site(area: (usize, usize), sites: (usize, usize)) -> Option<f32> {
    if sites.0 == 0 || sites.1 == 0 || area.0 <= sites.0 {
        return None;
    }
    let across = area.0 as f64 / sites.0 as f64;
    let down = area.1 as f64 / sites.1 as f64;
    let most = f64::from(MOST_PIXELS_PER_SITE);
    ((across - down).abs() <= across / 100.0 && across <= most * 1.01)
        .then_some(across.min(most) as f32)
}

/// The largest merge's scale [`merged_pixels_per_site`] takes: every
/// High Res Shot we know of is 2 or under (a tripod's is 2 exactly).
/// The sharpen's widest kernel is sized to it
/// (`develop::sharpen::MOST_HALF`).
pub const MOST_PIXELS_PER_SITE: f32 = 2.0;

impl Shot {
    /// The pixels a photosite as a factor: one for a frame whose
    /// pixels are its photosites.
    pub fn pixels_per_site(&self) -> f32 {
        self.pixels_per_site.unwrap_or(1.0)
    }

    /// The shot in words: what the body and the lens were, and what
    /// they were set to. `make` and `model` are the file's camera tags.
    /// The camera and the lens are named as we show them
    /// ([`crate::names`]), a camera's JPEG as its raw.
    pub fn summary(&self, make: &str, model: &str) -> ShotSummary {
        let focal = self.focal_length.map(focal_text).unwrap_or_default();
        let aperture = self.f_number.map(aperture_text).unwrap_or_default();
        let shutter = self
            .exposure_time
            .and_then(shutter_text)
            .unwrap_or_default();
        let iso = self.iso.map(|i| format!("ISO {i}")).unwrap_or_default();
        ShotSummary {
            camera: join([
                crate::names::camera(&camera_name(make, model)).as_str(),
                // The lens's maker is left out: it is almost always
                // the body's, and a third party's name is in the
                // lens's own already.
                crate::names::lens(self.lens_model.as_deref().unwrap_or_default()).as_str(),
            ]),
            exposure: join([
                focal.as_str(),
                aperture.as_str(),
                shutter.as_str(),
                iso.as_str(),
            ]),
        }
    }
}

/// The parts that said something, a middle dot between them.
fn join<'a>(parts: impl IntoIterator<Item = &'a str>) -> String {
    parts
        .into_iter()
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" \u{b7} ")
}

/// The camera in one name. A model usually repeats its maker ("Canon
/// EOS R5") and a maker often says more than the body does ("NIKON
/// CORPORATION"), so when the two start with the same word the model
/// speaks for both.
pub fn camera_name(make: &str, model: &str) -> String {
    let (make, model) = (make.trim(), model.trim());
    fn first(s: &str) -> &str {
        s.split_whitespace().next().unwrap_or_default()
    }
    if model.is_empty() {
        make.to_string()
    } else if make.is_empty() || first(model).eq_ignore_ascii_case(first(make)) {
        model.to_string()
    } else {
        format!("{make} {model}")
    }
}

/// A camera's name folded to its letters and digits, lowercase: how a
/// camera profile's camera is compared with a frame's. "Z 5" and "Z5"
/// are one name so, "EOS R6" and "EOS R6 Mark II" are not.
pub fn folded_name(name: &str) -> String {
    name.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// A focal length: "50 mm".
pub fn focal_text(mm: f32) -> String {
    format!("{} mm", number(mm))
}

/// The f-numbers a barrel and a camera display are marked with, a
/// third of a stop apart. Each is a rounding of the exact `2^(k/6)`:
/// the mark reading 11 is 11.314, which is what an APEX aperture
/// decodes to, so the window below has to be wider than that 2.8%.
/// The marks are 12% apart, so no value falls in two windows.
const F_NUMBERS: [f32; 37] = [
    1.0, 1.1, 1.2, 1.4, 1.6, 1.8, 2.0, 2.2, 2.5, 2.8, 3.2, 3.5, 4.0, 4.5, 5.0, 5.6, 6.3, 7.1, 8.0,
    9.0, 10.0, 11.0, 13.0, 14.0, 16.0, 18.0, 20.0, 22.0, 25.0, 29.0, 32.0, 36.0, 40.0, 45.0, 51.0,
    57.0, 64.0,
];

/// An aperture: "f/1.2", by the mark it sits on. A file that stores
/// the aperture as an APEX value gives back 5.657 and 11.314 for what
/// the lens and every camera call f/5.6 and f/11, so a value within
/// 3% of a mark is that mark; anything else is a number.
pub fn aperture_text(f_number: f32) -> String {
    let marked = F_NUMBERS
        .iter()
        .copied()
        .find(|&f| (f - f_number).abs() <= 0.03 * f_number);
    format!("f/{}", number(marked.unwrap_or(f_number)))
}

/// An exposure compensation as the camera shows it, in tenths: "+0.3
/// EV", "-1.0 EV". None for one that rounds to zero, or is no number.
pub fn bias_text(stops: f64) -> Option<String> {
    (stops.is_finite() && stops.abs() >= 0.05).then(|| format!("{stops:+.1} EV"))
}

/// A shutter speed: "1/250 s" under a second, "30 s" at or over one.
/// A time no fraction says honestly (0.6 s is not 1/2 s) is given the
/// way the camera shows it, in tenths.
pub fn shutter_text(seconds: f32) -> Option<String> {
    if !seconds.is_finite() || seconds <= 0.0 {
        return None;
    }
    if seconds >= 1.0 {
        return Some(format!("{} s", number(seconds)));
    }
    let n = (1.0 / seconds).round();
    let honest = n >= 2.0 && (1.0 / n - seconds).abs() <= 0.05 * seconds;
    Some(if honest {
        format!("1/{n:.0} s")
    } else {
        format!("{} s", number(seconds))
    })
}

/// A number with a decimal only where it has one to show.
fn number(v: f32) -> String {
    if (v - v.round()).abs() < 0.05 {
        format!("{:.0}", v.round())
    } else {
        format!("{v:.1}")
    }
}

impl RawFrame {
    /// The file's own `ProfileToneCurve` (IFD 0), when the file is not
    /// one of ours (a merge, a linear DNG of a develop). Offered on the
    /// Embedded profile behind the **Profile tone curve** switch, and
    /// part of [`RawFrame::own_render`] when the file also carries a
    /// `ProfileGainTableMap`.
    pub fn own_tone_curve(&self) -> Option<std::sync::Arc<crate::tone_curve::ToneCurve>> {
        (!self.dng.ours && self.dng.merged.is_none())
            .then(|| self.dng.tone_curve.clone())
            .flatten()
    }

    /// Whether the file carries its own render beyond its colors: a
    /// `ProfileGainTableMap`, a phone's local tone mapping, read at the
    /// file's `BaselineExposure` and toned by [`RawFrame::own_curve`].
    /// The profile's `ProfileHueSatMap` and `ProfileLookTable` (a
    /// Pixel's) go on with it where the file has them
    /// ([`DngTags::tables`]), and do not offer a render by themselves.
    /// Never one of ours (a merge, a
    /// linear DNG of a develop), whose tags are not the maker's.
    pub fn own_render(&self) -> bool {
        offers_own_render(
            self.dng.gain_table.is_some(),
            self.dng.ours,
            self.dng.merged.is_some(),
        )
    }

    /// The curve the file's own render tones with, where it offers one
    /// ([`RawFrame::own_render`]): its `ProfileToneCurve`, or for a
    /// file with a map and no curve (a Galaxy's linear DNG) the default
    /// one ([`ToneCurve::default_render`](crate::tone_curve::ToneCurve::default_render)),
    /// as a DNG reader tones a profile that brings none.
    pub fn own_curve(&self) -> Option<std::sync::Arc<crate::tone_curve::ToneCurve>> {
        self.own_render().then(|| {
            self.dng
                .tone_curve
                .clone()
                .unwrap_or_else(crate::tone_curve::ToneCurve::default_render)
        })
    }

    /// Check the invariants a decoder must uphold.
    pub fn validate(&self) -> Result<()> {
        let expected = self.width * self.height * self.channels;
        if self.samples.len() != expected {
            return Err(Error::Unsupported(format!(
                "{}x{}x{} frame with {} samples",
                self.width,
                self.height,
                self.channels,
                self.samples.len()
            )));
        }
        let want_channels = match self.layout {
            SensorLayout::Cfa(_) | SensorLayout::Monochrome => 1,
            SensorLayout::Linear => 3,
        };
        if self.channels != want_channels {
            return Err(Error::Unsupported(format!(
                "{:?} layout with {} samples per pixel",
                self.layout, self.channels
            )));
        }
        if self.levels.black.cpp != self.channels || self.levels.white.cpp != self.channels {
            return Err(Error::Unsupported(
                "level pattern does not match samples per pixel".into(),
            ));
        }
        if let Some(c) = self.crop
            && (c.width == 0
                || c.height == 0
                || c.x + c.width > self.width
                || c.y + c.height > self.height)
        {
            return Err(Error::Unsupported(format!(
                "crop {c:?} outside {}x{}",
                self.width, self.height
            )));
        }
        Ok(())
    }

    /// The crop to develop: the recommended one, or the whole frame.
    pub fn effective_crop(&self) -> Rect {
        self.crop.unwrap_or(Rect {
            x: 0,
            y: 0,
            width: self.width,
            height: self.height,
        })
    }

    /// Compare the samples in the crop against the declared white level.
    pub fn white_check(&self) -> WhiteCheck {
        let crop = self.effective_crop();
        let cpp = self.channels;
        let white = &self.levels.white;
        let declared = white.values.iter().copied().fold(f32::INFINITY, f32::min);
        let sample = |i: usize| match &self.samples {
            Samples::U16(v) => v[i] as f32,
            Samples::F32(v) => v[i],
        };
        let mut brightest = 0.0f32;
        let mut above = 0usize;
        let mut total = 0usize;
        for y in crop.y..crop.y + crop.height {
            for x in crop.x..crop.x + crop.width {
                let base = (y * self.width + x) * cpp;
                for ch in 0..cpp {
                    let s = sample(base + ch);
                    brightest = brightest.max(s);
                    if s > white.at(y, x, ch) {
                        above += 1;
                    }
                    total += 1;
                }
            }
        }
        WhiteCheck {
            declared,
            brightest,
            above,
            total,
        }
    }
}

/// Where the samples sit against the declared white level, over the crop.
///
/// A white level is metadata, and metadata can be wrong. This reports what
/// the data do: the brightest sample and how many sit above the level
/// declared for their position. It cannot say on its own that the level is
/// wrong, because Canon declares its white below the ADC ceiling on
/// purpose (the specular white marks where linearity ends, and blown
/// highlights sit above it in every file), so a population above the
/// level is normal there. What it gives is the numbers to look at when a
/// render disagrees with another tool's: rawler 0.8's white for the EOS R6
/// Mark II family, 12735 for a sensor that clips at 16383 and declares
/// 14888, was found by exactly that.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WhiteCheck {
    /// The lowest white level declared over the pattern.
    pub declared: f32,
    /// The brightest sample in the crop.
    pub brightest: f32,
    /// Samples above the white level declared for their position.
    pub above: usize,
    /// Samples examined.
    pub total: usize,
}

impl WhiteCheck {
    /// The share of samples above the declared level.
    pub fn fraction_above(&self) -> f64 {
        if self.total == 0 {
            0.0
        } else {
            self.above as f64 / self.total as f64
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A merge's scale is one ratio on both sides; the sensor's own
    /// size, a smaller area, sides that disagree, and a scale past any
    /// merge's are none, and a frame with none is one pixel a site.
    #[test]
    fn a_merges_scale_is_its_area_over_its_sensor() {
        let sensor = (5184, 3888);
        assert_eq!(
            merged_pixels_per_site((8160, 6120), sensor),
            Some(8160.0 / 5184.0)
        );
        assert_eq!(merged_pixels_per_site((10368, 7776), sensor), Some(2.0));
        // A few pixels over twice the sensor is a tripod's merge; past
        // a hundredth over, nothing we know of.
        assert_eq!(merged_pixels_per_site((10400, 7800), sensor), Some(2.0));
        assert_eq!(merged_pixels_per_site((10480, 7860), sensor), None);
        assert_eq!(merged_pixels_per_site(sensor, sensor), None);
        assert_eq!(merged_pixels_per_site((5000, 3700), sensor), None);
        assert_eq!(merged_pixels_per_site((8160, 3888), sensor), None);
        assert_eq!(merged_pixels_per_site((15552, 11664), sensor), None);
        assert_eq!(merged_pixels_per_site((8160, 6120), (0, 0)), None);
        assert_eq!(Shot::default().pixels_per_site(), 1.0);
        let merge = Shot {
            pixels_per_site: Some(1.574),
            ..Shot::default()
        };
        assert_eq!(merge.pixels_per_site(), 1.574);
    }

    #[test]
    fn shutter_reads_as_a_photographer_says_it() {
        assert_eq!(shutter_text(1.0 / 250.0).unwrap(), "1/250 s");
        assert_eq!(shutter_text(0.5).unwrap(), "1/2 s");
        assert_eq!(shutter_text(1.0 / 8000.0).unwrap(), "1/8000 s");
        assert_eq!(shutter_text(0.005).unwrap(), "1/200 s");
        // A third of a second as a camera records it.
        assert_eq!(shutter_text(1.0 / 3.0).unwrap(), "1/3 s");
        // And as an APEX value rounds it: 1/3 is 11% away, so tenths.
        assert_eq!(shutter_text(0.3).unwrap(), "0.3 s");
        // 0.6 s is not 1/2 s, and 0.4 s sits between 1/2 and 1/3.
        assert_eq!(shutter_text(0.6).unwrap(), "0.6 s");
        assert_eq!(shutter_text(0.4).unwrap(), "0.4 s");
        assert_eq!(shutter_text(0.8).unwrap(), "0.8 s");
        // A hair under a second still counts up, not "1.0 s".
        assert_eq!(shutter_text(0.98).unwrap(), "1 s");
        // A second and over counts up.
        assert_eq!(shutter_text(1.0).unwrap(), "1 s");
        assert_eq!(shutter_text(1.3).unwrap(), "1.3 s");
        assert_eq!(shutter_text(30.0).unwrap(), "30 s");
        // Nothing to say.
        assert_eq!(shutter_text(0.0), None);
        assert_eq!(shutter_text(-1.0), None);
        assert_eq!(shutter_text(f32::NAN), None);
    }

    #[test]
    fn an_aperture_lands_on_the_mark_it_was_set_to() {
        assert_eq!(aperture_text(1.2), "f/1.2");
        assert_eq!(aperture_text(5.6), "f/5.6");
        assert_eq!(aperture_text(2.0), "f/2");
        // What an APEX aperture decodes to: the marks named 5.6, 11
        // and 22.
        assert_eq!(aperture_text(5.656_854), "f/5.6");
        assert_eq!(aperture_text(11.313_708), "f/11");
        assert_eq!(aperture_text(22.627_417), "f/22");
        // Nowhere near a mark: as it is.
        assert_eq!(aperture_text(6.0), "f/6");
        assert_eq!(aperture_text(3.0), "f/3");
    }

    #[test]
    fn a_focal_length_keeps_the_half_millimeter() {
        assert_eq!(focal_text(50.0), "50 mm");
        assert_eq!(focal_text(10.5), "10.5 mm");
        assert_eq!(focal_text(400.0), "400 mm");
    }

    #[test]
    fn camera_name_says_the_maker_once() {
        assert_eq!(camera_name("Canon", "Canon EOS R5"), "Canon EOS R5");
        assert_eq!(camera_name("NIKON CORPORATION", "NIKON D850"), "NIKON D850");
        assert_eq!(camera_name("SONY", "ILCE-7RM5"), "SONY ILCE-7RM5");
        assert_eq!(camera_name("FUJIFILM", " X-T5 "), "FUJIFILM X-T5");
        assert_eq!(camera_name("", "X-T5"), "X-T5");
        assert_eq!(camera_name("Canon", ""), "Canon");
        assert_eq!(camera_name("", ""), "");
    }

    #[test]
    fn a_summary_is_the_camera_then_the_triangle() {
        let shot = Shot {
            camera: None,
            lens_model: Some("RF50mm F1.2 L USM".into()),
            lens_make: Some("Canon".into()),
            decoder_lens_model: None,
            focal_length: Some(50.0),
            f_number: Some(1.2),
            exposure_time: Some(1.0 / 250.0),
            iso: Some(400),
            focus_distance: Some(2.0),
            camera_frame: None,
            focus_point: None,
            exposure_lift: None,
            pixels_per_site: None,
            merged: false,
            camera_whites: Default::default(),
        };
        let s = shot.summary("Canon", "Canon EOS R5");
        assert_eq!(s.camera, "Canon EOS R5 \u{b7} RF 50mm F1.2L USM");
        assert_eq!(
            s.exposure,
            "50 mm \u{b7} f/1.2 \u{b7} 1/250 s \u{b7} ISO 400"
        );
    }

    #[test]
    fn a_compensation_is_said_in_tenths_and_not_at_zero() {
        assert_eq!(bias_text(-67.0 / 100.0).as_deref(), Some("-0.7 EV"));
        assert_eq!(bias_text(1.0 / 3.0).as_deref(), Some("+0.3 EV"));
        assert_eq!(bias_text(-1.0).as_deref(), Some("-1.0 EV"));
        assert_eq!(bias_text(0.0), None);
        assert_eq!(bias_text(f64::NAN), None);
    }

    #[test]
    fn a_summary_drops_what_the_file_left_out() {
        let shot = Shot {
            f_number: Some(8.0),
            iso: Some(100),
            ..Default::default()
        };
        let s = shot.summary("SONY", "ILCE-7RM5");
        assert_eq!(s.camera, "Sony ILCE-7RM5");
        assert_eq!(s.exposure, "f/8 \u{b7} ISO 100");
        // A file that says nothing says nothing.
        assert_eq!(Shot::default().summary("", ""), ShotSummary::default());
    }

    #[test]
    fn exif_orientation_codes_map_in_tag_order() {
        assert_eq!(Orientation::from_exif(1), Some(Orientation::Normal));
        assert_eq!(Orientation::from_exif(6), Some(Orientation::Rotate90));
        assert_eq!(Orientation::from_exif(8), Some(Orientation::Rotate270));
        assert_eq!(Orientation::from_exif(0), None);
        assert_eq!(Orientation::from_exif(9), None);
        for code in 1..=8u16 {
            assert_eq!(Orientation::from_exif(code).unwrap() as u16 + 1, code);
        }
    }

    #[test]
    fn a_quarter_turn_steps_the_tag_along_its_own_cycle() {
        use Orientation::*;
        // Four turns are none, and a turn never mirrors a frame that
        // was not mirrored, nor unmirrors one that was.
        for tag in [
            Normal,
            FlipHorizontal,
            Rotate180,
            FlipVertical,
            Transpose,
            Rotate90,
            Transverse,
            Rotate270,
        ] {
            assert_eq!(tag.turned(0), tag);
            assert_eq!(tag.turned(4), tag);
            assert_eq!(tag.turned(1).turned(3), tag);
            assert_eq!(tag.turned(-1), tag.turned(3));
            for q in 0..4 {
                assert_eq!(tag.turned(q).turns_from(tag), Some(q as u8));
            }
        }
        // A frame the camera called upright, turned right, is the
        // tag a camera held on its side would have written.
        assert_eq!(Normal.turned(1), Rotate90);
        assert_eq!(Normal.turned(-1), Rotate270);
        assert_eq!(Rotate90.turned(1), Rotate180);
        assert_eq!(FlipHorizontal.turned(1), Transverse);
        assert_eq!(Transpose.turned(1), FlipHorizontal);
        // Mirrored and not are different cycles, and no turn crosses.
        assert_eq!(Normal.turns_from(FlipHorizontal), None);
        assert_eq!(Transpose.turns_from(Rotate90), None);
        // The tag values, which is what an XMP carries.
        assert_eq!(Normal.to_exif(), 1);
        assert_eq!(Rotate90.to_exif(), 6);
        assert_eq!(Rotate270.to_exif(), 8);
        for code in 1..=8u16 {
            assert_eq!(Orientation::from_exif(code).unwrap().to_exif(), code);
        }
    }

    #[test]
    fn cfa_pattern_shifts_with_the_origin() {
        let p = CfaPattern::rggb();
        assert_eq!(p.color_at(0, 0), CfaColor::Red);
        assert_eq!(p.color_at(1, 1), CfaColor::Blue);
        assert_eq!(p.color_at(2, 3), CfaColor::Green);
        let s = p.shifted(1, 0);
        assert_eq!(s.color_at(0, 0), CfaColor::Green);
        assert_eq!(s.color_at(0, 1), CfaColor::Red);
        let s = p.shifted(1, 1);
        assert_eq!(s.color_at(0, 0), CfaColor::Blue);
    }

    #[test]
    fn a_pattern_prints_as_a_person_would_name_it() {
        assert_eq!(CfaPattern::rggb().to_string(), "2x2 RGGB");
        assert_eq!(
            CfaPattern::rggb().shifted(1, 1).to_string(),
            "2x2 BGGR",
            "the colors come out in order"
        );
        assert_eq!(CfaPattern::xtrans().to_string(), "6x6 (X-Trans)");
        // Anything a 3x3 matrix does not model is a question mark; the
        // backend's own code stays in the Debug.
        let odd = CfaPattern::new(
            2,
            2,
            vec![
                CfaColor::Red,
                CfaColor::Green,
                CfaColor::Blue,
                CfaColor::Other(3),
            ],
        )
        .unwrap();
        assert_eq!(odd.to_string(), "2x2 RGB?");
    }

    #[test]
    fn level_pattern_indexes_by_cell_then_channel() {
        let l = LevelPattern::new(2, 2, 1, vec![10.0, 11.0, 12.0, 13.0]).unwrap();
        assert_eq!(l.at(0, 1, 0), 11.0);
        assert_eq!(l.at(3, 2, 0), 12.0);
        assert_eq!(l.shifted(1, 1).at(0, 0, 0), 13.0);
        let u = LevelPattern::uniform(7.0, 3);
        assert_eq!(u.at(9, 9, 2), 7.0);
        assert!(LevelPattern::new(2, 2, 1, vec![0.0; 3]).is_err());
    }

    /// A 200x200 frame with the given samples, black 100, white 1000, and a
    /// crop that leaves out a 10-sample border.
    fn frame_with(samples: Vec<u16>) -> RawFrame {
        RawFrame {
            make: "Test".into(),
            model: "Cam".into(),
            other_names: Vec::new(),
            width: 200,
            height: 200,
            channels: 1,
            layout: SensorLayout::Cfa(CfaPattern::rggb()),
            samples: Samples::U16(samples),
            levels: Levels {
                black: LevelPattern::uniform(100.0, 1),
                white: LevelPattern::uniform(1000.0, 1),
                black_deltas: None,
                saturation: None,
            },
            as_shot_coefficients: None,
            calibrations: Vec::new(),
            crop: Some(Rect {
                x: 10,
                y: 10,
                width: 180,
                height: 180,
            }),
            orientation: Orientation::Normal,
            shot: Shot::default(),
            dng: DngTags::default(),
        }
    }

    #[test]
    fn white_check_counts_samples_above_the_level_inside_the_crop() {
        // Everything at the declared level: clipped there, nothing above.
        let clipped = frame_with(vec![1000; 200 * 200]).white_check();
        assert_eq!(clipped.declared, 1000.0);
        assert_eq!(clipped.brightest, 1000.0);
        assert_eq!(clipped.above, 0);
        assert_eq!(clipped.total, 180 * 180);
        assert_eq!(clipped.fraction_above(), 0.0);

        // Three samples above it.
        let mut samples = vec![500u16; 200 * 200];
        for i in [50 * 200 + 50, 60 * 200 + 120, 150 * 200 + 30] {
            samples[i] = 1200;
        }
        let hot = frame_with(samples).white_check();
        assert_eq!(hot.above, 3);
        assert_eq!(hot.brightest, 1200.0);

        // The same samples outside the crop are ignored.
        let mut border = vec![500u16; 200 * 200];
        for row in border.chunks_mut(200).take(10) {
            row.fill(1300);
        }
        let ignored = frame_with(border).white_check();
        assert_eq!(ignored.above, 0);
        assert_eq!(ignored.brightest, 500.0);
    }

    /// The 3:2 frame of a 4:3 area, as an Olympus body writes it.
    fn three_two(orientation: Orientation) -> CameraFrame {
        CameraFrame {
            area: Rect {
                x: 8,
                y: 8,
                width: 5184,
                height: 3888,
            },
            frame: Rect {
                x: 8,
                y: 224,
                width: 5184,
                height: 3456,
            },
            orientation,
        }
    }

    fn near(a: [f32; 4], b: [f32; 4]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6)
    }

    /// The frame as fractions of the area, and on the picture each tag
    /// turns it to: a band across a landscape picture, down a portrait
    /// one, the way `develop::orient` moves its pixels.
    #[test]
    fn a_camera_frame_turns_with_the_picture() {
        let (top, height) = (216.0 / 3888.0, 3456.0 / 3888.0);
        let band = [0.0, top, 1.0, height];
        let down = [top, 0.0, height, 1.0];
        let f = three_two(Orientation::Normal);
        assert!(near(f.fractions(), band));
        for o in [
            Orientation::Normal,
            Orientation::FlipHorizontal,
            Orientation::Rotate180,
            Orientation::FlipVertical,
        ] {
            assert!(near(f.oriented(o), band), "{o:?}");
        }
        for o in [
            Orientation::Transpose,
            Orientation::Rotate90,
            Orientation::Transverse,
            Orientation::Rotate270,
        ] {
            assert!(near(f.oriented(o), down), "{o:?}");
        }
        // A frame off the center lands where `orient` puts its pixels:
        // a pixel at the top left, under a clockwise turn, at the top
        // right.
        let corner = CameraFrame {
            frame: Rect {
                x: 8,
                y: 8,
                width: 2592,
                height: 1944,
            },
            ..f
        };
        assert!(near(
            corner.oriented(Orientation::Rotate90),
            [0.5, 0.0, 0.5, 0.5]
        ));
        assert!(near(
            corner.oriented(Orientation::Rotate270),
            [0.0, 0.5, 0.5, 0.5]
        ));
        // The camera's preview is shown as the tag turns it.
        assert!(near(three_two(Orientation::Rotate270).shown(), down));
    }

    /// The index's text reads back the fact it was written from, and
    /// text that is not one reads as none.
    #[test]
    fn a_camera_frame_reads_back_from_its_text() {
        let f = three_two(Orientation::Rotate90);
        assert_eq!(f.to_text(), "8 8 5184 3888 8 224 5184 3456 6");
        assert_eq!(CameraFrame::from_text(&f.to_text()), Some(f));
        for bad in [
            "",
            "8 8 5184 3888 8 224 5184 3456",
            "8 8 0 3888 8 224 5184 3456 1",
            "a b c d e f g h i",
            "8 8 5184 3888 8 224 5184 3456 9",
        ] {
            assert_eq!(CameraFrame::from_text(bad), None, "{bad:?}");
        }
    }

    /// The camera's picture cut to the frame: a 3:2 band of a 4:3
    /// picture, its rows the band's, on whole pixels.
    #[test]
    fn the_camera_picture_is_cut_to_the_frame() {
        let (w, h) = (40u32, 30u32);
        let rgb: Vec<u8> = (0..h)
            .flat_map(|y| (0..w).flat_map(move |x| [x as u8, y as u8, 7]))
            .collect();
        let (cw, ch, cut) = three_two(Orientation::Normal).cut_shown(w, h, &rgb, 3);
        assert_eq!((cw, ch), (40, 26));
        assert_eq!(cut.len(), (cw * ch * 3) as usize);
        // Rows 2 to 27 of 30: the band's edges, 1.67 and 28.33, on
        // the nearest rows.
        assert_eq!(&cut[..3], &[0, 2, 7]);
        assert_eq!(&cut[cut.len() - 3..], &[39, 27, 7]);
        let (pw, ph, _) = three_two(Orientation::Rotate90).cut_shown(h, w, &rgb, 3);
        assert_eq!((pw, ph), (26, 40), "on end");
        // A picture the camera cut already (its JPEG beside the raw, or
        // a cut preview) is not cut again: 3:2, landscape and on end.
        let shot: Vec<u8> = vec![7; 45 * 30 * 3];
        let (sw, sh, same) = three_two(Orientation::Normal).cut_shown(45, 30, &shot, 3);
        assert_eq!((sw, sh, same.len()), (45, 30, shot.len()));
        let (sw, sh, _) = three_two(Orientation::Rotate90).cut_shown(30, 45, &shot, 3);
        assert_eq!((sw, sh), (30, 45));
        // Within a hundredth is the sensor's shape: a copy rounded to
        // whole pixels is still cut.
        assert!(three_two(Orientation::Normal).shows_whole_area(176, 133));
        // Taken where the decoder develops the note's area, or will not
        // say; refused where it says another size.
        let f = three_two(Orientation::Normal);
        assert!(f.develops_at(Some((5184, 3888))) && f.develops_at(None));
        assert!(!f.develops_at(Some((10368, 7776))));
        assert!(!three_two(Orientation::Normal).shows_whole_area(176, 117));
    }
}
