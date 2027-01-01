//! Lightroom's Transform, its Upright and its sliders, onto our
//! perspective.
//!
//! Lightroom keeps what its Upright solved, not only how it was asked:
//! beside the mode in `PerspectiveUpright` (1 Auto, 2 Full, 3 Level,
//! 4 Vertical, 5 Guided) there is `UprightTransform_<mode>`, nine
//! numbers, the rows of a homography. It takes a point of the file, in
//! shares of its width and height in the file's own way up, to the
//! same shares of the corrected picture: sent through it, the guides a
//! Guided Upright was drawn with (`UprightFourSegments_N`, two ends in
//! the same shares) come out level and plumb to the last digit the
//! catalog writes. The crop's shares are of that corrected picture.
//!
//! Ours is a turn, two tilts, a stretch and a shear about the plane's
//! center ([`greycard_edit::geometry`]), with the crop for where and
//! how large: eight numbers, as many as a homography has. So the matrix
//! is not kept but read off: where a rectangle of Lightroom's corrected
//! picture lies on the file is a homography of that rectangle, and one
//! turn, one pair of tilts, one stretch, one shear and one rectangle of
//! our plane make the same ([`fit`]). A transform that mirrors the
//! picture is none of ours, and one past where a slider of ours stops
//! is not carried.
//!
//! The Transform sliders (`PerspectiveVertical` and the rest) are
//! applied over the Upright, and Lightroom keeps no matrix for them.
//! Theirs is made here ([`Sliders::matrix`]) by the law measured from
//! Lightroom's own exports of a chart whose every pixel says where it
//! came from, and the one transform of the two is read off as an
//! Upright alone is. The sliders stretch the picture as they tilt it,
//! which is our stretch: a strong tilt wants more of it than the slider
//! has, and is not carried.

use std::collections::BTreeMap;

/// A homography's rows.
pub type Matrix = [[f64; 3]; 3];

/// The Transform sliders and where each rests.
pub(crate) const SLIDERS: [(&str, f64); 7] = [
    ("PerspectiveVertical", 0.0),
    ("PerspectiveHorizontal", 0.0),
    ("PerspectiveRotate", 0.0),
    ("PerspectiveAspect", 0.0),
    ("PerspectiveScale", 100.0),
    ("PerspectiveX", 0.0),
    ("PerspectiveY", 0.0),
];

/// Whether `name`, a key the mapper has no place for, is one a carried
/// Transform carries: the Upright's or a slider's.
pub fn is_transform_key(name: &str) -> bool {
    name == "PerspectiveUpright" || SLIDERS.iter().any(|(key, _)| *key == name)
}

/// The farthest a point of ours may land from Lightroom's, as a share
/// of the rectangle's longer side, for the transform to be carried. The
/// eight numbers are read off, not fitted, so this is the arithmetic's
/// slack and no measure of likeness: the transforms of the catalogs we
/// hold come back to the floats' last digits.
pub const MAX_MISS: f64 = 1e-6;

/// The Transform a frame's settings hold: its Upright, its sliders, or
/// the one over the other.
#[derive(Debug, Clone, PartialEq)]
pub enum Transform {
    /// None, or one that moves nothing.
    None,
    /// The transform: the file's shares to the corrected picture's.
    Matrix(Matrix),
    /// One that cannot be carried, and why.
    Not(String),
}

/// What became of Lightroom's Transform.
#[derive(Debug, Clone, PartialEq)]
pub enum Transformed {
    /// The settings hold none.
    None,
    /// Carried: the turn, the tilts, the stretch and the shear set.
    Carried,
    /// Not carried, and why.
    Not(String),
}

fn finite(text: &str) -> Option<f64> {
    text.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Nine finite numbers between commas, as rows.
fn matrix_of(text: &str) -> Option<Matrix> {
    let mut m = [[0.0; 3]; 3];
    let mut parts = text.split(',');
    for row in &mut m {
        for v in row.iter_mut() {
            *v = finite(parts.next()?)?;
        }
    }
    parts.next().is_none().then_some(m)
}

fn determinant(m: &Matrix) -> f64 {
    m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
}

/// The matrix undoing `m`, none when it flattens the plane.
pub(crate) fn inverse(m: &Matrix) -> Option<Matrix> {
    let det = determinant(m);
    let scale = m.iter().flatten().fold(0.0f64, |a, v| a.max(v.abs()));
    if !det.is_finite() || det.abs() <= 1e-12 * scale.powi(3) {
        return None;
    }
    let c = |a: usize, b: usize, c: usize, d: usize| (m[a][b] * m[c][d] - m[a][d] * m[c][b]) / det;
    Some([
        [c(1, 1, 2, 2), c(0, 2, 2, 1), c(0, 1, 1, 2)],
        [c(1, 2, 2, 0), c(0, 0, 2, 2), c(0, 2, 1, 0)],
        [c(1, 0, 2, 1), c(0, 1, 2, 0), c(0, 0, 1, 1)],
    ])
}

/// Where `m` takes a point, none when it takes it to the horizon or
/// past it.
pub(crate) fn through(m: &Matrix, (x, y): (f64, f64)) -> Option<(f64, f64)> {
    let d = m[2][0] * x + m[2][1] * y + m[2][2];
    (d > 1e-9).then(|| {
        (
            (m[0][0] * x + m[0][1] * y + m[0][2]) / d,
            (m[1][0] * x + m[1][1] * y + m[1][2]) / d,
        )
    })
}

impl Transform {
    /// The Upright the settings hold, the sliders apart: the transform
    /// of the mode in force. A mode with no transform beside it
    /// (settings synced from another frame that Lightroom has not
    /// solved for this one) or one that does not read cannot be
    /// carried.
    pub(crate) fn upright(words: &BTreeMap<String, String>) -> Transform {
        let unread = || Transform::Not("its Upright does not read".into());
        let Some(mode) = words.get("PerspectiveUpright") else {
            return Transform::None;
        };
        let Some(mode) = finite(mode) else {
            return unread();
        };
        if mode == 0.0 {
            return Transform::None;
        }
        if mode.fract() != 0.0 || !(1.0..=5.0).contains(&mode) {
            return unread();
        }
        let Some(text) = words.get(&format!("UprightTransform_{}", mode as u8)) else {
            return Transform::Not("Lightroom kept no transform for its Upright".into());
        };
        let Some(m) = matrix_of(text).filter(|m| inverse(m).is_some() && m[2][2] > 0.0) else {
            return unread();
        };
        let m = m.map(|row| row.map(|v| v / m[2][2]));
        if is_identity(&m) {
            return Transform::None;
        }
        Transform::Matrix(m)
    }

    /// The whole Transform the settings hold, for a file Lightroom has
    /// at `size` before any turn and at `focal35` millimeters as 35 mm
    /// film would have it ([`focal_for`]): the Upright, and the sliders
    /// over it. Sliders that do not read, or set over an Upright that
    /// cannot be carried, are not carried either: the crop sits over
    /// both. Nor is a tilt with no focal length to go by: what
    /// Lightroom takes then has been measured only for a picture that
    /// says none at all, and is not guessed for the rest.
    pub fn of(
        words: &BTreeMap<String, String>,
        size: (f64, f64),
        focal35: Option<f64>,
    ) -> Transform {
        const UNREAD: &str = "its Transform sliders do not read";
        const NO_FOCAL: &str = "Lightroom kept no 35 mm focal length for its tilt";
        let upright = Self::upright(words);
        let sliders = match Sliders::of(words) {
            Ok(Some(sliders)) => sliders,
            Ok(None) => return upright,
            Err(Unread) => return Transform::Not(UNREAD.into()),
        };
        let focal35 = focal35.filter(|f| f.is_finite() && *f > 0.0);
        if sliders.tilted() && focal35.is_none() {
            return Transform::Not(NO_FOCAL.into());
        }
        let Some(over) = sliders.matrix(size, focal35) else {
            return Transform::Not(UNREAD.into());
        };
        let m = match upright {
            Transform::Not(why) => return Transform::Not(why),
            Transform::None => over,
            Transform::Matrix(under) => product(&over, &under),
        };
        if inverse(&m).is_none() || m[2][2].is_nan() || m[2][2] <= 0.0 {
            return Transform::Not(UNREAD.into());
        }
        let m = m.map(|row| row.map(|v| v / m[2][2]));
        if is_identity(&m) {
            return Transform::None;
        }
        Transform::Matrix(m)
    }
}

/// Whether `m`, its last number one, moves nothing.
fn is_identity(m: &Matrix) -> bool {
    (0..3).all(|i| (0..3).all(|j| (m[i][j] - f64::from(u8::from(i == j))).abs() < 1e-9))
}

/// `a` after `b`.
pub(crate) fn product(a: &Matrix, b: &Matrix) -> Matrix {
    let mut m = [[0.0; 3]; 3];
    for (i, row) in m.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    m
}

/// The focal length Lightroom's tilt falls back on, millimeters as
/// 35 mm film would have it: for a file with no focal length at all,
/// or the lens's alone and nothing to scale it by.
const FALLBACK_FOCAL35: f64 = 35.0;

/// The focal length the tilt sliders go by for a file, as 35 mm film
/// would have it, from the XMP packet Lightroom keeps for it (the
/// catalog's or a sidecar's). As measured on charts and raws, the
/// first of:
///
/// - the 35 mm one the packet says (`exif:FocalLengthIn35mmFilm`);
/// - the lens's scaled by the sensor's size, when the packet has the
///   focal-plane resolution ([`sensor_scaled`]). Lightroom does so for
///   a TIFF; for a raw it has a table of sensors, which this came
///   within 2.5% of on the Canon bodies measured;
/// - [`FALLBACK_FOCAL35`] when the packet says no focal length, or one
///   of 0, and for the lens's alone in a file that is no `raw`.
///
/// None, and the tilt not carried, where Lightroom scales by what is
/// not here: a raw with the lens's alone, whose sensor is in
/// Lightroom's table, and a focal-plane resolution in no known unit or
/// without the pixels it is of.
pub fn focal_for(xmp: &str, raw: bool) -> Option<f64> {
    if let Some(film) = number_in(xmp, "exif:FocalLengthIn35mmFilm").filter(|f| *f > 0.0) {
        return Some(film);
    }
    let Some(lens) = number_in(xmp, "exif:FocalLength").filter(|f| *f > 0.0) else {
        return Some(FALLBACK_FOCAL35);
    };
    if number_in(xmp, "exif:FocalPlaneXResolution").is_some() {
        return sensor_scaled(xmp, lens);
    }
    (!raw).then_some(FALLBACK_FOCAL35)
}

/// The lens's focal length `lens` as 35 mm film would have it, scaled
/// by the sensor's diagonal against film's: the sensor's size is the
/// picture's pixels (`exif:PixelXDimension`, else `tiff:ImageWidth`, and
/// the same down) over the focal-plane resolution, in its unit (inches
/// unless it says centimeters or millimeters). The diagonal, not the
/// width: a 23.6 by 15.6 mm chart came out at 76.4 for 50 mm, which the
/// width (76.3) and the height (76.9) miss.
fn sensor_scaled(xmp: &str, lens: f64) -> Option<f64> {
    let positive = |key| number_in(xmp, key).filter(|v| *v > 0.0);
    let across = positive("exif:PixelXDimension").or_else(|| positive("tiff:ImageWidth"))?;
    let down = positive("exif:PixelYDimension").or_else(|| positive("tiff:ImageLength"))?;
    // EXIF's units: 2 the inch, its default, 3 the centimeter, 4 the
    // millimeter.
    let unit = number_in(xmp, "exif:FocalPlaneResolutionUnit").unwrap_or(2.0);
    let mm = [(2.0, 25.4), (3.0, 10.0), (4.0, 1.0)]
        .into_iter()
        .find_map(|(u, mm)| (u == unit).then_some(mm))?;
    let width = across / positive("exif:FocalPlaneXResolution")? * mm;
    let height = down / positive("exif:FocalPlaneYResolution")? * mm;
    let film = lens * FILM / width.hypot(height);
    (film.is_finite() && film > 0.0).then_some(film)
}

/// 35 mm film's diagonal as the tilt's law has it, millimeters.
const FILM: f64 = 43.2666;

/// The number an XMP packet gives `key`, as an attribute or an element,
/// a whole number or a rational as EXIF keeps one. Only the name
/// itself: `exif:FocalLength` is not `exif:FocalLengthIn35mmFilm`.
fn number_in(xmp: &str, key: &str) -> Option<f64> {
    let mut from = 0;
    while let Some(at) = xmp[from..].find(key) {
        let rest = &xmp[from + at + key.len()..];
        from += at + key.len();
        // An attribute's value between its quotes, or an element's text.
        let text = match rest.strip_prefix("=\"") {
            Some(value) => value.split('"').next(),
            None => rest.strip_prefix('>').and_then(|r| r.split('<').next()),
        };
        let Some(text) = text else { continue };
        let n = match text.trim().split_once('/') {
            Some((n, d)) => finite(n.trim())
                .zip(finite(d.trim()).filter(|d| *d != 0.0))
                .map(|(n, d)| n / d),
            None => finite(text.trim()),
        };
        return n.filter(|n| n.is_finite());
    }
    None
}

/// Transform sliders that do not read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Unread;

/// The Transform sliders as set, each in its own units: Vertical,
/// Horizontal, Aspect and the offsets -100 to 100, Rotate in degrees,
/// Scale in percent.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Sliders {
    vertical: f64,
    horizontal: f64,
    rotate: f64,
    aspect: f64,
    scale: f64,
    x: f64,
    y: f64,
}

impl Sliders {
    /// The sliders the settings hold: none when every one is at its
    /// rest, an error when one does not read or is past where
    /// Lightroom's own stops (and the law was measured).
    fn of(words: &BTreeMap<String, String>) -> Result<Option<Sliders>, Unread> {
        let mut at = SLIDERS.map(|(_, rest)| rest);
        for (v, (key, _)) in at.iter_mut().zip(SLIDERS) {
            if let Some(text) = words.get(key) {
                *v = finite(text).ok_or(Unread)?;
            }
        }
        if at == SLIDERS.map(|(_, rest)| rest) {
            return Ok(None);
        }
        let [vertical, horizontal, rotate, aspect, scale, x, y] = at;
        let within = [vertical, horizontal, aspect, x, y]
            .iter()
            .all(|v| v.abs() <= 100.0)
            && rotate.abs() <= 10.0
            && (50.0..=150.0).contains(&scale);
        within
            .then_some(Some(Sliders {
                vertical,
                horizontal,
                rotate,
                aspect,
                scale,
                x,
                y,
            }))
            .ok_or(Unread)
    }

    /// Whether the Vertical or the Horizontal is set: the two the
    /// focal length is for.
    fn tilted(&self) -> bool {
        self.vertical != 0.0 || self.horizontal != 0.0
    }

    /// The Vertical and the Horizontal as the one tilt they are, for a
    /// file `diagonal` pixels from corner to corner at `focal35`
    /// millimeters: a perspective's row along (Horizontal, Vertical),
    /// no longer past 50 mm than a lens that long would give, and the
    /// picture stretched along that direction as a camera turned about
    /// its center would stretch it.
    fn tilt(&self, diagonal: f64, focal35: f64) -> Matrix {
        let length = self.vertical.hypot(self.horizontal);
        let along = [self.horizontal / length, self.vertical / length];
        // The row's length.
        let k = (60.0 / focal35).min(1.2) / diagonal * length / 100.0;
        let (u, t) = (k * diagonal / 2.0, k * focal35 / FILM * diagonal);
        let stretch = (1.0 + u) * ((1.0 - u).powi(2) + t * t).sqrt() - 1.0;
        [
            [
                1.0 + stretch * along[0] * along[0],
                stretch * along[0] * along[1],
                0.0,
            ],
            [
                stretch * along[0] * along[1],
                1.0 + stretch * along[1] * along[1],
                0.0,
            ],
            [-k * along[0], -k * along[1], 1.0],
        ]
    }

    /// The sliders' transform of a file `size` across and down before
    /// any turn: the picture's pixels about its center to the corrected
    /// picture's about its own. In Lightroom's order: Rotate, the
    /// Vertical and Horizontal as one tilt, Aspect, Scale, and the
    /// offsets last. Every slider acts along the file's own axes,
    /// however it is shown. None for a tilt with no `focal35` to go by.
    fn centered(&self, (w, h): (f64, f64), focal35: Option<f64>) -> Option<Matrix> {
        let diagonal = w.hypot(h);
        let (sin, cos) = self.rotate.to_radians().sin_cos();
        let mut m = [[cos, -sin, 0.0], [sin, cos, 0.0], [0.0, 0.0, 1.0]];
        if self.tilted() {
            m = product(&self.tilt(diagonal, focal35?), &m);
        }
        // Aspect: one axis longer and the other as much shorter.
        let r = (1.0 + self.aspect.abs() / 500.0).sqrt();
        let (ax, ay) = if self.aspect >= 0.0 {
            (1.0 / r, r)
        } else {
            (r, 1.0 / r)
        };
        let scale = self.scale / 100.0;
        // The offsets: a hundred is 0.45 of the diagonal over the
        // shorter side, as a share of the width across and of the
        // height up.
        let share = 0.45 * diagonal / w.min(h) / 100.0;
        let last = [
            [scale * ax, 0.0, share * w * self.x],
            [0.0, scale * ay, -share * h * self.y],
            [0.0, 0.0, 1.0],
        ];
        Some(product(&last, &m))
    }

    /// The sliders' transform as an Upright's is kept: the file's
    /// shares, in its own way up, to the corrected picture's. None for
    /// a file with no size, or a tilt with no `focal35` to go by.
    fn matrix(&self, size: (f64, f64), focal35: Option<f64>) -> Option<Matrix> {
        let (w, h) = size;
        let sized = w.is_finite() && h.is_finite() && w >= 1.0 && h >= 1.0;
        if !sized {
            return None;
        }
        let focal35 = focal35.filter(|f| f.is_finite() && *f > 0.0);
        let to = [[w, 0.0, -w / 2.0], [0.0, h, -h / 2.0], [0.0, 0.0, 1.0]];
        let back = [[1.0 / w, 0.0, 0.5], [0.0, 1.0 / h, 0.5], [0.0, 0.0, 1.0]];
        let m = product(&back, &product(&self.centered(size, focal35)?, &to));
        (m[2][2] > 0.0 && m.iter().flatten().all(|v| v.is_finite()))
            .then(|| m.map(|row| row.map(|v| v / m[2][2])))
    }
}

/// A turn, two tilts, a stretch, a shear, and a rectangle of our plane
/// read off a transform.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Fit {
    /// The fine turn, degrees, as [`greycard_edit::geometry::Geometry`]
    /// takes it.
    pub angle: f64,
    /// The tilts' row, per plane pixel: the perspective's
    /// ([`greycard_edit::geometry::Geometry::perspective`]) with the
    /// stretch and the shear taken back off it.
    pub row: [f64; 2],
    /// The stretch, percent, as the geometry takes it: positive the
    /// picture wider, negative taller.
    pub stretch: f64,
    /// The shear, degrees, as the geometry takes it.
    pub shear: f64,
    /// The rectangle's center from the plane's, plane pixels.
    pub center: (f64, f64),
    /// The rectangle's size over the size asked for.
    pub scale: f64,
    /// The farthest a point of the rectangle lands from where it was
    /// asked to, source pixels: the arithmetic's slack.
    pub miss: f64,
}

/// The solution of `a x = b`, none when `a` is singular.
fn solve<const N: usize>(mut a: [[f64; N]; N], mut b: [f64; N]) -> Option<[f64; N]> {
    for i in 0..N {
        let p = (i..N).max_by(|&x, &y| a[x][i].abs().total_cmp(&a[y][i].abs()))?;
        let pivot = a[p][i].abs();
        if pivot.is_nan() || pivot <= 1e-300 {
            return None;
        }
        a.swap(i, p);
        b.swap(i, p);
        for r in 0..N {
            if r != i {
                let f = a[r][i] / a[i][i];
                let row = a[i];
                for (v, p) in a[r].iter_mut().zip(row).skip(i) {
                    *v -= f * p;
                }
                b[r] -= f * b[i];
            }
        }
    }
    let mut x = [0.0; N];
    for i in 0..N {
        x[i] = b[i] / a[i][i];
    }
    x.iter().all(|v| v.is_finite()).then_some(x)
}

/// Points a side of the grid the read is checked over.
const GRID: usize = 9;

/// Our plane's map for a rectangle of the plane, the quarter turns
/// apart.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Map {
    /// The fine turn, radians.
    turn: f64,
    /// The stretch and the shear, the plane's symmetric matrix: one of
    /// its diagonal at one and the other under it.
    skew: [[f64; 2]; 2],
    /// The perspective's row
    /// ([`greycard_edit::geometry::Geometry::perspective`]), which is
    /// `skew` times the tilts' own.
    row: [f64; 2],
    /// The rectangle's center from the plane's.
    center: (f64, f64),
    /// The rectangle's size over the size asked for.
    scale: f64,
}

/// Our plane's map, as [`greycard_edit::geometry::Geometry::to_source`]
/// has it, for a rectangle of the plane: `q` is a point of the
/// rectangle about its center at a scale of one, and what comes back
/// the source point about the source's center, none beyond the horizon.
fn model(map: &Map, quarter: &[[f64; 2]; 2], q: (f64, f64)) -> Option<(f64, f64)> {
    let d = [
        map.center.0 + map.scale * q.0,
        map.center.1 + map.scale * q.1,
    ];
    let den = 1.0 + map.row[0] * d[0] + map.row[1] * d[1];
    if den.is_nan() || den <= 1e-6 {
        return None;
    }
    let a = &map.skew;
    let e = [
        (a[0][0] * d[0] + a[0][1] * d[1]) / den,
        (a[1][0] * d[0] + a[1][1] * d[1]) / den,
    ];
    // The fine turn, then the quarter turns.
    let (sin, cos) = map.turn.sin_cos();
    let u = [cos * e[0] - sin * e[1], sin * e[0] + cos * e[1]];
    Some((
        quarter[0][0] * u[0] + quarter[0][1] * u[1],
        quarter[1][0] * u[0] + quarter[1][1] * u[1],
    ))
}

/// Our map through the rectangle's four corners: a homography has
/// eight numbers and so has ours, so there is one, and it is read off.
/// The homography through the corners is
/// `λ [s Q R A, Q R A t; s (A k)ᵀ, 1 + (A k)·t]` for the quarter turns
/// `Q`, the fine turn `R`, the stretch and the shear `A`, the tilts'
/// row `k`, the center `t` and the scale `s`. Its upper block with `Q`
/// and `λ` taken off is `s R A`, a turn times a symmetric matrix, which
/// a matrix that mirrors nothing is in one way only. None for a
/// transform that mirrors the picture or flattens it, and where the
/// rectangle's center lies past the horizon.
fn read(
    half: (f64, f64),
    quarter: &[[f64; 2]; 2],
    target: &impl Fn((f64, f64)) -> Option<(f64, f64)>,
) -> Option<Map> {
    let mut a = [[0.0; 8]; 8];
    let mut b = [0.0; 8];
    let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
    for (i, (sx, sy)) in corners.into_iter().enumerate() {
        let q = (sx * half.0, sy * half.1);
        let x = target(q)?;
        a[2 * i] = [q.0, q.1, 1.0, 0.0, 0.0, 0.0, -x.0 * q.0, -x.0 * q.1];
        a[2 * i + 1] = [0.0, 0.0, 0.0, q.0, q.1, 1.0, -x.1 * q.0, -x.1 * q.1];
        (b[2 * i], b[2 * i + 1]) = (x.0, x.1);
    }
    let g = solve(a, b)?;
    // The upper block undoes the column beside it to `t / s`, and the
    // row under it times that is `1 - λ`.
    let at = solve([[g[0], g[1]], [g[3], g[4]]], [g[2], g[5]])?;
    let lambda = 1.0 - (g[6] * at[0] + g[7] * at[1]);
    if lambda.is_nan() || lambda <= 1e-12 {
        return None;
    }
    // The quarter turns and `λ` taken off the upper block: `s R A`.
    let block = [
        [
            (quarter[0][0] * g[0] + quarter[1][0] * g[3]) / lambda,
            (quarter[0][0] * g[1] + quarter[1][0] * g[4]) / lambda,
        ],
        [
            (quarter[0][1] * g[0] + quarter[1][1] * g[3]) / lambda,
            (quarter[0][1] * g[1] + quarter[1][1] * g[4]) / lambda,
        ],
    ];
    let det = block[0][0] * block[1][1] - block[0][1] * block[1][0];
    if det.is_nan() || det <= 0.0 {
        return None;
    }
    // The turn is the one that leaves the rest symmetric.
    let turn = (block[1][0] - block[0][1]).atan2(block[0][0] + block[1][1]);
    let (sin, cos) = turn.sin_cos();
    let across = cos * block[0][0] + sin * block[1][0];
    let both = cos * block[0][1] + sin * block[1][1];
    let down = cos * block[1][1] - sin * block[0][1];
    // The scale is the longer of the two, the stretch only ever
    // drawing one axis out.
    let scale = across.max(down);
    if scale.is_nan() || scale <= 1e-12 {
        return None;
    }
    let map = Map {
        turn,
        skew: [[across / scale, both / scale], [both / scale, down / scale]],
        row: [g[6] / (lambda * scale), g[7] / (lambda * scale)],
        center: (scale * at[0], scale * at[1]),
        scale,
    };
    let numbers = [
        map.turn,
        map.skew[0][0],
        map.skew[0][1],
        map.skew[1][1],
        map.row[0],
        map.row[1],
        map.center.0,
        map.center.1,
    ];
    numbers.iter().all(|v| v.is_finite()).then_some(map)
}

/// The turn, the tilts, the stretch, the shear and the rectangle of our
/// plane a transform is: `size` is the rectangle's in plane pixels at a
/// scale of one, `quarter` the plane's quarter turns as
/// [`greycard_edit::geometry::Geometry::matrix`] has them with nothing
/// else set, and `target` where a point of the rectangle about its
/// center should land, about the source's center (none beyond the
/// transform's horizon). None when a point of the rectangle has nowhere
/// to land, or the transform mirrors the picture or flattens it. What
/// comes back says how far it misses ([`Fit::miss`]), which for a
/// homography is the arithmetic's slack.
pub(crate) fn fit(
    size: (f64, f64),
    quarter: &[[f64; 2]; 2],
    target: impl Fn((f64, f64)) -> Option<(f64, f64)>,
) -> Option<Fit> {
    if !(size.0 > 0.0 && size.1 > 0.0 && size.0.is_finite() && size.1.is_finite()) {
        return None;
    }
    // In units of the rectangle's half diagonal, so the row, the
    // center and the scale are all of the order of one.
    let unit = size.0.hypot(size.1) / 2.0;
    let half = (size.0 / 2.0 / unit, size.1 / 2.0 / unit);
    let target = |q: (f64, f64)| {
        target((q.0 * unit, q.1 * unit))
            .map(|x| (x.0 / unit, x.1 / unit))
            .filter(|x| x.0.is_finite() && x.1.is_finite())
    };
    let map = read(half, quarter, &target)?;
    // The farthest a point of the rectangle lands from its own.
    let mut far = 0.0f64;
    for i in 0..GRID {
        for j in 0..GRID {
            let at = |n: usize, h: f64| (2.0 * n as f64 / (GRID - 1) as f64 - 1.0) * h;
            let q = (at(j, half.0), at(i, half.1));
            let (x, y) = (target(q)?, model(&map, quarter, q)?);
            far = far.max((y.0 - x.0).hypot(y.1 - x.1));
        }
    }
    // The stretch as the geometry takes it: the axis under one is the
    // one drawn out, across for a wider picture and down for a taller.
    let [[across, both], [_, down]] = map.skew;
    let stretch = if across < down {
        100.0 * (1.0 / across - 1.0)
    } else {
        -100.0 * (1.0 / down - 1.0)
    };
    // The tilts' own row: the stretch and the shear taken back off.
    let row = solve(map.skew, map.row)?;
    let fit = Fit {
        angle: map.turn.to_degrees(),
        row: [row[0] / unit, row[1] / unit],
        stretch,
        shear: both.atan().to_degrees(),
        center: (map.center.0 * unit, map.center.1 * unit),
        scale: map.scale,
        miss: far * unit,
    };
    [
        fit.angle,
        fit.row[0],
        fit.row[1],
        fit.stretch,
        fit.shear,
        fit.center.0,
        fit.center.1,
        fit.scale,
        fit.miss,
    ]
    .iter()
    .all(|v| v.is_finite())
    .then_some(fit)
}

#[cfg(test)]
pub(crate) mod tests {
    use greycard_edit::geometry::Geometry;

    use super::*;

    /// A Guided Upright as the catalog of a Lightroom Classic 15.4
    /// keeps it: the file's size, the transform, and the guides.
    pub(crate) struct Guided {
        pub(crate) size: (f64, f64),
        pub(crate) transform: &'static str,
        pub(crate) guides: &'static [&'static str],
    }

    /// Three frames of one catalog: four guides on a frame held on its
    /// side, four on one held upside down, and three (two level, one
    /// plumb) on one held level.
    pub(crate) const GUIDED: [Guided; 3] = [
        Guided {
            size: (6240.0, 4160.0),
            transform: "1.278213412,-0.038873476,0.002241090,0.192976620,1.112272693,\
                        -0.120191829,0.258915962,-0.017334936,1.000000000",
            guides: &[
                "0.622489224,0.231455422,0.175499691,0.285676117",
                "0.657273707,0.781444099,0.072133621,0.779842780",
                "0.355913802,0.720175212,0.335908080,-0.014990644",
                "0.636337582,0.802095869,0.620708482,0.165713143",
            ],
        },
        Guided {
            size: (7728.0, 5152.0),
            transform: "0.982027449,-0.006066586,-0.001837159,-0.011802760,0.985133847,\
                        0.000019972,-0.021299288,-0.015043209,1.000000000",
            guides: &[
                "0.671257468,0.885005388,0.322229722,0.887494612",
                "0.674205107,0.138739224,0.321996352,0.135522629",
                "0.321503910,0.878543721,0.320519834,0.146881955",
                "0.672202706,0.869665521,0.675147322,0.142306085",
            ],
        },
        Guided {
            size: (7728.0, 5152.0),
            transform: "1.014072745,-0.000302389,-0.012829590,0.016872306,1.042421163,\
                        -0.019494966,-0.032868802,0.023569617,1.000000000",
            guides: &[
                "0.086160099,0.231109914,0.813735064,0.214148707",
                "0.843757181,0.230339440,0.852951947,0.695199353",
                "0.837867274,0.738191792,0.025592462,0.771695704",
            ],
        },
    ];

    /// A guide's two ends.
    pub(crate) fn ends(guide: &str) -> [(f64, f64); 2] {
        let v: Vec<f64> = guide.split(',').map(|n| n.parse().unwrap()).collect();
        [(v[0], v[1]), (v[2], v[3])]
    }

    /// How far a line between two points is from level or plumb,
    /// degrees.
    pub(crate) fn off_axis(a: (f64, f64), b: (f64, f64)) -> f64 {
        let t = (b.1 - a.1).atan2(b.0 - a.0).to_degrees().rem_euclid(90.0);
        t.min(90.0 - t)
    }

    fn words(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn the_mode_in_force_picks_its_transform() {
        let t = GUIDED[1].transform;
        // No mode, or none in force: no Upright.
        assert_eq!(Transform::upright(&words(&[])), Transform::None);
        assert_eq!(
            Transform::upright(&words(&[
                ("PerspectiveUpright", "0"),
                ("UprightTransform_5", t)
            ])),
            Transform::None
        );
        // Guided, with its transform beside it.
        let Transform::Matrix(m) = Transform::upright(&words(&[
            ("PerspectiveUpright", "5"),
            ("UprightTransform_5", t),
            ("PerspectiveScale", "100"),
            ("PerspectiveVertical", "0"),
        ])) else {
            panic!("no matrix");
        };
        assert_eq!(m[0][0], 0.982027449);
        assert_eq!(m[2], [-0.021299288, -0.015043209, 1.0]);
        // Auto, with every mode's kept: its own is taken, and one that
        // moves nothing is no Upright.
        let same = "1.000000000,0.000000000,0.000000000,0.000000000,1.000000000,\
                    0.000000000,0.000000000,0.000000000,1.000000000";
        let all = [
            ("UprightTransform_0", same),
            ("UprightTransform_1", GUIDED[2].transform),
            ("UprightTransform_5", same),
        ];
        let with = |mode: &'static str| {
            let mut w = words(&all);
            w.insert("PerspectiveUpright".into(), mode.into());
            Transform::upright(&w)
        };
        assert!(matches!(with("1"), Transform::Matrix(m) if m[0][0] == 1.014072745));
        assert_eq!(with("5"), Transform::None);
        // A mode Lightroom has not solved for this frame.
        assert_eq!(
            with("4"),
            Transform::Not("Lightroom kept no transform for its Upright".into())
        );
    }

    #[test]
    fn a_transform_that_does_not_read_is_not_carried() {
        let unread = Transform::Not("its Upright does not read".into());
        for (mode, transform) in [
            ("5", "1,0,0,0,1,0,0,0"),
            ("5", "1,0,0,0,1,0,0,0,1,0"),
            ("5", "1,0,0,0,nan,0,0,0,1"),
            ("5", "1,0,0,0,inf,0,0,0,1"),
            ("5", "1,0,0,0,wide,0,0,0,1"),
            ("5", ""),
            // One that flattens the plane, and one that turns it over.
            ("5", "1,2,0,2,4,0,0,0,1"),
            ("5", "0,0,0,0,0,0,0,0,0"),
            ("5", "1,0,0,0,1,0,0,0,-1"),
            ("wide", "1,0,0.1,0,1,0,0,0,1"),
            ("2.5", "1,0,0.1,0,1,0,0,0,1"),
            ("-1", "1,0,0.1,0,1,0,0,0,1"),
            // A mode past Guided, which Lightroom has none of.
            ("6", "1,0,0.1,0,1,0,0,0,1"),
            ("nan", "1,0,0.1,0,1,0,0,0,1"),
        ] {
            let mut w = words(&[("PerspectiveUpright", mode)]);
            for n in 0..6 {
                w.insert(format!("UprightTransform_{n}"), transform.into());
            }
            assert_eq!(Transform::upright(&w), unread, "{mode}: {transform}");
        }
    }

    #[test]
    fn the_sliders_read_at_their_rest_off_it_and_not_at_all() {
        assert_eq!(Sliders::of(&words(&[])), Ok(None));
        assert_eq!(
            Sliders::of(&words(&[
                ("PerspectiveScale", "100"),
                ("PerspectiveVertical", "0"),
                ("PerspectiveUpright", "5"),
            ])),
            Ok(None)
        );
        let set = Sliders::of(&words(&[
            ("PerspectiveVertical", "16"),
            ("PerspectiveHorizontal", "-56"),
            ("PerspectiveScale", "114"),
        ]));
        assert_eq!(
            set,
            Ok(Some(Sliders {
                vertical: 16.0,
                horizontal: -56.0,
                rotate: 0.0,
                aspect: 0.0,
                scale: 114.0,
                x: 0.0,
                y: 0.0,
            }))
        );
        // No number, or one past where Lightroom's own slider stops.
        for (key, value) in [
            ("PerspectiveVertical", "nan"),
            ("PerspectiveVertical", "101"),
            ("PerspectiveHorizontal", "-140"),
            ("PerspectiveRotate", "11"),
            ("PerspectiveAspect", "wide"),
            ("PerspectiveScale", "0"),
            ("PerspectiveScale", "151"),
            ("PerspectiveX", "inf"),
            ("PerspectiveY", ""),
        ] {
            let w = words(&[(key, value)]);
            assert_eq!(Sliders::of(&w), Err(Unread), "{key} = {value}");
            assert_eq!(
                Transform::of(&w, (6000.0, 4000.0), None),
                Transform::Not("its Transform sliders do not read".into()),
                "{key} = {value}"
            );
        }
    }

    /// Lightroom's export of a chart under the sliders `set`, measured:
    /// the chart's size, the focal length its EXIF gave, and the
    /// transform solved from every pixel of the export, which says
    /// where on the chart it came from (to a fifth of a pixel).
    struct Measured {
        size: (f64, f64),
        focal35: Option<f64>,
        set: &'static [(&'static str, f64)],
        matrix: Matrix,
    }

    /// Exports of Lightroom Classic 16.0.1: each slider alone, all
    /// seven together twice, a square chart, one stored tall, and a
    /// short, a long and a very long lens.
    const MEASURED: &[Measured] = &[
        Measured {
            size: (1800.0, 1200.0),
            focal35: None,
            set: &[("Vertical", 40.0)],
            matrix: [
                [0.8824643, -0.1175149, 0.0587504],
                [-0.0001086, 0.8164559, 0.0330574],
                [-0.0000742, -0.2349757, 1.0000000],
            ],
        },
        Measured {
            size: (1800.0, 1200.0),
            focal35: None,
            set: &[("Horizontal", -60.0)],
            matrix: [
                [2.1075051, -0.0000385, -0.3400050],
                [0.4273790, 1.4275761, -0.2137319],
                [0.8549938, 0.0000079, 1.0000000],
            ],
        },
        Measured {
            size: (1800.0, 1200.0),
            focal35: None,
            set: &[("Rotate", 5.0)],
            matrix: [
                [0.9961453, -0.0581492, 0.0309622],
                [0.1306158, 0.9961790, -0.0634323],
                [-0.0000853, -0.0000155, 1.0000000],
            ],
        },
        Measured {
            size: (1800.0, 1200.0),
            focal35: None,
            set: &[("Aspect", 50.0)],
            matrix: [
                [0.9534037, -0.0000550, 0.0232824],
                [-0.0001188, 1.0487684, -0.0243635],
                [-0.0000810, -0.0000369, 1.0000000],
            ],
        },
        Measured {
            size: (1800.0, 1200.0),
            focal35: None,
            set: &[("Aspect", -50.0)],
            matrix: [
                [1.0487168, -0.0000560, -0.0243813],
                [-0.0001304, 0.9534235, 0.0233106],
                [-0.0001064, -0.0000304, 1.0000000],
            ],
        },
        Measured {
            size: (1800.0, 1200.0),
            focal35: None,
            set: &[("Scale", 125.0)],
            matrix: [
                [1.2499658, -0.0000415, -0.1249908],
                [-0.0001017, 1.2499944, -0.1249703],
                [-0.0000626, -0.0000081, 1.0000000],
            ],
        },
        Measured {
            size: (1800.0, 1200.0),
            focal35: None,
            set: &[("X", 50.0), ("Y", -50.0)],
            matrix: [
                [0.9997076, -0.0002728, 0.4057172],
                [-0.0002453, 0.9995960, 0.4056029],
                [-0.0002218, -0.0003116, 1.0000000],
            ],
        },
        Measured {
            size: (1800.0, 1200.0),
            focal35: None,
            set: &[
                ("Vertical", 30.0),
                ("Horizontal", -20.0),
                ("Rotate", 3.0),
                ("Aspect", 25.0),
                ("Scale", 110.0),
                ("X", 20.0),
                ("Y", -10.0),
            ],
            matrix: [
                [1.1934572, -0.1870948, 0.1515882],
                [0.1617415, 1.0293820, -0.0209997],
                [0.1815818, -0.2041405, 1.0000000],
            ],
        },
        Measured {
            size: (1800.0, 1200.0),
            focal35: None,
            set: &[
                ("Vertical", -45.0),
                ("Horizontal", 35.0),
                ("Rotate", -4.0),
                ("Aspect", -40.0),
                ("Scale", 85.0),
                ("X", -30.0),
                ("Y", 25.0),
            ],
            matrix: [
                [0.8003850, 0.0688010, -0.1898945],
                [-0.2841456, 0.9286092, -0.0388502],
                [-0.3623354, 0.2694203, 1.0000000],
            ],
        },
        Measured {
            size: (1800.0, 1200.0),
            focal35: None,
            set: &[("Vertical", 16.0), ("Horizontal", -56.0), ("Scale", 114.0)],
            matrix: [
                [2.0568062, -0.1111446, -0.3266229],
                [0.2659355, 1.4228052, -0.1981460],
                [0.7225078, -0.1376078, 1.0000000],
            ],
        },
        Measured {
            size: (1400.0, 1400.0),
            focal35: None,
            set: &[("Vertical", 50.0)],
            matrix: [
                [0.8249710, -0.1750242, 0.0875058],
                [-0.0000919, 0.7385780, 0.0432374],
                [-0.0000535, -0.3499954, 1.0000000],
            ],
        },
        Measured {
            size: (1800.0, 1200.0),
            focal35: Some(85.0),
            set: &[("Vertical", 100.0)],
            matrix: [
                [0.8363152, -0.1637785, 0.0818629],
                [-0.0000656, 1.5677024, -0.3656883],
                [0.0000427, -0.3275087, 1.0000000],
            ],
        },
        Measured {
            size: (900.0, 600.0),
            focal35: Some(18.0),
            set: &[("Vertical", 60.0), ("Horizontal", 60.0)],
            matrix: [
                [0.4600419, -0.1379999, 0.1724720],
                [-0.2106192, 0.5266678, 0.1754749],
                [-0.3996280, -0.2663920, 1.0000000],
            ],
        },
        Measured {
            size: (900.0, 600.0),
            focal35: Some(200.0),
            set: &[("Vertical", 60.0), ("Horizontal", 60.0)],
            matrix: [
                [1.1120263, 0.1486558, -0.1858366],
                [0.3677161, 1.1342633, -0.3064747],
                [-0.1332153, -0.0887602, 1.0000000],
            ],
        },
        Measured {
            size: (600.0, 900.0),
            focal35: None,
            set: &[("X", 50.0)],
            matrix: [
                [0.9998155, -0.0001164, 0.4057698],
                [-0.0001264, 0.9998571, 0.0000545],
                [-0.0001501, -0.0000909, 1.0000000],
            ],
        },
        Measured {
            size: (600.0, 900.0),
            focal35: None,
            set: &[("Y", 50.0)],
            matrix: [
                [1.0000147, -0.0000856, 0.0000171],
                [-0.0000243, 0.9999618, -0.4056168],
                [0.0000330, -0.0000851, 1.0000000],
            ],
        },
        Measured {
            size: (600.0, 900.0),
            focal35: None,
            set: &[("Vertical", 50.0)],
            matrix: [
                [0.8002223, -0.1997614, 0.0998848],
                [-0.0000932, 0.6864185, 0.0569493],
                [-0.0000570, -0.3994922, 1.0000000],
            ],
        },
    ];

    #[test]
    fn the_sliders_matrix_is_the_one_lightroom_exports_by() {
        for case in MEASURED {
            let w: BTreeMap<String, String> = case
                .set
                .iter()
                .map(|(k, v)| (format!("Perspective{k}"), v.to_string()))
                .collect();
            // A chart that says no focal length is taken at 35 mm:
            // these are what measured it.
            let focal35 = case.focal35.or(Some(FALLBACK_FOCAL35));
            let Transform::Matrix(m) = Transform::of(&w, case.size, focal35) else {
                panic!("no matrix: {:?}", case.set);
            };
            // Where each sends the picture, in its pixels: within half
            // a pixel over the whole of it.
            for i in 0..5 {
                for j in 0..5 {
                    let at = (0.1 + 0.2 * f64::from(j), 0.1 + 0.2 * f64::from(i));
                    let (ours, theirs) =
                        (through(&m, at).unwrap(), through(&case.matrix, at).unwrap());
                    let off = ((ours.0 - theirs.0) * case.size.0)
                        .hypot((ours.1 - theirs.1) * case.size.1);
                    assert!(off < 0.5, "{:?} at {at:?}: {off} px", case.set);
                }
            }
        }
    }

    #[test]
    fn the_tilt_goes_by_the_focal_length_as_film_has_it() {
        let size = (6000.0, 4000.0);
        let tilt = |focal35| {
            let s = Sliders::of(&words(&[("PerspectiveVertical", "50")]))
                .unwrap()
                .unwrap();
            s.matrix(size, focal35)
        };
        let at = |focal35| tilt(Some(focal35)).unwrap();
        // To 50 mm the row is one, longer lenses' less.
        assert_eq!(at(24.0)[2][1], at(50.0)[2][1]);
        assert!(at(85.0)[2][1].abs() < at(50.0)[2][1].abs());
        assert_ne!(at(24.0)[1][1], at(50.0)[1][1]);
        // With none to go by there is no tilt to make.
        assert_eq!(tilt(None), None);
    }

    #[test]
    fn a_packets_number_reads_as_an_attribute_an_element_or_a_rational() {
        let film = "exif:FocalLengthIn35mmFilm";
        let said = |text: &str| number_in(&format!("<rdf:Description {text}/>"), film);
        assert_eq!(said(r#"exif:FocalLengthIn35mmFilm="41""#), Some(41.0));
        assert_eq!(said(r#"exif:FocalLength="270/10""#), None);
        assert_eq!(said(r#"exif:FocalLengthIn35mmFilm="410/10""#), Some(41.0));
        assert_eq!(said(r#"exif:FocalLengthIn35mmFilm="1/0""#), None);
        assert_eq!(said(r#"exif:FocalLengthIn35mmFilm="long""#), None);
        assert_eq!(
            number_in(
                "<exif:FocalLengthIn35mmFilm>85</exif:FocalLengthIn35mmFilm>",
                film
            ),
            Some(85.0)
        );
        assert_eq!(number_in(film, film), None);
        assert_eq!(
            number_in(
                r#"<x exif:FocalLengthIn35mmFilm="41" exif:FocalLength="27/1"/>"#,
                "exif:FocalLength"
            ),
            Some(27.0)
        );
    }

    /// What Lightroom's tilt was measured to go by: the packets as its
    /// catalog keeps them, and each file's focal length as the tilt of
    /// its exports came out.
    #[test]
    fn the_tilt_goes_by_the_focal_length_lightroom_works_out() {
        let near = |a: Option<f64>, b: f64, within: f64| a.is_some_and(|a| (a - b).abs() <= within);
        // A Fujifilm raw says the 35 mm one.
        let fuji = r#"<x tiff:ImageWidth="7728" tiff:ImageLength="5152" exif:FocalLength="1600/100" exif:FocalLengthIn35mmFilm="24" exif:FocalPlaneXResolution="108260745/32768" exif:FocalPlaneYResolution="108260745/32768" exif:FocalPlaneResolutionUnit="3" exif:PixelXDimension="7728" exif:PixelYDimension="5152"/>"#;
        assert_eq!(focal_for(fuji, true), Some(24.0));
        // A chart with 50 mm and the focal-plane resolution of a 23.6
        // by 15.6 mm sensor came out at 76.4, of 36 by 24 at 50.
        let apsc = r#"<x exif:FocalLength="50/1" exif:FocalPlaneXResolution="57150/59" exif:FocalPlaneYResolution="12700/13" exif:FocalPlaneResolutionUnit="2" exif:PixelXDimension="900" exif:PixelYDimension="600"/>"#;
        assert!(near(focal_for(apsc, false), 76.4, 0.1));
        let full = r#"<x exif:FocalLength="50/1" exif:FocalPlaneXResolution="635" exif:FocalPlaneYResolution="635" exif:FocalPlaneResolutionUnit="2" tiff:ImageWidth="900" tiff:ImageLength="600"/>"#;
        assert!(near(focal_for(full, false), 50.0, 0.1));
        // Canon raws, which say no 35 mm one: Lightroom takes the
        // camera's own sensor, which the focal-plane resolution comes
        // within 2.5% of (a 350D at 160 mm came out at 257, a 5D Mark
        // II at 28 mm at 28, an EOS R at 85 mm at 85).
        let canon = |lens: &str, x: &str, y: &str, unit: &str, across: &str, down: &str| {
            format!(
                r#"<x tiff:Make="Canon" exif:FocalLength="{lens}" exif:FocalPlaneXResolution="{x}" exif:FocalPlaneYResolution="{y}" exif:FocalPlaneResolutionUnit="{unit}" exif:PixelXDimension="{across}" exif:PixelYDimension="{down}"/>"#
            )
        };
        for (packet, lightroom) in [
            (
                canon("160/1", "3456000/874", "2304000/582", "2", "3456", "2304"),
                257.0,
            ),
            (
                canon("28/1", "5616000/1459", "3744000/958", "2", "5616", "3744"),
                28.0,
            ),
            (
                canon(
                    "85/1",
                    "61166933/32768",
                    "61166933/32768",
                    "3",
                    "6720",
                    "4480",
                ),
                85.0,
            ),
        ] {
            assert!(
                near(focal_for(&packet, true), lightroom, 0.025 * lightroom),
                "{packet}"
            );
        }
        // The lens's alone: 35 mm for a TIFF (at 24, 50, 85 and 200,
        // and naming a camera, which Lightroom looks up for no TIFF),
        // and for a raw not guessed: a DNG naming a camera came out at
        // its own, a DNG naming none at 35.
        let lens = r#"<x tiff:Make="Canon" tiff:Model="Canon EOS 80D" exif:FocalLength="50/1"/>"#;
        assert_eq!(
            (focal_for(lens, false), focal_for(lens, true)),
            (Some(FALLBACK_FOCAL35), None)
        );
        // None at all, or 0 for either: 35 mm, TIFF or DNG.
        for none in [
            r#"<x exif:ExposureTime="1/60"/>"#,
            r#"<x exif:FocalLength="0/1"/>"#,
            r#"<x exif:FocalLength="50/1" exif:FocalLengthIn35mmFilm="0"/>"#,
        ] {
            assert_eq!(
                focal_for(none, true).or(focal_for(none, false)),
                Some(FALLBACK_FOCAL35),
                "{none}"
            );
        }
        assert_eq!(
            focal_for(r#"<x exif:FocalLength="0/1"/>"#, true),
            Some(FALLBACK_FOCAL35)
        );
        // A focal-plane resolution in a unit not known, or without the
        // pixels it is of, scales nothing.
        let odd = apsc.replace(r#"Unit="2""#, r#"Unit="9""#);
        let bare = r#"<x exif:FocalLength="50/1" exif:FocalPlaneXResolution="635" exif:FocalPlaneYResolution="635"/>"#;
        for odd in [odd.as_str(), bare] {
            assert_eq!(
                (focal_for(odd, false), focal_for(odd, true)),
                (None, None),
                "{odd}"
            );
        }
    }

    #[test]
    fn a_tilt_with_no_focal_length_is_not_carried() {
        let size = (6000.0, 4000.0);
        // With none to go by a tilt is not carried; the other sliders
        // need none.
        let tilted = words(&[("PerspectiveHorizontal", "10"), ("PerspectiveScale", "120")]);
        assert_eq!(
            Transform::of(&tilted, size, None),
            Transform::Not("Lightroom kept no 35 mm focal length for its tilt".into())
        );
        assert!(matches!(
            Transform::of(&tilted, size, Some(41.0)),
            Transform::Matrix(_)
        ));
        let scaled = words(&[("PerspectiveRotate", "2"), ("PerspectiveScale", "120")]);
        assert!(matches!(
            Transform::of(&scaled, size, None),
            Transform::Matrix(_)
        ));
    }

    #[test]
    fn the_sliders_are_laid_over_the_upright() {
        let base = [
            ("PerspectiveUpright", "5"),
            ("UprightTransform_5", GUIDED[0].transform),
        ];
        let size = GUIDED[0].size;
        let Transform::Matrix(upright) = Transform::upright(&words(&base)) else {
            panic!("no matrix");
        };
        // At their rest the sliders leave the Upright as it is.
        for (key, rest) in SLIDERS {
            let mut w = words(&base);
            w.insert(key.into(), format!("{rest}"));
            assert_eq!(
                Transform::of(&w, size, None),
                Transform::Matrix(upright),
                "{key}"
            );
        }
        // Off it, theirs comes after: a Scale of 120 about the center
        // of the picture the Upright made.
        let mut w = words(&base);
        w.insert("PerspectiveScale".into(), "120".into());
        let Transform::Matrix(both) = Transform::of(&w, size, None) else {
            panic!("no matrix");
        };
        for at in [(0.0, 0.0), (0.3, 0.9), (1.0, 0.5)] {
            let (alone, scaled) = (through(&upright, at).unwrap(), through(&both, at).unwrap());
            assert!(
                (scaled.0 - 0.5 - 1.2 * (alone.0 - 0.5)).abs() < 1e-9,
                "{at:?}"
            );
            assert!(
                (scaled.1 - 0.5 - 1.2 * (alone.1 - 0.5)).abs() < 1e-9,
                "{at:?}"
            );
        }
        // Over an Upright that cannot be carried they cannot either,
        // and the Upright's reason is the one given.
        let mut w = words(&[("PerspectiveUpright", "4"), ("PerspectiveScale", "120")]);
        assert_eq!(
            Transform::of(&w, size, None),
            Transform::Not("Lightroom kept no transform for its Upright".into())
        );
        // With no Upright the sliders are the Transform, and one that
        // moves nothing is none.
        w.remove("PerspectiveUpright");
        assert!(matches!(
            Transform::of(&w, size, None),
            Transform::Matrix(_)
        ));
        assert_eq!(Transform::upright(&w), Transform::None);
    }

    #[test]
    fn a_carried_transform_carries_the_modes_key_and_the_sliders() {
        assert!(is_transform_key("PerspectiveUpright"));
        for (key, _) in SLIDERS {
            assert!(is_transform_key(key), "{key}");
        }
        assert!(!is_transform_key("PerspectiveUprightGuides") && !is_transform_key("crop"));
    }

    #[test]
    fn the_transform_levels_the_guides_it_was_solved_from() {
        // What says the matrix takes the file's shares to the corrected
        // picture's, rows first: Lightroom's own guides, drawn along
        // what should stand level or plumb, do so through it, and
        // through no other reading of the nine numbers.
        for (n, frame) in GUIDED.iter().enumerate() {
            let m = matrix_of(frame.transform).unwrap();
            let mut transposed = m;
            for i in 0..3 {
                for j in 0..3 {
                    transposed[i][j] = m[j][i];
                }
            }
            let back = inverse(&m).unwrap();
            for guide in frame.guides {
                let [a, b] = ends(guide);
                let off = |m: &Matrix| off_axis(through(m, a).unwrap(), through(m, b).unwrap());
                assert!(off(&m) < 1e-4, "{n}: {guide}: {}", off(&m));
                assert!(off_axis(a, b) > 0.05, "{n}: {guide}");
                assert!(off(&back) > 0.05 && off(&transposed) > 0.05, "{n}: {guide}");
            }
        }
    }

    #[test]
    fn the_inverse_undoes_the_matrix() {
        for frame in &GUIDED {
            let m = matrix_of(frame.transform).unwrap();
            let back = inverse(&m).unwrap();
            for p in [(0.0, 0.0), (1.0, 0.0), (0.3, 0.9), (1.0, 1.0)] {
                let q = through(&back, through(&m, p).unwrap()).unwrap();
                assert!((q.0 - p.0).abs() < 1e-12 && (q.1 - p.1).abs() < 1e-12);
            }
        }
        // A point at or past the horizon lands nowhere.
        assert_eq!(
            through(
                &[[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [-2.0, 0.0, 1.0]],
                (0.5, 0.5)
            ),
            None
        );
    }

    /// The stretch and the shear as the geometry has them
    /// (`Geometry::matrix` over the turns), in f64.
    fn skew_of(g: &Geometry) -> [[f64; 2]; 2] {
        let s = f64::from(g.stretch) / 100.0;
        let c = f64::from(g.shear).to_radians().tan();
        let (across, down) = if s >= 0.0 {
            (1.0 / (1.0 + s), 1.0)
        } else {
            (1.0, 1.0 / (1.0 - s))
        };
        [[across, c], [c, down]]
    }

    /// The quarter turns as the geometry has them, the map's numbers
    /// for a geometry and a rectangle of its plane (center from the
    /// plane's and scale), and the tilts' own row.
    fn of_geometry(
        g: &Geometry,
        (w, h): (f32, f32),
        center: (f64, f64),
        scale: f64,
    ) -> ([[f64; 2]; 2], Map, [f64; 2]) {
        let quarters = Geometry {
            turns: g.turns,
            ..Geometry::default()
        };
        let tilted = Geometry {
            stretch: 0.0,
            shear: 0.0,
            ..g.clone()
        };
        let k = tilted.perspective(w, h).map(f64::from);
        let skew = skew_of(g);
        (
            quarters.matrix(w, h).map(|r| r.map(f64::from)),
            Map {
                turn: f64::from(g.angle).to_radians(),
                skew,
                row: [
                    skew[0][0] * k[0] + skew[0][1] * k[1],
                    skew[1][0] * k[0] + skew[1][1] * k[1],
                ],
                center,
                scale,
            },
            k,
        )
    }

    /// Geometries across the sliders' reach, each quarter turn among
    /// them.
    fn geometries() -> Vec<Geometry> {
        let mut out = Vec::new();
        for turns in 0..4u8 {
            for angle in [-44.0f32, -7.5, 0.0, 0.4, 21.0] {
                for (vertical, horizontal) in [
                    (0.0f32, 0.0f32),
                    (12.0, 0.0),
                    (0.0, -9.0),
                    (-30.0, 22.0),
                    (38.0, -38.0),
                ] {
                    for (stretch, shear) in [
                        (0.0f32, 0.0f32),
                        (12.0, 0.0),
                        (-30.0, 0.0),
                        (0.0, 7.0),
                        (48.0, -19.0),
                        (-8.0, 15.0),
                    ] {
                        out.push(Geometry {
                            turns,
                            angle,
                            vertical,
                            horizontal,
                            stretch,
                            shear,
                            ..Geometry::default()
                        });
                    }
                }
            }
        }
        out
    }

    #[test]
    fn the_model_is_the_geometrys_own_map() {
        let (w, h) = (6000.0f32, 4000.0f32);
        for g in geometries() {
            let (pw, ph) = g.plane_size(w, h);
            let (quarter, map, _) = of_geometry(&g, (w, h), (140.0, -90.0), 0.8);
            for q in [
                (-900.0, -600.0),
                (0.0, 0.0),
                (700.0, -350.0),
                (850.0, 610.0),
            ] {
                let plane = (
                    pw / 2.0 + 140.0 + 0.8 * q.0 as f32,
                    ph / 2.0 - 90.0 + 0.8 * q.1 as f32,
                );
                let Some((x, y)) = model(&map, &quarter, q) else {
                    panic!("{g:?} {q:?}: past the horizon");
                };
                let s = g.to_source(plane, w, h);
                let (dx, dy) = (x - f64::from(s.0 - w / 2.0), y - f64::from(s.1 - h / 2.0));
                assert!(dx.hypot(dy) < 0.05, "{g:?} {q:?}: {dx} {dy}");
            }
        }
    }

    #[test]
    fn a_transform_of_our_own_kind_comes_back_as_it_was() {
        let (w, h) = (6000.0f32, 4000.0f32);
        let size = (3300.0, 2100.0);
        for g in geometries() {
            for (center, scale) in [
                ((0.0, 0.0), 1.0),
                ((310.0, -220.0), 0.62),
                ((-150.0, 90.0), 1.3),
            ] {
                let (quarter, map, k) = of_geometry(&g, (w, h), center, scale);
                let Some(fit) = fit(size, &quarter, |q| model(&map, &quarter, q)) else {
                    // A corner of the rectangle past the horizon: no
                    // picture there for either.
                    let corner = (size.0 / 2.0, size.1 / 2.0);
                    assert!(
                        [(1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)]
                            .iter()
                            .any(|s| model(&map, &quarter, (s.0 * corner.0, s.1 * corner.1))
                                .is_none()),
                        "{g:?} {center:?} {scale}"
                    );
                    continue;
                };
                let said = format!("{g:?} {center:?} {scale}: {fit:?}");
                assert!((fit.angle - f64::from(g.angle)).abs() < 1e-6, "{said}");
                assert!((fit.row[0] - k[0]).abs() < 1e-11, "{said}");
                assert!((fit.row[1] - k[1]).abs() < 1e-11, "{said}");
                assert!((fit.stretch - f64::from(g.stretch)).abs() < 1e-6, "{said}");
                assert!((fit.shear - f64::from(g.shear)).abs() < 1e-6, "{said}");
                assert!((fit.center.0 - center.0).abs() < 1e-5, "{said}");
                assert!((fit.center.1 - center.1).abs() < 1e-5, "{said}");
                assert!((fit.scale - scale).abs() < 1e-9, "{said}");
                assert!(fit.miss < 1e-6, "{said}");
            }
        }
    }

    #[test]
    fn a_stretch_and_a_shear_come_back_as_themselves() {
        let quarter = [[1.0, 0.0], [0.0, 1.0]];
        let level = |fit: &Fit| {
            fit.angle.abs() < 1e-9
                && fit.row[0].abs() < 1e-12
                && fit.row[1].abs() < 1e-12
                && fit.center.0.abs() < 1e-9
                && fit.center.1.abs() < 1e-9
                && fit.miss < 1e-9
        };
        // The source's points two percent farther apart across than the
        // plane's: the plane shows the picture that much narrower, and
        // the frame is the one drawn out to take it, a stretch of two
        // percent the tall way at a scale of 1.02.
        let fit = fit((3000.0, 2000.0), &quarter, |q| Some((q.0 * 1.02, q.1))).unwrap();
        assert!(level(&fit), "{fit:?}");
        assert!((fit.stretch + 2.0).abs() < 1e-9, "{fit:?}");
        assert!(fit.shear.abs() < 1e-9, "{fit:?}");
        assert!((fit.scale - 1.02).abs() < 1e-12, "{fit:?}");
        // The other way about it is the wide way, at a scale of one.
        let fit = super::fit((3000.0, 2000.0), &quarter, |q| Some((q.0 / 1.02, q.1))).unwrap();
        assert!(level(&fit), "{fit:?}");
        assert!((fit.stretch - 2.0).abs() < 1e-9, "{fit:?}");
        assert!((fit.scale - 1.0).abs() < 1e-12, "{fit:?}");
        // Each axis leaning toward the other by a tenth is a shear of
        // that slope, and no turn.
        let lean = |q: (f64, f64)| Some((q.0 + 0.1 * q.1, 0.1 * q.0 + q.1));
        let fit = super::fit((3000.0, 2000.0), &quarter, lean).unwrap();
        assert!(level(&fit), "{fit:?}");
        assert!(fit.stretch.abs() < 1e-9, "{fit:?}");
        assert!(
            (fit.shear - 0.1f64.atan().to_degrees()).abs() < 1e-9,
            "{fit:?}"
        );
        // One axis alone leaning is a turn and a shear and a stretch
        // together, and still the same map.
        let slant = |q: (f64, f64)| Some((q.0 + 0.1 * q.1, q.1));
        let fit = super::fit((3000.0, 2000.0), &quarter, slant).unwrap();
        assert!(fit.angle.abs() > 1.0 && fit.shear.abs() > 1.0, "{fit:?}");
        assert!(fit.miss < 1e-9, "{fit:?}");
    }

    #[test]
    fn a_fit_with_nowhere_to_land_is_none() {
        let quarter = [[1.0, 0.0], [0.0, 1.0]];
        assert_eq!(fit((0.0, 100.0), &quarter, Some), None);
        assert_eq!(fit((f64::NAN, 100.0), &quarter, Some), None);
        assert_eq!(fit((100.0, 100.0), &quarter, |_| None), None);
        assert_eq!(
            fit((100.0, 100.0), &quarter, |_| Some((f64::NAN, 0.0))),
            None
        );
        // Every point to one place: no rectangle of ours is a point.
        assert_eq!(fit((100.0, 100.0), &quarter, |_| Some((3.0, 4.0))), None);
        // The picture mirrored, which no turn undoes.
        assert_eq!(fit((100.0, 100.0), &quarter, |q| Some((-q.0, q.1))), None);
        assert_eq!(fit((100.0, 100.0), &quarter, |q| Some((q.1, q.0))), None);
    }
}
