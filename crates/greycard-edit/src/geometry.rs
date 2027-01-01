//! Orientation, straighten, perspective and crop: the picture turned
//! by quarters, mirrored, turned about its center by a fine angle,
//! its keystone taken out, an anamorphic lens's squeeze undone, and a
//! rectangle of that leveled plane shown. Crop positions are fractions
//! of the plane's width and
//! height so an edit fits any size of the same frame.

use serde::{Deserialize, Serialize};

/// A rectangle of the leveled plane, fractions of the source's size.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Crop {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Crop {
    /// A crop of fractions `[x, y, w, h]`, as the camera's frame is
    /// given (`greycard_core::raw::CameraFrame::oriented`).
    pub fn of(f: [f32; 4]) -> Self {
        Crop {
            x: f[0],
            y: f[1],
            w: f[2],
            h: f[3],
        }
    }
}

/// A crop as written, each side possibly null (a NaN serialized).
#[derive(Deserialize)]
struct CropAsWritten {
    x: Option<f32>,
    y: Option<f32>,
    w: Option<f32>,
    h: Option<f32>,
}

/// `Geometry::crop` read: a crop whose every side is a finite number,
/// else none.
pub(crate) fn crop_or_none<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<Crop>, D::Error> {
    let written = Option::<CropAsWritten>::deserialize(d)?;
    Ok(written.and_then(|c| match (c.x, c.y, c.w, c.h) {
        (Some(x), Some(y), Some(w), Some(h)) if [x, y, w, h].iter().all(|v| v.is_finite()) => {
            Some(Crop { x, y, w, h })
        }
        _ => None,
    }))
}

/// The shape a crop keeps.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Aspect {
    #[default]
    Free,
    /// The plane's own, the way up it already is; `portrait` turns it.
    Original,
    /// Width to height, as landscape; `portrait` turns it.
    Ratio { w: f32, h: f32 },
}

impl Aspect {
    /// Width over height for a plane of `w` by `h`, none when free.
    ///
    /// A named ratio is written as landscape and `portrait` turns it,
    /// so the flag is the whole of what says which way up it goes.
    /// The plane's own ratio already says that — a frame shot on end
    /// arrives here as a tall `w` by `h` — so `Original` keeps it and
    /// `portrait` turns that. Standing it up as landscape first and
    /// reading the way up off a flag that starts false is what sent
    /// a portrait frame's "Original" crop straight to landscape.
    pub fn ratio(self, w: f32, h: f32, portrait: bool) -> Option<f32> {
        let upright = match self {
            Aspect::Free => return None,
            Aspect::Original => (w / h).max(1e-3),
            Aspect::Ratio { w, h } => {
                let r = (w / h).max(1e-3);
                if r >= 1.0 { r } else { 1.0 / r }
            }
        };
        Some(if portrait { 1.0 / upright } else { upright })
    }

    /// The aspect a name from the panel's list stands for, with the text
    /// of the custom box for when the name is "Custom". A ratio kept in
    /// the list by its text ("7:3") is named by that text. An unknown
    /// name, or a custom box that will not read, is Free.
    pub fn from_name(name: &str, custom: &str) -> Self {
        match name {
            "Free" => Aspect::Free,
            "Original" => Aspect::Original,
            "Custom" => Self::parse_ratio(custom).unwrap_or(Aspect::Free),
            other => PRESETS
                .iter()
                .find(|(n, _)| *n == other)
                .map(|(_, a)| *a)
                .or_else(|| Self::parse_ratio(other))
                .unwrap_or(Aspect::Free),
        }
    }

    /// The name for this aspect, and the custom box's text when it
    /// needs one: the inverse of [`Aspect::from_name`].
    pub fn name(self) -> (&'static str, Option<String>) {
        match self {
            Aspect::Free => ("Free", None),
            Aspect::Original => ("Original", None),
            Aspect::Ratio { w, h } => {
                let preset = PRESETS.iter().find(|(_, a)| {
                matches!(a, Aspect::Ratio { w: pw, h: ph } if (pw - w).abs() < 1e-4 && (ph - h).abs() < 1e-4)
            });
                match preset {
                    Some((name, _)) => (name, None),
                    None => ("Custom", Some(format!("{w}:{h}"))),
                }
            }
        }
    }

    /// "65:24", "65/24", "65x24", or "2.7" as a ratio; none for text
    /// that will not read, a side at nothing, or one past the floats
    /// ("inf", "1e39"), which would write a sidecar that does not read
    /// back.
    pub fn parse_ratio(text: &str) -> Option<Self> {
        let text = text.trim();
        let (w, h) = match text.split_once([':', '/', 'x', 'X']) {
            Some((a, b)) => (a.trim().parse::<f32>().ok()?, b.trim().parse::<f32>().ok()?),
            None => (text.parse::<f32>().ok()?, 1.0),
        };
        (w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite()).then_some(Aspect::Ratio { w, h })
    }

    /// Whether this is a square ratio, which is the same either way
    /// up and so holds no `portrait` flag.
    pub fn is_square(self) -> bool {
        matches!(self, Aspect::Ratio { w, h } if (w - h).abs() <= 1e-4 * w.max(h))
    }
}

/// The presets the panel offers, by name; "Free", "Original" and a
/// custom ratio besides.
pub const PRESETS: [(&str, Aspect); 8] = [
    ("1:1", Aspect::Ratio { w: 1.0, h: 1.0 }),
    ("3:2", Aspect::Ratio { w: 3.0, h: 2.0 }),
    ("4:3", Aspect::Ratio { w: 4.0, h: 3.0 }),
    ("5:4", Aspect::Ratio { w: 5.0, h: 4.0 }),
    ("7:5", Aspect::Ratio { w: 7.0, h: 5.0 }),
    ("16:9", Aspect::Ratio { w: 16.0, h: 9.0 }),
    ("16:10", Aspect::Ratio { w: 16.0, h: 10.0 }),
    ("65:24", Aspect::Ratio { w: 65.0, h: 24.0 }),
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Geometry {
    /// Quarter turns counter-clockwise on the screen, 0 to 3.
    pub turns: u8,
    /// The source mirrored left to right before it is turned.
    pub flip: bool,
    /// Degrees the picture turns counter-clockwise on the screen, ±45.
    pub angle: f32,
    /// The keystone taken out, as the tilt of the camera in degrees
    /// for a lens whose focal length is the plane's half height (a
    /// vertical field of 90 degrees): positive for a camera that
    /// looked up, whose verticals converge at the top. A wider lens
    /// wants less for the same tilt, a longer one more. ±[`MAX_TILT`].
    pub vertical: f32,
    /// The same about the vertical axis, for the plane's half width:
    /// positive for a camera that looked to the right, whose
    /// horizontals converge there.
    pub horizontal: f32,
    /// The picture stretched along one axis, percent: positive that
    /// much wider, negative that much taller, the other axis as it
    /// was. What a strong tilt stretches out of proportion, this
    /// takes back. ±[`MAX_STRETCH`]. Left out of a state at zero, as
    /// the shear is, so a state from before them reads, writes, and
    /// is keyed as it was.
    #[serde(skip_serializing_if = "unset")]
    pub stretch: f32,
    /// The picture sheared along its diagonals, as the lean of each
    /// axis toward the other in degrees: positive draws it out toward
    /// the top right and the bottom left. ±[`MAX_SHEAR`].
    #[serde(skip_serializing_if = "unset")]
    pub shear: f32,
    /// How much of the keystone the tilts take out, percent: at
    /// [`FULL_STRENGTH`] all of it, at zero none, the lines left
    /// converging as they were shot. The tilts' row is scaled by it,
    /// and two such rows add, so what is left is that share of the
    /// keystone exactly: at 80 a fifth of it. The tilts stay the whole
    /// correction, so a guide or Auto sets them as it always did and
    /// this says how much of it shows; the stretch and the shear are
    /// not scaled. Left out of a state at full, so a state from before
    /// it reads, writes, and is keyed as it was.
    #[serde(skip_serializing_if = "full")]
    pub strength: f32,
    /// The squeeze of an anamorphic lens undone: the source's longer
    /// side ([`Geometry::unsqueeze`]) this many times as long, 1 for
    /// none, up to [`MAX_DESQUEEZE`]. The plane itself is that much
    /// longer, and the crop, the turn, the keystone, the stretch, and
    /// the shear act on the picture desqueezed. Left out of a state at
    /// 1, so a state from before it reads, writes, and is keyed as it
    /// was.
    /// Read held to those bounds ([`squeeze_held`]).
    #[serde(skip_serializing_if = "unsqueezed", deserialize_with = "squeeze_held")]
    pub desqueeze: f32,
    /// The crop, none for the whole frame (the largest that fits, when
    /// turned). Read leniently: a crop with a null or infinite side,
    /// which a build before §585 wrote from a fit into an unknown
    /// frame size, is no crop, rather than a frame that will not open.
    #[serde(deserialize_with = "crop_or_none")]
    pub crop: Option<Crop>,
    #[serde(deserialize_with = "crate::meta::newer_loose")]
    pub aspect: Aspect,
    pub portrait: bool,
    /// The crop may reach past the picture's edge, out to the turned
    /// picture's bounds ([`Geometry::holds`]); what of the frame the
    /// picture does not cover is written black. Off, the crop is held
    /// on the picture, as it always was. Left out of a state while
    /// off, so a state from before it reads, writes, and is keyed as
    /// it was.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub past_edge: bool,
    /// What the picture does not cover of a frame let past its edge is
    /// made up by the learned fill, in place of black. Acts with
    /// [`Geometry::past_edge`] alone ([`Geometry::fills_edge`]) and
    /// stays as it was set while that is off. Left out of a state while
    /// off, as the reach is.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub fill_edge: bool,
    /// The crop was decided at the source's own size
    /// ([`Geometry::decided_at`]) and is taken as it is at every size
    /// the picture is drawn at, never checked again: a check made
    /// again at another size can come out otherwise. For the renderers
    /// alone, never stored, never keyed.
    #[serde(skip)]
    pub decided: bool,
}

/// Whether a stretch or a shear is none.
fn unset(v: &f32) -> bool {
    *v == 0.0
}

/// Whether the perspective's strength is the whole of it.
fn full(v: &f32) -> bool {
    *v == FULL_STRENGTH
}

/// Whether a desqueeze is none.
fn unsqueezed(v: &f32) -> bool {
    *v == 1.0
}

/// A desqueeze as a file says it, held from 1 to [`MAX_DESQUEEZE`]:
/// under it, zero, and negative are none, past it the most. A null is
/// none, rather than a frame that will not open.
fn squeeze_held<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
    let by = Option::<f64>::deserialize(d)?.filter(|v| !v.is_nan());
    Ok((by.unwrap_or(1.0) as f32).clamp(1.0, MAX_DESQUEEZE))
}

impl Default for Geometry {
    fn default() -> Self {
        Self {
            turns: 0,
            flip: false,
            angle: 0.0,
            vertical: 0.0,
            horizontal: 0.0,
            stretch: 0.0,
            shear: 0.0,
            strength: FULL_STRENGTH,
            desqueeze: 1.0,
            crop: None,
            aspect: Aspect::Free,
            portrait: false,
            past_edge: false,
            fill_edge: false,
            decided: false,
        }
    }
}

/// The largest turn allowed, degrees.
pub const MAX_ANGLE: f32 = 45.0;
/// The largest keystone allowed, degrees of tilt: the far edge of the
/// plane shown at nearly six times the near one.
pub const MAX_TILT: f32 = 40.0;
/// The largest stretch allowed, percent: one axis 2.4 times as long.
/// Lightroom's Vertical or Horizontal at its end stretches the picture
/// by up to 131 percent, and the strongest Transform in the Lightroom
/// test catalog by 138.
pub const MAX_STRETCH: f32 = 140.0;
/// The largest shear allowed, degrees.
pub const MAX_SHEAR: f32 = 20.0;
/// The perspective's strength that takes the whole keystone out, and
/// the most allowed, percent.
pub const FULL_STRENGTH: f32 = 100.0;
/// The largest desqueeze allowed: past any lens made for pictures, whose
/// strongest squeeze by two.
pub const MAX_DESQUEEZE: f32 = 3.0;
/// The squeezes the panel offers, as lenses are named by them.
pub const SQUEEZES: [f32; 4] = [1.33, 1.5, 1.8, 2.0];
/// How much taller than wide a source stands before its height is the
/// side a lens squeezed. Not at square: a reduced picture's sides are
/// whole pixels, so a source a pixel off square could stand one way at
/// its own size and the other at a smaller one. No sensor's or film's
/// shape is near this one.
const STANDS: f32 = 1.05;
/// The most shear [`Geometry::auto_perspective`] sets, degrees.
pub const AUTO_SHEAR: f32 = 5.0;
/// The most turn [`Geometry::auto_perspective`] sets, degrees.
pub const AUTO_ANGLE: f32 = 10.0;
/// The angle in degrees some two of four guide lines have between them
/// at the least. At the limits of the turn, the tilts, and the shear
/// together, a facade's own edges keep 29.
const APART: f64 = 20.0;
/// The angle in degrees past which two lines crossing at the center
/// are an upright and a level, and not one line drawn twice.
const CROSSED: f64 = 10.0;
/// How near the horizon a guide's stroke may come, the center being at
/// one and the horizon at zero: both tilts at their limit leave a
/// corner of the picture at a third.
const NEAR_HORIZON: f64 = 0.1;
/// Where a plane point is taken as beyond the horizon: the
/// perspective's divisor is held above this, so the point lands far
/// outside the source rather than nowhere or, worse, mirrored back
/// inside it.
const HORIZON: f32 = 1e-4;
/// The least divisor a point of the source takes to the plane with
/// and still bounds the frame ([`Geometry::bounds`]): a sixteenth,
/// where a point stands sixteen times farther out than it would with
/// no keystone.
pub const BOUNDS_FRONT: f32 = 1.0 / 16.0;
/// The farthest the frame's bounds reach from the plane's center, in
/// the plane's half sides: one keystone at its limit reaches six.
pub const BOUNDS_REACH: f32 = 8.0;
/// The smallest crop, as a fraction of the source's shorter side.
pub const MIN_CROP: f32 = 0.02;

/// What a crop laid on another frame under an angle or a keystone
/// keeps clear of the source's edge, as a fraction of the picture's
/// shorter side ([`Geometry::crop_laid`]): ten times what a fit at its
/// made-up size may overshoot, so it fits at any real size.
const LAID_MARGIN: f32 = 1e-4;

/// The product of two matrices, rows.
fn times(a: &[[f32; 2]; 2], b: &[[f32; 2]; 2]) -> [[f32; 2]; 2] {
    let mut m = [[0.0f32; 2]; 2];
    for i in 0..2 {
        for j in 0..2 {
            m[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j];
        }
    }
    m
}

/// A rectangle of the leveled plane in source pixels: what the
/// viewport shows or the export writes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub origin: (f32, f32),
    pub size: (f32, f32),
}

/// How a picture as shown faces the scene the sensor saw: the sensor's
/// picture mirrored left to right when `mirrored`, then turned
/// `quarters` quarter turns counter-clockwise on the screen. The
/// square's eight symmetries, as the camera's orientation tag and an
/// edit's quarter turns and mirror each make one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Facing {
    pub quarters: u8,
    pub mirrored: bool,
}

impl Facing {
    /// An edit's: its mirror, then its quarter turns ([`Geometry::matrix`]
    /// mirrors the source before it turns it).
    pub fn of_edit(g: &Geometry) -> Self {
        Self {
            quarters: g.turns % 4,
            mirrored: g.flip,
        }
    }

    /// A camera's orientation tag as greycard reads one: `mirrored`,
    /// then `clockwise` quarter turns.
    pub fn clockwise(clockwise: u8, mirrored: bool) -> Self {
        Self {
            quarters: (4 - clockwise % 4) % 4,
            mirrored,
        }
    }

    /// A camera's orientation tag (with the frame's own turn on it,
    /// `Orientation::turned`): each tag is a quarter turn or three
    /// clockwise after an optional mirror.
    pub fn of_orientation(o: greycard_core::raw::Orientation) -> Self {
        use greycard_core::raw::Orientation;
        match o.turns_from(Orientation::Normal) {
            Some(q) => Self::clockwise(q, false),
            None => Self::clockwise(o.turns_from(Orientation::FlipHorizontal).unwrap_or(0), true),
        }
    }

    /// This, then `next` on what it shows.
    pub fn then(self, next: Facing) -> Self {
        // A turn followed by a mirror is the mirror followed by the
        // turn the other way.
        let q = if next.mirrored {
            (4 - self.quarters % 4) % 4
        } else {
            self.quarters % 4
        };
        Self {
            quarters: (q + next.quarters) % 4,
            mirrored: self.mirrored != next.mirrored,
        }
    }

    /// What undoes this.
    pub fn inverse(self) -> Self {
        if self.mirrored {
            // A mirror then a turn, twice over, is nothing.
            self
        } else {
            Self {
                quarters: (4 - self.quarters % 4) % 4,
                mirrored: false,
            }
        }
    }

    /// What takes a picture facing as `from` does to one facing as
    /// `to`: undo `from`, then do `to`.
    pub fn between(from: Facing, to: Facing) -> Self {
        from.inverse().then(to)
    }
}

/// Where a frame's picture stands, as far as is known, before its
/// edit: the source's width over its height under the frame's own turn,
/// and how that faces the scene (the camera's orientation tag and the
/// frame's turn together). What [`Geometry::crop_laid`] fits a crop
/// by.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Stood {
    pub shape: Option<f32>,
    pub facing: Option<Facing>,
}

/// Whether a camera's frame (fractions of the source) is centered on
/// it, within a thousandth: a quarter turn and a mirror leave it so.
pub fn camera_centered(c: Crop) -> bool {
    let (x, y) = c.center();
    (x - 0.5).abs() < 1e-3 && (y - 0.5).abs() < 1e-3
}

/// [`Geometry::framed_by_camera`] from what the index keeps of an
/// edit: whether it stores no crop, and whether its aspect is a ratio.
pub fn framed_by_camera(uncropped: bool, by_ratio: bool, camera: Option<Crop>) -> bool {
    uncropped && camera.is_some_and(|c| !(by_ratio && camera_centered(c)))
}

impl Geometry {
    /// Whether the geometry leaves a source `w` by `h` as it is: no
    /// turn, mirror, angle, keystone, stretch, shear, desqueeze, or
    /// crop, and no
    /// aspect that fits
    /// a crop of its own ([`Geometry::effective_crop`]) to less than
    /// the whole of it. A ratio over no crop frames the picture as a
    /// crop does, so the size is needed to say: 3:2 over a 4:3 source
    /// cuts it, over a 3:2 one it is the whole frame. So does the
    /// camera's frame over no crop (`camera`, see
    /// [`Geometry::effective_crop`]).
    pub fn is_identity_on(&self, w: f32, h: f32, camera: Option<Crop>) -> bool {
        if self.turns != 0
            || self.flip
            || self.angle != 0.0
            || self.keystoned()
            || self.skewed()
            || self.desqueezed()
            || self.crop.is_some()
        {
            return false;
        }
        if !self.frames_by_aspect() && self.camera_crop(w, h, camera).is_none() {
            return true;
        }
        let f = self.frame(w, h, camera);
        f.size == (w.round().max(1.0), h.round().max(1.0))
            && f.origin.0.abs() < 0.5
            && f.origin.1.abs() < 0.5
    }

    /// Whether the aspect may frame the picture with no crop stored,
    /// as far as that can be said without the size: a ratio, which
    /// [`Geometry::effective_crop`] fits about the center, or Original
    /// turned by the Portrait switch. Free, and Original the way the
    /// frame stands, are the whole plane.
    pub fn frames_by_aspect(&self) -> bool {
        self.crop.is_none()
            && match self.aspect {
                Aspect::Free => false,
                Aspect::Original => self.portrait,
                Aspect::Ratio { .. } => true,
            }
    }

    /// Whether the crop in force came out otherwise at another size
    /// than the source's before [`Geometry::decided_at`] carried it
    /// there: where an edge of the source leans on the plane (an
    /// angle, a keystone, a stretch, or a shear), or an aspect is
    /// fitted over no crop. Elsewhere a crop is checked against the
    /// picture's own sides, the same at every size it is drawn smaller.
    pub fn crop_depends_on_size(&self) -> bool {
        self.leans() || self.frames_by_aspect()
    }

    /// Whether a plane pixel lands between source pixels: the fine
    /// angle, the keystone, the stretch, the shear, and the desqueeze
    /// do that; quarter turns and the mirror land on them.
    pub fn resamples(&self) -> bool {
        self.leans() || self.desqueezed()
    }

    /// Whether the source's edges leave the plane's: the fine angle,
    /// the keystone, the stretch, and the shear move them, and the
    /// desqueeze, which the plane grows with, does not.
    pub fn leans(&self) -> bool {
        self.angle != 0.0 || self.keystoned() || self.skewed()
    }

    /// Whether the desqueeze does anything.
    pub fn desqueezed(&self) -> bool {
        self.desqueeze > 1.0
    }

    /// How many times as long the desqueeze makes the width and the
    /// height of a source `w` by `h`, one of the two always 1. The lens
    /// squeezes along the camera's long side, which is the source's
    /// height on a frame shot on end, so a frame's axis is read from
    /// its shape: a paste onto a frame held the other way, and the
    /// frame's own turn, need nothing said.
    pub fn unsqueeze(&self, w: f32, h: f32) -> (f32, f32) {
        if !self.desqueezed() {
            return (1.0, 1.0);
        }
        let f = self.desqueeze.min(MAX_DESQUEEZE);
        if h > w * STANDS { (1.0, f) } else { (f, 1.0) }
    }

    /// The size of a source `w` by `h` desqueezed, before anything
    /// turns it.
    fn wide(&self, w: f32, h: f32) -> (f32, f32) {
        let (fx, fy) = self.unsqueeze(w, h);
        (w * fx, h * fy)
    }

    /// A guide's stroke on a source `w` by `h`, on the source
    /// desqueezed.
    fn stroke_wide(&self, s: GuideStroke, w: f32, h: f32) -> GuideStroke {
        let (fx, fy) = self.unsqueeze(w, h);
        s.map(|(x, y)| (x * fx, y * fy))
    }

    /// Whether the perspective does anything: a tilt, at a strength
    /// that shows some of it.
    pub fn keystoned(&self) -> bool {
        (self.vertical != 0.0 || self.horizontal != 0.0) && self.strength > 0.0
    }

    /// Whether the stretch or the shear does anything.
    pub fn skewed(&self) -> bool {
        self.stretch != 0.0 || self.shear != 0.0
    }

    /// The stretch and the shear as one matrix, rows: where a point of
    /// the plane about its center stands before the perspective and
    /// the turn take it to the source. The stretched axis reads less
    /// of the source and the other all it did, so a stretch only ever
    /// magnifies; the shear is its tangent off the diagonal. Symmetric,
    /// so the plane turned a quarter or mirrored has one of the same
    /// kind ([`Geometry::turned`], [`Geometry::flipped`]), and a
    /// stretch moves no vanishing point: a line the tilts stood up
    /// stays up.
    fn skew(&self) -> [[f32; 2]; 2] {
        let s = self.stretch.clamp(-MAX_STRETCH, MAX_STRETCH) / 100.0;
        let c = self.shear.clamp(-MAX_SHEAR, MAX_SHEAR).to_radians().tan();
        let (ax, ay) = if s >= 0.0 {
            (1.0 / (1.0 + s), 1.0)
        } else {
            (1.0, 1.0 / (1.0 - s))
        };
        [[ax, c], [c, ay]]
    }

    /// The perspective's row: the divisor for a plane point about
    /// the center is one plus this dotted with the point, in plane
    /// pixels. Tangents of the tilts over the half sides, so the
    /// plane's edges sit at one plus or minus the tangent: the far
    /// edge (the top for a camera that looked up) divides by more
    /// and so reaches less of the source, spreading it out. The tilts
    /// act on the point the stretch and the shear leave
    /// ([`Self::skew`]), so under those the row is theirs taken back
    /// through that matrix.
    pub fn perspective(&self, w: f32, h: f32) -> [f32; 2] {
        let k = self.tilts(w, h);
        if !self.skewed() {
            return k;
        }
        let a = self.skew();
        [
            a[0][0] * k[0] + a[1][0] * k[1],
            a[0][1] * k[0] + a[1][1] * k[1],
        ]
    }

    /// The tilts' own row, for a point the stretch and the shear have
    /// placed, at the strength in force.
    fn tilts(&self, w: f32, h: f32) -> [f32; 2] {
        let k = self.whole_tilts(w, h);
        if self.strength == FULL_STRENGTH {
            return k;
        }
        let s = self.strength.clamp(0.0, FULL_STRENGTH) / FULL_STRENGTH;
        [k[0] * s, k[1] * s]
    }

    /// The tilts' row at full strength: the whole correction they ask
    /// for, which is what a guide solves for.
    fn whole_tilts(&self, w: f32, h: f32) -> [f32; 2] {
        let (pw, ph) = self.plane_size(w, h);
        let kh = self
            .horizontal
            .clamp(-MAX_TILT, MAX_TILT)
            .to_radians()
            .tan();
        let kv = self.vertical.clamp(-MAX_TILT, MAX_TILT).to_radians().tan();
        [kh / (pw / 2.0), -kv / (ph / 2.0)]
    }

    /// The leveled plane's size for a source `w` by `h`: the source's,
    /// desqueezed, or turned on its side by an odd quarter turn.
    pub fn plane_size(&self, w: f32, h: f32) -> (f32, f32) {
        let (w, h) = self.wide(w, h);
        if self.turns % 2 == 1 { (h, w) } else { (w, h) }
    }

    /// The matrix taking a point of the plane, about its center, to
    /// a source `w` by `h` about its center: the stretch and the
    /// shear, the fine turn, the quarter turns (exact), the mirror,
    /// then the desqueeze's axis back to the source's own pixels, last,
    /// since it is the lens's and everything else acts on the picture
    /// it leaves. Rows.
    pub fn matrix(&self, w: f32, h: f32) -> [[f32; 2]; 2] {
        let mut m = self.rigid();
        if self.skewed() {
            m = times(&m, &self.skew());
        }
        if self.desqueezed() {
            let (fx, fy) = self.unsqueeze(w, h);
            m[0] = m[0].map(|v| v / fx);
            m[1] = m[1].map(|v| v / fy);
        }
        m
    }

    /// What undoes [`Self::matrix`]: the turns' transpose, they being
    /// orthogonal, after the stretch and the shear undone, on the
    /// source desqueezed.
    fn unmatrix(&self, w: f32, h: f32) -> [[f32; 2]; 2] {
        let m = self.rigid();
        let mut back = [[m[0][0], m[1][0]], [m[0][1], m[1][1]]];
        if self.desqueezed() {
            let (fx, fy) = self.unsqueeze(w, h);
            back = back.map(|r| [r[0] * fx, r[1] * fy]);
        }
        if !self.skewed() {
            return back;
        }
        let a = self.skew();
        let det = a[0][0] * a[1][1] - a[0][1] * a[1][0];
        let unskew = [
            [a[1][1] / det, -a[0][1] / det],
            [-a[1][0] / det, a[0][0] / det],
        ];
        times(&unskew, &back)
    }

    /// The matrix's turns and mirror alone, which keep every length.
    fn rigid(&self) -> [[f32; 2]; 2] {
        let (s, c) = self.angle.to_radians().sin_cos();
        // The fine turn as `to_source` had it.
        let r = [[c, -s], [s, c]];
        let q: [[f32; 2]; 2] = match self.turns % 4 {
            0 => [[1.0, 0.0], [0.0, 1.0]],
            1 => [[0.0, -1.0], [1.0, 0.0]],
            2 => [[-1.0, 0.0], [0.0, -1.0]],
            _ => [[0.0, 1.0], [-1.0, 0.0]],
        };
        let mut m = times(&q, &r);
        if self.flip {
            m[0] = [-m[0][0], -m[0][1]];
        }
        m
    }

    /// The source point under a point of the leveled plane, both in
    /// pixels with the origin at the top left of each: the perspective
    /// first, about the plane's center, then the matrix. A point
    /// beyond the horizon lands far outside the source.
    pub fn to_source(&self, r: (f32, f32), w: f32, h: f32) -> (f32, f32) {
        let (pw, ph) = self.plane_size(w, h);
        let m = self.matrix(w, h);
        let k = self.perspective(w, h);
        let (dx, dy) = (r.0 - pw / 2.0, r.1 - ph / 2.0);
        let d = (1.0 + k[0] * dx + k[1] * dy).max(HORIZON);
        let (dx, dy) = (dx / d, dy / d);
        (
            w / 2.0 + m[0][0] * dx + m[0][1] * dy,
            h / 2.0 + m[1][0] * dx + m[1][1] * dy,
        )
    }

    /// Whether a point of the leveled plane is on the near side of
    /// the horizon, where it stands for a source point at all.
    pub fn in_front(&self, r: (f32, f32), w: f32, h: f32) -> bool {
        let (pw, ph) = self.plane_size(w, h);
        let k = self.perspective(w, h);
        1.0 + k[0] * (r.0 - pw / 2.0) + k[1] * (r.1 - ph / 2.0) > HORIZON
    }

    /// The stretch of the plane's segment from `from` to `to` that
    /// lies on the source, in front of the horizon: its start and end
    /// as fractions of the segment, or none where no part of it does.
    /// `slack` is how far past the source's edge still counts, in
    /// source pixels.
    ///
    /// Exact, with nothing sampled: a plane point is on the source
    /// where five expressions are not negative (its divisor over the
    /// horizon, and the source point within each of the four edges,
    /// multiplied through by the divisor), each of them linear in the
    /// plane point and so linear along the segment. The source is
    /// convex and the map takes lines to lines, so what is on it is
    /// one piece.
    pub fn on_source(
        &self,
        from: (f32, f32),
        to: (f32, f32),
        w: f32,
        h: f32,
        slack: f32,
    ) -> Option<(f32, f32)> {
        let (pw, ph) = self.plane_size(w, h);
        let m = self.matrix(w, h);
        let k = self.perspective(w, h);
        let sides = |p: (f32, f32)| -> [f64; 5] {
            let (dx, dy) = (f64::from(p.0 - pw / 2.0), f64::from(p.1 - ph / 2.0));
            let d = 1.0 + f64::from(k[0]) * dx + f64::from(k[1]) * dy;
            let ux = f64::from(m[0][0]) * dx + f64::from(m[0][1]) * dy;
            let uy = f64::from(m[1][0]) * dx + f64::from(m[1][1]) * dy;
            let (rx, ry) = (
                f64::from(w) / 2.0 + f64::from(slack),
                f64::from(h) / 2.0 + f64::from(slack),
            );
            [
                d - f64::from(HORIZON),
                ux + rx * d,
                rx * d - ux,
                uy + ry * d,
                ry * d - uy,
            ]
        };
        let (a, b) = (sides(from), sides(to));
        let (mut lo, mut hi) = (0.0f64, 1.0f64);
        for (a, b) in a.into_iter().zip(b) {
            if a < 0.0 && b < 0.0 {
                return None;
            }
            // Where this one crosses zero on the way.
            if a < 0.0 {
                lo = lo.max(a / (a - b));
            } else if b < 0.0 {
                hi = hi.min(a / (a - b));
            }
        }
        (lo <= hi).then_some((lo as f32, hi as f32))
    }

    /// The point of the leveled plane over a source point: the
    /// inverse of `to_source`, the matrix undone, then the
    /// perspective (its inverse has the row negated). A source point
    /// beyond the plane's horizon lands far out in the plane.
    pub fn to_plane(&self, s: (f32, f32), w: f32, h: f32) -> (f32, f32) {
        let (pw, ph) = self.plane_size(w, h);
        let m = self.unmatrix(w, h);
        let k = self.perspective(w, h);
        let (dx, dy) = (s.0 - w / 2.0, s.1 - h / 2.0);
        let (ux, uy) = (m[0][0] * dx + m[0][1] * dy, m[1][0] * dx + m[1][1] * dy);
        let d = (1.0 - k[0] * ux - k[1] * uy).max(HORIZON);
        (pw / 2.0 + ux / d, ph / 2.0 + uy / d)
    }

    /// How [`Self::to_plane`] moves a direction at source point `s`:
    /// its derivative there, rows, plane pixels per source pixel. A
    /// direction measured by mapping a second point instead goes wrong
    /// once that point passes the horizon, where the divisor is held.
    pub fn plane_jacobian(&self, s: (f32, f32), w: f32, h: f32) -> [[f32; 2]; 2] {
        let m = self.unmatrix(w, h);
        let k = self.perspective(w, h);
        let (dx, dy) = (s.0 - w / 2.0, s.1 - h / 2.0);
        let u = [m[0][0] * dx + m[0][1] * dy, m[1][0] * dx + m[1][1] * dy];
        let d = (1.0 - k[0] * u[0] - k[1] * u[1]).max(HORIZON);
        // r = u / d: dr/du = (I d + u kᵀ) / d², then du/ds = M⁻¹.
        let mut a = [[0.0f32; 2]; 2];
        for (i, row) in a.iter_mut().enumerate() {
            for (j, v) in row.iter_mut().enumerate() {
                let id = if i == j { d } else { 0.0 };
                *v = (id + u[i] * k[j]) / (d * d);
            }
        }
        times(&a, &m)
    }

    /// The geometry turned by `quarters` more quarter turns
    /// counter-clockwise on the screen, the crop turning with the
    /// picture and a held aspect swapping its way.
    pub fn turned(&self, quarters: i32) -> Self {
        let mut g = self.clone();
        let q = quarters.rem_euclid(4) as u8;
        g.turns = (self.turns + q) % 4;
        // The keystone turns with the picture: what converged at the
        // top converges on the left after a quarter counter-clockwise,
        // and what converged on the right, at the top.
        let (kh, kv) = (self.horizontal, self.vertical);
        // A negated zero is zero, but it is not what a file should
        // say: a turned edit with no keystone would otherwise differ
        // from a fresh one byte for byte.
        let zeroed = |v: f32| if v == 0.0 { 0.0 } else { v };
        (g.horizontal, g.vertical) = match q {
            0 => (kh, kv),
            1 => (zeroed(-kv), kh),
            2 => (zeroed(-kh), zeroed(-kv)),
            _ => (kv, zeroed(-kh)),
        };
        // So do the stretch and the shear: on its side the wider
        // picture is the taller, and the diagonal it was drawn out
        // along is the other one.
        if q % 2 == 1 {
            g.stretch = zeroed(-self.stretch);
            g.shear = zeroed(-self.shear);
        }
        if let Some(c) = self.crop {
            g.crop = Some(match q {
                0 => c,
                // (x, y) to (y, 1 - x).
                1 => Crop {
                    x: c.y,
                    y: 1.0 - c.x - c.w,
                    w: c.h,
                    h: c.w,
                },
                2 => Crop {
                    x: 1.0 - c.x - c.w,
                    y: 1.0 - c.y - c.h,
                    w: c.w,
                    h: c.h,
                },
                _ => Crop {
                    x: 1.0 - c.y - c.h,
                    y: c.x,
                    w: c.h,
                    h: c.w,
                },
            });
        }
        // A named ratio held across a quarter turn stands the other
        // way up on the screen, and the flag is the only thing that
        // says so. `Original` needs no flip: the plane it is read
        // against turns too, and turning the flag as well would turn
        // it twice.
        // A square stands the same either way, so it is left be.
        if q % 2 == 1 && matches!(self.aspect, Aspect::Ratio { .. }) && !self.aspect.is_square() {
            g.portrait = !self.portrait;
        }
        g
    }

    /// The geometry with `aspect` picked from the panel's list in
    /// place of the one it holds, on a source `w` by `h`, and the
    /// `portrait` flag set the way the pick asks.
    ///
    /// A named ratio is written landscape and the flag turns it, so
    /// the flag alone says which way up it goes. Picked where no
    /// ratio was held (the aspect free or the frame's own, or no
    /// crop to keep the way up of), it takes the plane's own way up:
    /// a 3:2 picked on a frame shot on end is a tall 3:2, where a
    /// flag left false made it wide. One ratio picked over another
    /// leaves the flag as it is, so a tall 3:2 changed to 4:3 is a
    /// tall 4:3, and whatever the flag was turned to by hand stays.
    ///
    /// `Original` reads the flag against the plane's own shape, so
    /// left on from a tall ratio it would turn a tall frame's
    /// "Original" wide; picked, it leaves the crop the frame's way
    /// up, flag off. (The panel's switch shows whether the crop is
    /// tall, so it reads on for that on a tall frame; under
    /// "Original" it is the flag the other way from a tall plane,
    /// mapped there and never stored.) Free reads no flag and leaves
    /// it be. The same aspect picked again, and a source of no size,
    /// change nothing.
    ///
    /// A square is the same either way up, so picking one clears the
    /// flag, and a flag left on a square (saved before the switch was
    /// greyed under it) is read as off when another ratio is picked
    /// over it: the crop comes up wide, as the switch showed it. We
    /// clear it here, at the pick, so it is one step with the aspect
    /// and a sidecar is never rewritten just by being opened.
    ///
    /// On a frame the camera framed (`camera`), the way up is its
    /// frame's: a 3:4 frame of a 4:3 sensor stands a ratio on end.
    pub fn with_aspect(&self, aspect: Aspect, w: f32, h: f32, camera: Option<Crop>) -> Self {
        let mut g = self.clone();
        if aspect == self.aspect {
            return g;
        }
        g.aspect = aspect;
        if self.aspect.is_square() {
            g.portrait = false;
        }
        match aspect {
            Aspect::Ratio { .. } if aspect.is_square() => g.portrait = false,
            Aspect::Ratio { .. }
                if !matches!(self.aspect, Aspect::Ratio { .. }) || self.crop.is_none() =>
            {
                let (pw, ph) = self.own_shape(w, h, camera);
                if pw >= 1.0 && ph >= 1.0 {
                    g.portrait = ph > pw;
                }
            }
            Aspect::Original => g.portrait = false,
            Aspect::Ratio { .. } | Aspect::Free => {}
        }
        g
    }

    /// Width over height of the picture as shown, for a source of
    /// `shape` width over height: desqueezed, and turned on its side by
    /// an odd quarter turn.
    pub fn shown_shape(&self, shape: f32) -> f32 {
        let (fx, fy) = self.unsqueeze(shape, 1.0);
        let shape = shape * fx / fy;
        if self.turns % 2 == 1 {
            1.0 / shape
        } else {
            shape
        }
    }

    /// Whether the crop reads the same in both: its rectangle, the
    /// aspect it keeps and which way up, whether it may pass the
    /// picture's edge and is filled there, and the straighten angle.
    pub fn same_crop(&self, other: &Geometry) -> bool {
        self.crop == other.crop
            && self.aspect == other.aspect
            && self.portrait == other.portrait
            && self.past_edge == other.past_edge
            && self.fill_edge == other.fill_edge
            && self.angle == other.angle
    }

    /// Whether what the picture does not cover of the frame is to be
    /// filled: the frame let past the picture's edge, and the fill on.
    pub fn fills_edge(&self) -> bool {
        self.past_edge && self.fill_edge
    }

    /// `onto` with this geometry's crop laid over it: the rectangle,
    /// the aspect and its way up, whether it may pass the picture's
    /// edge, and the straighten angle. `onto`'s
    /// quarter turns, mirror and keystone stay: they are how that
    /// frame stands and was shot. `at` is where this geometry's frame
    /// stands, `onto_at` where `onto`'s does ([`Stood`]).
    ///
    /// The crop is fractions of the picture as shown, so on a frame
    /// facing the scene as this one does it frames the same part at
    /// any size, as darktable and Lightroom paste it. Onto a frame that
    /// faces it otherwise (the camera held another way, other quarter
    /// turns, a mirror) it is moved by the difference
    /// ([`Facing::between`]) so it keeps the same part of the scene: a
    /// quarter turn turns the rectangle and a held ratio's way up, a
    /// mirror mirrors the rectangle and its angle. Where either frame's
    /// facing is not known, a frame standing the other way (one wider
    /// than high, the other higher than wide) takes a quarter turn, and
    /// a mirror on one edit and not the other a mirror. Then:
    ///
    /// - a held ratio is kept: on a frame of another shape (3:2 onto
    ///   4:3) the crop keeps its center and its share of the picture
    ///   at the ratio, inside the frame;
    /// - a crop that may not stand on the frame ([`Geometry::holds`]: off
    ///   the picture under an angle or a keystone of its own, or, let
    ///   past the edge, out of the bounds) is the largest of its shape
    ///   that may, about its own center,
    ///   moved toward the frame's only as far as it must to stay at
    ///   least [`MIN_CROP`] a side.
    ///
    /// `None` where either frame's shape is not known, so a crop is
    /// never laid as fractions that may disagree with its aspect, and
    /// where no crop of at least [`MIN_CROP`] fits the frame.
    pub fn crop_laid(&self, at: Stood, onto: &Geometry, onto_at: Stood) -> Option<Geometry> {
        let shape = |a: Option<f32>| a.filter(|a| a.is_finite() && *a > 0.0);
        let from_plane = self.shown_shape(shape(at.shape)?);
        let onto_shape = shape(onto_at.shape)?;
        // The source in pixels of a size the fit's tolerances are made
        // for, its shorter side a thousand whatever its shape, so the
        // fit's slack and the margin below stay in proportion to it.
        let (w, h) = if onto_shape >= 1.0 {
            (1000.0 * onto_shape, 1000.0)
        } else {
            (1000.0, 1000.0 / onto_shape)
        };
        let (pw, ph) = onto.plane_size(w, h);
        let onto_plane = pw / ph;
        let moved = match (at.facing, onto_at.facing) {
            (Some(from), Some(to)) => Facing::between(
                from.then(Facing::of_edit(self)),
                to.then(Facing::of_edit(onto)),
            ),
            _ => Facing {
                quarters: if (from_plane - 1.0) * (onto_plane - 1.0) < 0.0 {
                    // Onto a tall frame a quarter one way and onto a
                    // wide one the other, so there and back is home.
                    if onto_plane < 1.0 { 1 } else { 3 }
                } else {
                    0
                },
                mirrored: self.flip != onto.flip,
            },
        };
        let mut laid = Geometry {
            crop: self.crop,
            aspect: self.aspect,
            portrait: self.portrait,
            angle: self.angle,
            ..Geometry::default()
        };
        if moved.mirrored {
            // A mirror leaves a held ratio's way up as it is.
            let portrait = laid.portrait;
            laid = laid.flipped(false);
            laid.portrait = portrait;
        }
        // A held ratio turns its way up; `Original` reads against the
        // frame's own shape, which has turned already.
        let laid = laid.turned(i32::from(moved.quarters));
        let mut g = onto.clone();
        g.crop = laid.crop;
        g.aspect = laid.aspect;
        g.portrait = laid.portrait;
        // The reach goes with the crop: one that ran past the edge
        // frames the same part only where it still may.
        g.past_edge = self.past_edge;
        g.fill_edge = self.fill_edge;
        // A keystone acts on the leveled picture, so another angle under
        // it would turn its axis and lean the verticals it stood up:
        // a frame with one keeps its own angle. So does one with a
        // stretch or a shear, which act on the leveled picture too.
        if !onto.keystoned() && !onto.skewed() {
            g.angle = laid.angle;
        }
        let Some(c) = g.crop else {
            return Some(g);
        };
        let least = MIN_CROP * w.min(h);
        let held = g.aspect.ratio(pw, ph, g.portrait);
        let ratio = held.unwrap_or(c.w * pw / (c.h * ph).max(1e-6));
        let mut fitted = c;
        if held.is_some() && ((c.w * pw) / (c.h * ph) / ratio - 1.0).abs() > 1e-3 {
            // Its share of the picture, at the ratio, about its center.
            let area = (c.w * c.h).clamp(0.0, 1.0) * pw * ph;
            let (mut fw, mut fh) = ((area * ratio).sqrt() / pw, (area / ratio).sqrt() / ph);
            // No side under the least a crop may be, none past the
            // frame.
            let under = (least / (fw * pw)).max(least / (fh * ph));
            if under > 1.0 {
                (fw, fh) = (fw * under, fh * under);
            }
            let over = fw.max(fh);
            if over > 1.0 {
                (fw, fh) = (fw / over, fh / over);
            }
            let (cx, cy) = c.center();
            fitted = Crop {
                x: (cx - fw / 2.0).clamp(0.0, 1.0 - fw),
                y: (cy - fh / 2.0).clamp(0.0, 1.0 - fh),
                w: fw,
                h: fh,
            };
        }
        // Under an angle or a keystone the fit is found to a hair of
        // the edge, and a hair at this made-up size is pixels at a real
        // one, where `effective_crop` would find it off the source and
        // refit it about the frame's center: so here a crop must fit
        // with [`LAID_MARGIN`] of the short side to spare, and one
        // fitted is drawn in by twice that. Unturned, the edges are
        // exact at any size.
        let margin = LAID_MARGIN * pw.min(ph);
        let spared = |c: &Crop| {
            if !g.leans() {
                return g.holds(c, w, h);
            }
            let (mx, my) = (margin / pw, margin / ph);
            let grown = Crop {
                x: c.x - mx,
                y: c.y - my,
                w: c.w + 2.0 * mx,
                h: c.h + 2.0 * my,
            };
            // Let past the edge, the margin is to the bounds, and the
            // center stays the crop's own.
            g.holds(&grown, w, h)
        };
        if !spared(&fitted) {
            // About its own center; where the angle has turned that
            // too near the source's edge to leave a crop at all, the
            // first center on the way to the frame's that does.
            let (cx, cy) = fitted.center();
            fitted = (0..=10)
                .map(|i| {
                    let t = i as f32 / 10.0;
                    let center = (cx + (0.5 - cx) * t, cy + (0.5 - cy) * t);
                    g.largest_holding(center, ratio, w, h)
                })
                .find(|f| f.w * pw >= least && f.h * ph >= least)
                .unwrap_or_else(|| g.largest_holding((0.5, 0.5), ratio, w, h));
            if g.leans() {
                // Drawn in about its center, its shape kept.
                let k = 1.0 - 4.0 * margin / (fitted.w * pw).min(fitted.h * ph).max(1e-6);
                let k = k.max(0.5);
                let (cx, cy) = fitted.center();
                let (fw, fh) = (fitted.w * k, fitted.h * k);
                fitted = Crop {
                    x: cx - fw / 2.0,
                    y: cy - fh / 2.0,
                    w: fw,
                    h: fh,
                };
            }
        }
        // Never under the least a crop may be: grown about its center to
        // it where that still fits with the margin, else no crop is laid
        // at all, as onto a frame of no known shape.
        let short = (fitted.w * pw).min(fitted.h * ph);
        if short < least {
            let k = least / short.max(1e-6) * 1.0001;
            let (cx, cy) = fitted.center();
            let (fw, fh) = (fitted.w * k, fitted.h * k);
            fitted = Crop {
                x: cx - fw / 2.0,
                y: cy - fh / 2.0,
                w: fw,
                h: fh,
            };
            if (fitted.w * pw).min(fitted.h * ph) < least || !spared(&fitted) {
                return None;
            }
        }
        g.crop = Some(fitted);
        Some(g)
    }

    /// The geometry for a source that has itself been turned
    /// `quarters` quarter turns clockwise under it: the frame's own
    /// orientation changed (`Sidecar::turn`), so everything the
    /// geometry says about *where* on the picture it acts has to
    /// turn with the picture, while what it says about which way up
    /// the picture is stays put.
    ///
    /// So the crop, the keystone and a held aspect turn exactly as
    /// [`Geometry::turned`] turns them the other way, and the
    /// quarter turns do not move: the source turned right already
    /// turns the picture right. A mirror is the one exception. It
    /// reverses which way a turn of the source reads on the screen,
    /// so a mirrored edit takes a half turn to keep the screen
    /// turning the way the key asked.
    ///
    /// Masks are not touched. They are in the developed picture's
    /// own units (see [`crate::mask`]), which is where an edit's own
    /// quarter turns leave them too: a turn moves what is under a
    /// mask, it does not carry the mask with it.
    pub fn under_turned_source(&self, quarters: i32) -> Self {
        let mut g = self.turned(-quarters);
        let half = if self.flip && quarters.rem_euclid(2) == 1 {
            2
        } else {
            0
        };
        g.turns = (self.turns + half) % 4;
        g
    }

    /// The quarter turns and the mirror a small picture of the
    /// *unturned* source has to be shown with, for a source this
    /// geometry sits on that carries `turn` quarter turns clockwise
    /// of its own: what the filmstrip, the grid and the culling
    /// loupe need, since all three draw the camera's own picture,
    /// which the turn has not been applied to.
    ///
    /// Folding the turn in rather than turning the picture first is
    /// what makes a turn free in those three: the same matrix the
    /// edit's quarter turns already ride on carries it.
    pub fn shown_turns(&self, turn: u8) -> (u8, bool) {
        let turn = i32::from(turn % 4);
        let q = if self.flip { turn } else { -turn };
        ((i32::from(self.turns) + q).rem_euclid(4) as u8, self.flip)
    }

    /// The geometry mirrored on the screen, left to right, or top to
    /// bottom when `vertical`: the mirror toggles and the turns
    /// reverse, so the picture stays level, and the crop mirrors.
    pub fn flipped(&self, vertical: bool) -> Self {
        let mut g = self.clone();
        g.flip = !self.flip;
        g.angle = -self.angle;
        g.turns = (4 - self.turns + if vertical { 2 } else { 0 }) % 4;
        // A mirror reverses the keystone along its own axis, and
        // swaps the diagonals a shear draws along.
        if vertical {
            g.vertical = -self.vertical;
        } else {
            g.horizontal = -self.horizontal;
        }
        g.shear = -self.shear;
        if let Some(c) = self.crop {
            g.crop = Some(if vertical {
                Crop {
                    y: 1.0 - c.y - c.h,
                    ..c
                }
            } else {
                Crop {
                    x: 1.0 - c.x - c.w,
                    ..c
                }
            });
        }
        g
    }

    /// Whether a rectangle of the leveled plane lies wholly on the
    /// source, and within the frame's bounds ([`Geometry::bounds`]):
    /// where a keystone stretches the source toward the horizon, a
    /// crop out past them could make a frame of billions of pixels.
    pub fn fits(&self, crop: &Crop, w: f32, h: f32) -> bool {
        self.cornered(crop, w, h, true)
    }

    /// [`Geometry::fits`]' test of a rectangle's corners: each in front
    /// of the horizon and within the bounds' reach, and on the source
    /// too when `on_source`.
    fn cornered(&self, crop: &Crop, w: f32, h: f32, on_source: bool) -> bool {
        let inside =
            |p: (f32, f32)| p.0 >= -0.01 && p.1 >= -0.01 && p.0 <= w + 0.01 && p.1 <= h + 0.01;
        let (pw, ph) = self.plane_size(w, h);
        let k = self.perspective(w, h);
        // Within the bounds: no farther out than their reach, and on
        // the near side of their cut, where a source point divides by
        // at least `BOUNDS_FRONT` on its way to the plane, which is a
        // plane point dividing by at most its inverse on the way back.
        let within = |p: (f32, f32)| {
            let (dx, dy) = (p.0 - pw / 2.0, p.1 - ph / 2.0);
            dx.abs() <= BOUNDS_REACH * pw / 2.0
                && dy.abs() <= BOUNDS_REACH * ph / 2.0
                && 1.0 + k[0] * dx + k[1] * dy <= 1.0 / BOUNDS_FRONT
        };
        let (x0, y0) = (crop.x * pw, crop.y * ph);
        let (x1, y1) = ((crop.x + crop.w) * pw, (crop.y + crop.h) * ph);
        // A rectangle's corners bound it through the perspective too,
        // since straight lines stay straight; but only in front of
        // the horizon, past which a corner would come back mirrored.
        // The bounds are convex, so its corners within them hold it.
        [(x0, y0), (x1, y0), (x0, y1), (x1, y1)]
            .into_iter()
            .all(|p| {
                self.in_front(p, w, h)
                    && (!on_source || inside(self.to_source(p, w, h)))
                    && within(p)
            })
    }

    /// Whether a crop may stand: on the source ([`Geometry::fits`]),
    /// or, where the crop may pass the picture's edge
    /// ([`Geometry::past_edge`]), within the turned picture's bounds
    /// ([`Geometry::bounds`]) with its center on the picture, so no
    /// frame is all empty and none reaches past what the crop's
    /// editing shows. Unturned the bounds are the picture, and this is
    /// [`Geometry::fits`].
    ///
    /// The crops that hold about a center on the picture are convex in
    /// their size, and a crop drawn from a point of the picture holds
    /// at no size, which the bisections of [`Geometry::drag_within`]
    /// and [`Geometry::drawn`] lean on.
    pub fn holds(&self, crop: &Crop, w: f32, h: f32) -> bool {
        if self.fits(crop, w, h) {
            return true;
        }
        if !self.past_edge || !self.cornered(crop, w, h, false) {
            return false;
        }
        let (pw, ph) = self.plane_size(w, h);
        let b = self.bounds(w, h);
        let (x0, y0) = (crop.x * pw, crop.y * ph);
        let (x1, y1) = ((crop.x + crop.w) * pw, (crop.y + crop.h) * ph);
        let in_bounds = x0 >= b.origin.0 - 0.01
            && y0 >= b.origin.1 - 0.01
            && x1 <= b.origin.0 + b.size.0 + 0.01
            && y1 <= b.origin.1 + b.size.1 + 0.01;
        let c = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        let s = self.to_source(c, w, h);
        in_bounds && self.in_front(c, w, h) && s.0 >= 0.0 && s.1 >= 0.0 && s.0 <= w && s.1 <= h
    }

    /// A drag of a handle by `dx, dy` (fractions of the plane) kept on
    /// a source `w` by `h`: the whole of it where that fits, else as
    /// much of it as does. The offset is first scaled back until the
    /// crop lands on the source, then whatever is left of each axis is
    /// tried on its own, so a crop pushed into one edge slides along
    /// it rather than stopping dead.
    ///
    /// A move of a crop held on a picture turned, tilted, or sheared
    /// is the exception ([`Self::moved_on_source`]): there the edges
    /// it slides along are not the axes, and the axes one at a time
    /// stop it dead.
    pub fn drag_within(
        &self,
        start: &Crop,
        handle: Handle,
        dx: f32,
        dy: f32,
        ratio: Option<f32>,
        (w, h): (f32, f32),
    ) -> Crop {
        let (pw, ph) = self.plane_size(w, h);
        let at = |ox: f32, oy: f32| start.dragged(handle, ox, oy, ratio, pw, ph);
        // Before the whole of it is taken, so a move that fits whole
        // still stops its margin short of the edges.
        if handle == Handle::Move
            && !self.past_edge
            && self.leans()
            && let Some(moved) = self.moved_on_source(start, dx, dy, w, h)
        {
            return moved;
        }
        let whole = at(dx, dy);
        if self.holds(&whole, w, h) {
            return whole;
        }
        // The largest share of the whole drag that still fits, then
        // the rest of each axis alone from there.
        let share = |from: (f32, f32), to: (f32, f32)| {
            let (mut lo, mut hi) = (0.0f32, 1.0f32);
            for _ in 0..16 {
                let mid = (lo + hi) / 2.0;
                let p = (
                    from.0 + (to.0 - from.0) * mid,
                    from.1 + (to.1 - from.1) * mid,
                );
                if self.holds(&at(p.0, p.1), w, h) {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            (from.0 + (to.0 - from.0) * lo, from.1 + (to.1 - from.1) * lo)
        };
        let mut off = share((0.0, 0.0), (dx, dy));
        off = share(off, (dx, off.1));
        off = share(off, (off.0, dy));
        at(off.0, off.1)
    }

    /// `start` moved by `dx, dy` (fractions of the plane) as near as it
    /// can come to that on the source: the place nearest the one asked
    /// for, its size kept. `None` where `start` does not fit to begin
    /// with, or nothing near that place passes [`Self::fits`]' own
    /// rounding, for [`Self::drag_within`]'s axes to take.
    ///
    /// Turned, tilted, or sheared, the source's edges lean, and a crop
    /// up against two of them may only travel along them: every move
    /// along an axis leaves the source, so the axes tried one at a
    /// time, as a handle is, stop it dead, and a crop near them goes
    /// by fits and starts, the more so the farther the pointer goes. Where the
    /// crop's corners may be is the source on the plane (a convex
    /// quadrilateral, the map taking lines to lines) within the
    /// bounds, each side a half-plane linear in the plane point
    /// (the five [`Self::on_source`] multiplies through, and the
    /// bounds' five), so where the crop itself may be moved is those
    /// half-planes moved in by its corners: a convex polygon, and the
    /// nearest of its points to the place asked for is the move.
    /// Nearest in a convex set never jumps further than the pointer
    /// went, never goes back against it, and slides along an edge
    /// the pointer pushes into. It may come flush with the source's
    /// edges: the crop is decided at the source's size and carried to
    /// every other ([`Self::decided_at`]).
    fn moved_on_source(&self, start: &Crop, dx: f32, dy: f32, w: f32, h: f32) -> Option<Crop> {
        if !self.fits(start, w, h) {
            return None;
        }
        let (pw, ph) = self.plane_size(w, h);
        let m = self.matrix(w, h).map(|r| r.map(f64::from));
        let k = self.perspective(w, h).map(f64::from);
        let (x0, y0) = (
            f64::from(start.x * pw - pw / 2.0),
            f64::from(start.y * ph - ph / 2.0),
        );
        let (x1, y1) = (x0 + f64::from(start.w * pw), y0 + f64::from(start.h * ph));
        let corners = [(x0, y0), (x1, y0), (x0, y1), (x1, y1)];
        // Held on the source, or, on a side `start` is already past
        // by `fits`' rounding, no farther out than it is, measured in
        // source pixels: under a keystone the same multiple of the
        // divisor is a different distance at another depth.
        let (hw, hh) = (f64::from(w) / 2.0, f64::from(h) / 2.0);
        let source = |c: &(f64, f64)| {
            let d = 1.0 + k[0] * c.0 + k[1] * c.1;
            (
                (m[0][0] * c.0 + m[0][1] * c.1) / d,
                (m[1][0] * c.0 + m[1][1] * c.1) / d,
            )
        };
        let reached = |of: &dyn Fn((f64, f64)) -> f64| {
            corners
                .iter()
                .map(|c| of(source(c)))
                .fold(f64::NEG_INFINITY, f64::max)
        };
        let (left, right) = (hw.max(reached(&|u| -u.0)), hw.max(reached(&|u| u.0)));
        let (top, bottom) = (hh.max(reached(&|u| -u.1)), hh.max(reached(&|u| u.1)));
        let reach = (
            f64::from(BOUNDS_REACH * pw / 2.0),
            f64::from(BOUNDS_REACH * ph / 2.0),
        );
        // Each side as `a · p + b >= 0`, for `p` about the plane's
        // center in plane pixels.
        let sides: [([f64; 2], f64); 10] = [
            (k, 1.0 - f64::from(HORIZON)),
            ([m[0][0] + left * k[0], m[0][1] + left * k[1]], left),
            ([right * k[0] - m[0][0], right * k[1] - m[0][1]], right),
            ([m[1][0] + top * k[0], m[1][1] + top * k[1]], top),
            ([bottom * k[0] - m[1][0], bottom * k[1] - m[1][1]], bottom),
            ([1.0, 0.0], reach.0),
            ([-1.0, 0.0], reach.0),
            ([0.0, 1.0], reach.1),
            ([0.0, -1.0], reach.1),
            ([-k[0], -k[1]], 1.0 / f64::from(BOUNDS_FRONT) - 1.0),
        ];
        // Each as `n · t + e >= 0` for the move `t`, `n` of unit length.
        // A side `start` passes only by a rounding error is held where
        // it is rather than taken as one no move can satisfy.
        let held: Vec<([f64; 2], f64)> = sides
            .into_iter()
            .filter_map(|(a, b)| {
                let len = a[0].hypot(a[1]);
                (len > 1e-12).then(|| {
                    let e = corners
                        .iter()
                        .map(|c| a[0] * c.0 + a[1] * c.1 + b)
                        .fold(f64::INFINITY, f64::min);
                    ([a[0] / len, a[1] / len], e.max(0.0) / len)
                })
            })
            .collect();
        let ok = |t: [f64; 2]| {
            held.iter()
                .all(|(n, e)| n[0] * t[0] + n[1] * t[1] + e >= -1e-9)
        };
        let asked = [f64::from(dx * pw), f64::from(dy * ph)];
        // The nearest point of a convex polygon is the point asked, or
        // on one of its sides, or one of its corners.
        let mut near = [0.0, 0.0];
        let mut best = asked[0].hypot(asked[1]);
        let mut take = |t: [f64; 2]| {
            let d = (t[0] - asked[0]).hypot(t[1] - asked[1]);
            if d < best && ok(t) {
                best = d;
                near = t;
            }
        };
        take(asked);
        for (i, (n, e)) in held.iter().enumerate() {
            let s = n[0] * asked[0] + n[1] * asked[1] + e;
            take([asked[0] - s * n[0], asked[1] - s * n[1]]);
            for (o, f) in &held[i + 1..] {
                let det = n[0] * o[1] - n[1] * o[0];
                if det.abs() > 1e-12 {
                    take([(-e * o[1] + f * n[1]) / det, (-f * n[0] + e * o[0]) / det]);
                }
            }
        }
        // A crop already as large as fits, or moved flush with an
        // edge, keeps no more room than it had, and is as large as
        // `fits`' own rounding lets it be: its corners are figured in
        // `f32` about the middle of a picture thousands of pixels
        // across, a few ten-thousandths of a pixel out either way, and
        // the largest fit found is the one they rounded in favor of.
        // Moved, they round otherwise, and the place found can fail by
        // that. A few of the next values `f32` holds either way round
        // them another way; failing that, the crop is drawn in about
        // its middle by a few millionths of its size (a hundred-
        // thousandth under a strong keystone), once, and has the room
        // from then on.
        let (x, y) = (start.x + near[0] as f32 / pw, start.y + near[1] as f32 / ph);
        // A step of the coarser of the two edges' places, so each
        // value tried is one `f32` holds and none repeats.
        let ulp = |a: f32, b: f32| {
            let v = a.abs().max(b.abs());
            v.next_up() - v
        };
        let (sx, sy) = (ulp(x, x + start.w), ulp(y, y + start.h));
        let mut hairs: Vec<(i32, i32)> = (-4..=4)
            .flat_map(|i| (-4..=4).map(move |j| (i, j)))
            .collect();
        hairs.sort_by_key(|&(i, j)| i * i + j * j);
        for (i, j) in hairs {
            let moved = Crop {
                x: x + i as f32 * sx,
                y: y + j as f32 * sy,
                ..*start
            };
            if self.fits(&moved, w, h) {
                return Some(moved);
            }
        }
        let (cx, cy) = (
            start.x + start.w / 2.0 + near[0] as f32 / pw,
            start.y + start.h / 2.0 + near[1] as f32 / ph,
        );
        // Twice as much each time, from a fifth of a millionth: the
        // first that stands is at most twice what was needed.
        (0..=10).find_map(|k| {
            let s = 1.0 - 2e-7 * (1 << k) as f32;
            let (cw, ch) = (start.w * s, start.h * s);
            let moved = Crop {
                x: cx - cw / 2.0,
                y: cy - ch / 2.0,
                w: cw,
                h: ch,
            };
            self.fits(&moved, w, h).then_some(moved)
        })
    }

    /// The nearest point of the turned source to `p` (fractions of the
    /// plane) a fresh crop can actually be drawn from: what a press
    /// has to land on before one can be. `p` back unchanged when it
    /// is on the source already and a crop can be drawn there; `None`
    /// only for an empty source, where nothing is.
    ///
    /// A press can be off the source even inside the plane's own unit
    /// square: turned, the source is a rotated shape inside it, not
    /// the square itself, and a corner of the square can sit in a
    /// wedge the turn cut away.
    ///
    /// Absent a keystone, the plane and the source are the same
    /// distances apart — a quarter turn, a mirror and the fine angle
    /// are all rigid — so clamping in source pixels, where the source
    /// is just its own rectangle, and mapping the clamped point back
    /// through [`Self::to_plane`] is the plane's nearest point too,
    /// not only a point somewhere on the source: nearest is preserved
    /// exactly by a distance-preserving map. A keystone bends that a
    /// little, the source's edges no longer straight lines in the
    /// plane, but the clamp still lands on the source, which is what
    /// a fresh crop needs before it needs to be the nearest. A
    /// stretch or a shear does the same, the two axes no longer
    /// measured alike.
    ///
    /// The nearest point can be a corner of the turned source itself,
    /// where no upright rectangle of even [`MIN_CROP`] fits any way
    /// round — every one pokes out one side or another of a shape
    /// that has already turned away from the axes there. Stepped
    /// straight in from the corner toward the plane's own center
    /// until one does, rather than handed back a point [`Self::drawn`]
    /// can never do anything with.
    pub fn anchored(&self, p: (f32, f32), w: f32, h: f32) -> Option<(f32, f32)> {
        if w <= 0.0 || h <= 0.0 {
            return None;
        }
        let (pw, ph) = self.plane_size(w, h);
        let nearest = |p: (f32, f32)| -> Option<(f32, f32)> {
            let source = self.to_source((p.0 * pw, p.1 * ph), w, h);
            let clamped = (source.0.clamp(0.0, w), source.1.clamp(0.0, h));
            let back = self.to_plane(clamped, w, h);
            let q = (back.0 / pw, back.1 / ph);
            self.fits(
                &Crop {
                    x: q.0,
                    y: q.1,
                    w: 0.0,
                    h: 0.0,
                },
                w,
                h,
            )
            .then_some(q)
        };
        let q = nearest(p)?;
        // A minimum crop drawable from `q` at all, any way round: the
        // same test `drawn` is held to, asked of it directly rather
        // than assumed from `q` being on the source.
        let drawable = |q: (f32, f32)| self.drawn(q, q, None, w, h).is_some();
        if drawable(q) {
            return Some(q);
        }
        let center = (0.5, 0.5);
        if !drawable(center) {
            return None;
        }
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        for _ in 0..24 {
            let mid = (lo + hi) / 2.0;
            let step = (q.0 + (center.0 - q.0) * mid, q.1 + (center.1 - q.1) * mid);
            if drawable(step) {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        Some((q.0 + (center.0 - q.0) * hi, q.1 + (center.1 - q.1) * hi))
    }

    /// A crop drawn from `anchor` to `to` (fractions of the plane, a
    /// press and the pointer since): the rectangle between the two,
    /// no smaller than [`MIN_CROP`], held to `ratio` when given by
    /// growing the shorter side to match. Unlike a handle's drag,
    /// going past the anchor on either axis flips the rectangle to
    /// its far side rather than stopping there: the anchor is a
    /// corner of whichever rectangle comes out, never a wall.
    ///
    /// Too big for the source, an aspect held shrinks both axes
    /// together, straight back toward the anchor, so it stays held
    /// all the way in; free, each axis is its own, the largest share
    /// of the whole reach that still fits and then whatever is left
    /// of each axis alone from there — the same two-step
    /// [`Self::drag_within`] takes — so a free crop pushed past one
    /// edge slides along it rather than shrinking on the other axis
    /// too.
    ///
    /// The anchor itself can already be within [`MIN_CROP`] of an
    /// edge, or on it — [`Self::anchored`] puts a press pulled in
    /// from the letterbox exactly there. The way the pointer reaches
    /// can then have no room at all: the floor pushed out from the
    /// anchor is what does not fit, not the reach shrunk down to it,
    /// and no amount of shrinking helps when the floor itself is the
    /// problem. So a side that will not fit going the pointer's way
    /// is tried the other way instead, at the pointer's own reach
    /// first and shrunk from there if that still does not fit either,
    /// each of the four ways in turn before the next axis flips too.
    /// `None` only when none of the four fits at all — an empty
    /// source, or `MIN_CROP` bigger than it — since a crop `drawn`
    /// cannot itself stand on is worse than none at all.
    pub fn drawn(
        &self,
        anchor: (f32, f32),
        to: (f32, f32),
        ratio: Option<f32>,
        w: f32,
        h: f32,
    ) -> Option<Crop> {
        if w <= 0.0 || h <= 0.0 {
            return None;
        }
        let (pw, ph) = self.plane_size(w, h);
        let (min_w, min_h) = (MIN_CROP * pw.min(ph) / pw, MIN_CROP * pw.min(ph) / ph);
        let sized = |ew: f32, eh: f32| -> (f32, f32) {
            let (ew, eh) = (ew.max(min_w), eh.max(min_h));
            match ratio {
                None => (ew, eh),
                Some(ratio) => {
                    let width_for = |height: f32| height * ph * ratio / pw;
                    let height_for = |width: f32| width * pw / ratio / ph;
                    let by_width = height_for(ew);
                    if by_width >= eh {
                        (ew, by_width)
                    } else {
                        (width_for(eh), eh)
                    }
                }
            }
        };
        // A rectangle at the anchor, `ew` by `eh`, out toward `sx`,
        // `sy` (positive out from the anchor, negative back into it):
        // the sign a plain reach's own is if it is not being flipped.
        let place = |sx: f32, sy: f32, ew: f32, eh: f32| -> Crop {
            let (x0, x1) = if sx >= 0.0 {
                (anchor.0, anchor.0 + ew)
            } else {
                (anchor.0 - ew, anchor.0)
            };
            let (y0, y1) = if sy >= 0.0 {
                (anchor.1, anchor.1 + eh)
            } else {
                (anchor.1 - eh, anchor.1)
            };
            Crop {
                x: x0,
                y: y0,
                w: x1 - x0,
                h: y1 - y0,
            }
        };
        // The whole of a reach `(ex, ey)` (magnitudes) out toward
        // `sx`, `sy`, or, too big, the largest of it that still fits:
        // held to an aspect, both axes shrunk together, straight back
        // toward the anchor; free, each axis its own. `None` when
        // even the floor does not fit that way.
        let attempt = |sx: f32, sy: f32, ex: f32, ey: f32| -> Option<Crop> {
            let build = |ex: f32, ey: f32| -> Crop {
                let (ew, eh) = sized(ex, ey);
                place(sx, sy, ew, eh)
            };
            let whole = build(ex, ey);
            if self.holds(&whole, w, h) {
                return Some(whole);
            }
            let shrunk = match ratio {
                Some(_) => {
                    let (mut lo, mut hi) = (0.0f32, 1.0f32);
                    for _ in 0..24 {
                        let mid = (lo + hi) / 2.0;
                        if self.holds(&build(ex * mid, ey * mid), w, h) {
                            lo = mid;
                        } else {
                            hi = mid;
                        }
                    }
                    build(ex * lo, ey * lo)
                }
                None => {
                    let share = |from: (f32, f32), to: (f32, f32)| {
                        let (mut lo, mut hi) = (0.0f32, 1.0f32);
                        for _ in 0..16 {
                            let mid = (lo + hi) / 2.0;
                            let p = (
                                from.0 + (to.0 - from.0) * mid,
                                from.1 + (to.1 - from.1) * mid,
                            );
                            if self.holds(&build(p.0, p.1), w, h) {
                                lo = mid;
                            } else {
                                hi = mid;
                            }
                        }
                        (from.0 + (to.0 - from.0) * lo, from.1 + (to.1 - from.1) * lo)
                    };
                    let mut off = share((0.0, 0.0), (ex, ey));
                    off = share(off, (ex, off.1));
                    off = share(off, (off.0, ey));
                    build(off.0, off.1)
                }
            };
            self.holds(&shrunk, w, h).then_some(shrunk)
        };
        let (dx, dy) = (to.0 - anchor.0, to.1 - anchor.1);
        let (sx, sy) = (
            if dx >= 0.0 { 1.0f32 } else { -1.0 },
            if dy >= 0.0 { 1.0f32 } else { -1.0 },
        );
        let (ex, ey) = (dx.abs(), dy.abs());
        attempt(sx, sy, ex, ey)
            .or_else(|| attempt(-sx, sy, ex, ey))
            .or_else(|| attempt(sx, -sy, ex, ey))
            .or_else(|| attempt(-sx, -sy, ex, ey))
    }

    /// The largest crop about `center` (fractions) of width over height
    /// `ratio` that lies on the turned source.
    pub fn largest_fit(&self, center: (f32, f32), ratio: f32, w: f32, h: f32) -> Crop {
        // Half sizes in plane pixels for a scale of one: the aspect in
        // pixels, so a ratio holds whatever the source's shape.
        let (pw, ph) = self.plane_size(w, h);
        let (a, b) = (ratio, 1.0);
        let at = |scale: f32| Crop {
            x: center.0 - a * scale / pw,
            y: center.1 - b * scale / ph,
            w: 2.0 * a * scale / pw,
            h: 2.0 * b * scale / ph,
        };
        let (mut lo, mut hi) = (0.0f32, pw.max(ph));
        for _ in 0..48 {
            let mid = (lo + hi) / 2.0;
            if self.fits(&at(mid), w, h) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let mut crop = at(lo);
        if self.angle == 0.0 && self.shear == 0.0 {
            // Unturned, the fit is against the source's own edges:
            // land on them exactly rather than a hair inside or out.
            // A stretch puts them that much past the plane's.
            let a = self.skew();
            let (rx, ry) = (0.5 / a[0][0], 0.5 / a[1][1]);
            let x1 = (crop.x + crop.w).min(0.5 + rx);
            let y1 = (crop.y + crop.h).min(0.5 + ry);
            crop.x = crop.x.max(0.5 - rx);
            crop.y = crop.y.max(0.5 - ry);
            crop.w = x1 - crop.x;
            crop.h = y1 - crop.y;
        }
        crop
    }

    /// The largest crop about `center` of width over height `ratio`
    /// that may stand ([`Geometry::holds`]): [`Geometry::largest_fit`]
    /// where the crop is held on the picture, and out to the bounds
    /// where it may pass the edge. Of no size when `center` is off the
    /// picture.
    pub fn largest_holding(&self, center: (f32, f32), ratio: f32, w: f32, h: f32) -> Crop {
        if !self.past_edge {
            return self.largest_fit(center, ratio, w, h);
        }
        let (pw, ph) = self.plane_size(w, h);
        let at = |scale: f32| Crop {
            x: center.0 - ratio * scale / pw,
            y: center.1 - scale / ph,
            w: 2.0 * ratio * scale / pw,
            h: 2.0 * scale / ph,
        };
        let b = self.bounds(w, h);
        let (mut lo, mut hi) = (0.0f32, b.size.0.max(b.size.1));
        for _ in 0..48 {
            let mid = (lo + hi) / 2.0;
            if self.holds(&at(mid), w, h) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        at(lo)
    }

    /// `crop` drawn in onto the picture: itself where it lies on the
    /// source, else the largest of its shape about its own center that
    /// does, no bigger than it was; about the plane's center where its
    /// own is off the picture. What a crop let past the edge becomes
    /// when it is held on the picture again.
    pub fn drawn_in(&self, crop: &Crop, w: f32, h: f32) -> Crop {
        if self.fits(crop, w, h) {
            return *crop;
        }
        let (pw, ph) = self.plane_size(w, h);
        let ratio = (crop.w * pw) / (crop.h * ph).max(1e-6);
        let mut fitted = self.largest_fit(crop.center(), ratio, w, h);
        if fitted.w < 1e-4 || fitted.h < 1e-4 {
            fitted = self.largest_fit((0.5, 0.5), ratio, w, h);
        }
        let shrink = (crop.w / fitted.w).min(crop.h / fitted.h).min(1.0);
        let (cx, cy) = fitted.center();
        Crop {
            x: cx - fitted.w * shrink / 2.0,
            y: cy - fitted.h * shrink / 2.0,
            w: fitted.w * shrink,
            h: fitted.h * shrink,
        }
    }

    /// What of `crop` lies within the bounds ([`Geometry::bounds`]),
    /// where that may stand ([`Geometry::holds`]). Its shape is the
    /// cut's, not the crop's.
    fn cut_to_bounds(&self, crop: &Crop, w: f32, h: f32) -> Option<Crop> {
        let (pw, ph) = self.plane_size(w, h);
        let b = self.bounds(w, h);
        let x0 = crop.x.max(b.origin.0 / pw);
        let y0 = crop.y.max(b.origin.1 / ph);
        let x1 = (crop.x + crop.w).min((b.origin.0 + b.size.0) / pw);
        let y1 = (crop.y + crop.h).min((b.origin.1 + b.size.1) / ph);
        let cut = Crop {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        };
        (cut.w > 0.0 && cut.h > 0.0 && self.holds(&cut, w, h)).then_some(cut)
    }

    /// The crop in force: the one set, or the largest that fits.
    ///
    /// `camera` is the camera's frame, where the camera framed less
    /// of the picture than the raw keeps (an aspect chosen on the
    /// body): fractions of the source `w` by `h` as the develop makes
    /// it, the camera's tag and the frame's turns on it, before this
    /// geometry. It is the crop of an edit that stores none and whose
    /// aspect frames nothing ([`Geometry::frames_by_aspect`]), a
    /// default and never stored: so a frame shot at 3:2 on a 4:3
    /// sensor shows at 3:2 until a crop is set, and the whole sensor
    /// is a crop set to it. Where the camera framed nothing, `None`.
    ///
    /// Whether a stored crop stands is decided by the size: `holds`
    /// allows a fixed hundredth of a pixel, and a reduced picture,
    /// whole pixels each way, is a shade another shape, so a crop flush
    /// with a leaning edge can stand at one size and be refitted at
    /// another. A renderer drawing at another size than the source's
    /// takes the geometry [`Geometry::decided_at`] the source's, whose
    /// crop is taken here as it is.
    pub fn effective_crop(&self, w: f32, h: f32, camera: Option<Crop>) -> Crop {
        match self.crop {
            Some(c) if self.decided => c,
            Some(c) if self.holds(&c, w, h) => c,
            // One let past the edge that has left the bounds (a slider
            // since, which drew them in): what of it lies in them, so
            // the frame stays where it was put.
            // A held ratio is kept: the largest of it in the cut, about
            // the cut's center, so an export is the shape the edit says.
            Some(c) if self.past_edge && self.cut_to_bounds(&c, w, h).is_some() => {
                let cut = self.cut_to_bounds(&c, w, h).unwrap_or(c);
                let (pw, ph) = self.plane_size(w, h);
                match self.aspect.ratio(pw, ph, self.portrait) {
                    Some(ratio) => at_ratio_within(&cut, ratio, pw, ph),
                    None => cut,
                }
            }
            // A crop of the user's that no longer fits (a turn since):
            // refitted as it always was, the camera's frame no part of
            // it, so the edit's picture and its key stay put.
            Some(_) => {
                let (pw, ph) = self.plane_size(w, h);
                let ratio = self.aspect.ratio(pw, ph, self.portrait).unwrap_or(pw / ph);
                self.largest_fit((0.5, 0.5), ratio, w, h)
            }
            None => {
                if let Some(c) = self.camera_crop(w, h, camera) {
                    return c;
                }
                let (pw, ph) = self.plane_size(w, h);
                let ratio = self.ratio(w, h, camera).unwrap_or(pw / ph);
                // About the camera frame's center; one centered on the
                // picture (as a body's frames are) is the picture's
                // own, exactly, so an aspect over no crop frames as it
                // did before the camera's frame was read.
                let center = match camera.filter(|c| w > 0.0 && h > 0.0 && !camera_centered(*c)) {
                    Some(c) => self.camera_on_plane(c, w, h).center(),
                    None => (0.5, 0.5),
                };
                self.largest_fit(center, ratio, w, h)
            }
        }
    }

    /// Whether the camera's frame `camera` frames this geometry's
    /// picture, so that it moves the picture and the key: no crop
    /// stored, and not a ratio over no crop about a centered frame,
    /// which [`Geometry::effective_crop`] fits exactly as with none.
    pub fn framed_by_camera(&self, camera: Option<Crop>) -> bool {
        framed_by_camera(
            self.crop.is_none(),
            matches!(self.aspect, Aspect::Ratio { .. }),
            camera,
        )
    }

    /// The geometry a picture of a source `w` by `h` is rendered under
    /// at any size: the crop in force there ([`Geometry::effective_crop`]
    /// with `camera`, the camera's frame where no crop is stored) set
    /// as the crop and [`Geometry::decided`], so every size the picture
    /// is drawn at, a reduced develop's, a thumbnail's, the source's
    /// own, cuts the same fractions of the plane, and a renderer that
    /// takes a whole geometry and no camera frame cuts the picture the
    /// source's size cuts. `w` by `h` is the size the crop is made at,
    /// the full develop's. For the renderers alone; never an edit's to
    /// keep, since it would turn the default into a crop the user did
    /// not set. The geometry as it is where it leaves the source whole.
    pub fn decided_at(&self, w: f32, h: f32, camera: Option<Crop>) -> Geometry {
        let mut g = self.clone();
        if w > 0.0 && h > 0.0 && !self.is_identity_on(w, h, camera) {
            g.crop = Some(self.effective_crop(w, h, camera));
            g.decided = true;
        }
        g
    }

    /// The camera's frame (fractions of the source) on the leveled
    /// plane, through the quarter turns, the mirror, and the desqueeze
    /// alone, which are exact.
    fn camera_on_plane(&self, camera: Crop, w: f32, h: f32) -> Crop {
        let plain = Geometry {
            turns: self.turns,
            flip: self.flip,
            desqueeze: self.desqueeze,
            ..Geometry::default()
        };
        let (pw, ph) = self.plane_size(w, h);
        let a = plain.to_plane((camera.x * w, camera.y * h), w, h);
        let b = plain.to_plane(((camera.x + camera.w) * w, (camera.y + camera.h) * h), w, h);
        Crop {
            x: a.0.min(b.0) / pw,
            y: a.1.min(b.1) / ph,
            w: (a.0 - b.0).abs() / pw,
            h: (a.1 - b.1).abs() / ph,
        }
    }

    /// The crop no crop stands for on a frame the camera framed: the
    /// camera's frame on the plane, or, where an angle or a keystone
    /// leaves that off the source, the largest of its shape about its
    /// center, as a crop of that shape is fitted. `None` where a crop
    /// is stored, where the aspect frames the picture, and where the
    /// camera framed nothing.
    fn camera_crop(&self, w: f32, h: f32, camera: Option<Crop>) -> Option<Crop> {
        if self.crop.is_some() || self.frames_by_aspect() || w <= 0.0 || h <= 0.0 {
            return None;
        }
        let c = self.camera_on_plane(camera?, w, h);
        if self.fits(&c, w, h) {
            return Some(c);
        }
        let (pw, ph) = self.plane_size(w, h);
        Some(self.largest_fit(c.center(), c.w * pw / (c.h * ph).max(1e-6), w, h))
    }

    /// The picture's own shape on the plane, in pixels: the camera's
    /// frame's on a frame the camera framed, else the plane's. What
    /// Original holds and what a ratio picked takes its way up from.
    pub fn own_shape(&self, w: f32, h: f32, camera: Option<Crop>) -> (f32, f32) {
        let (pw, ph) = self.plane_size(w, h);
        match camera.filter(|_| w > 0.0 && h > 0.0) {
            Some(c) => {
                let c = self.camera_on_plane(c, w, h);
                (c.w * pw, c.h * ph)
            }
            None => (pw, ph),
        }
    }

    /// Width over height the crop is held to, none when free: the
    /// aspect's, Original the picture's own shape
    /// ([`Geometry::own_shape`]), so on a frame the camera framed at
    /// 3:2 Original is 3:2, and the whole sensor is Free or 4:3 away.
    pub fn ratio(&self, w: f32, h: f32, camera: Option<Crop>) -> Option<f32> {
        let (ow, oh) = self.own_shape(w, h, camera);
        self.aspect.ratio(ow, oh, self.portrait)
    }

    /// What the export writes and the viewport shows: the crop in
    /// source pixels of the leveled plane, `camera` as
    /// [`Geometry::effective_crop`] takes it. Each side is rounded to
    /// the nearest pixel, a half up; a desqueezed frame's half, which
    /// would put its last pixel's center on the picture's very edge,
    /// down.
    pub fn frame(&self, w: f32, h: f32, camera: Option<Crop>) -> Frame {
        let (pw, ph) = self.plane_size(w, h);
        let c = self.effective_crop(w, h, camera);
        if self.desqueezed() {
            return self.desqueezed_frame(&c, w, h);
        }
        Frame {
            origin: (c.x * pw, c.y * ph),
            size: ((c.w * pw).round().max(1.0), (c.h * ph).round().max(1.0)),
        }
    }

    /// [`Geometry::frame`] of the crop `c` on a picture desqueezed.
    /// Where the desqueeze is all that resamples, the side it leaves
    /// alone starts on a whole pixel of the source, as a crop that
    /// resamples nothing does, so that side is the source's own pixels
    /// and only the stretched one is read between them.
    fn desqueezed_frame(&self, c: &Crop, w: f32, h: f32) -> Frame {
        let (fx, fy) = self.unsqueeze(w, h);
        let (long_x, long_y) = if self.turns % 2 == 1 {
            (fy > 1.0, fx > 1.0)
        } else {
            (fx > 1.0, fy > 1.0)
        };
        let (pw, ph) = self.plane_size(w, h);
        let side = |at: f32, across: f32, plane: f32, long: bool| {
            // Past a half by more than the arithmetic's rounding.
            let size = (across * plane - plane * 4e-6).round().max(1.0);
            let mut origin = at * plane;
            if !long && !self.leans() {
                origin = origin.round();
                if !self.past_edge {
                    origin = origin.min(plane - size).max(0.0);
                }
            }
            (origin, size)
        };
        let (x, sw) = side(c.x, c.w, pw, long_x);
        let (y, sh) = side(c.y, c.h, ph, long_y);
        Frame {
            origin: (x, y),
            size: (sw, sh),
        }
    }

    /// The turned source's whole extent in the leveled plane, for the
    /// crop's editing, about the plane's center.
    ///
    /// Two keystones together, or one with an angle, can tilt a corner
    /// of the source to the horizon or past it, where its point on the
    /// plane is at infinity or comes back on the far side: such a
    /// corner never defines the frame. The source is cut first where
    /// the perspective's divisor falls to [`BOUNDS_FRONT`], its edges
    /// meeting that line in place of the corner, and the extent each
    /// way is held to [`BOUNDS_REACH`] of the plane's half side, so the
    /// frame is finite at every slider position and never more than
    /// that squared times the plane's pixels. Any keystone short of
    /// those reaches the corners as it always did.
    pub fn bounds(&self, w: f32, h: f32) -> Frame {
        let (pw, ph) = self.plane_size(w, h);
        let m = self.unmatrix(w, h);
        let k = self.perspective(w, h);
        // The divisor `to_plane` takes for a source point: linear in it.
        let divisor = |s: (f32, f32)| {
            let (dx, dy) = (s.0 - w / 2.0, s.1 - h / 2.0);
            let (ux, uy) = (m[0][0] * dx + m[0][1] * dy, m[1][0] * dx + m[1][1] * dy);
            1.0 - k[0] * ux - k[1] * uy
        };
        let corners = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)];
        let (mut hx, mut hy) = (0.0f32, 0.0f32);
        let mut reach = |s: (f32, f32)| {
            let p = self.to_plane(s, w, h);
            hx = hx.max((p.0 - pw / 2.0).abs());
            hy = hy.max((p.1 - ph / 2.0).abs());
        };
        // The source's outline cut to the near side of the line: each
        // corner in front of it, and where each edge crosses it.
        for (i, &a) in corners.iter().enumerate() {
            let b = corners[(i + 1) % 4];
            let (da, db) = (divisor(a) - BOUNDS_FRONT, divisor(b) - BOUNDS_FRONT);
            if da >= 0.0 {
                reach(a);
            }
            if (da < 0.0) != (db < 0.0) {
                let t = da / (da - db);
                reach((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
            }
        }
        let hx = hx.min(BOUNDS_REACH * pw / 2.0);
        let hy = hy.min(BOUNDS_REACH * ph / 2.0);
        // A desqueezed side is seldom whole pixels to the last bit: a
        // hair past one is not another.
        let hair = if self.desqueezed() { 0.01 } else { 0.0 };
        Frame {
            origin: (pw / 2.0 - hx, ph / 2.0 - hy),
            size: ((2.0 * hx - hair).ceil(), (2.0 * hy - hair).ceil()),
        }
    }

    /// The angle that levels a line drawn at `degrees` counter-clockwise
    /// on the screen: the nearer of horizontal and vertical is taken,
    /// and the result added to the turn in force, within its limit.
    pub fn leveled_by(&self, degrees: f32) -> f32 {
        let line = degrees.rem_euclid(360.0);
        let mut d = line;
        while d > 45.0 {
            d -= 90.0;
        }
        if self.skewed() {
            // A stretch or a shear leans a line on the screen, so the
            // turn is what lies between the line and its axis where
            // those two place them, not between the pair as drawn.
            let a = self.skew();
            let placed = |degrees: f32| {
                // Counter-clockwise on a screen whose y runs down.
                let (s, c) = degrees.to_radians().sin_cos();
                (a[1][0] * c - a[1][1] * s)
                    .atan2(a[0][0] * c - a[0][1] * s)
                    .to_degrees()
            };
            let off = (placed(line - d) - placed(line)).rem_euclid(360.0);
            d = if off > 180.0 { off - 360.0 } else { off };
        }
        (self.angle - d).clamp(-MAX_ANGLE, MAX_ANGLE)
    }

    /// The turn and the keystone that make two lines of the source run
    /// the way `axis` asks, from a stroke drawn along each: a stroke is
    /// its two ends in source pixels, and the two may be given either
    /// way round and in either order.
    ///
    /// The two lines meet at a vanishing point. Every plane point at
    /// infinity along (0, 1) reaches the one source point, which the
    /// matrix untwists to `(0, 1 / k.y)`: so the turn is the one that
    /// puts the vanishing point on the plane's vertical axis, and the
    /// tilt the one whose perspective row sends it to infinity. The two
    /// axes solve apart, since the vertical vanishing point does not
    /// depend on `k.x` nor the horizontal one on `k.y`; the keystone
    /// already in force is left alone, and the turn is the whole turn,
    /// not a correction to the one in force, so the tool run twice on
    /// its own result says the same thing.
    ///
    /// A stretch or a shear in force is kept: the plane's axis is taken
    /// where they place it ([`Self::skew`]), and since a shear leans
    /// that axis into the other, the other axis's tilt comes into the
    /// answer too.
    ///
    /// The turns and the mirror are read from `self`, which is where
    /// the matrix's fixed part comes from, and under a stretch or a
    /// shear those two and the other axis's tilt; nothing else is.
    /// `None` when
    /// a stroke is shorter than a pixel, when the two lie on one line,
    /// or when they cross within a pixel of the center, where the
    /// answer would be a tilt of a quarter turn.
    pub fn guided_by(
        &self,
        a: [(f32, f32); 2],
        b: [(f32, f32); 2],
        axis: Guide,
        w: f32,
        h: f32,
    ) -> Option<Guided> {
        let v = self.vanishing(a, b, w, h)?;
        Some(self.guided_at(v, axis, w, h))
    }

    /// [`Self::guided_by`] from the pair's vanishing point, as
    /// [`Self::vanishing`] gives it.
    fn guided_at(&self, [wx, wy, far]: [f64; 3], axis: Guide, w: f32, h: f32) -> Guided {
        let (pw, ph) = self.plane_size(w, h);
        // The plane's axis where the stretch and the shear place it:
        // the axis itself with neither.
        let skew = self.skew().map(|row| row.map(f64::from));
        let (ax, ay) = match axis {
            Guide::Vertical => (skew[0][1], skew[1][1]),
            Guide::Horizontal => (skew[0][0], skew[1][0]),
        };
        // The turn that puts the point on that axis, taken the way
        // round that turns least: a line is the same line either way
        // up.
        let mut t = match axis {
            Guide::Vertical => (-wx).atan2(wy) - (-ax).atan2(ay),
            Guide::Horizontal => wy.atan2(wx) - ay.atan2(ax),
        };
        while t > std::f64::consts::FRAC_PI_2 {
            t -= std::f64::consts::PI;
        }
        while t <= -std::f64::consts::FRAC_PI_2 {
            t += std::f64::consts::PI;
        }
        let (s, c) = t.sin_cos();
        // The point with the turn undone lies along the placed axis,
        // the turn being rigid, at that axis over the row's dot with
        // it: so the dot is the axis's square over its dot with the
        // point.
        let (ux, uy) = (c * wx + s * wy, c * wy - s * wx);
        let dot = (ax * ax + ay * ay) * far / (ax * ux + ay * uy);
        // The tilt is the one whose row gives that dot with the other
        // axis's tilt held, half a side and a sign apart.
        let held = self.whole_tilts(w, h).map(f64::from);
        let tan = match axis {
            Guide::Vertical => -f64::from(ph) / 2.0 * (dot - held[0] * ax) / ay,
            Guide::Horizontal => f64::from(pw) / 2.0 * (dot - held[1] * ay) / ax,
        };
        Guided {
            angle: (t.to_degrees() as f32).clamp(-MAX_ANGLE, MAX_ANGLE),
            tilt: (tan.atan().to_degrees() as f32).clamp(-MAX_TILT, MAX_TILT),
        }
    }

    /// Whether two strokes say which way their lines run, as
    /// [`Self::guided_by`] needs them to.
    pub fn guides_read(&self, [a, b]: [GuideStroke; 2], w: f32, h: f32) -> bool {
        self.vanishing(a, b, w, h).is_some()
    }

    /// Whether two of the four-line guide's strokes follow two lines
    /// and not one twice. Its strokes come in any order, so two may be
    /// an upright and a level: those say which way they run wherever
    /// they cross, the center too, where a pair of one family does not
    /// ([`Self::guides_read`]).
    pub fn guides_differ(&self, [a, b]: [GuideStroke; 2], w: f32, h: f32) -> bool {
        self.meet(a, b, w, h)
            .is_some_and(|v| self.untwisted(v).is_some() || v[2].abs() > CROSSED.to_radians().sin())
    }

    /// Where two strokes' lines meet, homogeneous about the source's
    /// center, with the matrix's quarter turns and mirror undone: the
    /// fine turn, the stretch, and the shear are what is left between
    /// it and the plane's axis. `None` for strokes that say nothing
    /// ([`Self::guided_by`]).
    fn vanishing(&self, a: GuideStroke, b: GuideStroke, w: f32, h: f32) -> Option<[f64; 3]> {
        self.untwisted(self.meet(a, b, w, h)?)
    }

    /// Where two strokes' lines meet ([`crossing`]) on the source
    /// desqueezed, which is what the turns and the tilts act on.
    fn meet(&self, a: GuideStroke, b: GuideStroke, w: f32, h: f32) -> Option<[f64; 3]> {
        let (sw, sh) = self.wide(w, h);
        crossing(self.stroke_wide(a, w, h), self.stroke_wide(b, w, h), sw, sh)
    }

    /// A vanishing point homogeneous about the source's center, with
    /// the matrix's quarter turns and mirror undone, as
    /// [`Self::vanishing`] gives it; `None` when it has no direction
    /// from the center, or is within a pixel of it.
    fn untwisted(&self, v: [f64; 3]) -> Option<[f64; 3]> {
        let reach = v[0].hypot(v[1]);
        if !reach.is_finite() || reach < 1e-6 || reach <= v[2].abs() {
            return None;
        }
        // The matrix's fixed part undone: the mirror, then the quarter
        // turns backwards, leaving the fine turn to solve for.
        let vx = if self.flip { -v[0] } else { v[0] };
        let (wx, wy) = match self.turns % 4 {
            0 => (vx, v[1]),
            1 => (v[1], -vx),
            2 => (-vx, -v[1]),
            _ => (-v[1], vx),
        };
        Some([wx, wy, v[2]])
    }

    /// The turn, both keystones, and the shear that make four lines of
    /// the source true at once, two standing up and two lying flat,
    /// each a stroke as [`Self::guided_by`] takes it. They come in any
    /// order: which two stand up is settled here.
    ///
    /// Every way to deal them is solved, three pairings with either
    /// pair upright, and the one that moves the picture least is kept:
    /// the turn, the shear, and both tilts added up, each tilt as the
    /// lines ask for it and not as its limit holds it. A side of a
    /// window dealt with its sill meets it at the window's corner, so
    /// the wrong pairings put the horizon through the picture, and one
    /// that has a stroke on it or past it is no answer at all. The
    /// order drawn is taken as uprights then levels when nothing beats
    /// it.
    ///
    /// Each pair's vanishing point is two conditions, so the two pairs
    /// are four and settle four numbers. A turn and the two tilts are
    /// only three: with those alone the pairs each ask for a turn of
    /// their own. The shear is the fourth, the lean left between the
    /// two directions once the tilts have sent both points to
    /// infinity, so nothing has to be weighed and all four lines come
    /// out true.
    ///
    /// The stretch moves no line off its axis, so four lines say
    /// nothing of it, and the one in force is kept. The turns and the
    /// mirror are read from `self` as well, and nothing else is: the
    /// answer replaces the turn, the tilts, and the shear in force.
    /// Refused when two strokes follow one line, when all four run
    /// nearly one way, and when every way to deal them asks for a turn
    /// or a shear past its limit, where the nearest one allowed would
    /// leave them all crooked. A tilt past its limit is held at it, as
    /// a pair's is, and the other is solved with it held, so its own
    /// pair still comes out true.
    pub fn guided_by_four(
        &self,
        lines: [GuideStroke; 4],
        w: f32,
        h: f32,
    ) -> Result<GuidedFour, FourRefused> {
        let differ = |i: usize, j: usize| self.guides_differ([lines[i], lines[j]], w, h);
        if !differ(0, 1) {
            return Err(FourRefused::First);
        }
        if ![(2, 3), (0, 2), (0, 3), (1, 2), (1, 3)]
            .into_iter()
            .all(|(i, j)| differ(i, j))
        {
            return Err(FourRefused::Later);
        }
        // On the source desqueezed from here, as the crossings are.
        let (sw, sh) = self.wide(w, h);
        let lines = lines.map(|s| self.stroke_wide(s, w, h));
        // Two families stand apart, whatever the tilts: four lines
        // that run nearly one way are one.
        let widest = (0..4)
            .flat_map(|i| (0..i).map(move |j| (i, j)))
            .map(|(i, j)| between(lines[i], lines[j]))
            .fold(0.0, f64::max);
        if widest < APART {
            return Err(FourRefused::PastLimits);
        }
        // Uprights then levels, the order drawn first.
        let deals = [
            ([0, 1], [2, 3]),
            ([2, 3], [0, 1]),
            ([0, 2], [1, 3]),
            ([1, 3], [0, 2]),
            ([0, 3], [1, 2]),
            ([1, 2], [0, 3]),
        ];
        let mut best: Option<(GuidedFour, f64)> = None;
        for (n, (upright, level)) in deals.into_iter().enumerate() {
            // The order drawn, when it answers, is not dealt the other
            // way up: with a stretch and a turn near its limit both can
            // answer, and the uprights are the two drawn as such.
            if n == 1 && best.is_some() {
                continue;
            }
            let meet = |[i, j]: [usize; 2]| crossing(lines[i], lines[j], sw, sh);
            let (Some(up), Some(flat)) = (meet(upright), meet(level)) else {
                continue;
            };
            if !before_horizon(up, flat, &lines, sw, sh) {
                continue;
            }
            let (Some(up), Some(flat)) = (self.untwisted(up), self.untwisted(flat)) else {
                continue;
            };
            let Ok((got, moved)) = self.four_at(up, flat, w, h) else {
                continue;
            };
            // A tie, a turn at its limit either way, is the order drawn.
            if best.is_none_or(|(_, least)| moved < least - 0.1) {
                best = Some((got, moved));
            }
        }
        best.map(|(got, _)| got).ok_or(FourRefused::PastLimits)
    }

    /// [`Self::guided_by_four`] from the two pairs' vanishing points,
    /// as [`Self::vanishing`] gives them, and how far it moves the
    /// picture: the turn, the shear, and the two tilts asked for, in
    /// degrees, added up.
    fn four_at(
        &self,
        up: [f64; 3],
        flat: [f64; 3],
        w: f32,
        h: f32,
    ) -> Result<(GuidedFour, f64), FourRefused> {
        use std::f64::consts::{FRAC_PI_2, PI};
        let (pw, ph) = self.plane_size(w, h);
        let unsheared = Geometry {
            shear: 0.0,
            ..self.clone()
        };
        let skew = unsheared.skew();
        let (ax, ay) = (f64::from(skew[0][0]), f64::from(skew[1][1]));
        // The plane's axes are placed at (ax, c) and (c, ay), c the
        // shear's tangent, and the turn is rigid: so the angle between
        // the two points falls short of a quarter turn by the leans
        // atan(c / ax) and atan(c / ay) together. Lines have no sign,
        // so that angle is read within a half turn.
        let along = flat[1].atan2(flat[0]);
        let lean = FRAC_PI_2 - (up[1].atan2(up[0]) - along).rem_euclid(PI);
        // The tangent of that sum solved for c: a quadratic, its root
        // that is zero with no lean.
        let t = lean.tan();
        let sum = 1.0 / ax + 1.0 / ay;
        let c = 2.0 * t / (sum + (sum * sum + 4.0 * t * t / (ax * ay)).sqrt());
        let shear = c.atan().to_degrees() as f32;
        // The turn the way round that turns least.
        let mut turn = (along - c.atan2(ax)).rem_euclid(PI);
        if turn > FRAC_PI_2 {
            turn -= PI;
        }
        let angle = turn.to_degrees() as f32;
        // A hair of room for the rounding of an answer at the limit.
        let within = |v: f32, max: f32| v.abs() <= max + 0.01;
        if !within(angle, MAX_ANGLE) || !within(shear, MAX_SHEAR) {
            return Err(FourRefused::PastLimits);
        }
        // Each axis's dot with the tilts' row, as a pair has it, then
        // the row itself from the two.
        let (s, cos) = turn.sin_cos();
        let dot = |axis: (f64, f64), v: [f64; 3]| {
            let (ux, uy) = (cos * v[0] + s * v[1], cos * v[1] - s * v[0]);
            (axis.0 * axis.0 + axis.1 * axis.1) * v[2] / (axis.0 * ux + axis.1 * uy)
        };
        let (dh, dv) = (dot((ax, c), flat), dot((c, ay), up));
        let det = ax * ay - c * c;
        let mut row = [(ay * dh - c * dv) / det, (ax * dv - c * dh) / det];
        let asked = |half: f32, k: f64| (f64::from(half) / 2.0 * k).abs().atan().to_degrees();
        let moved = turn.to_degrees().abs()
            + c.atan().to_degrees().abs()
            + asked(pw, row[0])
            + asked(ph, row[1]);
        // The shear ties each pair to both tilts: one held at its
        // limit moves what the other pair asks of the other tilt.
        let steepest = f64::from(MAX_TILT).to_radians().tan();
        let most = [
            steepest / (f64::from(pw) / 2.0),
            steepest / (f64::from(ph) / 2.0),
        ];
        if row[1].abs() > most[1] {
            row[1] = row[1].clamp(-most[1], most[1]);
            row[0] = (dh - c * row[1]) / ax;
        } else if row[0].abs() > most[0] {
            row[0] = row[0].clamp(-most[0], most[0]);
            row[1] = (dv - c * row[0]) / ay;
        }
        let tilt = |tan: f64| (tan.atan().to_degrees() as f32).clamp(-MAX_TILT, MAX_TILT);
        let got = GuidedFour {
            angle: angle.clamp(-MAX_ANGLE, MAX_ANGLE),
            vertical: tilt(-f64::from(ph) / 2.0 * row[1]),
            horizontal: tilt(f64::from(pw) / 2.0 * row[0]),
            shear: shear.clamp(-MAX_SHEAR, MAX_SHEAR),
        };
        Ok((got, moved))
    }

    /// The turn, both keystones, and the shear that the source's own
    /// lines ask for: the vanishing points of the lines found near its
    /// x axis and near its y axis, each homogeneous in source pixels
    /// (`(x, y, z)` is the point `(x / z, y / z)`, or a direction when
    /// `z` is zero), as `greycard_core::vanishing` finds them.
    ///
    /// Which family stands upright is read from the quarter turns. With
    /// both, the four-line guide's solve, as if two lines of each had
    /// been traced; with one, that axis's pair guide, and the other
    /// tilt and the shear nothing. Every one of the four is set, so the
    /// answer depends on the lines and not on the settings in force,
    /// and a second run changes nothing. Both families asking for a
    /// turn past its limit, or a shear past [`AUTO_SHEAR`], fall back
    /// to the upright family alone: the shear squares up what two tilts
    /// of a fixed lens leave a little off square, and much more of it
    /// says the level family is not square to the uprights where it
    /// stands, as a roof's slope or a second facade is not. The stretch, the
    /// turns, and the mirror are kept. `None` when no family is given,
    /// when the one given has no direction from the center, or when the
    /// answer would turn the picture past [`AUTO_ANGLE`].
    pub fn auto_perspective(
        &self,
        along_x: Option<[f64; 3]>,
        along_y: Option<[f64; 3]>,
        w: f32,
        h: f32,
    ) -> Option<GuidedFour> {
        let base = Geometry {
            angle: 0.0,
            vertical: 0.0,
            horizontal: 0.0,
            shear: 0.0,
            ..self.clone()
        };
        let (cx, cy) = (f64::from(w) / 2.0, f64::from(h) / 2.0);
        let (fx, fy) = self.unsqueeze(w, h);
        let (fx, fy) = (f64::from(fx), f64::from(fy));
        let centered = |v: Option<[f64; 3]>| {
            v.filter(|v| v.iter().all(|x| x.is_finite()))
                .and_then(|[x, y, z]| base.untwisted([(x - cx * z) * fx, (y - cy * z) * fy, z]))
        };
        let (upright, level) = if self.turns % 2 == 1 {
            (centered(along_x), centered(along_y))
        } else {
            (centered(along_y), centered(along_x))
        };
        let pair = |v: [f64; 3], axis: Guide| {
            let got = base.guided_at(v, axis, w, h);
            let (vertical, horizontal) = match axis {
                Guide::Vertical => (got.tilt, 0.0),
                Guide::Horizontal => (0.0, got.tilt),
            };
            GuidedFour {
                angle: got.angle,
                vertical,
                horizontal,
                shear: 0.0,
            }
        };
        // A turn past AUTO_ANGLE is lines that run on a slant (a stair's
        // rail, a roof's rafters), not a camera held crooked.
        let level_enough = |got: &GuidedFour| got.angle.abs() <= AUTO_ANGLE;
        match (upright, level) {
            (Some(up), Some(flat)) => base
                .four_at(up, flat, w, h)
                .ok()
                .map(|(got, _)| got)
                .filter(|got| got.shear.abs() <= AUTO_SHEAR && level_enough(got))
                .or_else(|| Some(pair(up, Guide::Vertical)).filter(level_enough)),
            (Some(up), None) => Some(pair(up, Guide::Vertical)).filter(level_enough),
            (None, Some(flat)) => Some(pair(flat, Guide::Horizontal)).filter(level_enough),
            (None, None) => None,
        }
    }
}

/// Where two strokes' lines meet, homogeneous about the center of a
/// source `w` by `h`. `None` for a stroke shorter than a pixel.
fn crossing(a: GuideStroke, b: GuideStroke, w: f32, h: f32) -> Option<[f64; 3]> {
    // A stroke as the line through its ends, about the source's
    // center and with a unit normal, so the cross product below is
    // the sine of the angle between the two and the arithmetic
    // stays in scale whatever the pixels.
    let line = |s: [(f32, f32); 2]| -> Option<[f64; 3]> {
        let p = |q: (f32, f32)| {
            (
                f64::from(q.0) - f64::from(w) / 2.0,
                f64::from(q.1) - f64::from(h) / 2.0,
            )
        };
        let (p0, p1) = (p(s[0]), p(s[1]));
        let (dx, dy) = (p1.0 - p0.0, p1.1 - p0.1);
        let n = dx.hypot(dy);
        if !n.is_finite() || n < 1.0 {
            return None;
        }
        Some([-dy / n, dx / n, (p0.0 * dy - p0.1 * dx) / n])
    };
    let (l, m) = (line(a)?, line(b)?);
    // Where they meet, homogeneous: the third part is the sine of
    // the angle between them, zero when they are already parallel
    // and the point is at infinity.
    Some([
        l[1] * m[2] - l[2] * m[1],
        l[2] * m[0] - l[0] * m[2],
        l[0] * m[1] - l[1] * m[0],
    ])
}

/// Whether every stroke lies on the center's side of the line through
/// two families' vanishing points, both from [`crossing`]: the horizon,
/// with nothing of the picture on it or past it.
fn before_horizon(up: [f64; 3], flat: [f64; 3], lines: &[GuideStroke; 4], w: f32, h: f32) -> bool {
    let line = [
        up[1] * flat[2] - up[2] * flat[1],
        up[2] * flat[0] - up[0] * flat[2],
        up[0] * flat[1] - up[1] * flat[0],
    ];
    // Over its value at the center, so one there and zero on the line.
    lines.iter().flatten().all(|&(x, y)| {
        let (x, y) = (
            f64::from(x) - f64::from(w) / 2.0,
            f64::from(y) - f64::from(h) / 2.0,
        );
        let near = (line[0] * x + line[1] * y) / line[2] + 1.0;
        near.is_finite() && near > NEAR_HORIZON
    })
}

/// The angle between two strokes' lines, in degrees up to 90.
fn between(a: GuideStroke, b: GuideStroke) -> f64 {
    let way = |[p, q]: GuideStroke| (f64::from(q.1 - p.1)).atan2(f64::from(q.0 - p.0));
    let off = (way(a) - way(b)).to_degrees().rem_euclid(180.0);
    off.min(180.0 - off)
}

/// Which way the lines a guided pair of strokes follows should run in
/// the leveled plane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Guide {
    /// Lines that should stand upright: the turn and [`Geometry::vertical`].
    Vertical,
    /// Lines that should lie flat: the turn and [`Geometry::horizontal`].
    Horizontal,
}

/// What the perspective guide in hand traces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuideTool {
    /// Two lines that should run one way.
    Pair(Guide),
    /// Four lines: two that should stand upright and two that should
    /// lie flat, in any order.
    Four,
}

/// The perspective guide between its strokes. The strokes before the
/// last are kept here, in source pixels, rather than in the overlay in
/// view pixels: between two the user can zoom with the wheel or a key,
/// pan, or step to another file, and a line held in view pixels would
/// then be read against a view — or a picture — that is not the one it
/// was drawn on. It also remembers which tool they were drawn for, so
/// a half-finished set can never be completed on another one.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Guiding {
    pub tool: Option<GuideTool>,
    pub kept: Vec<GuideStroke>,
}

/// A guide stroke: its two ends, in source pixels.
pub type GuideStroke = [(f32, f32); 2];

/// The strokes of a guide that has all it needs, in the order drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Guides {
    Pair(Guide, [GuideStroke; 2]),
    Four([GuideStroke; 4]),
}

impl Guiding {
    /// A stroke released for `tool`, in source pixels: the whole set
    /// when it completes one, else nothing and this stroke is kept.
    /// Strokes kept for another tool are dropped rather than used.
    pub fn stroke(&mut self, tool: GuideTool, s: GuideStroke) -> Option<Guides> {
        if self.tool != Some(tool) {
            self.kept.clear();
        }
        self.tool = Some(tool);
        self.kept.push(s);
        let done = match (tool, self.kept.as_slice()) {
            (GuideTool::Pair(axis), &[a, b]) => Guides::Pair(axis, [a, b]),
            (GuideTool::Four, &[a, b, c, d]) => Guides::Four([a, b, c, d]),
            _ => return None,
        };
        self.kept.clear();
        Some(done)
    }

    /// The first two of four kept again, the later two refused
    /// ([`FourRefused::Later`]): only those are drawn again.
    pub fn keep_first(&mut self, first: [GuideStroke; 2]) {
        self.tool = Some(GuideTool::Four);
        self.kept = first.to_vec();
    }

    /// Nothing in hand: the tool put down, or the picture changed.
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

impl GuideTool {
    /// The tool a guide button asks for, none when it is down.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "Vertical" => Some(GuideTool::Pair(Guide::Vertical)),
            "Horizontal" => Some(GuideTool::Pair(Guide::Horizontal)),
            "Four" => Some(GuideTool::Four),
            _ => None,
        }
    }
}

/// What a guided pair of strokes asks for: the turn, and the keystone
/// on the strokes' own axis. Degrees, both within their limits, and
/// both the value the slider takes rather than a correction to it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Guided {
    pub angle: f32,
    pub tilt: f32,
}

/// What four guided strokes ask for, as [`Guided`] is for two: the
/// turn, both keystones, and the shear, each the value its slider
/// takes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GuidedFour {
    pub angle: f32,
    pub vertical: f32,
    pub horizontal: f32,
    pub shear: f32,
}

/// Why four strokes give no answer ([`Geometry::guided_by_four`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FourRefused {
    /// The first two drawn follow one line.
    First,
    /// The first two are good, and a later one follows a line already
    /// drawn.
    Later,
    /// Dealt any way, they ask for a turn or a shear past its limit,
    /// or put the horizon through themselves.
    PastLimits,
}

/// The handles of a crop, clockwise from the top left, and the whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handle {
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
    Move,
}

impl Handle {
    pub fn from_index(i: i32) -> Option<Self> {
        use Handle::*;
        [
            TopLeft,
            Top,
            TopRight,
            Right,
            BottomRight,
            Bottom,
            BottomLeft,
            Left,
            Move,
        ]
        .get(usize::try_from(i).ok()?)
        .copied()
    }
}

impl Crop {
    /// The crop with a handle moved by `dx, dy` (fractions), its aspect
    /// held when `ratio` is given (width over height in pixels of a
    /// source `w` by `h`). Not checked against the source; the caller
    /// does that.
    pub fn dragged(
        &self,
        handle: Handle,
        dx: f32,
        dy: f32,
        ratio: Option<f32>,
        w: f32,
        h: f32,
    ) -> Crop {
        use Handle::*;
        if handle == Move {
            return Crop {
                x: self.x + dx,
                y: self.y + dy,
                ..*self
            };
        }
        let (mut x0, mut y0, mut x1, mut y1) = (self.x, self.y, self.x + self.w, self.y + self.h);
        let min_w = MIN_CROP * w.min(h) / w;
        let min_h = MIN_CROP * w.min(h) / h;
        match handle {
            TopLeft | Left | BottomLeft => x0 = (x0 + dx).min(x1 - min_w),
            TopRight | Right | BottomRight => x1 = (x1 + dx).max(x0 + min_w),
            _ => {}
        }
        match handle {
            TopLeft | Top | TopRight => y0 = (y0 + dy).min(y1 - min_h),
            BottomLeft | Bottom | BottomRight => y1 = (y1 + dy).max(y0 + min_h),
            _ => {}
        }
        if let Some(ratio) = ratio {
            // Fractions to pixels: the width the height asks for.
            let width_for = |height: f32| height * h * ratio / w;
            let height_for = |width: f32| width * w / ratio / h;
            match handle {
                Left | Right => {
                    let nh = height_for(x1 - x0);
                    let cy = (y0 + y1) / 2.0;
                    y0 = cy - nh / 2.0;
                    y1 = cy + nh / 2.0;
                }
                Top | Bottom => {
                    let nw = width_for(y1 - y0);
                    let cx = (x0 + x1) / 2.0;
                    x0 = cx - nw / 2.0;
                    x1 = cx + nw / 2.0;
                }
                _ => {
                    // A corner: the larger of the two moves wins, the
                    // other follows, anchored at the opposite corner.
                    let (cw, ch) = (x1 - x0, y1 - y0);
                    let by_width = height_for(cw);
                    let nh = if by_width * h >= ch * h { by_width } else { ch };
                    let nw = width_for(nh);
                    match handle {
                        TopLeft => {
                            x0 = x1 - nw;
                            y0 = y1 - nh;
                        }
                        TopRight => {
                            x1 = x0 + nw;
                            y0 = y1 - nh;
                        }
                        BottomLeft => {
                            x0 = x1 - nw;
                            y1 = y0 + nh;
                        }
                        _ => {
                            x1 = x0 + nw;
                            y1 = y0 + nh;
                        }
                    }
                }
            }
        }
        Crop {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        }
    }

    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
}

/// A small RGB8 picture turned `turns` quarters and mirrored if
/// `flip`: its size, and its pixels. Nearest neighbor, which is
/// exact for the quarter turns and the mirror.
///
/// It goes through [`Geometry::to_source`] rather than swapping
/// indices of its own, so a thumbnail on the filmstrip and the
/// picture in the viewport can never disagree about which way a
/// turn goes.
pub fn turn_pixels(w: u32, h: u32, rgb: &[u8], turns: u8, flip: bool) -> (u32, u32, Vec<u8>) {
    let geometry = Geometry {
        turns,
        flip,
        ..Geometry::default()
    };
    let (sw, sh) = (w as f32, h as f32);
    let (pw, ph) = geometry.plane_size(sw, sh);
    let (pw, ph) = (pw.round() as u32, ph.round() as u32);
    let mut out = vec![0u8; (pw * ph * 3) as usize];
    for y in 0..ph {
        for x in 0..pw {
            let (sx, sy) = geometry.to_source((x as f32 + 0.5, y as f32 + 0.5), sw, sh);
            let sx = (sx.floor().max(0.0) as u32).min(w - 1);
            let sy = (sy.floor().max(0.0) as u32).min(h - 1);
            let s = ((sy * w + sx) * 3) as usize;
            let d = ((y * pw + x) * 3) as usize;
            out[d..d + 3].copy_from_slice(&rgb[s..s + 3]);
        }
    }
    (pw, ph, out)
}

/// The largest rectangle of width over height `ratio` (in pixels of
/// a plane `pw` by `ph`) inside `within`, about its center; `within`
/// itself where it is that shape already.
fn at_ratio_within(within: &Crop, ratio: f32, pw: f32, ph: f32) -> Crop {
    let (w, h) = (within.w * pw, within.h * ph);
    if h <= 0.0 || ratio <= 0.0 || (w / h / ratio - 1.0).abs() <= 1e-3 {
        return *within;
    }
    let (w, h) = if w / h > ratio {
        (h * ratio, h)
    } else {
        (w, w / ratio)
    };
    let (cx, cy) = within.center();
    Crop {
        x: cx - w / pw / 2.0,
        y: cy - h / ph / 2.0,
        w: w / pw,
        h: h / ph,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guide_completes_a_set_for_one_tool_and_no_other() {
        let a = [(100.0, 200.0), (120.0, 900.0)];
        let b = [(500.0, 200.0), (480.0, 900.0)];
        let upright = GuideTool::Pair(Guide::Vertical);
        let flat = GuideTool::Pair(Guide::Horizontal);
        let mut g = Guiding::default();
        // The first is kept, the second completes the pair, in order.
        assert_eq!(g.stroke(upright, a), None);
        assert_eq!(g.kept, [a]);
        assert_eq!(
            g.stroke(upright, b),
            Some(Guides::Pair(Guide::Vertical, [a, b]))
        );
        // And nothing is left over for a third stroke to pair with.
        assert!(g.kept.is_empty());
        assert_eq!(g.stroke(upright, a), None);

        // A stroke drawn for one axis never completes a pair on the
        // other: it is dropped, and the new one becomes the first.
        let mut g = Guiding::default();
        assert_eq!(g.stroke(upright, a), None);
        assert_eq!(g.stroke(flat, b), None);
        assert_eq!(g.kept, [b]);
        assert_eq!(g.tool, Some(flat));
        assert_eq!(
            g.stroke(flat, a),
            Some(Guides::Pair(Guide::Horizontal, [b, a]))
        );

        // Four lines are handed back in the order drawn, and a pair's
        // own first is not taken for one of them.
        let (c, d) = ([(0.0, 10.0), (900.0, 20.0)], [(0.0, 800.0), (900.0, 790.0)]);
        let mut g = Guiding::default();
        assert_eq!(g.stroke(upright, d), None);
        for (n, s) in [a, b, c].into_iter().enumerate() {
            assert_eq!(g.stroke(GuideTool::Four, s), None);
            assert_eq!(g.kept.len(), n + 1);
        }
        assert_eq!(
            g.stroke(GuideTool::Four, d),
            Some(Guides::Four([a, b, c, d]))
        );
        assert!(g.kept.is_empty());

        // The tool put down, or the picture changed: the kept stroke
        // goes with it.
        let mut g = Guiding::default();
        assert_eq!(g.stroke(upright, a), None);
        g.clear();
        assert_eq!(g, Guiding::default());
        assert_eq!(g.stroke(upright, b), None);

        assert_eq!(GuideTool::from_name("Vertical"), Some(upright));
        assert_eq!(GuideTool::from_name("Horizontal"), Some(flat));
        assert_eq!(GuideTool::from_name("Four"), Some(GuideTool::Four));
        assert_eq!(GuideTool::from_name(""), None);
    }

    #[test]
    fn a_small_picture_turns_as_the_viewport_does() {
        // 3 wide, 2 high, each pixel its own value.
        let rgb: Vec<u8> = (0..6).flat_map(|i| [i, i, i]).collect();
        let (w, h, once) = turn_pixels(3, 2, &rgb, 1, false);
        assert_eq!((w, h), (2, 3));
        // A quarter turn counterclockwise on screen: the top-right pixel
        // (2) comes to the top-left.
        assert_eq!(once[0], 2);
        assert_eq!(once[(2 * 2 + 1) * 3], 3);
        let mut again = (w, h, once);
        for _ in 0..3 {
            again = turn_pixels(again.0, again.1, &again.2, 1, false);
        }
        assert_eq!(again.2, rgb, "four quarters are the picture");
        let (_, _, mirrored) = turn_pixels(3, 2, &rgb, 0, true);
        assert_eq!(&mirrored[..9], &[2, 2, 2, 1, 1, 1, 0, 0, 0]);
        let (_, _, back) = turn_pixels(3, 2, &mirrored, 0, true);
        assert_eq!(back, rgb);
    }

    const W: f32 = 6000.0;
    const H: f32 = 4000.0;

    /// A stroke: its two ends, in source pixels.
    type Stroke = [(f32, f32); 2];

    #[test]
    fn a_crop_with_a_null_side_reads_as_no_crop() {
        let read = |crop: &str| -> Option<Crop> {
            serde_json::from_str::<Geometry>(&format!(r#"{{"crop": {crop}}}"#))
                .expect("it reads")
                .crop
        };
        assert_eq!(read("null"), None);
        assert_eq!(
            read(r#"{"x": null, "y": null, "w": null, "h": null}"#),
            None
        );
        assert_eq!(read(r#"{"x": 0.1, "y": 0.1, "w": null, "h": 0.5}"#), None);
        assert_eq!(
            read(r#"{"x": 0.1, "y": 0.2, "w": 0.5, "h": 0.6}"#),
            Some(Crop {
                x: 0.1,
                y: 0.2,
                w: 0.5,
                h: 0.6
            })
        );
    }

    #[test]
    fn the_whole_frame_is_the_identity() {
        let g = Geometry::default();
        assert!(g.is_identity_on(W, H, None));
        let f = g.frame(W, H, None);
        assert_eq!(f.origin, (0.0, 0.0));
        assert_eq!(f.size, (W, H));
        assert_eq!(g.to_source((123.0, 45.0), W, H), (123.0, 45.0));
        assert_eq!(g.bounds(W, H), f);
    }

    #[test]
    fn the_plane_jacobian_is_to_planes_derivative() {
        let (w, h) = (6000.0, 4000.0);
        for g in [
            Geometry::default(),
            Geometry {
                turns: 1,
                flip: true,
                angle: 7.0,
                vertical: 25.0,
                horizontal: -12.0,
                ..Default::default()
            },
            Geometry {
                vertical: -40.0,
                ..Default::default()
            },
            Geometry {
                turns: 3,
                angle: -5.0,
                vertical: 12.0,
                horizontal: 20.0,
                stretch: -30.0,
                shear: 11.0,
                ..Default::default()
            },
        ] {
            for s in [(1000.0, 500.0), (4500.0, 3200.0), (3000.0, 2000.0)] {
                let j = g.plane_jacobian(s, w, h);
                let e = 0.5;
                for (c, (ex, ey)) in [(e, 0.0), (0.0, e)].into_iter().enumerate() {
                    let a = g.to_plane((s.0 - ex, s.1 - ey), w, h);
                    let b = g.to_plane((s.0 + ex, s.1 + ey), w, h);
                    for r in 0..2 {
                        let want = ([b.0, b.1][r] - [a.0, a.1][r]) / (2.0 * e);
                        assert!(
                            (j[r][c] - want).abs() < 2e-3 * (1.0 + want.abs()),
                            "{g:?} at {s:?}: [{r}][{c}] {} vs {want}",
                            j[r][c]
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn to_plane_undoes_to_source() {
        let g = Geometry {
            angle: 17.0,
            ..Default::default()
        };
        let p = (123.0, 456.0);
        let s = g.to_source(p, 6000.0, 4000.0);
        let back = g.to_plane(s, 6000.0, 4000.0);
        assert!(
            (back.0 - p.0).abs() < 1e-3 && (back.1 - p.1).abs() < 1e-3,
            "{back:?}"
        );
    }

    /// The desqueeze makes the plane the source at its factor along the
    /// long side, to the pixel, and nothing else: each point of the
    /// source lands that much farther along, and the crop's shares, a
    /// quarter turn, and a frame on end want nothing said.
    #[test]
    fn a_desqueeze_scales_the_long_side_exactly() {
        for f in SQUEEZES {
            let g = Geometry {
                desqueeze: f,
                ..Geometry::default()
            };
            assert!(g.resamples() && !g.leans());
            assert!(!g.is_identity_on(6000.0, 4000.0, None));
            for (w, h, (fx, fy)) in [
                (6000.0, 4000.0, (f, 1.0)),
                (4000.0, 6000.0, (1.0, f)),
                (4000.0, 4000.0, (f, 1.0)),
            ] {
                assert_eq!(g.unsqueeze(w, h), (fx, fy));
                assert_eq!(g.plane_size(w, h), (w * fx, h * fy));
                let whole = g.frame(w, h, None);
                assert_eq!(whole.size, ((w * fx).round(), (h * fy).round()));
                assert_eq!(whole.size, g.bounds(w, h).size);
                for (x, y) in [(0.0, 0.0), (w, h), (w * 0.25, h * 0.7)] {
                    let p = g.to_plane((x, y), w, h);
                    assert!((p.0 - x * fx).abs() < 0.01 && (p.1 - y * fy).abs() < 0.01);
                    let s = g.to_source(p, w, h);
                    assert!((s.0 - x).abs() < 0.01 && (s.1 - y).abs() < 0.01);
                }
                // On its side, the same picture turned.
                let q = g.turned(1);
                assert_eq!(q.plane_size(w, h), (h * fy, w * fx));
                let c = q.to_plane((0.0, 0.0), w, h);
                assert!(c.0.abs() < 0.01 && (c.1 - w * fx).abs() < 0.01, "{c:?}");
            }
        }
        let wide = Geometry {
            desqueeze: 1.33,
            ..Geometry::default()
        };
        assert_eq!(wide.frame(6000.0, 4000.0, None).size, (7980.0, 4000.0));
        // Past the most, the most; under one, none.
        let past = |f| Geometry {
            desqueeze: f,
            ..Geometry::default()
        };
        assert_eq!(past(9.0).unsqueeze(3.0, 2.0), (MAX_DESQUEEZE, 1.0));
        assert_eq!(past(0.5).unsqueeze(3.0, 2.0), (1.0, 1.0));
    }

    /// Everything else acts on the picture desqueezed: under every turn,
    /// mirror, angle, and keystone the map is the one of a source
    /// already at the desqueezed size, its pixels then found back along
    /// the one axis.
    #[test]
    fn a_desqueeze_comes_before_everything_else() {
        for (w, h) in [(6000.0f32, 4000.0f32), (4000.0, 6000.0)] {
            for turns in 0..4 {
                for flip in [false, true] {
                    let plain = Geometry {
                        turns,
                        flip,
                        angle: 4.0,
                        vertical: 12.0,
                        horizontal: -7.0,
                        stretch: 20.0,
                        shear: 3.0,
                        ..Geometry::default()
                    };
                    let g = Geometry {
                        desqueeze: 1.5,
                        ..plain.clone()
                    };
                    let (fx, fy) = g.unsqueeze(w, h);
                    let (ww, wh) = (w * fx, h * fy);
                    assert_eq!(g.plane_size(w, h), plain.plane_size(ww, wh));
                    let (pw, ph) = g.plane_size(w, h);
                    for (u, v) in [(0.5, 0.5), (0.2, 0.3), (0.8, 0.6), (0.4, 0.9)] {
                        let p = (u * pw, v * ph);
                        let s = g.to_source(p, w, h);
                        let long = plain.to_source(p, ww, wh);
                        assert!(
                            (s.0 * fx - long.0).abs() < 0.05 && (s.1 * fy - long.1).abs() < 0.05,
                            "{s:?} {long:?}"
                        );
                        let back = g.to_plane(s, w, h);
                        assert!((back.0 - p.0).abs() < 0.1 && (back.1 - p.1).abs() < 0.1);
                    }
                }
            }
        }
    }

    /// No desqueezed frame puts a pixel's center on the picture's edge or
    /// past it, where the export would write it black: whole, and cropped
    /// flush to the far corner, whatever the sides come to.
    #[test]
    fn a_desqueezed_frame_stays_on_the_picture() {
        for f in [1.25f32, 1.33, 1.5, 1.8, 2.0, 2.37] {
            for side in (5990..6010).chain(1001..1020).chain(14_190..14_210) {
                for (w, h) in [(side as f32, 1000.0f32), (900.0, side as f32)] {
                    for turns in 0..2 {
                        for crop in [None, Some(Crop::of([0.1, 0.13, 0.9, 0.87]))] {
                            let g = Geometry {
                                desqueeze: f,
                                turns,
                                crop,
                                ..Geometry::default()
                            };
                            let r = g.frame(w, h, None);
                            for at in [(0.5, 0.5), (r.size.0 - 0.5, r.size.1 - 0.5)] {
                                let at = (r.origin.0 + at.0, r.origin.1 + at.1);
                                let s = g.to_source(at, w, h);
                                assert!(
                                    s.0 >= 0.0 && s.1 >= 0.0 && s.0 < w && s.1 < h,
                                    "{s:?} on {w} by {h}: {g:?}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    /// What a file says of a desqueeze is held to what one can be, and
    /// nonsense in it never keeps a frame from opening.
    #[test]
    fn a_desqueeze_is_read_held_to_its_bounds() {
        for (said, want) in [
            ("1.33", 1.33),
            ("3", MAX_DESQUEEZE),
            ("9", MAX_DESQUEEZE),
            ("1e30", MAX_DESQUEEZE),
            ("1e300", MAX_DESQUEEZE),
            ("0", 1.0),
            ("0.5", 1.0),
            ("-2", 1.0),
            ("null", 1.0),
        ] {
            let g: Geometry = serde_json::from_str(&format!(r#"{{"desqueeze":{said}}}"#)).unwrap();
            assert_eq!(g.desqueeze, want, "{said}");
        }
    }

    /// A level line drawn on the picture desqueezed is what the guides
    /// read: two strokes level there ask for no turn, though they are
    /// not at the angle they seem on the source.
    #[test]
    fn the_guides_read_the_picture_desqueezed() {
        let (w, h) = (6000.0f32, 4000.0f32);
        let g = Geometry {
            desqueeze: 2.0,
            ..Geometry::default()
        };
        // Leaning by ten degrees on the picture shown.
        let t = 10f32.to_radians().tan();
        let across = |y: f32| -> GuideStroke {
            [(1000.0, y), (11000.0, y + 10000.0 * t)].map(|p| g.to_source(p, w, h))
        };
        let set = g
            .guided_by(across(500.0), across(1800.0), Guide::Horizontal, w, h)
            .unwrap();
        let mut leveled = g.clone();
        leveled.angle = set.angle;
        let [a, b] = across(500.0).map(|s| leveled.to_plane(s, w, h));
        assert!((a.1 - b.1).abs() < 1.0, "{a:?} {b:?} at {}", set.angle);
        assert!((set.angle.abs() - 10.0).abs() < 0.05, "{}", set.angle);
    }

    #[test]
    fn a_turned_source_carries_the_crop_and_leaves_the_picture_turning() {
        // The source turned right: (dx, dy) about its center becomes
        // (-dy, dx) about the turned source's.
        fn turn_point(p: (f32, f32), w: f32, h: f32, q: i32) -> ((f32, f32), (f32, f32)) {
            let (mut d, mut w, mut h) = ((p.0 - w / 2.0, p.1 - h / 2.0), w, h);
            for _ in 0..q.rem_euclid(4) {
                d = (-d.1, d.0);
                std::mem::swap(&mut w, &mut h);
            }
            ((w / 2.0 + d.0, h / 2.0 + d.1), (w, h))
        }
        let (w, h) = (600.0f32, 400.0f32);
        let cases = [
            Geometry::default(),
            Geometry {
                turns: 1,
                crop: Some(Crop {
                    x: 0.1,
                    y: 0.2,
                    w: 0.4,
                    h: 0.3,
                }),
                angle: 7.0,
                vertical: 12.0,
                horizontal: -5.0,
                ..Geometry::default()
            },
            Geometry {
                turns: 2,
                flip: true,
                angle: -3.0,
                horizontal: 9.0,
                crop: Some(Crop {
                    x: 0.0,
                    y: 0.0,
                    w: 0.5,
                    h: 0.5,
                }),
                aspect: Aspect::Ratio { w: 3.0, h: 2.0 },
                ..Geometry::default()
            },
        ];
        for g in &cases {
            for q in 0..4i32 {
                // What the picture should look like: the old picture
                // turned `q` quarters clockwise on the screen, which
                // is `turned(-q)` of the same source.
                let want = g.turned(-q);
                let under = g.under_turned_source(q);
                let (_, (tw, th)) = turn_point((0.0, 0.0), w, h, q);
                assert_eq!(
                    want.plane_size(w, h),
                    under.plane_size(tw, th),
                    "{g:?} + {q}"
                );
                let (pw, ph) = want.plane_size(w, h);
                for r in [
                    (0.0, 0.0),
                    (pw, 0.0),
                    (pw / 3.0, ph / 7.0),
                    (pw / 2.0, ph / 2.0),
                    (pw, ph),
                ] {
                    let (got, _) = turn_point(want.to_source(r, w, h), w, h, q);
                    let mine = under.to_source(r, tw, th);
                    assert!(
                        (got.0 - mine.0).abs() < 0.01 && (got.1 - mine.1).abs() < 0.01,
                        "{g:?} + {q} at {r:?}: {got:?} vs {mine:?}"
                    );
                }
            }
        }
        // And in words: the top left quarter of a frame turned right
        // is its top right quarter.
        let g = Geometry {
            crop: Some(Crop {
                x: 0.0,
                y: 0.0,
                w: 0.5,
                h: 0.5,
            }),
            ..Geometry::default()
        };
        assert_eq!(
            g.under_turned_source(1).crop,
            Some(Crop {
                x: 0.5,
                y: 0.0,
                w: 0.5,
                h: 0.5
            })
        );
        // Four turns are none, and the quarter turns never move for
        // a geometry that is not mirrored.
        for q in 0..4 {
            assert_eq!(g.under_turned_source(q).turns, 0);
        }
        let mut whole = g.clone();
        for _ in 0..4 {
            whole = whole.under_turned_source(1);
        }
        assert_eq!(whole.crop, g.crop);
    }

    #[test]
    fn a_small_picture_folds_the_frame_turn_into_its_own() {
        // The strip and the loupe draw the camera's own picture, so
        // the frame's turn is folded into the quarter turns rather
        // than the picture being turned first.
        let g = Geometry::default();
        assert_eq!(g.shown_turns(0), (0, false));
        assert_eq!(g.shown_turns(1), (3, false));
        assert_eq!(g.shown_turns(3), (1, false));
        let g = Geometry {
            turns: 1,
            ..Geometry::default()
        };
        assert_eq!(g.shown_turns(1), (0, false));
        // Mirrored, a turn of the source reads the other way round on
        // the screen, which is what the stored geometry has already
        // been moved by.
        let g = Geometry {
            turns: 2,
            flip: true,
            ..Geometry::default()
        };
        assert_eq!(g.shown_turns(1), (3, true));
        // A mirrored edit turned right: the stored turns take the
        // half turn, and the shown turns come out a quarter the other
        // way from where they started, which is the screen turning
        // right.
        let g = Geometry {
            flip: true,
            ..Geometry::default()
        };
        let turned = g.under_turned_source(1);
        assert_eq!(turned.turns, 2);
        assert_eq!(turned.shown_turns(1), (3, true));
        assert_eq!(g.shown_turns(0), (0, true));
    }

    #[test]
    fn quarter_turns_and_the_mirror_are_exact_and_carry_the_crop() {
        // One quarter turn counter-clockwise: the top right corner of
        // the source is the top left of the plane, which stands on end.
        let g = Geometry {
            turns: 1,
            ..Default::default()
        };
        assert_eq!(g.plane_size(W, H), (H, W));
        assert_eq!(g.to_source((0.0, 0.0), W, H), (W, 0.0));
        assert_eq!(g.to_source((H, W), W, H), (0.0, H));
        assert_eq!(g.to_plane((W, 0.0), W, H), (0.0, 0.0));
        assert_eq!(g.frame(W, H, None).size, (H, W));
        assert_eq!(g.bounds(W, H).size, (H, W));
        // A pixel center lands on a pixel center.
        assert_eq!(g.to_source((10.5, 20.5), W, H), (W - 20.5, 10.5));
        // The mirror alone: left is right.
        let m = Geometry {
            flip: true,
            ..Default::default()
        };
        assert_eq!(m.to_source((0.0, 0.0), W, H), (W, 0.0));
        assert_eq!(m.to_source((10.5, 20.5), W, H), (W - 10.5, 20.5));
        assert_eq!(m.to_plane((W - 10.5, 20.5), W, H), (10.5, 20.5));
        assert!(!m.is_identity_on(W, H, None) && !m.resamples());
        // Four turns are none; a turn and its undoing are none.
        let c = Crop {
            x: 0.6,
            y: 0.1,
            w: 0.3,
            h: 0.2,
        };
        let with = Geometry {
            crop: Some(c),
            angle: 3.0,
            aspect: Aspect::Ratio { w: 3.0, h: 2.0 },
            ..Default::default()
        };
        // Crops compared to rounding.
        let same = |a: &Geometry, b: &Geometry| {
            let (ca, cb) = (a.crop.unwrap(), b.crop.unwrap());
            (a.turns, a.flip, a.angle, a.portrait) == (b.turns, b.flip, b.angle, b.portrait)
                && (ca.x - cb.x).abs() < 1e-6
                && (ca.y - cb.y).abs() < 1e-6
                && (ca.w - cb.w).abs() < 1e-6
                && (ca.h - cb.h).abs() < 1e-6
        };
        assert!(same(&with.turned(4), &with));
        assert!(same(&with.turned(1).turned(-1), &with));
        assert!(same(&with.turned(1).turned(3), &with));
        // The crop at the top right of the plane is at the top left
        // after a counter-clockwise turn, standing on end, and the
        // aspect follows it.
        let t = with.turned(1);
        let tc = t.crop.unwrap();
        assert!((tc.x - 0.1).abs() < 1e-6 && (tc.y - 0.1).abs() < 1e-6);
        assert!((tc.w - 0.2).abs() < 1e-6 && (tc.h - 0.3).abs() < 1e-6);
        assert!(t.portrait);
        // `Original` is the one aspect the flag does not follow: the
        // plane it is read against has turned already.
        let o = Geometry {
            aspect: Aspect::Original,
            ..with.clone()
        };
        assert!(!o.turned(1).portrait);
        assert!(
            (o.turned(1).aspect.ratio(H, W, false).unwrap() - H / W).abs() < 1e-6,
            "a turned Original follows the plane"
        );
        // The same source pixels are in the crop: its center in the
        // source is where it was.
        let center = |g: &Geometry| {
            let (pw, ph) = g.plane_size(W, H);
            let c = g.crop.unwrap();
            g.to_source(((c.x + c.w / 2.0) * pw, (c.y + c.h / 2.0) * ph), W, H)
        };
        let (a, b) = (center(&with), center(&t));
        assert!(
            (a.0 - b.0).abs() < 1e-2 && (a.1 - b.1).abs() < 1e-2,
            "{a:?} {b:?}"
        );
        // A mirror keeps the picture level and the crop over the same
        // pixels; mirrored twice is as it was.
        let f = with.flipped(false);
        assert_eq!(f.angle, -3.0);
        let (a, b) = (center(&with), center(&f));
        assert!(
            (a.0 - b.0).abs() < 1e-2 && (a.1 - b.1).abs() < 1e-2,
            "{a:?} {b:?}"
        );
        assert!(same(&f.flipped(false), &with));
        let v = with.flipped(true);
        assert_eq!(v.turns, 2);
        let (a, b) = (center(&with), center(&v));
        assert!(
            (a.0 - b.0).abs() < 1e-2 && (a.1 - b.1).abs() < 1e-2,
            "{a:?} {b:?}"
        );
        assert!(same(&v.flipped(true), &with));
        // A turned, mirrored, angled plane still comes back through
        // `to_plane`.
        let g = Geometry {
            turns: 3,
            flip: true,
            angle: -11.0,
            ..Default::default()
        };
        let p = (321.0, 654.0);
        let back = g.to_plane(g.to_source(p, W, H), W, H);
        assert!((back.0 - p.0).abs() < 1e-2 && (back.1 - p.1).abs() < 1e-2);
    }

    #[test]
    fn a_turn_levels_a_line_and_the_crop_shrinks_to_fit() {
        // A horizon rising to the right by three degrees on screen.
        let phi = 3.0f32;
        let g = Geometry {
            angle: -phi,
            ..Default::default()
        };
        // Points of the leveled plane along a level line map to
        // source points along the tilted one.
        let (cx, cy) = (W / 2.0, H / 2.0);
        for t in [-1000.0f32, 500.0, 1500.0] {
            let s = g.to_source((cx + t, cy), W, H);
            let (sn, cs) = phi.to_radians().sin_cos();
            assert!(
                (s.0 - (cx + t * cs)).abs() < 1e-2 && (s.1 - (cy - t * sn)).abs() < 1e-2,
                "{t}: {s:?}"
            );
        }
        // And the level tool says the same: a line drawn at +3 degrees
        // asks for -3.
        assert!((Geometry::default().leveled_by(phi) + phi).abs() < 1e-6);
        // Near vertical folds to the vertical.
        assert!((Geometry::default().leveled_by(92.0) + 2.0).abs() < 1e-6);
        assert!((Geometry::default().leveled_by(-88.0) + 2.0).abs() < 1e-6);
        // The frame without a crop is the largest fit, inside the source
        // and smaller than it, keeping the source's shape.
        let f = g.frame(W, H, None);
        assert!(f.size.0 < W && f.size.1 < H);
        assert!((f.size.0 / f.size.1 - W / H).abs() < 1e-2);
        let c = g.effective_crop(W, H, None);
        assert!(g.fits(&c, W, H));
        let bigger = Crop { w: c.w * 1.02, ..c };
        assert!(!g.fits(&bigger, W, H));
        // The bounds hold the whole turned source.
        let b = g.bounds(W, H);
        assert!(b.size.0 > W && b.size.1 > H);
    }

    /// A ratio over no crop frames the picture as the crop it fits
    /// would: not the identity where it cuts the source, the identity
    /// where it is the source's own shape.
    #[test]
    fn an_aspect_over_no_crop_is_the_identity_only_where_it_cuts_nothing() {
        let three_two = Geometry {
            aspect: Aspect::Ratio { w: 3.0, h: 2.0 },
            ..Default::default()
        };
        assert!(three_two.frames_by_aspect());
        assert!(
            three_two.is_identity_on(W, H, None),
            "3:2 over a 3:2 source"
        );
        assert!(
            !three_two.is_identity_on(4000.0, 3000.0, None),
            "3:2 over 4:3"
        );
        assert_eq!(three_two.frame(4000.0, 3000.0, None).size, (4000.0, 2667.0));
        let original = Geometry {
            aspect: Aspect::Original,
            ..Default::default()
        };
        assert!(
            !original.frames_by_aspect(),
            "the whole plane, as it stands"
        );
        assert!(
            original.is_identity_on(W, H, None) && original.is_identity_on(4000.0, 3000.0, None)
        );
        let stood = Geometry {
            portrait: true,
            ..original
        };
        assert!(stood.frames_by_aspect());
        assert!(
            !stood.is_identity_on(W, H, None),
            "the frame's shape stood on end"
        );
        // A crop stored is never the identity, as before.
        let cropped = Geometry {
            crop: Some(three_two.effective_crop(W, H, None)),
            ..three_two
        };
        assert!(!cropped.frames_by_aspect() && !cropped.is_identity_on(W, H, None));
    }

    #[test]
    fn the_keystone_spreads_the_far_edge_and_comes_back_through_to_plane() {
        // A camera that looked up: the source's verticals converge at
        // the top. The correction spreads the top: the plane's top
        // corners reach less far into the source than its bottom ones.
        let g = Geometry {
            vertical: 20.0,
            ..Default::default()
        };
        assert!(g.keystoned() && g.resamples() && !g.is_identity_on(W, H, None));
        let top = g.to_source((0.0, 0.0), W, H);
        let bottom = g.to_source((0.0, H), W, H);
        let t = 20.0f32.to_radians().tan();
        assert!(
            (top.0 - (W / 2.0 - W / 2.0 / (1.0 + t))).abs() < 1e-2,
            "{top:?}"
        );
        assert!(
            (bottom.0 - (W / 2.0 - W / 2.0 / (1.0 - t))).abs() < 1e-2,
            "{bottom:?}"
        );
        assert!(top.0 > bottom.0, "the top reaches less far out");
        // The center line and the center stay put.
        let c = g.to_source((W / 2.0, H / 2.0), W, H);
        assert!((c.0 - W / 2.0).abs() < 1e-3 && (c.1 - H / 2.0).abs() < 1e-3);
        let mid = g.to_source((W / 2.0, 100.0), W, H);
        assert!((mid.0 - W / 2.0).abs() < 1e-3);
        // A plane vertical maps to a source line converging upwards:
        // straight, and nearer the center at the top.
        let line: Vec<(f32, f32)> = [0.0f32, H / 3.0, 2.0 * H / 3.0, H]
            .into_iter()
            .map(|y| g.to_source((W / 4.0, y), W, H))
            .collect();
        let slope = |a: (f32, f32), b: (f32, f32)| (b.0 - a.0) / (b.1 - a.1);
        assert!((slope(line[0], line[1]) - slope(line[2], line[3])).abs() < 1e-4);
        assert!(line[0].0 > line[3].0);
        // Looking to the right converges the horizontals there: the
        // right edge reaches less far out.
        let r = Geometry {
            horizontal: 15.0,
            ..Default::default()
        };
        let right = r.to_source((W, H / 2.0), W, H);
        let left = r.to_source((0.0, H / 2.0), W, H);
        assert!(right.0 - W / 2.0 < W / 2.0 - left.0, "{left:?} {right:?}");
        // The inverse, with a turn, a mirror and both tilts.
        let g = Geometry {
            turns: 1,
            flip: true,
            angle: -7.0,
            vertical: -25.0,
            horizontal: 12.0,
            ..Default::default()
        };
        for p in [(100.0f32, 200.0f32), (3000.0, 4000.0), (3999.0, 5999.0)] {
            let back = g.to_plane(g.to_source(p, W, H), W, H);
            assert!(
                (back.0 - p.0).abs() < 1e-1 && (back.1 - p.1).abs() < 1e-1,
                "{p:?} -> {back:?}"
            );
        }
        // The frame without a crop fits and is smaller than the plane.
        let f = g.frame(W, H, None);
        assert!(f.size.0 < H && f.size.1 < W);
        assert!(g.fits(&g.effective_crop(W, H, None), W, H));
        // Beyond the horizon nothing fits: the bisection is not fooled
        // by a corner mirrored back into the source.
        let far = Geometry {
            vertical: 40.0,
            ..Default::default()
        };
        assert!(far.in_front((W / 2.0, 0.0), W, H));
        assert!(!far.in_front((W / 2.0, 20.0 * H), W, H));
        assert!(!far.fits(
            &Crop {
                x: 0.4,
                y: -30.0,
                w: 0.2,
                h: 31.0
            },
            W,
            H
        ));
        let b = far.bounds(W, H);
        assert!(b.size.0.is_finite() && b.size.1.is_finite());
    }

    /// `Geometry::bounds` as it was before the source was cut at the
    /// horizon: the reference for the slider positions it was right at.
    fn bounds_before(g: &Geometry, w: f32, h: f32) -> Frame {
        let (pw, ph) = g.plane_size(w, h);
        let (mut hx, mut hy) = (0.0f32, 0.0f32);
        for corner in [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)] {
            let p = g.to_plane(corner, w, h);
            hx = hx.max((p.0 - pw / 2.0).abs());
            hy = hy.max((p.1 - ph / 2.0).abs());
        }
        Frame {
            origin: (pw / 2.0 - hx, ph / 2.0 - hy),
            size: ((2.0 * hx).ceil(), (2.0 * hy).ceil()),
        }
    }

    /// Every slider position the panel reaches: both keystones over
    /// their whole range, with angles, quarter turns, and mirrors, on a
    /// wide source and a tall one.
    fn every_keystone(mut each: impl FnMut(Geometry, f32, f32)) {
        let steps =
            |lo: f32, hi: f32, n: i32| (0..=n).map(move |i| lo + (hi - lo) * i as f32 / n as f32);
        for (w, h) in [(W, H), (H, W)] {
            for vertical in steps(-MAX_TILT, MAX_TILT, 32) {
                for horizontal in steps(-MAX_TILT, MAX_TILT, 32) {
                    for angle in [-45.0, -30.0, -10.0, 0.0, 3.0, 10.0, 30.0, 45.0] {
                        for turns in 0..4 {
                            for flip in [false, true] {
                                let g = Geometry {
                                    turns,
                                    flip,
                                    angle,
                                    vertical,
                                    horizontal,
                                    ..Default::default()
                                };
                                each(g, w, h);
                            }
                        }
                    }
                }
            }
        }
    }

    /// The crops a frame is laid out with: none, an aspect over none,
    /// the whole frame, and one in a corner.
    fn with_crops(g: &Geometry) -> [Geometry; 4] {
        let crop = |x, y, w, h| Geometry {
            crop: Some(Crop { x, y, w, h }),
            ..g.clone()
        };
        [
            g.clone(),
            Geometry {
                aspect: Aspect::Ratio { w: 1.0, h: 1.0 },
                ..g.clone()
            },
            crop(0.0, 0.0, 1.0, 1.0),
            crop(0.05, 0.6, 0.3, 0.3),
        ]
    }

    /// Both keystones far over, alone or with an angle and a crop: a
    /// corner of the source at or past the horizon sent the bounds tens
    /// of millions of pixels wide. At every slider position the bounds
    /// and the frame are finite and at most 64 times the source's
    /// pixels (eight times its side each way), and the bounds hold the
    /// frame laid out with no crop.
    #[test]
    fn the_frame_is_finite_and_bounded_at_every_keystone() {
        // The stated limit, written out rather than read from the
        // constant it checks.
        const SIDE: f32 = 8.0;
        let most = f64::from(SIDE * SIDE);
        let pixels = |f: &Frame| f64::from(f.size.0) * f64::from(f.size.1);
        // As found: both at their ends, and both past 30 degrees.
        for (v, k) in [(40.0, 40.0), (31.0, 31.0), (-35.0, 32.0)] {
            let g = Geometry {
                vertical: v,
                horizontal: k,
                ..Default::default()
            };
            let b = g.bounds(W, H);
            assert!(pixels(&b) <= most * f64::from(W * H), "{v}, {k}: {b:?}");
        }
        let mut worst = 0.0f64;
        every_keystone(|g, w, h| {
            let source = f64::from(w) * f64::from(h);
            // A pixel each way of rounding up.
            let (pw, ph) = g.plane_size(w, h);
            let most = f64::from(SIDE * pw + 1.0) * f64::from(SIDE * ph + 1.0) / source;
            let b = g.bounds(w, h);
            assert!(
                b.origin.0.is_finite()
                    && b.origin.1.is_finite()
                    && b.size.0 >= 1.0
                    && b.size.1 >= 1.0,
                "{g:?}: {b:?}"
            );
            assert!(pixels(&b) / source <= most, "{g:?}: {b:?}");
            worst = worst.max(pixels(&b) / source);
            // The plane's center, the source's own, is always inside.
            assert!(
                b.origin.0 <= pw / 2.0 && b.origin.1 <= ph / 2.0,
                "{g:?}: {b:?}"
            );
            let f = g.frame(w, h, None);
            assert!(
                f.origin.0 >= b.origin.0 - 0.5
                    && f.origin.1 >= b.origin.1 - 0.5
                    && f.origin.0 + f.size.0 <= b.origin.0 + b.size.0 + 1.0
                    && f.origin.1 + f.size.1 <= b.origin.1 + b.size.1 + 1.0,
                "{g:?}: the frame {f:?} outside the bounds {b:?}"
            );
            for c in with_crops(&g) {
                let f = c.frame(w, h, None);
                assert!(
                    f.origin.0.is_finite() && f.origin.1.is_finite(),
                    "{c:?}: {f:?}"
                );
                assert!(pixels(&f) / source <= most, "{c:?}: {f:?}");
            }
        });
        assert!(worst > 30.0, "the reach is used: {worst}");
    }

    /// The cut at the horizon, not only the reach, shapes the bounds:
    /// with an angle and a keystone far over, the corner past the
    /// horizon, which the reach alone would hold at the reach, gives
    /// way to where the source's edges cross the cut, short of it.
    #[test]
    fn the_cut_at_the_horizon_shapes_the_bounds() {
        for (v, k) in [(30.0, 0.0), (0.0, 40.0), (35.0, -35.0), (-30.0, 10.0)] {
            let g = Geometry {
                vertical: v,
                horizontal: k,
                angle: 45.0,
                ..Default::default()
            };
            let b = g.bounds(W, H);
            assert!(
                b.size.0 < BOUNDS_REACH * W - 1000.0 || b.size.1 < BOUNDS_REACH * H - 1000.0,
                "{v}, {k}: {b:?} is the reach both ways"
            );
            assert!(b.size.0 > W && b.size.1 > H, "{v}, {k}: {b:?}");
        }
    }

    /// `Geometry::fits` as it was before it held a crop within the
    /// bounds: the reference for the crops it was right about.
    fn fits_before(g: &Geometry, crop: &Crop, w: f32, h: f32) -> bool {
        let inside =
            |p: (f32, f32)| p.0 >= -0.01 && p.1 >= -0.01 && p.0 <= w + 0.01 && p.1 <= h + 0.01;
        let (pw, ph) = g.plane_size(w, h);
        let (x0, y0) = (crop.x * pw, crop.y * ph);
        let (x1, y1) = ((crop.x + crop.w) * pw, (crop.y + crop.h) * ph);
        [(x0, y0), (x1, y0), (x0, y1), (x1, y1)]
            .into_iter()
            .all(|p| g.in_front(p, w, h) && inside(g.to_source(p, w, h)))
    }

    /// A stored crop far out where both keystones stretch the source
    /// toward the horizon fitted it, and the frame and the export's
    /// buffer came out 32 million by 129 million pixels: a sidecar
    /// written by hand or imported was enough. It no longer fits, and
    /// is refitted as a crop a turn has left off the source is.
    #[test]
    fn a_stored_crop_out_toward_the_horizon_is_refitted() {
        let (w, h) = (8192.0f32, 5464.0f32);
        let far = Crop {
            x: 5398.8,
            y: -27635.7,
            w: 3950.0,
            h: 23688.0,
        };
        let g = Geometry {
            vertical: 40.0,
            horizontal: 40.0,
            crop: Some(far),
            ..Default::default()
        };
        assert!(fits_before(&g, &far, w, h), "it fitted");
        assert!(!g.fits(&far, w, h));
        let f = g.frame(w, h, None);
        let pixels = f64::from(f.size.0) * f64::from(f.size.1);
        assert!(pixels <= 64.0 * f64::from(w) * f64::from(h), "{f:?}");
        let refit = Geometry {
            crop: None,
            ..g.clone()
        };
        assert_eq!(
            g.effective_crop(w, h, None),
            refit.largest_fit((0.5, 0.5), w / h, w, h)
        );
    }

    /// At every slider position, the largest crop the old test let fit
    /// about points all over the source, in three shapes: the frame
    /// it makes is never more than 64 times the source's pixels.
    #[test]
    fn no_stored_crop_makes_a_frame_past_the_limit() {
        let mut worst = 0.0f64;
        for (w, h) in [(W, H), (H, W)] {
            for vi in -8..=8 {
                for ki in -8..=8 {
                    for angle in [0.0, 10.0, -30.0, 45.0] {
                        for turns in [0u8, 1] {
                            let g = Geometry {
                                turns,
                                angle,
                                vertical: vi as f32 * 5.0,
                                horizontal: ki as f32 * 5.0,
                                ..Default::default()
                            };
                            let b = g.bounds(w, h);
                            let (pw, ph) = g.plane_size(w, h);
                            let source = f64::from(w) * f64::from(h);
                            // Far past the bounds: the old test's reach.
                            let span = (b.size.0 / pw).max(b.size.1 / ph).max(1.0) * 1e4;
                            // About points of the source all over it, the
                            // stretched ones toward the horizon among them.
                            let along = [0.002f32, 0.05, 0.3, 0.5, 0.7, 0.95, 0.998];
                            for sx in along {
                                for sy in along {
                                    let p = g.to_plane((sx * w, sy * h), w, h);
                                    let (cx, cy) = (p.0 / pw, p.1 / ph);
                                    for (a, r) in [(1.0f32, 1.0f32), (4.0, 1.0), (1.0, 4.0)] {
                                        let at = |s: f32| Crop {
                                            x: cx - a * s / 2.0,
                                            y: cy - r * s / 2.0,
                                            w: a * s,
                                            h: r * s,
                                        };
                                        let fits = |s: f32| fits_before(&g, &at(s), w, h);
                                        if !fits(1e-4) {
                                            continue;
                                        }
                                        // Grown until it no longer fits,
                                        // then the largest that does.
                                        let (mut lo, mut hi) = (1e-4f32, 1e-4f32);
                                        while hi < span && fits(hi) {
                                            lo = hi;
                                            hi *= 2.0;
                                        }
                                        for _ in 0..24 {
                                            let mid = (lo + hi) / 2.0;
                                            if fits(mid) {
                                                lo = mid;
                                            } else {
                                                hi = mid;
                                            }
                                        }
                                        let c = Geometry {
                                            crop: Some(at(lo)),
                                            ..g.clone()
                                        };
                                        let f = c.frame(w, h, None);
                                        let px = f64::from(f.size.0) * f64::from(f.size.1);
                                        let most =
                                            f64::from(8.0 * pw + 1.0) * f64::from(8.0 * ph + 1.0);
                                        assert!(px <= most, "{c:?} on {w}x{h}: {f:?}");
                                        worst = worst.max(px / source);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(worst > 4.0, "the crops reach out: {worst}");
    }

    /// Every crop that lies on the plane's own rectangle fits exactly
    /// as it did, at every slider position: only crops out past the
    /// bounds' reach or their cut at the horizon are refitted.
    #[test]
    fn a_crop_on_the_plane_fits_as_it_did() {
        let mut seed = 0x0c40u64;
        let mut rnd = || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 40) as f32 / (1u64 << 24) as f32
        };
        let (mut fitted, mut checked) = (0, 0);
        every_keystone(|g, w, h| {
            for _ in 0..4 {
                let (x0, x1) = (rnd(), rnd());
                let (y0, y1) = (rnd(), rnd());
                let c = Crop {
                    x: x0.min(x1),
                    y: y0.min(y1),
                    w: (x1 - x0).abs(),
                    h: (y1 - y0).abs(),
                };
                let before = fits_before(&g, &c, w, h);
                assert_eq!(g.fits(&c, w, h), before, "{c:?} under {g:?} on {w}x{h}");
                fitted += usize::from(before);
                checked += 1;
            }
            // The whole plane, and a hair past it, as a drag to the
            // edge leaves a crop.
            for c in [
                Crop {
                    x: 0.0,
                    y: 0.0,
                    w: 1.0,
                    h: 1.0,
                },
                Crop {
                    x: -1e-4,
                    y: -1e-4,
                    w: 1.0 + 2e-4,
                    h: 1.0 + 2e-4,
                },
            ] {
                assert_eq!(g.fits(&c, w, h), fits_before(&g, &c, w, h), "{c:?} {g:?}");
            }
        });
        assert!(fitted > checked / 10, "{fitted} of {checked} fit");
    }

    /// Wherever no corner of the source came near the horizon and the
    /// bounds were within reach, they are what they were, to the bit:
    /// both keystones within 20 degrees at any angle, and either one
    /// alone over its whole range with no angle, among them.
    #[test]
    fn the_bounds_are_as_they_were_wherever_they_were_sane() {
        let (mut same, mut ordinary) = (0, 0);
        every_keystone(|g, w, h| {
            let before = bounds_before(&g, w, h);
            let (pw, ph) = g.plane_size(w, h);
            let m = g.matrix(w, h);
            let k = g.perspective(w, h);
            let front = [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)].iter().all(|c| {
                let (dx, dy) = (c.0 - w / 2.0, c.1 - h / 2.0);
                let (ux, uy) = (m[0][0] * dx + m[1][0] * dy, m[0][1] * dx + m[1][1] * dy);
                1.0 - k[0] * ux - k[1] * uy >= BOUNDS_FRONT
            });
            let within = before.size.0 <= BOUNDS_REACH * pw && before.size.1 <= BOUNDS_REACH * ph;
            let plain = (g.vertical.abs() <= 20.0 && g.horizontal.abs() <= 20.0)
                || (g.angle == 0.0 && (g.vertical == 0.0 || g.horizontal == 0.0));
            if plain {
                ordinary += 1;
                assert!(
                    front && within,
                    "an ordinary position cut: {g:?} on {w}x{h}"
                );
            }
            if front && within {
                assert_eq!(g.bounds(w, h), before, "{g:?} on {w}x{h}");
                same += 1;
            }
        });
        assert!(ordinary > 10_000, "{ordinary} ordinary positions");
        assert!(same > ordinary, "{same} the same");
    }

    #[test]
    fn the_keystone_turns_and_mirrors_with_the_picture() {
        let g = Geometry {
            angle: 4.0,
            vertical: 18.0,
            horizontal: -9.0,
            ..Default::default()
        };
        let close =
            |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1e-1 && (a.1 - b.1).abs() < 1e-1;
        // Turned a quarter counter-clockwise, a point of the new
        // plane is the old plane's point a quarter clockwise of it.
        let t = g.turned(1);
        assert_eq!((t.horizontal, t.vertical), (-18.0, -9.0));
        for p in [(100.0f32, 300.0f32), (H - 50.0, W - 20.0), (2000.0, 2500.0)] {
            let old = (W - p.1, p.0);
            assert!(close(t.to_source(p, W, H), g.to_source(old, W, H)), "{p:?}");
        }
        let t2 = g.turned(2);
        for p in [(100.0f32, 300.0f32), (W - 20.0, H - 50.0)] {
            let old = (W - p.0, H - p.1);
            assert!(close(t2.to_source(p, W, H), g.to_source(old, W, H)));
        }
        assert_eq!(g.turned(1).turned(3), g);
        assert_eq!(g.turned(3).turned(1), g);
        // Mirrored, a point of the new plane is the old plane's point
        // across the axis.
        let m = g.flipped(false);
        assert_eq!((m.horizontal, m.vertical), (9.0, 18.0));
        for p in [(100.0f32, 300.0f32), (W - 20.0, H - 50.0)] {
            let old = (W - p.0, p.1);
            assert!(close(m.to_source(p, W, H), g.to_source(old, W, H)), "{p:?}");
        }
        let v = g.flipped(true);
        assert_eq!((v.horizontal, v.vertical), (-9.0, -18.0));
        for p in [(100.0f32, 300.0f32), (W - 20.0, H - 50.0)] {
            let old = (p.0, H - p.1);
            assert!(close(v.to_source(p, W, H), g.to_source(old, W, H)), "{p:?}");
        }
        assert_eq!(m.flipped(false), g);
        assert_eq!(v.flipped(true), g);
    }

    /// Two strokes along lines that should run `axis`'s way, drawn on
    /// the plane of `g` and handed back in source pixels: what the
    /// guide tool sees when the user traces two building edges on a
    /// picture that `g` has already straightened.
    fn strokes(g: &Geometry, axis: Guide, w: f32, h: f32) -> (Stroke, Stroke) {
        let (pw, ph) = g.plane_size(w, h);
        let at = |u: f32, t: f32| match axis {
            Guide::Vertical => g.to_source((u * pw, t * ph), w, h),
            Guide::Horizontal => g.to_source((t * pw, u * ph), w, h),
        };
        // Two lines a third of the plane apart, each spanning the
        // middle three fifths of it: a stroke a user could draw.
        ([at(0.3, 0.2), at(0.3, 0.8)], [at(0.7, 0.8), at(0.7, 0.2)])
    }

    #[test]
    fn two_guided_strokes_give_the_turn_and_the_tilt() {
        // The picture the strokes are drawn on is turned and keystoned
        // already; the solve reads only the quarter turns and the
        // mirror from it, and must find the rest back.
        for base in [
            Geometry::default(),
            Geometry {
                turns: 1,
                ..Default::default()
            },
            Geometry {
                flip: true,
                ..Default::default()
            },
            Geometry {
                turns: 3,
                flip: true,
                ..Default::default()
            },
        ] {
            for axis in [Guide::Vertical, Guide::Horizontal] {
                let mut worst: f32 = 0.0;
                for &turn in &[-10.0f32, -6.5, -1.0, 0.0, 1.0, 6.5, 10.0] {
                    for &tilt in &[-30.0f32, -18.0, -5.0, 0.0, 5.0, 18.0, 30.0] {
                        // The other axis's keystone is set too: it must
                        // not disturb this one's answer.
                        let g = Geometry {
                            angle: turn,
                            vertical: if axis == Guide::Vertical { tilt } else { 12.0 },
                            horizontal: if axis == Guide::Vertical { 12.0 } else { tilt },
                            ..base.clone()
                        };
                        let (a, b) = strokes(&g, axis, W, H);
                        let got = base.guided_by(a, b, axis, W, H).expect("a solution");
                        worst = worst
                            .max((got.angle - turn).abs())
                            .max((got.tilt - tilt).abs());
                        assert!(
                            (got.angle - turn).abs() < 0.05 && (got.tilt - tilt).abs() < 0.05,
                            "{axis:?} turn {turn} tilt {tilt} gave {got:?} (turns {}, flip {})",
                            base.turns,
                            base.flip
                        );
                        // And the lines are then straight up or across:
                        // the two ends of each stroke share a plane
                        // coordinate on the other axis.
                        let mut fixed = g.clone();
                        fixed.angle = got.angle;
                        match axis {
                            Guide::Vertical => fixed.vertical = got.tilt,
                            Guide::Horizontal => fixed.horizontal = got.tilt,
                        }
                        for s in [a, b] {
                            let p0 = fixed.to_plane(s[0], W, H);
                            let p1 = fixed.to_plane(s[1], W, H);
                            let off = match axis {
                                Guide::Vertical => (p0.0 - p1.0).abs(),
                                Guide::Horizontal => (p0.1 - p1.1).abs(),
                            };
                            assert!(off < 2.0, "{axis:?} {turn} {tilt}: {off} px out of true");
                        }
                    }
                }
                assert!(worst < 0.05, "worst {worst} for {axis:?}");
            }
        }
    }

    #[test]
    fn four_guided_strokes_give_the_turn_both_tilts_and_the_shear() {
        let based = |turns, flip, stretch| Geometry {
            turns,
            flip,
            stretch,
            ..Default::default()
        };
        let mut cases = Vec::new();
        for angle in [-30.0f32, -6.5, 0.0, 10.0] {
            for vertical in [-30.0f32, 0.0, 18.0] {
                for horizontal in [-18.0f32, 0.0, 30.0] {
                    for shear in [-15.0f32, 0.0, 6.0] {
                        cases.push([angle, vertical, horizontal, shear]);
                    }
                }
            }
        }
        for base in [
            based(0, false, 0.0),
            based(1, false, 0.0),
            based(0, true, 0.0),
            based(3, true, 0.0),
            // A stretch in force is kept, and allowed for.
            based(0, false, 60.0),
            based(1, true, -90.0),
        ] {
            let set = |[angle, vertical, horizontal, shear]: [f32; 4]| Geometry {
                angle,
                vertical,
                horizontal,
                shear,
                ..base.clone()
            };
            // What else is in force when they are drawn does not come
            // into the answer.
            let drawn_on = set([3.0, -7.0, 11.0, 4.0]);
            for &want in &cases {
                let g = set(want);
                let (a, b) = strokes(&g, Guide::Vertical, W, H);
                let (c, d) = strokes(&g, Guide::Horizontal, W, H);
                let got = drawn_on
                    .guided_by_four([a, b, c, d], W, H)
                    .expect("a solution");
                let got = [got.angle, got.vertical, got.horizontal, got.shear];
                for (got, want) in got.iter().zip(want) {
                    assert!((got - want).abs() < 0.05, "{got}, not {want}: {g:?}");
                }
                // All four lines true at once.
                let fixed = set(got);
                let ends = |s: Stroke| s.map(|p| fixed.to_plane(p, W, H));
                for [p, q] in [a, b].map(ends) {
                    assert!((p.0 - q.0).abs() < 2.0, "{p:?} {q:?} {g:?}");
                }
                for [p, q] in [c, d].map(ends) {
                    assert!((p.1 - q.1).abs() < 2.0, "{p:?} {q:?} {g:?}");
                }
            }
        }
    }

    /// Where two strokes' lines meet, homogeneous in source pixels, as
    /// the detector gives a family's point.
    fn meet(a: Stroke, b: Stroke) -> [f64; 3] {
        let line = |s: Stroke| {
            let [(x0, y0), (x1, y1)] = s.map(|(x, y)| (f64::from(x), f64::from(y)));
            [y0 - y1, x1 - x0, x0 * y1 - x1 * y0]
        };
        let (l, m) = (line(a), line(b));
        let v = [
            l[1] * m[2] - l[2] * m[1],
            l[2] * m[0] - l[0] * m[2],
            l[0] * m[1] - l[1] * m[0],
        ];
        let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        v.map(|x| x / n)
    }

    /// The source's own lines, as two vanishing points, set what the
    /// four-line guide would; the family upright is the one the quarter
    /// turns stand up, and what is in force does not come into it.
    #[test]
    fn auto_perspective_sets_what_the_lines_ask() {
        let based = |turns, flip, stretch| Geometry {
            turns,
            flip,
            stretch,
            ..Default::default()
        };
        for base in [
            based(0, false, 0.0),
            based(1, false, 0.0),
            based(2, true, 0.0),
            based(3, true, 30.0),
        ] {
            let set = |[angle, vertical, horizontal, shear]: [f32; 4]| Geometry {
                angle,
                vertical,
                horizontal,
                shear,
                ..base.clone()
            };
            let in_force = set([3.0, -7.0, 11.0, 4.0]);
            for want in [
                [0.0f32, 0.0, 0.0, 0.0],
                [-2.5, 18.0, 0.0, 0.0],
                [4.0, -12.0, 9.0, 3.0],
                [0.5, 25.0, -20.0, -4.0],
            ] {
                let g = set(want);
                let (a, b) = strokes(&g, Guide::Vertical, W, H);
                let (c, d) = strokes(&g, Guide::Horizontal, W, H);
                let (up, flat) = (meet(a, b), meet(c, d));
                let (along_x, along_y) = if base.turns % 2 == 1 {
                    (up, flat)
                } else {
                    (flat, up)
                };
                let got = in_force
                    .auto_perspective(Some(along_x), Some(along_y), W, H)
                    .expect("a solution");
                let got = [got.angle, got.vertical, got.horizontal, got.shear];
                for (got, want) in got.iter().zip(want) {
                    assert!((got - want).abs() < 0.05, "{got}, not {want}: {g:?}");
                }
                // The uprights alone: the turn and the vertical tilt,
                // the rest nothing.
                if want[2] == 0.0 && want[3] == 0.0 {
                    let (x, y) = if base.turns % 2 == 1 {
                        (Some(up), None)
                    } else {
                        (None, Some(up))
                    };
                    let got = in_force.auto_perspective(x, y, W, H).expect("a solution");
                    assert!((got.angle - want[0]).abs() < 0.05, "{got:?}");
                    assert!((got.vertical - want[1]).abs() < 0.05, "{got:?}");
                    assert_eq!((got.horizontal, got.shear), (0.0, 0.0));
                }
            }
        }
    }

    /// Two families no turn and shear in range make true at once fall
    /// back to the uprights; no family at all is no answer.
    #[test]
    fn auto_perspective_past_its_reach_keeps_the_uprights() {
        let g = Geometry {
            angle: 2.0,
            vertical: 15.0,
            ..Default::default()
        };
        let (a, b) = strokes(&g, Guide::Vertical, W, H);
        // Level lines that lean 25 degrees: a turn and a shear in range,
        // but far more shear than squares up a facade.
        let (s, c) = 25.0f64.to_radians().sin_cos();
        let level = [c, s, 0.0];
        let got = Geometry::default()
            .auto_perspective(Some(level), Some(meet(a, b)), W, H)
            .expect("the uprights' answer");
        assert!((got.angle - 2.0).abs() < 0.05, "{got:?}");
        assert!((got.vertical - 15.0).abs() < 0.05, "{got:?}");
        assert_eq!((got.horizontal, got.shear), (0.0, 0.0));
        // The same slant alone, a stair's rail with nothing upright: a
        // turn of 25 degrees is not set.
        assert_eq!(
            Geometry::default().auto_perspective(Some(level), None, W, H),
            None
        );
        assert_eq!(Geometry::default().auto_perspective(None, None, W, H), None);
        // A point at the center has no direction from it.
        let center = [f64::from(W) / 2.0, f64::from(H) / 2.0, 1.0];
        assert_eq!(
            Geometry::default().auto_perspective(None, Some(center), W, H),
            None
        );
    }

    /// Two uprights and two levels, in that order.
    fn four([a, b]: [Stroke; 2], [c, d]: [Stroke; 2]) -> [Stroke; 4] {
        [a, b, c, d]
    }

    /// Every order of four things.
    fn orders() -> Vec<[usize; 4]> {
        let mut all = Vec::new();
        for n in 0..256 {
            let o = [n / 64, n / 16 % 4, n / 4 % 4, n % 4];
            if (0..4).all(|i| o.contains(&i)) {
                all.push(o);
            }
        }
        assert_eq!(all.len(), 24);
        all
    }

    /// A window's sides, its head, and its sill, drawn in every order,
    /// set what made them lean: windows about the picture, the strokes
    /// from corner to corner and short of them, over turns, tilts, and
    /// shears, under quarter turns, a mirror, and a stretch.
    #[test]
    fn four_strokes_in_any_order_give_one_answer() {
        let based = |turns, flip, stretch| Geometry {
            turns,
            flip,
            stretch,
            ..Default::default()
        };
        let orders = orders();
        let mut drawn = 0;
        for base in [
            based(0, false, 0.0),
            based(1, false, 0.0),
            based(0, true, 0.0),
            based(3, true, 0.0),
            based(0, false, 60.0),
            based(1, true, -90.0),
        ] {
            for angle in [-30.0f32, -6.5, 0.0, 10.0] {
                for vertical in [-30.0f32, 0.0, 18.0] {
                    for horizontal in [-18.0f32, 0.0, 30.0] {
                        for shear in [-15.0f32, 0.0, 6.0] {
                            let g = Geometry {
                                angle,
                                vertical,
                                horizontal,
                                shear,
                                ..base.clone()
                            };
                            let (pw, ph) = g.plane_size(W, H);
                            // The middle, a corner's, a side's, and one
                            // with the center on its frame.
                            for [x0, y0, x1, y1] in [
                                [0.3f32, 0.3, 0.7, 0.7],
                                [0.55, 0.1, 0.9, 0.45],
                                [0.1, 0.25, 0.4, 0.8],
                                [0.5, 0.5, 0.8, 0.85],
                            ] {
                                for short in [0.0f32, 0.15] {
                                    let (dx, dy) = ((x1 - x0) * short, (y1 - y0) * short);
                                    let at = |x: f32, y: f32| g.to_source((x * pw, y * ph), W, H);
                                    let lines = [
                                        [at(x0, y0 + dy), at(x0, y1 - dy)],
                                        [at(x1, y1 - dy), at(x1, y0 + dy)],
                                        [at(x0 + dx, y0), at(x1 - dx, y0)],
                                        [at(x0 + dx, y1), at(x1 - dx, y1)],
                                    ];
                                    for o in &orders {
                                        let got = base
                                            .guided_by_four(o.map(|i| lines[i]), W, H)
                                            .unwrap_or_else(|why| panic!("{why:?} {o:?} {g:?}"));
                                        for (got, want) in [
                                            (got.angle, angle),
                                            (got.vertical, vertical),
                                            (got.horizontal, horizontal),
                                            (got.shear, shear),
                                        ] {
                                            assert!(
                                                (got - want).abs() < 0.05,
                                                "{got}, not {want}: {o:?} {g:?}"
                                            );
                                        }
                                        drawn += 1;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(drawn, 6 * 108 * 4 * 2 * 24);
    }

    /// Uprights then levels answer to the bit as that pairing alone
    /// does, the way the guide solved them when it knew no other.
    #[test]
    fn uprights_then_levels_answer_as_they_did() {
        for angle in [-44.0f32, -30.0, 0.0, 12.5, 44.0] {
            for vertical in [-39.0f32, 0.0, 21.0] {
                for horizontal in [-27.0f32, 0.0, 39.0] {
                    for shear in [-18.0f32, 0.0, 7.0] {
                        let g = Geometry {
                            angle,
                            vertical,
                            horizontal,
                            shear,
                            ..Default::default()
                        };
                        let (a, b) = strokes(&g, Guide::Vertical, W, H);
                        let (c, d) = strokes(&g, Guide::Horizontal, W, H);
                        let (up, flat) = (g.vanishing(a, b, W, H), g.vanishing(c, d, W, H));
                        let (alone, _) = g.four_at(up.unwrap(), flat.unwrap(), W, H).unwrap();
                        let got = g.guided_by_four([a, b, c, d], W, H).expect("a solution");
                        let bits = |g: GuidedFour| {
                            [g.angle, g.vertical, g.horizontal, g.shear].map(f32::to_bits)
                        };
                        assert_eq!(bits(got), bits(alone), "{g:?}");
                    }
                }
            }
        }
    }

    /// Near the turn's limit a stretch lets the same two pairs answer
    /// either way up, the other with less to move: the two drawn first
    /// stand up, as they did before the order was free.
    #[test]
    fn a_stretch_near_the_turns_limit_keeps_the_first_two_upright() {
        let g = Geometry {
            turns: 1,
            stretch: -81.0,
            angle: 37.8,
            vertical: -27.9,
            horizontal: -15.4,
            shear: -17.7,
            ..Default::default()
        };
        let (a, b) = strokes(&g, Guide::Vertical, W, H);
        let (c, d) = strokes(&g, Guide::Horizontal, W, H);
        let meet = |a, b| g.vanishing(a, b, W, H).unwrap();
        // The other way up answers too, and moves less.
        let (alone, moved) = g.four_at(meet(a, b), meet(c, d), W, H).unwrap();
        let (_, less) = g.four_at(meet(c, d), meet(a, b), W, H).unwrap();
        assert!(less < moved - 0.1, "{less} {moved}");
        let got = g.guided_by_four([a, b, c, d], W, H).expect("a solution");
        assert_eq!(got, alone);
        for (got, want) in [
            (got.angle, g.angle),
            (got.vertical, g.vertical),
            (got.horizontal, g.horizontal),
            (got.shear, g.shear),
        ] {
            assert!((got - want).abs() < 0.05, "{got}, not {want}");
        }
    }

    /// Lines with no two families in them are refused in every order,
    /// and never set a turn.
    #[test]
    fn four_strokes_of_one_family_are_refused_in_any_order() {
        let g = Geometry::default();
        // Fences: parallel, fanned, and crossing at a slant of a few
        // degrees, upright and level.
        let fans: [[f32; 4]; 3] = [
            [0.0, 0.0, 0.0, 0.0],
            [-6.0, -2.0, 2.0, 6.0],
            [6.0, -5.0, 4.0, -7.0],
        ];
        for fan in fans {
            for flat in [false, true] {
                let mut n = 0.0f32;
                let lines = fan.map(|lean| {
                    n += 1.0;
                    let (s, c) = lean.to_radians().sin_cos();
                    [-1000.0f32, 1000.0].map(|t| {
                        let (along, across) = (t * c, (n - 2.4) * 700.0 + t * s);
                        if flat {
                            (W / 2.0 + along, H / 2.0 + across)
                        } else {
                            (W / 2.0 + across, H / 2.0 + along)
                        }
                    })
                });
                for o in orders() {
                    assert_eq!(
                        g.guided_by_four(o.map(|i| lines[i]), W, H),
                        Err(FourRefused::PastLimits),
                        "{o:?} {fan:?}"
                    );
                }
            }
        }
        // Four near uprights, none 6 degrees off plumb, that some way
        // of dealing them would square up with a turn near 40: only
        // their running nearly one way refuses them.
        let near = [
            [(5213.0, 1547.0), (5257.0, 2160.0)],
            [(4641.0, 1570.0), (4542.0, 2895.0)],
            [(1899.0, 1014.0), (1935.0, 2707.0)],
            [(1856.0, 1837.0), (1816.0, 3171.0)],
        ];
        for o in orders() {
            assert_eq!(
                g.guided_by_four(o.map(|i| near[i]), W, H),
                Err(FourRefused::PastLimits),
                "{o:?}"
            );
        }
        // A side traced twice and never its opposite: one line, said
        // whichever strokes they are.
        let side = [(1000.0, 500.0), (1000.0, 3500.0)];
        let again = [(1000.0, 3000.0), (1000.0, 900.0)];
        let head = [(1100.0, 600.0), (5000.0, 700.0)];
        let sill = [(1100.0, 3400.0), (5000.0, 3300.0)];
        for o in orders() {
            let want = if o[0] < 2 && o[1] < 2 {
                FourRefused::First
            } else {
                FourRefused::Later
            };
            let lines = o.map(|i| [side, again, head, sill][i]);
            assert_eq!(g.guided_by_four(lines, W, H), Err(want), "{o:?}");
        }
    }

    #[test]
    fn four_strokes_out_of_reach_are_refused() {
        let g = Geometry::default();
        let upright = [
            [(1000.0, 500.0), (1000.0, 3500.0)],
            [(5000.0, 500.0), (5000.0, 3500.0)],
        ];
        let level = [
            [(500.0, 1000.0), (5500.0, 1000.0)],
            [(500.0, 3000.0), (5500.0, 3000.0)],
        ];
        // True already: nothing to do.
        let got = g
            .guided_by_four(four(upright, level), W, H)
            .expect("a solution");
        for v in [got.angle, got.vertical, got.horizontal, got.shear] {
            assert!(v.abs() < 1e-4, "{got:?}");
        }
        // One line twice, in either pair or across them.
        let refused = |a, b| g.guided_by_four(four(a, b), W, H).unwrap_err();
        assert!(g.guides_read(upright, W, H) && !g.guides_read([upright[0]; 2], W, H));
        assert_eq!(refused([upright[0]; 2], level), FourRefused::First);
        assert_eq!(refused(upright, [level[0]; 2]), FourRefused::Later);
        assert_eq!(refused(upright, upright), FourRefused::Later);
        // An upright and a level crossing at the center are two lines.
        let cross = [
            [(W / 2.0, 500.0), (W / 2.0, 3500.0)],
            [(500.0, H / 2.0), (5500.0, H / 2.0)],
        ];
        assert!(g.guides_differ(cross, W, H) && !g.guides_read(cross, W, H));
        assert!(!g.guides_differ([cross[0]; 2], W, H));
        // Two ways 45 degrees apart: a shear past its limit.
        let slanted = [
            [(1000.0, 1000.0), (3000.0, 3000.0)],
            [(3000.0, 1000.0), (5000.0, 3000.0)],
        ];
        assert_eq!(refused(slanted, level), FourRefused::PastLimits);
    }

    #[test]
    fn a_tilt_past_its_limit_leaves_the_other_pair_true() {
        // Strokes half of the way from two corners to where the lines
        // meet, `to` from the center.
        let toward = |to: (f32, f32), from: [(f32, f32); 2]| {
            let to = (W / 2.0 + to.0, H / 2.0 + to.1);
            from.map(|p| [p, ((p.0 + to.0) / 2.0, (p.1 + to.1) / 2.0)])
        };
        let out = |g: &Geometry, s: Stroke| {
            let [p, q] = s.map(|p| g.to_plane(p, W, H));
            ((p.0 - q.0).abs(), (p.1 - q.1).abs())
        };
        let feet = [(1500.0, 3500.0), (4500.0, 3500.0)];
        let sides = [(1000.0, 500.0), (1000.0, 3500.0)];
        // A vertical tilt of about 50 degrees, and then a horizontal
        // one, the other well inside its limit and a shear between.
        for (up, flat, vertical_held) in [
            ((-400.0, -1678.0), (8242.0, 600.0), true),
            ((-1300.0, -5495.0), (2517.0, 183.0), false),
        ] {
            let (upright, level) = (toward(up, feet), toward(flat, sides));
            let got = Geometry::default()
                .guided_by_four(four(upright, level), W, H)
                .expect("a solution");
            let held = if vertical_held {
                (got.vertical, got.horizontal)
            } else {
                (got.horizontal, got.vertical)
            };
            assert!(
                held.0.abs() == MAX_TILT && held.1.abs() < MAX_TILT,
                "{got:?}"
            );
            assert!(got.shear.abs() > 2.0, "{got:?}");
            let fixed = Geometry {
                angle: got.angle,
                vertical: got.vertical,
                horizontal: got.horizontal,
                shear: got.shear,
                ..Default::default()
            };
            if vertical_held {
                assert!(level.iter().all(|&s| out(&fixed, s).1 < 2.0), "{got:?}");
            } else {
                assert!(upright.iter().all(|&s| out(&fixed, s).0 < 2.0), "{got:?}");
            }
        }
    }

    #[test]
    fn a_short_shaky_stroke_still_lands_within_a_third_of_a_degree() {
        // What a hand costs: strokes over a seventh of the plane with
        // both ends nudged by up to two pixels either way.
        let mut seed = 12345u32;
        let mut rnd = move || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            ((seed >> 8) as f32 / 8388608.0 - 1.0) * 2.0
        };
        let mut worst: f32 = 0.0;
        for &turn in &[-8.0f32, 0.0, 5.0] {
            for &tilt in &[-25.0f32, -6.0, 0.0, 6.0, 25.0] {
                let g = Geometry {
                    angle: turn,
                    vertical: tilt,
                    ..Default::default()
                };
                let mut stroke = |u: f32| {
                    let ends = [
                        g.to_source((u * W, 0.425 * H), W, H),
                        g.to_source((u * W, 0.575 * H), W, H),
                    ];
                    ends.map(|(x, y)| (x + rnd(), y + rnd()))
                };
                let (a, b) = (stroke(0.3), stroke(0.7));
                let got = Geometry::default()
                    .guided_by(a, b, Guide::Vertical, W, H)
                    .expect("a solution");
                worst = worst
                    .max((got.angle - turn).abs())
                    .max((got.tilt - tilt).abs());
            }
        }
        assert!(worst < 0.3, "worst {worst} degrees");
    }

    #[test]
    fn parallel_strokes_set_the_turn_alone() {
        // No vanishing point: the tilt is nothing and the turn is the
        // lines' own, folded to the nearer quarter.
        let g = Geometry::default();
        let got = g
            .guided_by(
                [(1000.0, 500.0), (1100.0, 3500.0)],
                [(4000.0, 500.0), (4100.0, 3500.0)],
                Guide::Vertical,
                W,
                H,
            )
            .expect("a solution");
        assert_eq!(got.tilt, 0.0);
        // The lines lean 100 across in 3000 down, which is a turn of
        // that much clockwise to stand them up.
        assert!(
            (got.angle + (100.0f32 / 3000.0).atan().to_degrees()).abs() < 1e-3,
            "{got:?}"
        );
        // The same pair read as horizontals: upright is a quarter turn
        // from flat, and the turn is past the limit, so it clamps.
        let flat = g
            .guided_by(
                [(1000.0, 500.0), (1100.0, 3500.0)],
                [(4000.0, 500.0), (4100.0, 3500.0)],
                Guide::Horizontal,
                W,
                H,
            )
            .expect("a solution");
        assert_eq!(flat.tilt, 0.0);
        assert_eq!(flat.angle, MAX_ANGLE);
    }

    #[test]
    fn a_guide_refuses_what_it_cannot_read() {
        let g = Geometry::default();
        let good = [(1000.0, 500.0), (1100.0, 3500.0)];
        // A stroke of no length.
        assert!(
            g.guided_by(good, [(2000.0, 1000.0); 2], Guide::Vertical, W, H)
                .is_none()
        );
        // Both strokes on the one line.
        assert!(
            g.guided_by(
                good,
                [(1050.0, 2000.0), (1080.0, 2900.0)],
                Guide::Vertical,
                W,
                H
            )
            .is_none()
        );
        // Lines crossing at the center: a tilt of a quarter turn.
        assert!(
            g.guided_by(
                [(2000.0, 1000.0), (4000.0, 3000.0)],
                [(4000.0, 1000.0), (2000.0, 3000.0)],
                Guide::Vertical,
                W,
                H
            )
            .is_none()
        );
    }

    #[test]
    fn aspects_and_handles() {
        assert_eq!(Aspect::Free.ratio(W, H, false), None);
        assert!((Aspect::Original.ratio(W, H, false).unwrap() - 1.5).abs() < 1e-6);
        assert!((Aspect::Original.ratio(W, H, true).unwrap() - 1.0 / 1.5).abs() < 1e-6);
        // A frame shot on end keeps its way up: "Original" on it is
        // portrait with the flag still false, which is what a crop of
        // it going straight to landscape was.
        assert!((Aspect::Original.ratio(H, W, false).unwrap() - 1.0 / 1.5).abs() < 1e-6);
        assert!((Aspect::Original.ratio(H, W, true).unwrap() - 1.5).abs() < 1e-6);
        // The names the panel's list is made of, and their inverses.
        assert_eq!(Aspect::from_name("Free", ""), Aspect::Free);
        assert_eq!(Aspect::from_name("Original", ""), Aspect::Original);
        assert_eq!(Aspect::from_name("16:9", ""), PRESETS[5].1);
        assert_eq!(Aspect::from_name("what", ""), Aspect::Free);
        assert_eq!(Aspect::Free.name(), ("Free", None));
        assert_eq!(Aspect::Original.name(), ("Original", None));
        assert_eq!(PRESETS[7].1.name(), ("65:24", None));
        // 7:5 and 16:10 are named too, not shown as a custom ratio.
        for name in ["7:5", "16:10"] {
            let preset = Aspect::from_name(name, "");
            assert_ne!(preset, Aspect::Free, "{name}");
            assert_eq!(preset.name(), (name, None), "{name}");
        }
        // A 5:7 typed in the Custom box before 7:5 was listed stays
        // Custom 5:7, so reading the panel back gives the same ratio;
        // read long side first, it frames the crop 7:5 does.
        let typed = Aspect::Ratio { w: 5.0, h: 7.0 };
        assert_eq!(typed.name(), ("Custom", Some("5:7".into())));
        assert_eq!(Aspect::from_name("Custom", "5:7"), typed);
        assert_eq!(
            typed.ratio(6000.0, 4000.0, true),
            Aspect::from_name("7:5", "").ratio(6000.0, 4000.0, true)
        );
        assert_eq!(
            Aspect::Ratio { w: 7.0, h: 3.0 }.name(),
            ("Custom", Some("7:3".into()))
        );
        // A custom box reads four ways, and a side at nothing or text
        // that will not read leaves the aspect free.
        for text in ["65:24", "65/24", "65x24", "65X24", " 65 : 24 "] {
            assert_eq!(
                Aspect::parse_ratio(text),
                Some(Aspect::Ratio { w: 65.0, h: 24.0 }),
                "{text}"
            );
        }
        assert_eq!(
            Aspect::parse_ratio("2.7"),
            Some(Aspect::Ratio { w: 2.7, h: 1.0 })
        );
        // Nor does a side past the floats, which would write `null`.
        for text in [
            "", "0:1", "1:0", "-3:2", "wide", "3:", "inf:1", "1:inf", "inf", "1e39", "NaN", "nan:1",
        ] {
            assert_eq!(Aspect::parse_ratio(text), None, "{text}");
            assert_eq!(Aspect::from_name("Custom", text), Aspect::Free, "{text}");
        }
        // A named ratio is written landscape whichever way the frame
        // is, and only the flag turns it.
        let wide = PRESETS.iter().find(|(n, _)| *n == "65:24").unwrap().1;
        assert!((wide.ratio(W, H, false).unwrap() - 65.0 / 24.0).abs() < 1e-6);
        assert!((wide.ratio(H, W, false).unwrap() - 65.0 / 24.0).abs() < 1e-6);
        assert!((wide.ratio(H, W, true).unwrap() - 24.0 / 65.0).abs() < 1e-6);
        // And the largest fit on a frame shot on end is the frame.
        let upright = Geometry {
            aspect: Aspect::Original,
            ..Default::default()
        };
        let whole = upright.effective_crop(H, W, None);
        assert!(
            (whole.w - 1.0).abs() < 1e-3 && (whole.h - 1.0).abs() < 1e-3,
            "{whole:?}"
        );
        // A square crop at the center of a 3:2 frame.
        let g = Geometry::default();
        let sq = g.largest_fit((0.5, 0.5), 1.0, W, H);
        assert!(
            (sq.h - 1.0).abs() < 1e-3 && (sq.w * W - H).abs() < 1.0,
            "{sq:?}"
        );
        // Dragging the right edge with the aspect held keeps it square
        // about the middle.
        let d = sq.dragged(Handle::Right, -0.1, 0.0, Some(1.0), W, H);
        assert!((d.w * W - d.h * H).abs() < 1.0, "{d:?}");
        assert!((d.center().1 - 0.5).abs() < 1e-6);
        // A corner drag free changes both; a move changes neither size.
        let free = sq.dragged(Handle::BottomRight, -0.1, -0.1, None, W, H);
        assert!(free.w < sq.w && free.h < sq.h);
        let moved = sq.dragged(Handle::Move, 0.05, 0.0, None, W, H);
        assert_eq!((moved.w, moved.h), (sq.w, sq.h));
        assert!(!g.fits(
            &Crop {
                x: 0.9,
                y: 0.0,
                w: 0.2,
                h: 0.2
            },
            W,
            H
        ));
        assert!(Handle::from_index(8) == Some(Handle::Move) && Handle::from_index(9).is_none());
    }

    #[test]
    fn a_ratio_picked_takes_the_planes_way_up_once() {
        let three_two = Aspect::from_name("3:2", "");
        let four_three = Aspect::from_name("4:3", "");
        let crop = Some(Crop {
            x: 0.1,
            y: 0.1,
            w: 0.5,
            h: 0.5,
        });
        // A frame shot on end, nothing held: 3:2 picked is tall.
        let upright = Geometry::default().with_aspect(three_two, H, W, None);
        assert!(upright.portrait && upright.aspect == three_two);
        let (pw, ph) = upright.plane_size(H, W);
        assert!(upright.aspect.ratio(pw, ph, upright.portrait).unwrap() < 1.0);
        // A landscape frame, or one turned on its side by the edit,
        // takes it landscape, from "Original" as from free.
        let original = Geometry {
            aspect: Aspect::Original,
            portrait: true,
            crop,
            ..Default::default()
        };
        assert!(!original.with_aspect(three_two, W, H, None).portrait);
        let turned = Geometry {
            turns: 1,
            ..Default::default()
        };
        assert!(!turned.with_aspect(three_two, H, W, None).portrait);
        assert!(turned.with_aspect(three_two, W, H, None).portrait);
        // One ratio over another keeps the flag, whichever way it was
        // turned by hand; with no crop to keep the way up of, the
        // plane's is taken again.
        let held = Geometry {
            aspect: three_two,
            portrait: false,
            crop,
            ..Default::default()
        };
        assert!(!held.with_aspect(four_three, H, W, None).portrait);
        let flipped = Geometry {
            portrait: true,
            ..held.clone()
        };
        assert!(flipped.with_aspect(four_three, W, H, None).portrait);
        let uncropped = Geometry {
            crop: None,
            ..held.clone()
        };
        assert!(uncropped.with_aspect(four_three, H, W, None).portrait);
        // The same aspect again is no pick at all.
        assert_eq!(flipped.with_aspect(three_two, W, H, None), flipped);
        // "Original" is the frame's own shape, flag off; free leaves it.
        assert!(!flipped.with_aspect(Aspect::Original, H, W, None).portrait);
        assert!(flipped.with_aspect(Aspect::Free, H, W, None).portrait);
        // A source of no size says nothing about which way up.
        assert!(
            !Geometry::default()
                .with_aspect(three_two, 0.0, 0.0, None)
                .portrait
        );
    }

    /// A square holds no way up: picked, it clears the flag, even on
    /// a frame shot on end; a flag left on one reads as off when a
    /// ratio is picked over it; and a quarter turn leaves it be.
    #[test]
    fn a_square_holds_no_way_up() {
        let square = Aspect::from_name("1:1", "");
        let three_two = Aspect::from_name("3:2", "");
        assert!(square.is_square() && !three_two.is_square());
        assert!(Aspect::Ratio { w: 2.0, h: 2.0 }.is_square());
        assert!(!Aspect::Free.is_square() && !Aspect::Original.is_square());
        let crop = Some(Crop {
            x: 0.1,
            y: 0.1,
            w: 0.5,
            h: 0.5,
        });
        let tall = Geometry {
            aspect: Aspect::from_name("5:4", ""),
            portrait: true,
            crop,
            ..Default::default()
        };
        assert!(!tall.with_aspect(square, W, H, None).portrait);
        assert!(!Geometry::default().with_aspect(square, H, W, None).portrait);
        let saved = Geometry {
            aspect: square,
            portrait: true,
            crop,
            ..Default::default()
        };
        assert!(!saved.with_aspect(three_two, W, H, None).portrait);
        // Read and left alone, it is as it was saved.
        assert_eq!(saved.with_aspect(square, W, H, None), saved);
        assert!(saved.turned(1).portrait);
    }

    #[test]
    fn a_drag_past_the_edge_slides_along_it() {
        let g = Geometry::default();
        // A move pushed well past the right edge ends flush with it,
        // and the height it was at is kept.
        let start = Crop {
            x: 0.6,
            y: 0.3,
            w: 0.3,
            h: 0.3,
        };
        let m = g.drag_within(&start, Handle::Move, 0.9, 0.0, None, (W, H));
        assert!((m.x + m.w - 1.0).abs() < 1e-3, "{m:?}");
        assert!((m.y - start.y).abs() < 1e-6, "{m:?}");
        assert_eq!((m.w, m.h), (start.w, start.h));
        // Pushed into that edge at an angle, it still takes the whole
        // of the drag down.
        let d = g.drag_within(&start, Handle::Move, 0.9, 0.2, None, (W, H));
        assert!((d.x + d.w - 1.0).abs() < 1e-3, "{d:?}");
        assert!((d.y - (start.y + 0.2)).abs() < 1e-3, "{d:?}");
    }

    #[test]
    fn a_handle_dragged_out_stops_on_the_edge() {
        let g = Geometry::default();
        // A square crop, in pixels, of a 3:2 source.
        let start = Crop {
            x: 0.5,
            y: 0.2,
            w: 0.2,
            h: 0.3,
        };
        let c = g.drag_within(&start, Handle::BottomRight, 0.5, 0.5, Some(1.0), (W, H));
        assert!(g.fits(&c, W, H), "{c:?}");
        assert!((c.x + c.w - 1.0).abs() < 1e-3, "{c:?}");
        assert!(c.w > start.w && c.h > start.h, "{c:?}");
        // The aspect is still held: as many pixels across as down.
        assert!((c.w * W - c.h * H).abs() < 1.0, "{c:?}");
        // A drag that fits is passed through whole.
        let small = g.drag_within(&start, Handle::BottomRight, 0.05, 0.0, Some(1.0), (W, H));
        assert_eq!(
            small,
            start.dragged(Handle::BottomRight, 0.05, 0.0, Some(1.0), W, H)
        );
    }

    #[test]
    fn a_drawn_crop_runs_free_from_its_anchor_to_the_pointer() {
        let g = Geometry::default();
        let c = g.drawn((0.2, 0.3), (0.6, 0.5), None, W, H).unwrap();
        assert!(
            (c.x - 0.2).abs() < 1e-6 && (c.y - 0.3).abs() < 1e-6,
            "{c:?}"
        );
        assert!(
            (c.w - 0.4).abs() < 1e-6 && (c.h - 0.2).abs() < 1e-6,
            "{c:?}"
        );
    }

    #[test]
    fn a_drawn_crop_holds_the_aspect_asked_for() {
        let g = Geometry::default();
        // A mostly vertical reach with a wide aspect: the height is
        // the one reached, and the width grows past what was dragged
        // to keep the ratio.
        let c = g.drawn((0.1, 0.1), (0.14, 0.5), Some(2.0), W, H).unwrap();
        assert!((c.h - 0.4).abs() < 1e-6, "{c:?}");
        assert!(((c.w * W) / (c.h * H) - 2.0).abs() < 1e-3, "{c:?}");
        // And the other way about: a mostly horizontal reach with a
        // tall aspect grows the height instead.
        let c = g.drawn((0.4, 0.4), (0.5, 0.42), Some(0.5), W, H).unwrap();
        assert!((c.w - 0.1).abs() < 1e-6, "{c:?}");
        assert!(((c.w * W) / (c.h * H) - 0.5).abs() < 1e-3, "{c:?}");
    }

    #[test]
    fn a_drawn_crop_flips_past_its_anchor_instead_of_stopping_there() {
        let g = Geometry::default();
        // Dragged up and to the left of the anchor: the anchor is now
        // the bottom right corner, not a wall the rectangle stops at.
        let c = g.drawn((0.6, 0.6), (0.3, 0.4), None, W, H).unwrap();
        assert!(
            (c.x - 0.3).abs() < 1e-6 && (c.y - 0.4).abs() < 1e-6,
            "{c:?}"
        );
        assert!(
            (c.w - 0.3).abs() < 1e-6 && (c.h - 0.2).abs() < 1e-6,
            "{c:?}"
        );
        // A continuous drag that crosses the anchor on the way: the
        // rectangle at the end reflects only where the pointer ended
        // up, not anything it passed through.
        let mid = g.drawn((0.5, 0.5), (0.7, 0.6), None, W, H).unwrap();
        assert!((mid.x - 0.5).abs() < 1e-6 && (mid.w - 0.2).abs() < 1e-6);
        let past = g.drawn((0.5, 0.5), (0.3, 0.6), None, W, H).unwrap();
        assert!(
            (past.x - 0.3).abs() < 1e-6 && (past.w - 0.2).abs() < 1e-6,
            "{past:?}"
        );
    }

    #[test]
    fn a_drawn_crop_never_falls_under_the_minimum() {
        let g = Geometry::default();
        // A straight vertical drag, free: the width would be zero
        // without a floor, and `frame` would export a sliver.
        let c = g.drawn((0.3, 0.3), (0.3, 0.32), None, W, H).unwrap();
        assert!(c.w > 0.0, "{c:?}");
        let f = g.frame(W, H, None);
        assert!(f.size.0 >= 1.0, "{f:?}");
        // Too small a reach either way: floored on both axes, not a
        // sliver the other way either.
        let c = g.drawn((0.3, 0.3), (0.301, 0.301), None, W, H).unwrap();
        assert!(c.w > 0.003 && c.h > 0.003, "{c:?}");
        // Held to an aspect near an edge: still floored, not the
        // 0.01x0.01 a shrink with no floor left it at.
        let c = g
            .drawn((0.99, 0.99), (0.991, 0.991), Some(1.0), W, H)
            .unwrap();
        assert!(c.w > 0.003 && c.h > 0.003, "{c:?}");
    }

    #[test]
    fn a_free_drawn_crop_past_an_edge_slides_along_it() {
        let g = Geometry::default();
        // Past the right edge on one axis only: that axis clamps to
        // the edge and the other keeps the whole of its own reach,
        // rather than both shrinking together as an aspect would.
        let c = g.drawn((0.1, 0.1), (1.2, 0.95), None, W, H).unwrap();
        assert!((c.x + c.w - 1.0).abs() < 1e-3, "{c:?}");
        assert!((c.h - 0.85).abs() < 1e-3, "{c:?}");
    }

    #[test]
    fn a_press_off_the_source_is_pulled_onto_it_or_refused() {
        let g = Geometry::default();
        // Just past the top left corner: pulled onto the source, not
        // off it, and a draw from there stays free.
        let a = g.anchored((-0.05, -0.05), W, H).unwrap();
        assert!(g.fits(
            &Crop {
                x: a.0,
                y: a.1,
                w: 0.0,
                h: 0.0
            },
            W,
            H
        ));
        assert!(a.0 >= -0.01 && a.1 >= -0.01, "{a:?}");
        let c = g.drawn(a, (0.5, 0.4), None, W, H).unwrap();
        assert!(g.fits(&c, W, H), "{c:?}");

        // A small turn: a point just inside the plane's own corner is
        // in a wedge the turn cut away, off the source though it is
        // within the unit square. Pulled onto the source all the same.
        let turned = Geometry {
            angle: 3.0,
            ..Default::default()
        };
        assert!(!turned.fits(
            &Crop {
                x: 0.005,
                y: 0.005,
                w: 0.0,
                h: 0.0
            },
            W,
            H
        ));
        let a = turned.anchored((0.005, 0.005), W, H).unwrap();
        assert!(turned.fits(
            &Crop {
                x: a.0,
                y: a.1,
                w: 0.0,
                h: 0.0
            },
            W,
            H
        ));

        // An empty source: nothing is on it, not even the center.
        assert!(g.anchored((0.5, 0.5), 0.0, 0.0).is_none());
        assert!(g.drawn((0.1, 0.1), (0.5, 0.5), None, 0.0, 0.0).is_none());
    }

    #[test]
    fn anchored_finds_the_nearest_point_not_a_point_toward_the_center() {
        let g = Geometry::default();
        // Right of the picture at a fifth of the way down: the
        // nearest point is straight across, at the same height, not
        // pulled down toward the middle by a line to the center.
        let a = g.anchored((1.1, 0.2), W, H).unwrap();
        assert!(
            (a.0 - 1.0).abs() < 1e-4 && (a.1 - 0.2).abs() < 1e-4,
            "{a:?}"
        );
        // Straight out from the top right corner: the corner itself,
        // not a point a line to the center would have found.
        let a = g.anchored((1.5, 0.0), W, H).unwrap();
        assert!(
            (a.0 - 1.0).abs() < 1e-4 && (a.1 - 0.0).abs() < 1e-4,
            "{a:?}"
        );
        // A small turn: the nearest point to a corner of the unit
        // square a wedge the turn cut away sits near the edge it is
        // closest to, not pulled a tenth of the way toward the
        // middle the way a line to the center would.
        let turned = Geometry {
            angle: 3.0,
            ..Default::default()
        };
        let a = turned.anchored((0.005, 0.005), W, H).unwrap();
        assert!(a.0 < 0.02 && a.1 < 0.06, "{a:?} is not near the edge");
    }

    /// The nearest point to a press just outside a corner of a turned
    /// source can be that corner itself, where no upright rectangle
    /// of even the minimum fits any way round — every one pokes out
    /// one side or another of a shape that has already turned away
    /// from the axes there. `anchored` has to step in from it rather
    /// than hand back a point nothing can ever be drawn from.
    #[test]
    fn anchored_steps_in_from_a_corner_nothing_can_be_drawn_from() {
        let turned = Geometry {
            angle: 3.0,
            ..Default::default()
        };
        for p in [(1.02, 0.99), (-0.02, -0.02)] {
            let a = turned.anchored(p, W, H).unwrap();
            assert!(
                turned.drawn(a, a, None, W, H).is_some(),
                "{p:?} -> {a:?} still draws nothing"
            );
            assert!(
                turned.drawn(a, (0.5, 0.5), None, W, H).is_some(),
                "{p:?} -> {a:?} cannot even draw toward the middle"
            );
        }
        // The same under a keystone, near a corner it also pulls out
        // of true.
        let keystoned = Geometry {
            vertical: 35.0,
            horizontal: -35.0,
            ..Default::default()
        };
        let p = (-0.02, -0.02);
        let a = keystoned.anchored(p, W, H).unwrap();
        assert!(
            keystoned.drawn(a, a, None, W, H).is_some(),
            "{p:?} -> {a:?} still draws nothing"
        );
        assert!(
            keystoned.drawn(a, (0.5, 0.5), None, W, H).is_some(),
            "{p:?} -> {a:?} cannot even draw toward the middle"
        );
    }

    /// A press at, or just past, the right or bottom edge, dragged
    /// further out still: the floor a handle's own drag would apply
    /// going the pointer's way hangs the rectangle off the edge, the
    /// same shape the first round's wiped crop took at the corners.
    /// `drawn` has to turn the floor inward instead, or refuse.
    #[test]
    fn a_drawn_crop_floors_inward_at_a_letterbox_edge() {
        let g = Geometry::default();
        // Pressed past the right edge and dragged further out still:
        // anchored to the edge, then drawn with no room to its right,
        // so the rectangle the reach asks for lands to its left.
        let anchor = g.anchored((1.1, 0.2), W, H).unwrap();
        let c = g.drawn(anchor, (1.05, 0.7), None, W, H).unwrap();
        assert!(g.fits(&c, W, H), "{c:?}");
        assert!(c.x + c.w <= anchor.0 + 1e-3, "{c:?} hangs off the edge");

        // Pressed just inside the edge, close enough that even the
        // floor going right does not fit: the same, at the reach's
        // own size once flipped, not shrunk to the floor besides.
        let c = g.drawn((0.995, 0.5), (1.2, 0.7), None, W, H).unwrap();
        assert!(g.fits(&c, W, H), "{c:?}");
        assert!(
            (c.h - 0.2).abs() < 1e-3,
            "{c:?} shrank on its free axis too"
        );

        // Exactly on the edge, dragged with no horizontal reach at
        // all: still turns inward rather than a sliver hanging out.
        let c = g.drawn((1.0, 0.5), (1.0, 0.2), None, W, H).unwrap();
        assert!(g.fits(&c, W, H), "{c:?}");

        // Held to an aspect, at the bottom right corner: floors
        // inward on both axes together, the aspect still held.
        let c = g.drawn((1.0, 1.0), (1.05, 1.03), Some(1.5), W, H).unwrap();
        assert!(g.fits(&c, W, H), "{c:?}");
        assert!((c.w * W / (c.h * H) - 1.5).abs() < 1e-2, "{c:?}");

        // The same, turned 3°: the mapping differs but the contract
        // does not — whatever comes back still fits.
        let turned = Geometry {
            angle: 3.0,
            ..Default::default()
        };
        let anchor = turned.anchored((1.02, 0.5), W, H).unwrap();
        let c = turned.drawn(anchor, (1.1, 0.6), None, W, H).unwrap();
        assert!(turned.fits(&c, W, H), "{c:?}");
    }

    /// Every crop `drawn` hands back fits the source it was drawn on
    /// — the hard requirement a letterbox press broke — over a grid
    /// of anchors (on the source already, or pulled onto it from past
    /// every edge and corner) and pointers (short reaches, reaches
    /// well past the far side, and everything between), free and held
    /// to two aspects, upright, turned a quarter, turned 3°, and
    /// keystoned. And every anchor `anchored` accepts is one a crop
    /// can actually be drawn from: at least a drag toward the plane's
    /// own center has to find something, or `anchored` handed back a
    /// point nothing can ever be drawn from, which is what let a
    /// press just outside a corner of a turned source draw nothing at
    /// all and go unnoticed the first time this test was written,
    /// since it only ever checked `Some` results, never that there
    /// were any.
    #[test]
    fn every_drawn_crop_fits_and_every_anchor_can_draw_toward_the_middle() {
        let raw: Vec<f32> = vec![-0.3, -0.02, 0.0, 0.3, 0.5, 0.7, 1.0, 1.02, 1.3];
        for g in [
            Geometry::default(),
            Geometry {
                angle: 3.0,
                ..Default::default()
            },
            Geometry {
                turns: 1,
                ..Default::default()
            },
            Geometry {
                vertical: 20.0,
                horizontal: -15.0,
                ..Default::default()
            },
        ] {
            let anchors: Vec<(f32, f32)> = raw
                .iter()
                .flat_map(|&x| raw.iter().map(move |&y| (x, y)))
                .filter_map(|p| g.anchored(p, W, H))
                .collect();
            for &anchor in &anchors {
                assert!(
                    g.drawn(anchor, (0.5, 0.5), None, W, H).is_some(),
                    "{g:?} anchor {anchor:?} cannot draw toward the middle"
                );
                for &tx in &raw {
                    for &ty in &raw {
                        for ratio in [None, Some(1.5f32), Some(0.5f32)] {
                            if let Some(c) = g.drawn(anchor, (tx, ty), ratio, W, H) {
                                assert!(
                                    g.fits(&c, W, H),
                                    "{g:?} anchor {anchor:?} to ({tx},{ty}) ratio {ratio:?}: {c:?}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_drawn_crop_shrinks_to_the_frame_and_keeps_its_aspect() {
        let g = Geometry::default();
        // Reaching well past the source's edge: clamped to it, the
        // anchor still a corner, the aspect still held.
        let c = g.drawn((0.8, 0.5), (1.6, 1.6), Some(1.0), W, H).unwrap();
        assert!(g.fits(&c, W, H), "{c:?}");
        assert!(
            (c.x - 0.8).abs() < 1e-3 && (c.y - 0.5).abs() < 1e-3,
            "{c:?}"
        );
        assert!((c.w * W - c.h * H).abs() < 1.0, "{c:?}");
        assert!((c.x + c.w - 1.0).abs() < 1e-3, "{c:?}");
    }

    /// A 4:3 develop, 5184 by 3888, and the camera's 3:2 frame of it:
    /// the middle band, 216 rows off the top and the bottom.
    const FW: f32 = 5184.0;
    const FH: f32 = 3888.0;
    const BAND: Crop = Crop {
        x: 0.0,
        y: 216.0 / 3888.0,
        w: 1.0,
        h: 3456.0 / 3888.0,
    };

    fn close(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 0.51 && (a.1 - b.1).abs() < 0.51
    }

    /// No crop on a frame the camera framed at 3:2 is the camera's
    /// frame: the band, 5184 by 3456, centered. A crop set to the whole
    /// sensor is the whole sensor, and a frame the camera framed nothing
    /// of is as it was.
    #[test]
    fn no_crop_is_the_cameras_frame_and_a_whole_crop_is_the_sensor() {
        let g = Geometry::default();
        let f = g.frame(FW, FH, Some(BAND));
        assert_eq!(f.size, (5184.0, 3456.0));
        assert!(close(f.origin, (0.0, 216.0)), "{f:?}");
        assert!(!g.is_identity_on(FW, FH, Some(BAND)));
        assert!(g.is_identity_on(FW, FH, None), "no camera frame");
        assert_eq!(g.frame(FW, FH, None).size, (FW, FH));
        let whole = Geometry {
            crop: Some(Crop {
                x: 0.0,
                y: 0.0,
                w: 1.0,
                h: 1.0,
            }),
            ..Geometry::default()
        };
        assert_eq!(whole.frame(FW, FH, Some(BAND)).size, (FW, FH));
        assert_eq!(
            whole.effective_crop(FW, FH, Some(BAND)),
            whole.crop.unwrap()
        );
        // A crop of its own wins whatever the camera framed.
        let set = Geometry {
            crop: Some(Crop {
                x: 0.1,
                y: 0.1,
                w: 0.5,
                h: 0.5,
            }),
            ..Geometry::default()
        };
        assert_eq!(set.frame(FW, FH, Some(BAND)), set.frame(FW, FH, None));
        // A ratio over no crop is the user's framing (§666): fitted
        // about the camera frame's center over the whole sensor, as
        // picking that ratio in Crop fits it.
        let ratio = Geometry {
            aspect: Aspect::Ratio { w: 1.0, h: 1.0 },
            ..Geometry::default()
        };
        assert_eq!(ratio.frame(FW, FH, Some(BAND)).size, (3888.0, 3888.0));
    }

    /// The camera's frame turns with the picture: the edit's quarter
    /// turns and mirror stand the band on end in the plane, and the
    /// source on end (a frame shot on end, the tag turning the develop)
    /// takes the frame on end with it.
    #[test]
    fn the_cameras_frame_turns_with_the_picture() {
        for turns in 0..4u8 {
            for flip in [false, true] {
                let g = Geometry {
                    turns,
                    flip,
                    ..Geometry::default()
                };
                let f = g.frame(FW, FH, Some(BAND));
                let want = if turns % 2 == 1 {
                    (3456.0, 5184.0)
                } else {
                    (5184.0, 3456.0)
                };
                assert_eq!(f.size, want, "turns {turns} flip {flip}");
                let o = if turns % 2 == 1 {
                    (216.0, 0.0)
                } else {
                    (0.0, 216.0)
                };
                assert!(close(f.origin, o), "turns {turns} flip {flip}: {f:?}");
            }
        }
        // On end: the develop is 3888 by 5184 and the band runs down it.
        let down = Crop {
            x: BAND.y,
            y: 0.0,
            w: BAND.h,
            h: 1.0,
        };
        let f = Geometry::default().frame(FH, FW, Some(down));
        assert_eq!(f.size, (3456.0, 5184.0));
        assert!(close(f.origin, (216.0, 0.0)), "{f:?}");
    }

    /// Straightened, the camera's frame is no longer on the source: the
    /// largest of its 3:2 about its center that is, as a crop of that
    /// shape is fitted, never larger than the frame.
    #[test]
    fn an_angle_fits_the_cameras_shape_inside_the_source() {
        let g = Geometry {
            angle: 3.0,
            ..Geometry::default()
        };
        let c = g.effective_crop(FW, FH, Some(BAND));
        assert!(g.fits(&c, FW, FH), "{c:?}");
        let ratio = c.w * FW / (c.h * FH);
        assert!((ratio - 1.5).abs() < 1e-3, "{ratio}");
        assert!(c.w < 1.0 && c.h < BAND.h, "{c:?}");
        assert!(close(c.center(), BAND.center()));
    }

    /// Original on a frame the camera framed holds the camera's shape:
    /// a drag holds 3:2 and the Portrait switch stands it on end; a
    /// ratio picked there takes the camera frame's way up.
    #[test]
    fn original_holds_the_cameras_shape() {
        let original = Geometry {
            aspect: Aspect::Original,
            ..Geometry::default()
        };
        assert!((original.ratio(FW, FH, Some(BAND)).unwrap() - 1.5).abs() < 1e-5);
        assert_eq!(original.ratio(FW, FH, None), Some(FW / FH));
        assert_eq!(original.frame(FW, FH, Some(BAND)).size, (5184.0, 3456.0));
        let stood = Geometry {
            portrait: true,
            ..original.clone()
        };
        let f = stood.frame(FW, FH, Some(BAND));
        assert!((f.size.0 / f.size.1 - 2.0 / 3.0).abs() < 1e-3, "{f:?}");
        assert_eq!(f.size.1, FH);
        // A 3:4 frame of the 4:3 sensor stands on end: a 3:2 picked
        // over it is tall.
        let tall = Crop {
            x: (1.0 - 0.5625) / 2.0,
            y: 0.0,
            w: 0.5625,
            h: 1.0,
        };
        let three_two = Aspect::Ratio { w: 3.0, h: 2.0 };
        assert!(
            Geometry::default()
                .with_aspect(three_two, FW, FH, Some(tall))
                .portrait
        );
        assert!(
            !Geometry::default()
                .with_aspect(three_two, FW, FH, None)
                .portrait
        );
    }

    /// Original turned by the Portrait switch over no crop takes the
    /// camera frame's shape on end.
    #[test]
    fn a_portrait_original_over_no_crop_stands_the_cameras_shape_on_end() {
        // §666's Portrait switch over Original turns the picture's own
        // shape: on a frame the camera framed at 3:2 that is 2:3 now,
        // where it was the sensor's 3:4.
        let stood = Geometry {
            aspect: Aspect::Original,
            portrait: true,
            ..Geometry::default()
        };
        assert_eq!(stood.frame(FW, FH, None).size, (2916.0, 3888.0));
        assert_eq!(stood.frame(FW, FH, Some(BAND)).size, (2592.0, 3888.0));
        assert!(stood.framed_by_camera(Some(BAND)));
    }

    /// A crop of the user's that no longer fits is refitted as it was
    /// before the camera's frame was read, the frame no part of it.
    #[test]
    fn a_stored_crop_refitted_takes_no_camera_frame() {
        let g = Geometry {
            aspect: Aspect::Original,
            angle: 5.0,
            crop: Some(Crop {
                x: 0.0,
                y: 0.0,
                w: 1.0,
                h: 1.0,
            }),
            ..Geometry::default()
        };
        assert!(!g.fits(&g.crop.unwrap(), FW, FH));
        assert_eq!(
            g.effective_crop(FW, FH, Some(BAND)),
            g.effective_crop(FW, FH, None)
        );
        let f = g.frame(FW, FH, Some(BAND));
        assert_eq!(f, g.frame(FW, FH, None));
        assert!((f.size.0 / f.size.1 - FW / FH).abs() < 1e-3, "{f:?}");
        assert!(!g.framed_by_camera(Some(BAND)));
    }

    /// A ratio over no crop on a frame the camera framed about the
    /// picture's center fits exactly as with no camera frame, to the
    /// bit, whatever the turn, the angle, the ratio, and the Portrait
    /// switch; so its key stays the edit's own. About a frame off
    /// center it follows the frame.
    #[test]
    fn a_ratio_over_no_crop_about_a_centered_frame_is_as_without_one() {
        let bits = |c: Crop| [c.x, c.y, c.w, c.h].map(f32::to_bits);
        for turns in 0..4u8 {
            for angle in [0.0, 2.5] {
                for (w, h) in [(16.0, 9.0), (4.0, 5.0), (1.0, 1.0), (3.0, 2.0)] {
                    for portrait in [false, true] {
                        let g = Geometry {
                            turns,
                            angle,
                            aspect: Aspect::Ratio { w, h },
                            portrait,
                            ..Geometry::default()
                        };
                        assert_eq!(
                            bits(g.effective_crop(FW, FH, Some(BAND))),
                            bits(g.effective_crop(FW, FH, None)),
                            "turns {turns} angle {angle} {w}:{h} portrait {portrait}"
                        );
                        assert!(!g.framed_by_camera(Some(BAND)));
                    }
                }
            }
        }
        let off = Crop { y: 0.0, ..BAND };
        let g = Geometry {
            aspect: Aspect::Ratio { w: 16.0, h: 9.0 },
            ..Geometry::default()
        };
        assert_ne!(
            g.effective_crop(FW, FH, Some(off)),
            g.effective_crop(FW, FH, None)
        );
        assert!(g.framed_by_camera(Some(off)));
    }

    /// For a renderer that takes a whole geometry: the camera's frame
    /// set as the crop where none is, the same frame; a crop of the
    /// user's kept as it is, the camera's frame no part of it; and a
    /// geometry that leaves the source whole left alone.
    #[test]
    fn a_geometry_resolved_for_a_renderer_frames_alike() {
        let g = Geometry {
            turns: 1,
            ..Geometry::default()
        };
        let resolved = g.decided_at(FW, FH, Some(BAND));
        assert!(resolved.crop.is_some());
        assert_eq!(resolved.frame(FW, FH, None), g.frame(FW, FH, Some(BAND)));
        let plain = g.decided_at(FW, FH, None);
        assert_eq!(plain.frame(FW, FH, None), g.frame(FW, FH, None));
        let set = Geometry {
            crop: Some(BAND),
            ..Geometry::default()
        };
        assert_eq!(set.decided_at(FW, FH, Some(BAND)).crop, Some(BAND));
        assert_eq!(
            Geometry::default().decided_at(FW, FH, None),
            Geometry::default()
        );
    }

    /// Width over height of `c` in pixels of a plane `pw` by `ph`.
    fn pixel_ratio(c: Crop, pw: f32, ph: f32) -> f32 {
        c.w * pw / (c.h * ph)
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    fn near4(a: Crop, b: Crop) -> bool {
        near(a.x, b.x) && near(a.y, b.y) && near(a.w, b.w) && near(a.h, b.h)
    }

    /// A frame of `shape` under its frame turn, facing as `facing` says.
    fn stood(shape: f32, facing: Facing) -> Stood {
        Stood {
            shape: Some(shape),
            facing: Some(facing),
        }
    }

    /// A frame of `shape` whose facing is not known.
    fn unfaced(shape: f32) -> Stood {
        Stood {
            shape: Some(shape),
            facing: None,
        }
    }

    /// A point of a picture (fractions) as the picture is shown after
    /// `f`: the square's own map, apart from [`Facing`]'s arithmetic.
    fn shown(f: Facing, (x, y): (f32, f32)) -> (f32, f32) {
        let (mut x, mut y) = if f.mirrored { (1.0 - x, y) } else { (x, y) };
        for _ in 0..f.quarters {
            // A quarter counter-clockwise: the top left goes to the
            // bottom left.
            (x, y) = (y, 1.0 - x);
        }
        (x, y)
    }

    /// The part of the scene (the sensor's picture, fractions) a crop
    /// shown on a frame facing `f` covers.
    fn scene(f: Facing, c: Crop) -> Crop {
        let back = f.inverse();
        let (a, b) = (shown(back, (c.x, c.y)), shown(back, (c.x + c.w, c.y + c.h)));
        Crop {
            x: a.0.min(b.0),
            y: a.1.min(b.1),
            w: (a.0 - b.0).abs(),
            h: (a.1 - b.1).abs(),
        }
    }

    #[test]
    fn a_facing_is_what_the_render_and_the_camera_tag_do() {
        use greycard_core::raw::{FocusPoint, Orientation};
        let p = (0.2, 0.7);
        // An edit's: its plane point over the source point the
        // render's own map finds.
        for turns in 0..4 {
            for flip in [false, true] {
                let g = Geometry {
                    turns,
                    flip,
                    ..Geometry::default()
                };
                let (w, h) = (300.0, 200.0);
                let (pw, ph) = g.plane_size(w, h);
                let s = g.to_source((p.0 * pw, p.1 * ph), w, h);
                let back = shown(Facing::of_edit(&g).inverse(), p);
                assert!(near(s.0 / w, back.0) && near(s.1 / h, back.1), "{g:?}");
            }
        }
        // A camera's tag: as the camera's own frame is turned by it.
        let tags = [
            Orientation::Normal,
            Orientation::FlipHorizontal,
            Orientation::Rotate180,
            Orientation::FlipVertical,
            Orientation::Transpose,
            Orientation::Rotate90,
            Orientation::Transverse,
            Orientation::Rotate270,
        ];
        for o in tags {
            let point = FocusPoint {
                area: [p.0, p.1, 0.0, 0.0],
                aspect: 1.5,
            };
            let [x, y, _, _] = point.oriented(o);
            let got = shown(Facing::of_orientation(o), p);
            assert!(near(got.0, x) && near(got.1, y), "{o:?}");
        }
        // The arithmetic: then and inverse.
        for q in 0..4 {
            for m in [false, true] {
                let f = Facing {
                    quarters: q,
                    mirrored: m,
                };
                assert_eq!(f.then(f.inverse()), Facing::default());
                for q2 in 0..4 {
                    for m2 in [false, true] {
                        let g = Facing {
                            quarters: q2,
                            mirrored: m2,
                        };
                        let (a, b) = (shown(g, shown(f, p)), shown(f.then(g), p));
                        assert!(near(a.0, b.0) && near(a.1, b.1));
                    }
                }
            }
        }
    }

    #[test]
    fn a_crop_laid_on_a_frame_facing_alike_is_the_same_fractions() {
        let from = Geometry {
            crop: Some(Crop::of([0.1, 0.2, 0.5, 0.6])),
            aspect: Aspect::Free,
            angle: 2.0,
            vertical: 7.0,
            ..Geometry::default()
        };
        let onto = Geometry {
            horizontal: -3.0,
            ..Geometry::default()
        };
        // Known facings or not, the same shape facing alike takes the
        // same fractions; the frame's own keystone stays and none of
        // the source's comes.
        for (at, onto_at) in [
            (unfaced(1.5), unfaced(1.5)),
            (stood(1.5, Facing::default()), stood(1.5, Facing::default())),
        ] {
            let laid = from.crop_laid(at, &onto, onto_at).unwrap();
            assert_eq!(laid.crop, from.crop);
            // Its keystone keeps its own angle.
            assert_eq!(laid.angle, 0.0);
            assert_eq!(laid.aspect, Aspect::Free);
            assert_eq!((laid.turns, laid.flip), (0, false));
            assert_eq!((laid.vertical, laid.horizontal), (0.0, -3.0));
            let plain = from.crop_laid(at, &Geometry::default(), onto_at).unwrap();
            assert!(plain.same_crop(&from));
        }
        // A held ratio on a frame of the same shape: fractions too.
        let held = Geometry {
            crop: Some(Crop::of([0.2, 0.1, 0.6, 0.6])),
            aspect: Aspect::Ratio { w: 3.0, h: 2.0 },
            ..Geometry::default()
        };
        let at = stood(1.5, Facing::default());
        assert_eq!(held.crop_laid(at, &onto, at).unwrap().crop, held.crop);
        // No crop goes as no crop, its aspect with it.
        let none = Geometry {
            aspect: Aspect::Ratio { w: 1.0, h: 1.0 },
            ..Geometry::default()
        };
        let mut cropped = onto.clone();
        cropped.crop = Some(Crop::of([0.0, 0.0, 0.5, 0.5]));
        let laid = none.crop_laid(at, &cropped, at).unwrap();
        assert_eq!(laid.crop, None);
        assert_eq!(laid.aspect, none.aspect);
        // A shape not known, either side: nothing laid.
        assert_eq!(from.crop_laid(Stood::default(), &onto, at), None);
        assert_eq!(from.crop_laid(at, &onto, Stood::default()), None);
    }

    #[test]
    fn a_crop_keeps_its_part_of_the_scene_whatever_the_turns_and_mirrors() {
        // The scene's left, on a 3:2 frame with no turns, onto the same
        // scene turned three quarters (a quarter clockwise): its left
        // is at the top, and so is the crop.
        let left = Geometry {
            crop: Some(Crop::of([0.0, 0.0, 0.3, 1.0])),
            ..Geometry::default()
        };
        let three = Geometry {
            turns: 3,
            ..Geometry::default()
        };
        let at = stood(1.5, Facing::default());
        let laid = left.crop_laid(at, &three, at).unwrap();
        assert!(
            near4(laid.crop.unwrap(), Crop::of([0.0, 0.0, 1.0, 0.3])),
            "{laid:?}"
        );
        // Every difference of turns and of mirrors, either side: the
        // same part of the scene, a held ratio still its ratio, the
        // angle mirrored with the picture.
        for s_turns in 0..4 {
            for s_flip in [false, true] {
                for t_turns in 0..4 {
                    for t_flip in [false, true] {
                        let mut from = Geometry {
                            aspect: Aspect::Ratio { w: 4.0, h: 5.0 },
                            portrait: true,
                            turns: s_turns,
                            flip: s_flip,
                            ..Geometry::default()
                        };
                        // A tall 4:5 crop off the source's center, at
                        // its ratio on the plane it is shown on.
                        let (spw, sph) = from.plane_size(1.5, 1.0);
                        let w = 0.3;
                        let c = Crop {
                            x: 0.05,
                            y: 0.1,
                            w,
                            h: w * spw / (4.0 / 5.0) / sph,
                        };
                        from.crop = Some(c);
                        // The source's crop is drawn on its shown plane:
                        // the same scene shape seen through its turns.
                        let from_at = stood(1.5, Facing::default());
                        let onto = Geometry {
                            turns: t_turns,
                            flip: t_flip,
                            ..Geometry::default()
                        };
                        let laid = from.crop_laid(from_at, &onto, from_at).unwrap();
                        let what = format!("{s_turns} {s_flip} onto {t_turns} {t_flip}");
                        let want = scene(Facing::of_edit(&from), c);
                        let got = scene(Facing::of_edit(&onto), laid.crop.unwrap());
                        assert!(near4(got, want), "{what}: {got:?} {want:?}");
                        let (pw, ph) = onto.plane_size(1.5, 1.0);
                        assert!(
                            near(
                                pixel_ratio(laid.crop.unwrap(), pw, ph),
                                laid.aspect.ratio(pw, ph, laid.portrait).unwrap()
                            ),
                            "{what}"
                        );
                        let angled = Geometry {
                            angle: 3.0,
                            crop: None,
                            ..from.clone()
                        };
                        let laid = angled.crop_laid(from_at, &onto, from_at).unwrap();
                        let want = if s_flip == t_flip { 3.0 } else { -3.0 };
                        assert_eq!(laid.angle, want, "{what}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_crop_onto_a_frame_the_camera_held_on_end_keeps_its_scene() {
        use greycard_core::raw::Orientation;
        // A 3:2 sensor; the target held a quarter clockwise, its tag
        // saying so, no turns of its own: shown 2:3.
        let held = Facing::of_orientation(Orientation::Rotate90);
        let wide = stood(1.5, Facing::default());
        let tall = stood(2.0 / 3.0, held);
        let c = Crop::of([0.6, 0.1, 0.35, 0.5]);
        let from = Geometry {
            crop: Some(c),
            ..Geometry::default()
        };
        let laid = from.crop_laid(wide, &Geometry::default(), tall).unwrap();
        let got = scene(held, laid.crop.unwrap());
        assert!(near4(got, c), "{got:?}");
        // And back the other way round.
        let tall_crop = laid.clone();
        let back = tall_crop
            .crop_laid(tall, &Geometry::default(), wide)
            .unwrap();
        assert!(near4(back.crop.unwrap(), c), "{back:?}");
        // The tag's turn and an edit's are one: a frame held on end and
        // turned back by its edit faces as the sensor does.
        let turned_back = Geometry {
            turns: 1,
            ..Geometry::default()
        };
        let laid = from.crop_laid(wide, &turned_back, tall).unwrap();
        assert!(near4(laid.crop.unwrap(), c), "{laid:?}");
    }

    #[test]
    fn a_crop_onto_a_frame_standing_the_other_way_turns_when_facing_is_not_known() {
        // A wide 16:9 crop of a 3:2 landscape frame.
        let (pw, ph) = (1.5, 1.0);
        let mut c = Crop::of([0.1, 0.25, 0.8, 0.0]);
        c.h = c.w * pw / (16.0 / 9.0) / ph;
        let from = Geometry {
            crop: Some(c),
            aspect: Aspect::Ratio { w: 16.0, h: 9.0 },
            ..Geometry::default()
        };
        let laid = from
            .crop_laid(unfaced(1.5), &Geometry::default(), unfaced(2.0 / 3.0))
            .unwrap();
        assert!(laid.portrait, "the ratio stands up");
        let got = laid.crop.unwrap();
        let want = Geometry {
            crop: Some(c),
            ..Geometry::default()
        }
        .turned(1)
        .crop
        .unwrap();
        assert_eq!(got, want);
        assert!(near(pixel_ratio(got, 2.0 / 3.0, 1.0), 9.0 / 16.0));
        // Back onto a landscape frame it lands where it was.
        let back = laid
            .crop_laid(unfaced(2.0 / 3.0), &Geometry::default(), unfaced(1.5))
            .unwrap();
        assert!(!back.portrait);
        assert!(near4(back.crop.unwrap(), c), "{back:?}");
        // A mirror on one edit and not the other mirrors it.
        let mirrored = Geometry {
            flip: true,
            ..Geometry::default()
        };
        let laid = from
            .crop_laid(unfaced(1.5), &mirrored, unfaced(1.5))
            .unwrap();
        assert!(near4(
            laid.crop.unwrap(),
            Crop {
                x: 1.0 - c.x - c.w,
                ..c
            }
        ));
    }

    #[test]
    fn a_held_ratio_stays_on_a_frame_of_another_shape() {
        // A square crop of a 3:2 frame, right of center.
        let (pw, ph) = (1.5, 1.0);
        let c = Crop {
            x: 0.5,
            y: 0.2,
            w: 0.4,
            h: 0.4 * pw / ph,
        };
        let from = Geometry {
            crop: Some(c),
            aspect: Aspect::Ratio { w: 1.0, h: 1.0 },
            ..Geometry::default()
        };
        let wide = stood(1.5, Facing::default());
        // Onto a 4:3 frame: square still, about the same center, the
        // same share of the picture.
        let laid = from
            .crop_laid(
                wide,
                &Geometry::default(),
                stood(4.0 / 3.0, Facing::default()),
            )
            .unwrap();
        let got = laid.crop.unwrap();
        assert!(near(pixel_ratio(got, 4.0 / 3.0, 1.0), 1.0), "{got:?}");
        assert!(near(got.center().0, c.center().0) && near(got.center().1, c.center().1));
        assert!(near(got.w * got.h, c.w * c.h));
        // A free crop goes as the fractions it is.
        let free = Geometry {
            aspect: Aspect::Free,
            ..from.clone()
        };
        let laid = free
            .crop_laid(
                wide,
                &Geometry::default(),
                stood(4.0 / 3.0, Facing::default()),
            )
            .unwrap();
        assert_eq!(laid.crop, Some(c));
        // A crop that would run off a much wider frame is pulled
        // inside it, its ratio kept.
        let laid = from
            .crop_laid(wide, &Geometry::default(), stood(3.0, Facing::default()))
            .unwrap();
        let got = laid.crop.unwrap();
        assert!(got.x >= 0.0 && got.y >= 0.0 && got.x + got.w <= 1.0 && got.y + got.h <= 1.0);
        assert!(near(pixel_ratio(got, 3.0, 1.0), 1.0), "{got:?}");
    }

    #[test]
    fn a_crop_off_a_turned_frame_is_refitted_about_its_own_center() {
        // A small crop near the top left, onto a frame with an angle
        // of its own that leaves it off the source.
        let from = Geometry {
            crop: Some(Crop::of([0.02, 0.02, 0.2, 0.2])),
            angle: 10.0,
            ..Geometry::default()
        };
        let at = stood(1.5, Facing::default());
        let laid = from.crop_laid(at, &Geometry::default(), at).unwrap();
        let got = laid.crop.unwrap();
        let (w, h) = (1500.0, 1000.0);
        assert!(laid.fits(&got, w, h));
        // Nearer its own center than the frame's.
        let (cx, cy) = got.center();
        assert!(cx < 0.4 && cy < 0.4, "{got:?}");
    }

    /// A source `shape` wide over high with its shorter side `short`.
    fn sized(shape: f32, short: f32) -> (f32, f32) {
        if shape >= 1.0 {
            (short * shape, short)
        } else {
            (short, short / shape)
        }
    }

    /// The real sizes a laid crop is checked at, by the shorter side.
    const SHORT_SIDES: [f32; 4] = [2000.0, 4000.0, 6000.0, 12000.0];

    /// That `laid` lies on a source of `shape` at every real size: it
    /// fits, `effective_crop` gives it back as it is, and no side is
    /// under [`MIN_CROP`].
    fn holds(laid: &Geometry, shape: f32, what: &str) {
        let got = laid.crop.unwrap();
        for short in SHORT_SIDES {
            let (w, h) = sized(shape, short);
            let (pw, ph) = laid.plane_size(w, h);
            assert!(laid.fits(&got, w, h), "{what} at {short}: {got:?}");
            assert_eq!(laid.effective_crop(w, h, None), got, "{what} at {short}");
            let least = MIN_CROP * w.min(h);
            assert!(
                got.w * pw >= least && got.h * ph >= least,
                "{what} at {short}: {got:?}"
            );
        }
    }

    #[test]
    fn a_laid_crop_always_lies_on_the_frame_and_is_never_too_small() {
        let crops = [
            Crop::of([0.0, 0.0, 1.0, 1.0]),
            Crop::of([0.0, 0.0, 0.05, 0.05]),
            Crop::of([0.9, 0.9, 0.1, 0.1]),
            Crop::of([0.3, 0.0, 0.2, 1.0]),
        ];
        let aspects = [
            Aspect::Free,
            Aspect::Original,
            Aspect::Ratio { w: 65.0, h: 24.0 },
            Aspect::Ratio { w: 4.0, h: 5.0 },
        ];
        let shapes = [0.25, 2.0 / 3.0, 1.0, 1.5, 4.0];
        let facings = [
            None,
            Some(Facing::default()),
            Some(Facing {
                quarters: 1,
                mirrored: true,
            }),
        ];
        let (mut laid_n, mut none_n) = (0, 0);
        for c in crops {
            for aspect in aspects {
                for portrait in [false, true] {
                    for angle in [0.0, 12.0, -45.0] {
                        let from = Geometry {
                            crop: Some(c),
                            aspect,
                            portrait,
                            angle,
                            ..Geometry::default()
                        };
                        for &from_shape in &shapes {
                            for &shape in &shapes {
                                for turns in [0, 1] {
                                    for facing in facings {
                                        let onto = Geometry {
                                            turns,
                                            vertical: 10.0,
                                            ..Geometry::default()
                                        };
                                        let at = |s: f32| Stood {
                                            shape: Some(s),
                                            facing,
                                        };
                                        let what = format!(
                                            "{from:?} {from_shape} onto {shape} {turns} {facing:?}"
                                        );
                                        // Laid, or left off where no crop
                                        // of the least size fits.
                                        match from.crop_laid(at(from_shape), &onto, at(shape)) {
                                            Some(laid) => {
                                                laid_n += 1;
                                                holds(&laid, shape, &what);
                                            }
                                            None => none_n += 1,
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(none_n * 100 < laid_n, "{none_n} left off, {laid_n} laid");
    }

    /// A crop refitted under an angle or a keystone stays as laid at
    /// any real size, on any shape of frame however it stands:
    /// `effective_crop` gives it back, same center, same size.
    #[test]
    fn a_laid_crop_holds_at_every_real_size() {
        let targets = [
            ("plain", Geometry::default()),
            (
                "turned",
                Geometry {
                    turns: 1,
                    ..Geometry::default()
                },
            ),
            (
                "mirrored",
                Geometry {
                    flip: true,
                    ..Geometry::default()
                },
            ),
            (
                "keystoned",
                Geometry {
                    vertical: 8.0,
                    angle: 3.0,
                    ..Geometry::default()
                },
            ),
        ];
        // A crop a hair past the edge of a turned panorama, as one fitted
        // at its real size and nudged out: within the fit's slack at a
        // made-up size whose short side is tiny, so kept there, and off
        // the source at the real size, where it would be refitted about
        // the frame's center.
        for shape in [1.0f32 / 20.0, 20.0] {
            let g = Geometry {
                angle: 6.0,
                ..Geometry::default()
            };
            let (w, h) = sized(shape, 2000.0);
            let (pw, ph) = g.plane_size(w, h);
            let fit = g.largest_fit((0.5, 0.4), 1.0, w, h);
            let grow = 0.5e-4 * pw.min(ph);
            let (gx, gy) = (grow / pw, grow / ph);
            let from = Geometry {
                crop: Some(Crop {
                    x: fit.x - gx,
                    y: fit.y - gy,
                    w: fit.w + 2.0 * gx,
                    h: fit.h + 2.0 * gy,
                }),
                ..g.clone()
            };
            let at = stood(shape, Facing::default());
            let laid = from.crop_laid(at, &g, at).unwrap();
            holds(&laid, shape, &format!("nudged {shape}"));
        }
        for shape in [1.5f32, 1.0 / 20.0, 20.0] {
            let at = stood(shape, Facing::default());
            for (name, target) in &targets {
                for angle in [2.0, 4.0, 6.0, 10.0, -7.0] {
                    for (cx, cy) in [(0.3f32, 0.3f32), (0.45, 0.6), (0.6, 0.4), (0.05, 0.05)] {
                        for aspect in [
                            Aspect::Free,
                            Aspect::Ratio { w: 1.0, h: 1.0 },
                            Aspect::Ratio { w: 16.0, h: 9.0 },
                        ] {
                            // The crop drawn on a frame standing as the
                            // target does, so it lands as drawn, near
                            // the source's edge once turned.
                            let mut from = target.clone();
                            from.angle = angle;
                            from.aspect = aspect;
                            let (pw, ph) = from.plane_size(shape, 1.0);
                            let r = aspect.ratio(pw, ph, false).unwrap_or(pw / ph);
                            let side = 0.4 * pw.min(ph);
                            let (cw, ch) = ((side * r / pw).min(1.0), (side / ph).min(1.0));
                            from.crop = Some(Crop {
                                x: (cx - cw / 2.0).clamp(0.0, 1.0 - cw),
                                y: (cy - ch / 2.0).clamp(0.0, 1.0 - ch),
                                w: cw,
                                h: ch,
                            });
                            let what = format!("{name} {shape} {angle} {cx},{cy} {aspect:?}");
                            let laid = from
                                .crop_laid(at, target, at)
                                .unwrap_or_else(|| panic!("{what}: left off"));
                            holds(&laid, shape, &what);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_mirrored_camera_tag_and_an_edit_mirror_keep_the_scene() {
        use greycard_core::raw::Orientation;
        let c = Crop::of([0.05, 0.1, 0.3, 0.4]);
        let tags = [
            Orientation::Normal,
            Orientation::FlipHorizontal,
            Orientation::FlipVertical,
            Orientation::Transpose,
            Orientation::Transverse,
            Orientation::Rotate90,
        ];
        for from_tag in tags {
            for onto_tag in tags {
                for from_flip in [false, true] {
                    for onto_flip in [false, true] {
                        let shape = |o: Orientation| {
                            if Facing::of_orientation(o).quarters % 2 == 1 {
                                2.0 / 3.0
                            } else {
                                1.5
                            }
                        };
                        let from = Geometry {
                            crop: Some(c),
                            flip: from_flip,
                            turns: 1,
                            ..Geometry::default()
                        };
                        let onto = Geometry {
                            flip: onto_flip,
                            ..Geometry::default()
                        };
                        let (ff, of) = (
                            Facing::of_orientation(from_tag),
                            Facing::of_orientation(onto_tag),
                        );
                        let laid = from
                            .crop_laid(
                                stood(shape(from_tag), ff),
                                &onto,
                                stood(shape(onto_tag), of),
                            )
                            .unwrap();
                        let what =
                            format!("{from_tag:?} {from_flip} onto {onto_tag:?} {onto_flip}");
                        let want = scene(ff.then(Facing::of_edit(&from)), c);
                        let got = scene(of.then(Facing::of_edit(&onto)), laid.crop.unwrap());
                        assert!(near4(got, want), "{what}: {got:?} {want:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_frame_with_a_keystone_keeps_its_own_angle() {
        let at = stood(1.5, Facing::default());
        let from = Geometry {
            crop: Some(Crop::of([0.3, 0.3, 0.4, 0.4])),
            angle: 3.0,
            ..Geometry::default()
        };
        let keystoned = Geometry {
            vertical: 8.0,
            angle: -1.0,
            ..Geometry::default()
        };
        let laid = from.crop_laid(at, &keystoned, at).unwrap();
        assert_eq!(laid.angle, -1.0);
        assert_eq!(laid.vertical, 8.0);
        assert!(laid.crop.is_some());
        // Without one, the angle goes.
        let laid = from.crop_laid(at, &Geometry::default(), at).unwrap();
        assert_eq!(laid.angle, 3.0);
    }

    /// Geometries with a stretch and a shear among everything else a
    /// frame can hold.
    fn skewed() -> [Geometry; 5] {
        [
            Geometry {
                stretch: 30.0,
                ..Default::default()
            },
            Geometry {
                shear: -12.0,
                ..Default::default()
            },
            Geometry {
                angle: 6.0,
                stretch: -18.0,
                shear: 7.0,
                ..Default::default()
            },
            Geometry {
                turns: 1,
                flip: true,
                angle: -9.0,
                vertical: 22.0,
                horizontal: -14.0,
                stretch: 40.0,
                shear: -5.0,
                ..Default::default()
            },
            Geometry {
                turns: 2,
                vertical: -30.0,
                stretch: -MAX_STRETCH,
                shear: 20.0,
                ..Default::default()
            },
        ]
    }

    #[test]
    fn a_stretch_widens_one_axis_and_a_shear_draws_out_a_diagonal() {
        let (cx, cy) = (W / 2.0, H / 2.0);
        let near =
            |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 0.05 && (a.1 - b.1).abs() < 0.05;
        // A quarter wider: what stood 1000 px right of the center is
        // shown 1250 right of it, and nothing moves up or down.
        let wide = Geometry {
            stretch: 25.0,
            ..Default::default()
        };
        assert!(near(
            wide.to_plane((cx + 1000.0, cy + 700.0), W, H),
            (cx + 1250.0, cy + 700.0)
        ));
        // A quarter taller is the other axis, by as much.
        let tall = Geometry {
            stretch: -25.0,
            ..Default::default()
        };
        assert!(near(
            tall.to_plane((cx + 1000.0, cy + 700.0), W, H),
            (cx + 1000.0, cy + 875.0)
        ));
        // A positive shear draws the top right and the bottom left out
        // along their diagonal, and the other two corners in along
        // theirs.
        let sheared = Geometry {
            shear: 10.0,
            ..Default::default()
        };
        let out = |s: (f32, f32)| {
            let p = sheared.to_plane((cx + s.0, cy + s.1), W, H);
            (
                (p.0 - cx).hypot(p.1 - cy),
                (p.0 - cx) * s.1 - (p.1 - cy) * s.0,
            )
        };
        for s in [(1000.0f32, -1000.0f32), (-1000.0, 1000.0)] {
            let (far, off) = out(s);
            assert!(far > 1600.0 && off.abs() < 1.0, "{s:?}: {far} {off}");
        }
        for s in [(1000.0f32, 1000.0f32), (-1000.0, -1000.0)] {
            let (far, off) = out(s);
            assert!(far < 1250.0 && off.abs() < 1.0, "{s:?}: {far} {off}");
        }
        // Each resamples, and none is the identity.
        for g in [&wide, &tall, &sheared] {
            assert!(g.resamples() && !g.is_identity_on(W, H, None), "{g:?}");
        }
        // Stretched alone, the frame with no crop is still the plane,
        // the picture reaching past it along the stretch.
        for g in [&wide, &tall] {
            let f = g.frame(W, H, None);
            assert_eq!(f.size, (W, H), "{g:?}");
            assert!(f.origin.0.abs() < 0.5 && f.origin.1.abs() < 0.5, "{f:?}");
        }
        let b = wide.bounds(W, H);
        assert!(
            (b.size.0 - 1.25 * W).abs() <= 1.0 && (b.size.1 - H).abs() <= 1.0,
            "{b:?}"
        );
        // Sheared, it is smaller: the corners drawn in are off the
        // plane's own.
        let c = sheared.effective_crop(W, H, None);
        assert!(sheared.fits(&c, W, H) && c.w < 0.95 && c.w > 0.5, "{c:?}");
    }

    /// The stretch moves no vanishing point: the lines the tilts stand
    /// up are the same lines of the source with it as without.
    #[test]
    fn a_stretch_leaves_the_tilts_lines_standing() {
        let tilted = Geometry {
            angle: 3.0,
            vertical: 20.0,
            horizontal: -8.0,
            ..Default::default()
        };
        for stretch in [-40.0f32, 35.0] {
            let g = Geometry {
                stretch,
                ..tilted.clone()
            };
            // A plumb line and a level one of the stretched plane are
            // plumb and level in the unstretched one too.
            for (a, b) in [
                ((2000.0f32, 500.0f32), (2000.0f32, 3500.0f32)),
                ((500.0, 1200.0), (5500.0, 1200.0)),
            ] {
                let p = tilted.to_plane(g.to_source(a, W, H), W, H);
                let q = tilted.to_plane(g.to_source(b, W, H), W, H);
                let off = if a.0 == b.0 { p.0 - q.0 } else { p.1 - q.1 };
                assert!(off.abs() < 0.05, "{stretch}: {p:?} {q:?}");
            }
        }
    }

    #[test]
    fn a_stretch_and_a_shear_come_back_through_to_plane() {
        for g in skewed() {
            for (w, h) in [(W, H), (H, W)] {
                let (pw, ph) = g.plane_size(w, h);
                for (u, v) in [(0.1f32, 0.15f32), (0.5, 0.5), (0.85, 0.3), (0.3, 0.9)] {
                    let p = (u * pw, v * ph);
                    assert!(g.in_front(p, w, h), "{g:?}");
                    let back = g.to_plane(g.to_source(p, w, h), w, h);
                    assert!(
                        (back.0 - p.0).abs() < 0.05 && (back.1 - p.1).abs() < 0.05,
                        "{g:?}: {p:?} came back {back:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_stretch_and_the_shear_turn_and_mirror_with_the_picture() {
        let g = Geometry {
            angle: 4.0,
            vertical: 18.0,
            horizontal: -9.0,
            stretch: 20.0,
            shear: 6.0,
            ..Default::default()
        };
        let close =
            |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1e-1 && (a.1 - b.1).abs() < 1e-1;
        let points = [(100.0f32, 300.0f32), (2000.0, 2500.0), (3900.0, 150.0)];
        // On its side the wider picture is the taller, drawn out along
        // the other diagonal: each point is the old plane's a quarter
        // clockwise of it.
        let t = g.turned(1);
        assert_eq!((t.stretch, t.shear, t.angle), (-20.0, -6.0, 4.0));
        for p in points {
            let old = (W - p.1, p.0);
            assert!(close(t.to_source(p, W, H), g.to_source(old, W, H)), "{p:?}");
        }
        let t2 = g.turned(2);
        assert_eq!((t2.stretch, t2.shear), (20.0, 6.0));
        for p in points {
            let old = (W - p.0, H - p.1);
            assert!(
                close(t2.to_source(p, W, H), g.to_source(old, W, H)),
                "{p:?}"
            );
        }
        assert_eq!(g.turned(1).turned(3), g);
        assert_eq!(g.under_turned_source(1).under_turned_source(-1), g);
        // A mirror either way swaps the diagonals and leaves the
        // stretch.
        for vertical in [false, true] {
            let m = g.flipped(vertical);
            assert_eq!((m.stretch, m.shear), (20.0, -6.0));
            for p in points {
                let old = if vertical {
                    (p.0, H - p.1)
                } else {
                    (W - p.0, p.1)
                };
                assert!(close(m.to_source(p, W, H), g.to_source(old, W, H)), "{p:?}");
            }
            assert_eq!(m.flipped(vertical), g);
        }
        // With neither, a turn leaves a zero a file reads as it wrote.
        let plain = Geometry::default().turned(1);
        assert!(plain.stretch.is_sign_positive() && plain.shear.is_sign_positive());
    }

    /// The guide solves the turn and its axis's tilt with a stretch, a
    /// shear, and the other axis's tilt in force, and the lines then
    /// run true.
    #[test]
    fn a_guide_keeps_a_stretch_and_a_shear_in_force() {
        for (turns, flip) in [(0, false), (1, false), (3, true)] {
            for (stretch, shear) in [(30.0f32, 0.0f32), (0.0, 9.0), (-22.0, -14.0)] {
                for axis in [Guide::Vertical, Guide::Horizontal] {
                    for &turn in &[-10.0f32, -1.0, 6.5] {
                        for &tilt in &[-30.0f32, -5.0, 0.0, 18.0] {
                            let held = Geometry {
                                turns,
                                flip,
                                vertical: if axis == Guide::Vertical { 0.0 } else { 12.0 },
                                horizontal: if axis == Guide::Vertical { 12.0 } else { 0.0 },
                                stretch,
                                shear,
                                ..Default::default()
                            };
                            let mut g = held.clone();
                            g.angle = turn;
                            match axis {
                                Guide::Vertical => g.vertical = tilt,
                                Guide::Horizontal => g.horizontal = tilt,
                            }
                            let (a, b) = strokes(&g, axis, W, H);
                            let got = held.guided_by(a, b, axis, W, H).expect("a solution");
                            assert!(
                                (got.angle - turn).abs() < 0.05 && (got.tilt - tilt).abs() < 0.05,
                                "{axis:?} turn {turn} tilt {tilt} gave {got:?} under {held:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// The strength scales the tilts' row: at full the map is the one
    /// before it to the bit, at zero the tilts do nothing, and between
    /// the two what is left of the keystone is the rest of it exactly.
    /// The whole correction undone after one at strength `s` is the
    /// keystone of `1 - s` of the tilts' tangents, under a turn, a
    /// mirror, a stretch, and a shear.
    #[test]
    fn a_strength_leaves_the_rest_of_the_keystone() {
        let full = Geometry {
            turns: 1,
            flip: true,
            angle: 3.0,
            vertical: 22.0,
            horizontal: -9.0,
            stretch: 15.0,
            shear: -4.0,
            ..Default::default()
        };
        let points = [(100.0f32, 200.0f32), (3000.0, 4000.0), (3999.0, 5999.0)];
        let at = |strength: f32| Geometry {
            strength,
            ..full.clone()
        };
        let whole = at(FULL_STRENGTH);
        assert_eq!(whole, full);
        assert_eq!(whole.perspective(W, H), full.perspective(W, H));
        for p in points {
            assert_eq!(whole.to_source(p, W, H), full.to_source(p, W, H));
        }

        let none = Geometry {
            strength: 0.0,
            ..full.clone()
        };
        assert!(!none.keystoned() && none.resamples(), "{none:?}");
        assert_eq!(none.perspective(W, H), [0.0, 0.0]);
        let flat = Geometry {
            vertical: 0.0,
            horizontal: 0.0,
            ..full.clone()
        };
        for p in points {
            assert_eq!(none.to_source(p, W, H), flat.to_source(p, W, H));
        }
        let plain = Geometry {
            vertical: 18.0,
            strength: 0.0,
            ..Default::default()
        };
        assert!(plain.is_identity_on(W, H, None) && !plain.resamples());

        let tan = |d: f32| d.to_radians().tan();
        let untan = |t: f32| t.atan().to_degrees();
        for s in [0.25f32, 0.6, 0.8] {
            let g = at(s * FULL_STRENGTH);
            assert!(g.keystoned());
            let (k, ks) = (full.tilts(W, H), g.tilts(W, H));
            assert!(
                (ks[0] - s * k[0]).abs() < 1e-9 && (ks[1] - s * k[1]).abs() < 1e-9,
                "{s}: {ks:?} vs {k:?}"
            );
            // The rest of the keystone, and the same frame without one.
            let left = Geometry {
                vertical: untan((1.0 - s) * tan(full.vertical)),
                horizontal: untan((1.0 - s) * tan(full.horizontal)),
                ..full.clone()
            };
            let kept = Geometry {
                vertical: 0.0,
                horizontal: 0.0,
                ..full.clone()
            };
            let (pw, ph) = full.plane_size(W, H);
            for p in [
                (0.1 * pw, 0.2 * ph),
                (pw / 2.0, ph / 2.0),
                (0.9 * pw, 0.7 * ph),
            ] {
                // Rows add, so the whole correction undone after this
                // much of it is the rest of the keystone put back.
                let through = full.to_plane(g.to_source(p, W, H), W, H);
                let want = left.to_plane(kept.to_source(p, W, H), W, H);
                assert!(
                    (through.0 - want.0).abs() < 0.05 && (through.1 - want.1).abs() < 0.05,
                    "{s} at {p:?}: {through:?} vs {want:?}"
                );
            }
        }
    }

    /// A guide solves for the whole correction whatever the strength:
    /// the tilts are the correction, the strength how much of it shows.
    #[test]
    fn a_guide_solves_for_the_whole_keystone_at_any_strength() {
        for axis in [Guide::Vertical, Guide::Horizontal] {
            let g = Geometry {
                angle: 2.5,
                vertical: if axis == Guide::Vertical { 14.0 } else { 6.0 },
                horizontal: if axis == Guide::Vertical { -6.0 } else { -14.0 },
                shear: 5.0,
                ..Default::default()
            };
            let (a, b) = strokes(&g, axis, W, H);
            let whole = g.guided_by(a, b, axis, W, H).expect("a solution");
            for strength in [0.0f32, 40.0, 85.0] {
                let held = Geometry {
                    strength,
                    ..g.clone()
                };
                let got = held.guided_by(a, b, axis, W, H).expect("a solution");
                assert!(
                    (got.angle - whole.angle).abs() < 1e-4 && (got.tilt - whole.tilt).abs() < 1e-4,
                    "{axis:?} at {strength}: {got:?} vs {whole:?}"
                );
            }
        }
    }

    /// A line drawn on a stretched and sheared picture is level, or
    /// plumb, once the picture is turned by what the level tool says.
    #[test]
    fn a_line_is_leveled_under_a_stretch_and_a_shear() {
        let (cx, cy) = (W / 2.0, H / 2.0);
        for g in [
            Geometry {
                angle: 5.0,
                stretch: 30.0,
                shear: 8.0,
                ..Default::default()
            },
            Geometry {
                turns: 1,
                flip: true,
                angle: -3.0,
                stretch: -45.0,
                shear: -15.0,
                ..Default::default()
            },
        ] {
            // Lines of the source a few degrees off each axis.
            for degrees in [4.0f32, -7.0, 86.0, 97.0] {
                let (s, c) = degrees.to_radians().sin_cos();
                let ends = [
                    (cx - 900.0 * c, cy - 900.0 * s),
                    (cx + 900.0 * c, cy + 900.0 * s),
                ];
                let shown = |g: &Geometry| {
                    let (p, q) = (g.to_plane(ends[0], W, H), g.to_plane(ends[1], W, H));
                    (q.0 - p.0, q.1 - p.1)
                };
                // Its angle counter-clockwise on the screen.
                let (dx, dy) = shown(&g);
                let drawn = (-dy).atan2(dx).to_degrees();
                let leveled = Geometry {
                    angle: g.leveled_by(drawn),
                    ..g.clone()
                };
                let (dx, dy) = shown(&leveled);
                let off = dx.abs().min(dy.abs()) / dx.hypot(dy);
                assert!(off < 1e-3, "{g:?}: a line at {degrees} left {off} off true");
            }
        }
    }

    /// At every stretch and shear, with tilts, turns, and mirrors: the
    /// bounds are finite and hold the frame, and the frame with no crop
    /// lies on the picture.
    #[test]
    fn the_frame_holds_at_every_stretch_and_shear() {
        let steps =
            |lo: f32, hi: f32, n: i32| (0..=n).map(move |i| lo + (hi - lo) * i as f32 / n as f32);
        let mut seen = 0;
        for (w, h) in [(W, H), (H, W)] {
            for stretch in steps(-MAX_STRETCH, MAX_STRETCH, 8) {
                for shear in steps(-MAX_SHEAR, MAX_SHEAR, 8) {
                    for (vertical, horizontal) in [(0.0, 0.0), (25.0, -15.0), (-40.0, 40.0)] {
                        for angle in [-45.0, -10.0, 0.0, 30.0] {
                            for turns in 0..4 {
                                for flip in [false, true] {
                                    let g = Geometry {
                                        turns,
                                        flip,
                                        angle,
                                        vertical,
                                        horizontal,
                                        stretch,
                                        shear,
                                        ..Default::default()
                                    };
                                    let (pw, ph) = g.plane_size(w, h);
                                    let b = g.bounds(w, h);
                                    assert!(
                                        b.origin.0.is_finite()
                                            && b.origin.1.is_finite()
                                            && b.size.0 >= 1.0
                                            && b.size.1 >= 1.0
                                            && b.size.0 <= BOUNDS_REACH * pw + 1.0
                                            && b.size.1 <= BOUNDS_REACH * ph + 1.0,
                                        "{g:?}: {b:?}"
                                    );
                                    let c = g.effective_crop(w, h, None);
                                    assert!(g.fits(&c, w, h), "{g:?}: {c:?}");
                                    let f = g.frame(w, h, None);
                                    assert!(
                                        f.origin.0 >= b.origin.0 - 0.5
                                            && f.origin.1 >= b.origin.1 - 0.5
                                            && f.origin.0 + f.size.0 <= b.origin.0 + b.size.0 + 1.0
                                            && f.origin.1 + f.size.1 <= b.origin.1 + b.size.1 + 1.0,
                                        "{g:?}: the frame {f:?} outside the bounds {b:?}"
                                    );
                                    seen += 1;
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(seen > 10_000);
    }

    #[test]
    fn a_frame_with_a_stretch_or_a_shear_keeps_them_and_its_own_angle() {
        let at = stood(1.5, Facing::default());
        let from = Geometry {
            crop: Some(Crop::of([0.3, 0.3, 0.4, 0.4])),
            angle: 3.0,
            stretch: 25.0,
            shear: 4.0,
            ..Geometry::default()
        };
        for onto in [
            Geometry {
                stretch: -10.0,
                angle: -1.0,
                ..Geometry::default()
            },
            Geometry {
                shear: 2.0,
                angle: -1.0,
                ..Geometry::default()
            },
        ] {
            let laid = from.crop_laid(at, &onto, at).unwrap();
            assert_eq!(
                (laid.angle, laid.stretch, laid.shear),
                (-1.0, onto.stretch, onto.shear)
            );
            assert!(laid.crop.is_some());
        }
        // And a crop laid from a frame that has them brings neither.
        let laid = from.crop_laid(at, &Geometry::default(), at).unwrap();
        assert_eq!((laid.angle, laid.stretch, laid.shear), (3.0, 0.0, 0.0));
    }

    /// A geometry turned `angle` degrees, its crop let past the edge
    /// or held on the picture.
    fn turned_by(angle: f32, past_edge: bool) -> Geometry {
        Geometry {
            angle,
            past_edge,
            ..Geometry::default()
        }
    }

    /// The bounds of `g` on a `w` by `h` source as a crop.
    fn bounds_crop(g: &Geometry, w: f32, h: f32) -> Crop {
        let b = g.bounds(w, h);
        let (pw, ph) = g.plane_size(w, h);
        Crop {
            x: b.origin.0 / pw,
            y: b.origin.1 / ph,
            w: b.size.0 / pw,
            h: b.size.1 / ph,
        }
    }

    /// A crop held on the picture is judged as it always was: `holds`
    /// is `fits`, on the picture and off it, whatever the turn.
    #[test]
    fn a_held_crop_is_judged_as_it_was() {
        let (w, h) = (600.0, 400.0);
        for angle in [0.0, 3.0, -17.0, 45.0] {
            let g = Geometry {
                vertical: 6.0,
                ..turned_by(angle, false)
            };
            for &c in &[
                Crop::of([0.3, 0.3, 0.4, 0.4]),
                Crop::of([0.0, 0.0, 1.0, 1.0]),
                Crop::of([-0.1, 0.2, 0.5, 0.5]),
                Crop::of([0.45, 0.45, 0.1, 0.1]),
            ] {
                assert_eq!(g.holds(&c, w, h), g.fits(&c, w, h), "{angle} {c:?}");
            }
            let off = Crop::of([0.0, 0.0, 1.0, 1.0]);
            let was = g.effective_crop(w, h, None);
            let stored = Geometry {
                crop: Some(off),
                ..g.clone()
            };
            assert_eq!(stored.effective_crop(w, h, None), was, "{angle}");
        }
    }

    /// Let past the edge, a crop may run out to the turned picture's
    /// bounds and no farther, and is the frame as it was set.
    #[test]
    fn a_free_crop_runs_past_the_edge_to_the_bounds() {
        let (w, h) = (600.0, 400.0);
        let g = turned_by(10.0, true);
        let whole = Crop::of([0.0, 0.0, 1.0, 1.0]);
        assert!(!g.fits(&whole, w, h));
        assert!(g.holds(&whole, w, h));
        let all = bounds_crop(&g, w, h);
        assert!(g.holds(&all, w, h));
        let beyond = Crop {
            x: all.x - 0.01,
            w: all.w + 0.02,
            ..all
        };
        assert!(!g.holds(&beyond, w, h));
        let stored = Geometry {
            crop: Some(whole),
            ..g.clone()
        };
        assert_eq!(stored.effective_crop(w, h, None), whole);
        assert_eq!(stored.frame(w, h, None).size, (600.0, 400.0));
        // With no crop the frame starts on the picture all the same.
        let fresh = g.effective_crop(w, h, None);
        assert!(g.fits(&fresh, w, h));
        assert_eq!(fresh, turned_by(10.0, false).effective_crop(w, h, None));
    }

    /// A crop laid from a frame let past the edge (Paste, Sync) takes
    /// its reach with it and is the same frame there, the angle with
    /// it; one laid from a frame held on its picture holds the frame it
    /// lands on to its picture too.
    #[test]
    fn a_crop_laid_from_a_frame_past_the_edge_stays_past_it() {
        let at = unfaced(1.5);
        let whole = Crop::of([0.0, 0.0, 1.0, 1.0]);
        let from = Geometry {
            crop: Some(whole),
            fill_edge: true,
            ..turned_by(10.0, true)
        };
        for onto in [Geometry::default(), turned_by(10.0, true)] {
            let laid = from.crop_laid(at, &onto, at).unwrap();
            assert!(laid.past_edge && laid.fill_edge);
            assert_eq!(laid.angle, 10.0);
            assert_eq!(laid.crop, Some(whole), "the frame as it was");
            assert!(!laid.fits(&whole, 1500.0, 1000.0));
            assert!(laid.same_crop(&from));
        }
        // The other way: held on the picture, and drawn onto it.
        let held = Geometry {
            crop: Some(whole),
            ..turned_by(10.0, false)
        };
        let filled = Geometry {
            fill_edge: true,
            ..turned_by(10.0, true)
        };
        let laid = held.crop_laid(at, &filled, at).unwrap();
        assert!(!laid.past_edge && !laid.fill_edge);
        let c = laid.crop.expect("a crop is laid");
        assert!(laid.fits(&c, 1500.0, 1000.0), "{c:?}");
    }

    /// The stretch of a segment on the source is exact: against the
    /// source's own edges unturned, a short graze of a corner found
    /// where a coarse sampling would miss it, none for a segment off
    /// the picture, and the same as a fine walk along the segment
    /// under a turn, a keystone, a stretch and a shear.
    #[test]
    fn the_stretch_of_a_segment_on_the_source_is_exact() {
        let (w, h) = (600.0f32, 400.0f32);
        let plain = Geometry::default();
        let (a, b) = plain
            .on_source((-200.0, 100.0), (800.0, 100.0), w, h, 0.0)
            .unwrap();
        assert!((a - 0.2).abs() < 1e-6 && (b - 0.8).abs() < 1e-6, "{a} {b}");
        assert_eq!(
            plain.on_source((10.0, 10.0), (590.0, 390.0), w, h, 0.0),
            Some((0.0, 1.0))
        );
        assert_eq!(
            plain.on_source((-50.0, -5.0), (650.0, -5.0), w, h, 0.0),
            None
        );
        // The slack reaches that far past the edge.
        assert!(
            plain
                .on_source((-50.0, -0.4), (650.0, -0.4), w, h, 0.5)
                .is_some()
        );
        // A corner grazed over a thousandth of a long segment.
        let (a, b) = plain
            .on_source((-1.0, 2.0), (1999.0, -1998.0), w, h, 0.0)
            .unwrap();
        assert!(b - a < 1.0 / 1000.0 && b > a, "{a} {b}");
        let on = |g: &Geometry, p: (f32, f32)| {
            let s = g.to_source(p, w, h);
            g.in_front(p, w, h) && s.0 >= 0.0 && s.1 >= 0.0 && s.0 <= w && s.1 <= h
        };
        let moved = [
            turned_by(17.0, true),
            Geometry {
                vertical: 30.0,
                horizontal: -20.0,
                ..turned_by(-8.0, true)
            },
            Geometry {
                turns: 1,
                flip: true,
                stretch: 30.0,
                shear: -10.0,
                vertical: -25.0,
                ..turned_by(5.0, true)
            },
        ];
        for g in &moved {
            let (pw, ph) = g.plane_size(w, h);
            let ends = [
                ((0.0, 0.0), (pw, 0.0)),
                ((0.0, ph), (pw, ph)),
                ((0.0, 0.0), (0.0, ph)),
                ((pw, 0.0), (pw, ph)),
                ((-pw, 0.3 * ph), (2.0 * pw, 0.6 * ph)),
                ((0.2 * pw, -ph), (0.7 * pw, 2.0 * ph)),
            ];
            for (from, to) in ends {
                let at = |t: f32| (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
                let n = 20_000;
                let walked: Vec<f32> = (0..=n)
                    .map(|i| i as f32 / n as f32)
                    .filter(|&t| on(g, at(t)))
                    .collect();
                match g.on_source(from, to, w, h, 0.0) {
                    Some((a, b)) => {
                        let (first, last) = (walked[0], walked[walked.len() - 1]);
                        let step = 2.0 / n as f32;
                        assert!((a - first).abs() <= step, "{g:?} {a} {first}");
                        assert!((b - last).abs() <= step, "{g:?} {b} {last}");
                    }
                    None => assert!(walked.is_empty(), "{g:?} {from:?} {to:?}"),
                }
            }
        }
    }

    /// Two crops that differ only in whether they may pass the edge
    /// are not the same crop.
    #[test]
    fn the_reach_is_part_of_the_crop() {
        let a = Geometry {
            crop: Some(Crop::of([0.2, 0.2, 0.5, 0.5])),
            ..Geometry::default()
        };
        let b = Geometry {
            past_edge: true,
            ..a.clone()
        };
        assert!(a.same_crop(&a.clone()));
        assert!(!a.same_crop(&b));
        let filled = Geometry {
            fill_edge: true,
            ..b.clone()
        };
        assert!(!b.same_crop(&filled));
    }

    /// A crop let past the edge that has left the bounds keeps a held
    /// ratio where it is cut to them; a free one is the cut itself.
    #[test]
    fn a_free_crop_cut_to_the_bounds_keeps_a_held_ratio() {
        let (w, h) = (600.0, 400.0);
        let all = bounds_crop(&turned_by(20.0, true), w, h);
        let mut g = Geometry {
            crop: Some(all),
            aspect: Aspect::Ratio { w: 1.0, h: 1.0 },
            ..turned_by(5.0, true)
        };
        assert!(!g.holds(&all, w, h));
        let (pw, ph) = g.plane_size(w, h);
        let cut = g.effective_crop(w, h, None);
        assert!(g.holds(&cut, w, h), "{cut:?}");
        let shape = cut.w * pw / (cut.h * ph);
        assert!((shape - 1.0).abs() < 1e-3, "{shape}");
        g.aspect = Aspect::Free;
        let free = g.effective_crop(w, h, None);
        assert!(free.w > cut.w + 1e-4, "{free:?} {cut:?}");
        let (a, b) = (free.center(), cut.center());
        assert!((a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4);
    }

    /// A crop let past the edge keeps its center on the picture: one
    /// whose center is in an empty corner does not hold.
    #[test]
    fn a_free_crop_keeps_its_center_on_the_picture() {
        let (w, h) = (600.0, 400.0);
        let g = turned_by(20.0, true);
        let all = bounds_crop(&g, w, h);
        let corner = Crop {
            x: all.x,
            y: all.y,
            w: 0.05,
            h: 0.05,
        };
        assert!(!g.holds(&corner, w, h));
        let near_edge = Crop {
            x: all.x,
            y: 0.4,
            w: 0.4,
            h: 0.2,
        };
        assert!(!g.fits(&near_edge, w, h));
        assert!(g.holds(&near_edge, w, h));
    }

    /// A crop let past the edge that a slider has since left outside
    /// the bounds is cut to them, where it stood, not refitted about
    /// the plane's center.
    #[test]
    fn a_free_crop_that_left_the_bounds_is_cut_to_them() {
        let (w, h) = (600.0, 400.0);
        let wide = turned_by(20.0, true);
        let all = bounds_crop(&wide, w, h);
        let narrow = Geometry {
            crop: Some(all),
            ..turned_by(5.0, true)
        };
        assert!(!narrow.holds(&all, w, h));
        let cut = narrow.effective_crop(w, h, None);
        let now = bounds_crop(&narrow, w, h);
        for (a, b) in [
            (cut.x, now.x),
            (cut.y, now.y),
            (cut.w, now.w),
            (cut.h, now.h),
        ] {
            assert!((a - b).abs() < 1e-4, "{cut:?} {now:?}");
        }
    }

    /// Unturned, the bounds are the picture, so a crop let past the
    /// edge is held on it all the same.
    #[test]
    fn unturned_free_is_held() {
        let (w, h) = (600.0, 400.0);
        for turns in 0..4 {
            let g = Geometry {
                turns,
                flip: turns % 2 == 1,
                past_edge: true,
                ..Geometry::default()
            };
            assert!(g.holds(&Crop::of([0.0, 0.0, 1.0, 1.0]), w, h));
            for c in [
                Crop::of([-0.02, 0.0, 1.0, 1.0]),
                Crop::of([0.0, 0.0, 1.0, 1.03]),
                Crop::of([0.5, 0.5, 0.6, 0.2]),
            ] {
                assert!(!g.holds(&c, w, h), "{turns} {c:?}");
            }
        }
    }

    /// A quarter turn and a mirror carry the switch, and the crop past
    /// the edge holds on the turned picture as it did.
    #[test]
    fn a_turn_and_a_mirror_carry_the_switch() {
        let (w, h) = (600.0, 400.0);
        let g = Geometry {
            crop: Some(Crop::of([0.0, 0.05, 0.9, 0.9])),
            ..turned_by(8.0, true)
        };
        assert!(!g.fits(&g.crop.unwrap(), w, h) && g.holds(&g.crop.unwrap(), w, h));
        for moved in [g.turned(1), g.turned(3), g.flipped(false), g.flipped(true)] {
            assert!(moved.past_edge);
            let c = moved.crop.unwrap();
            assert!(moved.holds(&c, w, h), "{moved:?}");
            assert_eq!(moved.effective_crop(w, h, None), c);
        }
    }

    /// A handle dragged out of a crop let past the edge goes past the
    /// picture and stops at the bounds; held, it stops on the picture.
    #[test]
    fn a_handle_of_a_free_crop_is_dragged_past_the_edge() {
        let (w, h) = (600.0, 400.0);
        let start = Crop::of([0.3, 0.3, 0.4, 0.4]);
        let held = turned_by(10.0, false);
        let free = turned_by(10.0, true);
        let on = held.drag_within(&start, Handle::Right, 2.0, 0.0, None, (w, h));
        let past = free.drag_within(&start, Handle::Right, 2.0, 0.0, None, (w, h));
        assert!(held.fits(&on, w, h));
        assert!(!held.fits(&past, w, h) && free.holds(&past, w, h));
        let all = bounds_crop(&free, w, h);
        assert!(past.x + past.w > on.x + on.w + 0.05);
        assert!(
            (past.x + past.w - (all.x + all.w)).abs() < 2e-3,
            "{past:?} {all:?}"
        );
        // And a fresh one drawn from the picture out past its edge.
        let drawn = free.drawn((0.5, 0.5), (1.5, 0.9), None, w, h).unwrap();
        assert!(!held.fits(&drawn, w, h) && free.holds(&drawn, w, h));
    }

    /// The largest crop that holds about a center is the largest that
    /// fits when held, and larger, past the picture, when not; and one
    /// drawn in again lies on the picture about its own center, no
    /// bigger than it was.
    #[test]
    fn the_largest_holding_and_a_crop_drawn_in() {
        let (w, h) = (600.0, 400.0);
        let (held, free) = (turned_by(10.0, false), turned_by(10.0, true));
        let fit = held.largest_fit((0.5, 0.5), 1.5, w, h);
        assert_eq!(held.largest_holding((0.5, 0.5), 1.5, w, h), fit);
        let out = free.largest_holding((0.5, 0.5), 1.5, w, h);
        assert!(out.w > fit.w * 1.05 && free.holds(&out, w, h));
        let past = Crop::of([0.3, 0.02, 0.6, 0.5]);
        assert!(!held.fits(&past, w, h) && free.holds(&past, w, h));
        let drawn = held.drawn_in(&past, w, h);
        assert!(held.fits(&drawn, w, h));
        assert!(drawn.w <= past.w + 1e-6 && drawn.h <= past.h + 1e-6);
        let (a, b) = (drawn.center(), past.center());
        assert!((a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4);
        assert!((drawn.w / drawn.h - past.w / past.h).abs() < 1e-3);
        let on = Crop::of([0.4, 0.4, 0.2, 0.2]);
        assert_eq!(held.drawn_in(&on, w, h), on);
    }

    /// The switch is left out of a state while off, so a state from
    /// before it writes and is keyed as it was, and reads back on.
    #[test]
    fn the_switch_is_written_only_when_on() {
        let off = serde_json::to_value(Geometry::default()).unwrap();
        assert!(off.get("past_edge").is_none());
        let on = turned_by(0.0, true);
        let json = serde_json::to_string(&on).unwrap();
        assert!(json.contains("\"past_edge\":true"));
        assert_eq!(serde_json::from_str::<Geometry>(&json).unwrap(), on);
    }

    /// How far a move may land off the nearest place, in plane pixels:
    /// a crop as large as fits is nudged that much to pass `fits`'
    /// rounding.
    const SLIP: f32 = 0.01;

    /// A crop's size and shape kept by a move: to a ten-thousandth,
    /// more than a crop as large as fits may be drawn in by, once, to
    /// move at all.
    fn same_size(a: &Crop, b: &Crop) -> bool {
        (a.w / b.w - 1.0).abs() < 1e-4
            && (a.h / b.h - 1.0).abs() < 1e-4
            && ((a.w / a.h) / (b.w / b.h) - 1.0).abs() < 1e-6
    }

    /// Pictures whose edges lean: turned by 1, 2, 10, 30, and -2
    /// degrees; turned a quarter or mirrored and by an angle too;
    /// tilted either way alone, both ways at once, and near the
    /// tilt's limit; stretched; sheared; and tilted and turned.
    fn leaning() -> Vec<Geometry> {
        let mut all: Vec<Geometry> = [1.0, 2.0, 10.0, 30.0, -2.0]
            .into_iter()
            .map(|angle| turned_by(angle, false))
            .collect();
        let tilted = |vertical: f32, horizontal: f32| Geometry {
            vertical,
            horizontal,
            ..Geometry::default()
        };
        all.extend([
            Geometry {
                turns: 1,
                ..turned_by(2.0, false)
            },
            Geometry {
                flip: true,
                ..turned_by(-3.0, false)
            },
            tilted(8.0, 0.0),
            tilted(0.0, -8.0),
            tilted(8.0, 6.0),
            tilted(MAX_TILT - 2.0, 0.0),
            Geometry {
                stretch: 20.0,
                ..Geometry::default()
            },
            Geometry {
                shear: 5.0,
                ..Geometry::default()
            },
            Geometry {
                vertical: 8.0,
                ..turned_by(2.0, false)
            },
        ]);
        all
    }

    /// What a case is, for a failure's message.
    fn case_name(g: &Geometry, w: f32, h: f32) -> String {
        format!(
            "{w}x{h} turned {} by {} mirrored {} tilted {} {} stretched {} sheared {}",
            g.turns, g.angle, g.flip, g.vertical, g.horizontal, g.stretch, g.shear
        )
    }

    /// Each picture of [`leaning`] on a landscape and a portrait
    /// source, with the largest crop of 3:4, of 65:24, and a free one
    /// (a square, its ratio not held), for the moves below.
    fn moving_cases(mut each: impl FnMut(&Geometry, Crop, Option<f32>, (f32, f32), &str)) {
        for (w, h) in [(6000.0, 4000.0), (4000.0, 6000.0)] {
            for g in &leaning() {
                for (shape, held) in [(0.75, true), (65.0 / 24.0, true), (1.0, false)] {
                    let max = g.largest_fit((0.5, 0.5), shape, w, h);
                    let said = format!("{} of {shape}", case_name(g, w, h));
                    each(g, max, held.then_some(shape), (w, h), &said);
                }
            }
        }
    }

    /// The largest crop of a shape up against two opposite edges of a
    /// turned picture still has room along the other axis, and a move
    /// that way takes it there, along the leaning edges, rather than
    /// leaving it stuck in the middle.
    #[test]
    fn a_largest_crop_slides_along_a_turned_pictures_edges() {
        moving_cases(|g, max, ratio, (w, h), said| {
            let (pw, ph) = g.plane_size(w, h);
            // Wider than the plane: up against its sides, free to go
            // up and down; taller: across.
            let across = max.w * pw / (max.h * ph) < pw / ph;
            // Turned alone the picture is the same either way about
            // its middle, so there is room both ways; tilted or
            // sheared, at least one.
            let both = !g.keystoned() && !g.skewed();
            let mut ways = 0;
            let axes: &[bool] = if both { &[across] } else { &[true, false] };
            for (&across, sign) in axes.iter().flat_map(|a| [(a, 1.0f32), (a, -1.0)]) {
                let (dx, dy) = if across {
                    (0.02 * sign, 0.0)
                } else {
                    (0.0, 0.02 * sign)
                };
                let moved = g.drag_within(&max, Handle::Move, dx, dy, ratio, (w, h));
                assert!(g.fits(&moved, w, h), "{said}: {moved:?}");
                assert!(same_size(&moved, &max), "{said}: {moved:?}");
                let went = if across {
                    moved.center().0 - max.center().0
                } else {
                    moved.center().1 - max.center().1
                };
                assert!(
                    !both || went * sign > 0.002,
                    "{said}: moved {went} for {dx} {dy}"
                );
                ways += usize::from(went * sign > 0.002);
            }
            assert!(ways > 0, "{said}: stuck");
        });
    }

    /// A move of a crop held on a turned picture: its size kept, on the
    /// picture, never farther than the pointer went, and never back
    /// against it; along an axis, never against it on that axis.
    #[test]
    fn a_move_on_a_turned_picture_never_goes_against_the_pointer() {
        moving_cases(|g, max, ratio, (w, h), said| {
            let (pw, ph) = g.plane_size(w, h);
            let (cx, cy) = max.center();
            let scaled = |s: f32| Crop {
                x: cx - max.w * s / 2.0,
                y: cy - max.h * s / 2.0,
                w: max.w * s,
                h: max.h * s,
            };
            for start in [max, scaled(0.98), scaled(0.5)] {
                assert!(g.fits(&start, w, h), "{said}: {start:?}");
                for turn in 0..16 {
                    let a = turn as f32 * std::f32::consts::TAU / 16.0;
                    for len in [0.003, 0.03, 0.3] {
                        let (dx, dy) = (len * a.cos(), len * a.sin());
                        let moved = g.drag_within(&start, Handle::Move, dx, dy, ratio, (w, h));
                        let at = format!("{said} {start:?} by {dx} {dy}: {moved:?}");
                        assert!(g.fits(&moved, w, h), "{at}");
                        assert!(same_size(&moved, &start), "{at}");
                        let (a, b) = (moved.center(), start.center());
                        let m = ((a.0 - b.0) * pw, (a.1 - b.1) * ph);
                        let d = (dx * pw, dy * ph);
                        let reach = d.0.hypot(d.1);
                        assert!(m.0 * d.0 + m.1 * d.1 >= -SLIP * reach, "{at}");
                        assert!(m.0.hypot(m.1) <= reach + SLIP, "{at}");
                        if turn % 4 == 0 {
                            // Along an axis: never against it there.
                            assert!(m.0 * d.0 >= -SLIP * reach, "{at}");
                            assert!(m.1 * d.1 >= -SLIP * reach, "{at}");
                        }
                    }
                }
            }
        });
    }

    /// The pointer going on a little at a time: the crop goes on with
    /// it, never back, and never by more than the pointer went.
    #[test]
    fn a_move_on_a_turned_picture_follows_the_pointer_without_jumps() {
        moving_cases(|g, max, ratio, (w, h), said| {
            let (pw, ph) = g.plane_size(w, h);
            let (cx, cy) = max.center();
            for start in [
                max,
                Crop {
                    x: cx - max.w * 0.49,
                    y: cy - max.h * 0.49,
                    w: max.w * 0.98,
                    h: max.h * 0.98,
                },
            ] {
                for turn in 0..8 {
                    let a = turn as f32 * std::f32::consts::TAU / 8.0;
                    let (ux, uy) = (a.cos(), a.sin());
                    let step = 0.002;
                    let mut was = start;
                    let mut along = 0.0f32;
                    for i in 1..=150 {
                        let len = step * i as f32;
                        let moved =
                            g.drag_within(&start, Handle::Move, len * ux, len * uy, ratio, (w, h));
                        let at = format!("{said} {start:?} at {len} toward {turn}: {moved:?}");
                        let (a, b, o) = (moved.center(), was.center(), start.center());
                        let m = ((a.0 - b.0) * pw, (a.1 - b.1) * ph);
                        let d = (step * ux * pw, step * uy * ph);
                        let now = (a.0 - o.0) * pw * ux + (a.1 - o.1) * ph * uy;
                        assert!(
                            now >= along - 2.0 * SLIP,
                            "{at}: back from {along} to {now}"
                        );
                        assert!(
                            m.0.hypot(m.1) <= d.0.hypot(d.1) + 2.0 * SLIP,
                            "{at}: jumped"
                        );
                        along = along.max(now);
                        was = moved;
                    }
                }
            }
        });
    }

    /// Unturned, a move is what it was: the whole of it, or the axes
    /// one at a time.
    #[test]
    fn an_unturned_move_is_as_it_was() {
        let (w, h) = (6000.0, 4000.0);
        let g = Geometry::default();
        let start = Crop::of([0.5, 0.2, 0.4, 0.5]);
        let moved = g.drag_within(&start, Handle::Move, 0.3, 0.1, None, (w, h));
        assert!((moved.x + moved.w - 1.0).abs() < 1e-3, "{moved:?}");
        assert!((moved.y - 0.3).abs() < 1e-3, "{moved:?}");
        let blocked = g.drag_within(
            &Crop::of([0.0, 0.0, 1.0, 1.0]),
            Handle::Move,
            0.1,
            0.1,
            None,
            (w, h),
        );
        assert!(
            blocked.x.abs() < 1e-5 && blocked.y.abs() < 1e-5,
            "{blocked:?}"
        );
        assert_eq!((blocked.w, blocked.h), (1.0, 1.0));
    }

    /// A move under a keystone and a turn together stays on the source.
    #[test]
    fn a_move_under_a_turn_and_a_keystone_stays_on_the_source() {
        let (w, h) = (6000.0, 4000.0);
        let g = Geometry {
            vertical: 12.0,
            ..turned_by(2.0, false)
        };
        let max = g.largest_fit((0.5, 0.55), 0.75, w, h);
        for (dx, dy) in [(0.2, 0.0), (-0.2, 0.0), (0.0, 0.2), (0.0, -0.2), (0.1, 0.1)] {
            let moved = g.drag_within(&max, Handle::Move, dx, dy, None, (w, h));
            assert!(g.fits(&moved, w, h), "{dx} {dy}: {moved:?}");
            assert!(same_size(&moved, &max), "{dx} {dy}: {moved:?}");
        }
    }

    /// The sizes a picture of a `w` by `h` source is drawn at besides
    /// its own: halved, quartered, an eighth, a reduced size a pixel
    /// off the source's shape each way, and doubled.
    fn drawn_sizes(w: f32, h: f32) -> [(f32, f32); 6] {
        [
            (w / 2.0, h / 2.0),
            (w / 4.0, h / 4.0),
            (w / 8.0, h / 8.0),
            ((w / 4.0).floor(), (h / 4.0).floor() + 1.0),
            ((w / 4.0).floor() + 1.0, (h / 4.0).floor()),
            (w * 2.0, h * 2.0),
        ]
    }

    /// Crops flush with a leaning edge of the source, as the user makes
    /// them at the source's size: the largest of a shape, one a handle
    /// drew out against an edge (a side and a corner), and one moved
    /// into an edge each of eight ways.
    fn flush_crops(g: &Geometry, shape: f32, (w, h): (f32, f32)) -> Vec<(String, Crop)> {
        let max = g.largest_fit((0.5, 0.5), shape, w, h);
        let (cx, cy) = max.center();
        let roomy = |s: f32| Crop {
            x: cx - max.w * s / 2.0,
            y: cy - max.h * s / 2.0,
            w: max.w * s,
            h: max.h * s,
        };
        let mut all = vec![("largest".to_string(), max)];
        for (handle, dx, dy) in [
            (Handle::Right, 0.5, 0.0),
            (Handle::Top, 0.0, -0.5),
            (Handle::BottomLeft, -0.5, 0.5),
        ] {
            let drawn = g.drag_within(&roomy(0.5), handle, dx, dy, None, (w, h));
            all.push((format!("{handle:?} drawn out"), drawn));
        }
        for turn in 0..8 {
            let a = turn as f32 * std::f32::consts::TAU / 8.0;
            let (dx, dy) = (0.3 * a.cos(), 0.3 * a.sin());
            let moved = g.drag_within(&roomy(0.9), Handle::Move, dx, dy, None, (w, h));
            all.push((format!("moved by {dx} {dy}"), moved));
        }
        all
    }

    /// A stored crop flush with a leaning edge (the largest, one a
    /// handle drew out against an edge, one moved into an edge) is
    /// decided once, at the source's size, and is the same crop, to a
    /// millionth of the plane, at every size the picture is drawn at:
    /// halved, quartered, an eighth, a reduced size a pixel off the
    /// source's shape, and doubled. At the source's own size it is the
    /// crop it always was there; a moved one, flush with the edge, is
    /// the crop the user left.
    #[test]
    fn a_crop_against_a_leaning_edge_is_the_same_at_every_size_it_is_drawn_at() {
        for (w, h) in [(6000.0f32, 4000.0f32), (4640.0, 3472.0)] {
            for g in &leaning() {
                for shape in [0.75f32, 65.0 / 24.0, 1.0] {
                    for (how, crop) in flush_crops(g, shape, (w, h)) {
                        let said = format!("{} of {shape}, {how}: {crop:?}", case_name(g, w, h));
                        let stored = Geometry {
                            crop: Some(crop),
                            ..g.clone()
                        };
                        let truth = stored.effective_crop(w, h, None);
                        if how.starts_with("moved") {
                            assert_eq!(truth, crop, "{said}: a move stands where it was left");
                        }
                        let decided = stored.decided_at(w, h, None);
                        assert_eq!(decided.effective_crop(w, h, None), truth, "{said}");
                        assert_eq!(decided.frame(w, h, None), stored.frame(w, h, None));
                        for (sw, sh) in drawn_sizes(w, h) {
                            let at = decided.effective_crop(sw, sh, None);
                            let off = [
                                at.x - truth.x,
                                at.y - truth.y,
                                at.w - truth.w,
                                at.h - truth.h,
                            ]
                            .into_iter()
                            .fold(0.0f32, |m, d| m.max(d.abs()));
                            assert!(off <= 1e-6, "{said} at {sw}x{sh}: {at:?}");
                        }
                    }
                }
            }
        }
    }

    /// A crop the source's size refits (a turn since left it off the
    /// picture) is refitted once, there, and every size it is drawn at
    /// shows that refit, not one of its own.
    #[test]
    fn a_crop_refitted_at_the_source_size_is_the_refit_at_every_size() {
        for (w, h) in [(6000.0f32, 4000.0f32), (4640.0, 3472.0)] {
            for g in &leaning() {
                let stored = Geometry {
                    crop: Some(Crop::of([0.0, 0.0, 1.0, 1.0])),
                    aspect: Aspect::Ratio { w: 3.0, h: 2.0 },
                    ..g.clone()
                };
                let truth = stored.effective_crop(w, h, None);
                let decided = stored.decided_at(w, h, None);
                for (sw, sh) in drawn_sizes(w, h) {
                    assert_eq!(
                        decided.effective_crop(sw, sh, None),
                        truth,
                        "{} at {sw}x{sh}",
                        case_name(g, w, h)
                    );
                }
            }
        }
    }

    /// Unturned and with nothing set, a geometry leaves the source
    /// whole and is decided as it is; a decided geometry is decided
    /// again as it is, and never written.
    #[test]
    fn a_decided_geometry_is_the_renderers_alone() {
        let whole = Geometry::default();
        assert_eq!(whole.decided_at(6000.0, 4000.0, None), whole);
        let g = Geometry {
            crop: Some(Crop::of([0.3, 0.3, 0.4, 0.4])),
            ..turned_by(10.0, false)
        };
        let decided = g.decided_at(6000.0, 4000.0, None);
        assert!(decided.decided);
        assert_eq!(decided.decided_at(6000.0, 4000.0, None), decided);
        let json = serde_json::to_string(&decided).unwrap();
        assert_eq!(json, serde_json::to_string(&g).unwrap());
        assert!(!serde_json::from_str::<Geometry>(&json).unwrap().decided);
    }

    /// A crop as large as fits, pressed and dragged back and forth a
    /// thousand times along the edges it may slide on, is drawn in by
    /// the rounding of `fits` once at most, not at every press.
    #[test]
    fn a_largest_crop_dragged_back_and_forth_keeps_its_size() {
        moving_cases(|g, max, ratio, (w, h), said| {
            let mut crop = max;
            for i in 0..1000 {
                let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
                for (dx, dy) in [(0.01 * sign, 0.0), (0.0, 0.01 * sign)] {
                    crop = g.drag_within(&crop, Handle::Move, dx, dy, ratio, (w, h));
                }
            }
            assert!(g.fits(&crop, w, h), "{said}: {crop:?}");
            let kept = (crop.w / max.w - 1.0)
                .abs()
                .max((crop.h / max.h - 1.0).abs());
            assert!(kept < 1e-4, "{said}: {max:?} to {crop:?}");
        });
    }
}
