//! Masks: where a local adjustment acts, as shapes evaluated at a
//! point. Positions are in units of the developed picture's width,
//! both ways, so a shape keeps its proportions and survives a crop
//! or the edit's own quarter turns, which only change what is looked
//! at.
//!
//! A turn of the *frame* ([`crate::Sidecar::turn`]) is a different
//! thing and does not survive on its own: it re-orients the
//! developed picture itself, so the picture under a shape has moved.
//! [`Turned`] is the map that carries a shape with it.
//!
//! The curvature model of the linear gradient (edge distance
//! `d = y0 - c * x0^2`) is the idea used by darktable's gradient mask;
//! the formula alone, no code of it.

use serde::{Deserialize, Serialize};

use crate::brush::Stroke;

/// A point or a pair of radii, in units of the picture's width.
pub type Pos = [f32; 2];

/// How a point in the developed picture's own units moves when the
/// picture under it is turned a quarter at a time.
///
/// Both coordinates are in units of the picture's *width*, so a
/// quarter turn is not a plain rotation of the numbers: the width
/// becomes the height, and every distance in these units grows or
/// shrinks by the old picture's aspect. Left alone through a quarter
/// turn, a radial mask on the face of a portrait frame stays at 48%
/// across, slides to 63% down and grows by half. So the map is the
/// pixel rotation with the change of unit after it: for a quarter
/// clockwise of a picture `w` by `h`, a pixel `(x, y)` goes to
/// `(h - y, x)` and the new width is `h`, which in width units is
/// `(u, v) -> (1 - v·a, u·a)` with `a = w / h`, every length times
/// `a`. A half turn keeps the width, so nothing scales.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Turned {
    /// Quarter turns clockwise, 0 to 3.
    quarters: u8,
    /// The picture's width over its height, before the turn.
    aspect: f32,
}

impl Turned {
    /// `quarters` clockwise of a picture whose width over height is
    /// `aspect`. An aspect that is not a positive number is taken as
    /// a square, which is the nearest thing to doing no harm.
    pub fn new(quarters: i32, aspect: f32) -> Self {
        Self {
            quarters: quarters.rem_euclid(4) as u8,
            aspect: if aspect.is_finite() && aspect > 0.0 {
                aspect
            } else {
                1.0
            },
        }
    }

    pub fn is_identity(self) -> bool {
        self.quarters == 0
    }

    /// The turn that takes this one back, on the picture it leaves: a
    /// quarter turn leaves the height as the width.
    pub fn back(self) -> Self {
        let aspect = if self.quarters % 2 == 1 {
            1.0 / self.aspect
        } else {
            self.aspect
        };
        Self::new(-i32::from(self.quarters), aspect)
    }

    /// What a length in these units is multiplied by: the old
    /// picture's width over the new one's.
    pub fn scale(self) -> f32 {
        if self.quarters % 2 == 1 {
            self.aspect
        } else {
            1.0
        }
    }

    /// A point of the picture.
    pub fn pos(self, p: Pos) -> Pos {
        let a = self.aspect;
        match self.quarters {
            1 => [1.0 - p[1] * a, p[0] * a],
            2 => [1.0 - p[0], 1.0 / a - p[1]],
            3 => [p[1] * a, a * (1.0 - p[0])],
            _ => p,
        }
    }

    /// A vector rather than a point — a patch's offset to its source:
    /// the turn and the scale, and no origin to move.
    pub fn offset(self, d: Pos) -> Pos {
        let s = self.scale();
        match self.quarters {
            1 => [-d[1] * s, d[0] * s],
            2 => [-d[0], -d[1]],
            3 => [d[1] * s, -d[0] * s],
            _ => d,
        }
    }

    /// A radial's angle in degrees, which grows clockwise on the
    /// screen as [`Shape::Radial`] reads it, so it turns with the
    /// picture. Kept within ±180, where the viewport's drag puts it.
    pub fn angle(self, degrees: f32) -> f32 {
        if self.is_identity() {
            return degrees;
        }
        let a = (degrees + 90.0 * f32::from(self.quarters)).rem_euclid(360.0);
        if a > 180.0 { a - 360.0 } else { a }
    }
}

/// The smallest shape a drag makes, in units of the picture's width:
/// below it there is nothing to see and nothing to grab hold of, so a
/// drag that short is a click and a radius that short is that much.
pub const MIN_RADIUS: f32 = 0.005;

/// Default radial turn-handle reach past the axis ends, as a multiple of each
/// radius. Because rotation only uses direction from the center, viewports may
/// reposition these handles at a fixed screen-pixel offset instead.
pub const TURN_REACH: f32 = 1.2;

/// Minimum and maximum offset (in normalized image width) for a linear
/// gradient's turn handle past its `to` end along the gradient axis.
pub const LINE_TURN_LEAST: f32 = 0.03;
pub const LINE_TURN_MOST: f32 = 0.06;

/// Return a linear gradient's midpoint, unit axis vector (`from` -> `to`), and length.
fn line_axis(from: [f32; 2], to: [f32; 2]) -> ((f32, f32), (f32, f32), f32) {
    let mid = ((from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0);
    let (ax, ay) = (to[0] - from[0], to[1] - from[1]);
    let len = (ax * ax + ay * ay).sqrt();
    let dir = if len > f32::EPSILON {
        (ax / len, ay / len)
    } else {
        (0.0, 1.0)
    };
    (mid, dir, len)
}

/// Project `p` onto the line through `anchor` along unit vector `dir` so
/// end-handle drags resize along the gradient axis without rotating it.
fn onto_axis(anchor: (f32, f32), dir: (f32, f32), p: (f32, f32)) -> (f32, f32) {
    let t = (p.0 - anchor.0) * dir.0 + (p.1 - anchor.1) * dir.1;
    (anchor.0 + dir.0 * t, anchor.1 + dir.1 * t)
}

/// The point at least `MIN_RADIUS` from `anchor` toward `p` — `p`
/// itself once that is far enough. `p` on (or all but on) `anchor`
/// gives no direction to take from it, so it takes the direction from
/// `anchor` to `was` instead — wherever the moving end was before this
/// drag — and an arbitrary axis if that is degenerate too, rather than
/// ever collapsing to `anchor` or dividing by zero.
fn toward_at_least(anchor: (f32, f32), p: (f32, f32), was: (f32, f32)) -> (f32, f32) {
    let (dx, dy) = (p.0 - anchor.0, p.1 - anchor.1);
    let len = (dx * dx + dy * dy).sqrt();
    if len >= MIN_RADIUS {
        return p;
    }
    let (ux, uy) = if len > f32::EPSILON {
        (dx / len, dy / len)
    } else {
        let (ox, oy) = (was.0 - anchor.0, was.1 - anchor.1);
        let olen = (ox * ox + oy * oy).sqrt();
        if olen > f32::EPSILON {
            (ox / olen, oy / olen)
        } else {
            (1.0, 0.0)
        }
    };
    (anchor.0 + ux * MIN_RADIUS, anchor.1 + uy * MIN_RADIUS)
}

/// Shift's step for a linear gradient's direction, in degrees.
pub const ANGLE_STEP: f32 = 15.0;

/// `p` turned about `anchor` to the nearest [`ANGLE_STEP`], at its own
/// distance: Shift's hold on a linear gradient. Both coordinates are
/// in the picture's width, so the angle is the picture's own.
pub fn on_angle_step(anchor: (f32, f32), p: (f32, f32)) -> (f32, f32) {
    let (dx, dy) = (p.0 - anchor.0, p.1 - anchor.1);
    let reach = dx.hypot(dy);
    if reach <= f32::EPSILON {
        return p;
    }
    let step = ANGLE_STEP.to_radians();
    let (s, c) = ((dy.atan2(dx) / step).round() * step).sin_cos();
    (anchor.0 + reach * c, anchor.1 + reach * s)
}

/// The most a linear gradient's curvature is set to, either way: at a
/// quarter of the picture's diagonal from its axis an edge has moved by
/// an eighth of the diagonal, and at half of it by a half.
pub const MAX_CURVATURE: f32 = 2.0;

fn is_off(on: &bool) -> bool {
    !on
}

fn is_straight(curvature: &f32) -> bool {
    *curvature == 0.0
}

/// A linear gradient's ramp: where a point lies between its two ends,
/// 0 on the line through `from`, 1 on the one through `to`.
///
/// The curvature model (edge distance `d = y0 - c * x0^2`) is the idea
/// used by darktable's gradient mask. `x0` runs along the edge and `y0`
/// across it, toward `to`, both from the middle of the gradient and in
/// units of the picture's diagonal; `c` is the curvature. The ramp reads
/// `d` where the straight one reads `y0`, so the fade follows the curve
/// and is as long along the axis everywhere; square to a steep stretch
/// of the curve it is narrower. The diagonal, unlike the width, is the
/// same before and after a quarter turn, so a turned picture keeps its
/// curvature.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LinearRamp {
    from: Pos,
    axis: Pos,
    len2: f32,
    /// What the square of a point's cross product with the axis takes
    /// off the straight ramp: the curvature, brought from the diagonal
    /// to the masks' units and over the gradient's length. Exactly zero
    /// for a straight one. The viewport's shader is handed this number.
    pub bend: f32,
}

impl LinearRamp {
    /// The ramp on a picture `aspect` (height over width) tall; none for
    /// a gradient of no length.
    pub fn new(from: Pos, to: Pos, curvature: f32, aspect: f32) -> Option<Self> {
        let axis = [to[0] - from[0], to[1] - from[1]];
        let len2 = axis[0] * axis[0] + axis[1] * axis[1];
        if len2 < 1e-12 {
            return None;
        }
        let bend = if is_straight(&curvature) {
            0.0
        } else {
            curvature / (1f32.hypot(aspect) * len2 * len2.sqrt())
        };
        Some(Self {
            from,
            axis,
            len2,
            bend,
        })
    }

    /// Where (u, v) lies on the ramp, past 0 and 1 beyond its ends.
    pub fn at(&self, u: f32, v: f32) -> f32 {
        let (x, y) = (u - self.from[0], v - self.from[1]);
        let t = (x * self.axis[0] + y * self.axis[1]) / self.len2;
        if self.bend == 0.0 {
            return t;
        }
        let cross = x * self.axis[1] - y * self.axis[0];
        t - self.bend * cross * cross
    }

    /// The point `along` the edge from the axis, in the picture's width,
    /// on the line where the ramp reads `t`: what the guide lines draw.
    pub fn point(&self, t: f32, along: f32) -> (f32, f32) {
        let len = self.len2.sqrt();
        let cross = along * len;
        self.off_axis(t + self.bend * cross * cross, along)
    }

    /// The control point of the quadratic Bezier that is the same line
    /// between `a` and `b` along the edge: a stretch of a parabola is
    /// one exactly.
    pub fn control(&self, t: f32, a: f32, b: f32) -> (f32, f32) {
        self.off_axis(t + self.bend * a * b * self.len2, (a + b) / 2.0)
    }

    /// The point `t` of the way along the axis and `along` square to it.
    fn off_axis(&self, t: f32, along: f32) -> (f32, f32) {
        let k = along / self.len2.sqrt();
        (
            self.from[0] + t * self.axis[0] + k * self.axis[1],
            self.from[1] + t * self.axis[1] - k * self.axis[0],
        )
    }
}

/// The order of a shape's handles in [`Shape::handles`], which the drags
/// and the view's handle drawing go by.
pub mod handles {
    use std::ops::RangeInclusive;

    /// A linear gradient's middle, which moves the whole.
    pub const LINEAR_MIDDLE: usize = 0;
    /// A linear gradient's `from` end line.
    pub const LINEAR_FROM: usize = 1;
    /// A linear gradient's `to` end line.
    pub const LINEAR_TO: usize = 2;
    /// The ring on a linear gradient's axis past `to`, which turns it.
    pub const LINEAR_TURN: usize = 3;
    /// How many handles a linear gradient has.
    pub const LINEAR_COUNT: usize = 4;
    /// A radial gradient's center, which moves the whole.
    pub const RADIAL_CENTER: usize = 0;
    /// A radial gradient's axis ends: +x, -x, +y, -y in its own frame.
    pub const RADIAL_ENDS: RangeInclusive<usize> = 1..=4;
    /// The same four ends on the feather's inner ring.
    pub const RADIAL_FEATHERS: RangeInclusive<usize> = 5..=8;
    /// The four turn handles just past the axis ends.
    pub const RADIAL_TURNS: RangeInclusive<usize> = 9..=12;
    /// How many handles a radial gradient has.
    pub const RADIAL_COUNT: usize = 13;
}

/// A shape's value at a point, 0 to 1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Shape {
    /// One on the `from` side of the line through `from` at right
    /// angles to `from`-`to`, nothing beyond the like line through
    /// `to`, Hermite's step between: half at the middle line, flat at
    /// both ends. `curvature` bends all three lines alike into
    /// parabolas about the gradient's own axis ([`LinearRamp`]),
    /// positive with their arms toward `to`; left out of the sidecar
    /// at zero, the straight gradient, so one written before it reads
    /// and writes as it did.
    Linear {
        from: Pos,
        to: Pos,
        #[serde(default, skip_serializing_if = "is_straight")]
        curvature: f32,
    },
    /// One inside an ellipse turned by `angle` degrees, fading over
    /// the outer `feather` (0 to 1) of its radii to nothing at the
    /// edge.
    Radial {
        #[serde(alias = "centre")]
        center: Pos,
        radius: Pos,
        angle: f32,
        feather: f32,
    },
    /// Painted: its strokes in order, rasterized by `brush::Raster`.
    /// It has no value of its own; `Mask::at_with` is given one.
    Brush { strokes: Vec<Stroke> },
    /// The picture's subject, found by a model (greycard-ai). Like a
    /// brush it has no value of its own. `fine` has its outline crisp and
    /// its hair drawn from the picture (greycard-ai's `subject::fine`),
    /// left out of the sidecar where it is not asked for, as an Object's
    /// is: a mask made before it is the mask it was.
    Subject {
        #[serde(default, skip_serializing_if = "is_off")]
        fine: bool,
    },
    /// Everything the Subject model does not call the subject: one
    /// minus its matte, from the same run (greycard-ui's `ai` shares
    /// it, so a mask with both costs one model call rather than two).
    /// A kind of its own, not a Subject with `invert` set, so a later
    /// model that finds the true background — rather than the
    /// subject's complement — can fill it without touching the
    /// schema. Like a brush it has no value of its own.
    Background {
        #[serde(default, skip_serializing_if = "is_off")]
        fine: bool,
    },
    /// The picture's sky, found by a model (greycard-ai's `sky`), and
    /// nothing on a picture with none. `picks` are clicks that correct
    /// it: on sky it missed, or (not positive) on what is not sky.
    /// Like a brush it has no value of its own.
    Sky {
        #[serde(default)]
        picks: Vec<Pick>,
    },
    /// A part of the landscape, found from the same model's scene
    /// labels as the sky (greycard-ai's `landscape`): the picture's
    /// water, foliage, mountains or buildings, and nothing on a
    /// picture where the model is not sure of them. No picks: its
    /// outline is the model's own labels, which a click has nothing
    /// to steer, so a correction is another shape in the mask. A group
    /// a later build added loads as `Other` and is written back as it
    /// came, counted as a shape this build does not know. Like a brush
    /// it has no value of its own.
    Landscape { group: LandscapeGroup },
    /// Things picked out by a model from clicks and boxes. Like a
    /// brush it has no value of its own. `fine` has the edge from the
    /// Subject model, hair, branches, and the gaps between them
    /// (greycard-ai's `object::edge`), left out of the sidecar where it is
    /// not asked for, so one written before it reads and writes as it did.
    Object {
        picks: Vec<Pick>,
        boxes: Vec<[Pos; 2]>,
        #[serde(default, skip_serializing_if = "is_off")]
        fine: bool,
    },
    /// A part of a person, found by a model (greycard-ai's `sam3`)
    /// from a phrase in its table ("iris of the eye", "upper body
    /// clothing"), asked by `route`; of `person` alone when there is
    /// one (the person picked, or the one person on the picture it was
    /// made on), else of everyone (All people). The person is found
    /// afresh on every picture the shape lands on, by their signature,
    /// so a shape pasted to another frame looks for the same person
    /// rather than whoever stands where they stood. Like a brush it has
    /// no value of its own.
    Part {
        phrase: String,
        route: Route,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        person: Option<Person>,
    },
    /// A window on the picture's lightness: one where the [`Sample`]'s
    /// lightness lies from `low` to `high`, falling to nothing over
    /// `low_feather` below `low` and `high_feather` above `high`. All
    /// four in Oklab L, 0 to 1. It has no place of its own; it is
    /// given the picture's sample at a point (`Mask::at_sampled`).
    Luminance {
        low: f32,
        high: f32,
        low_feather: f32,
        high_feather: f32,
    },
    /// A window on the picture's color in Oklch: one where the
    /// sample's hue lies within `width / 2` degrees of `hue` and its
    /// chroma is `chroma` or more; nothing past `hue_feather` degrees
    /// further round, or `chroma_feather` under the floor. Given the
    /// sample as a luminance window is.
    Color {
        hue: f32,
        width: f32,
        hue_feather: f32,
        chroma: f32,
        chroma_feather: f32,
    },
    /// A window on how far the picture is: one where the frame's depth
    /// map lies from `near` to `far`, falling to nothing over
    /// `near_feather` nearer than `near` and `far_feather` farther than
    /// `far`, as a luminance window over its lightness. All four on
    /// the map's scale, 0 the nearest to 1 the farthest (the sky and
    /// whatever lies past the frame's own far end sit at 1), which is
    /// relative to each frame, not a distance. The map is the frame's,
    /// one for every Depth shape on it, made by a model
    /// (greycard-ai's `depth`); without it the shape is nothing, as a
    /// learned shape is without its raster. Near is never past far: a
    /// pair written the other way round is read swapped, feathers with
    /// it, wherever the window is read ([`Shape::of_depth`]), as a
    /// luminance window's High under its Low is.
    Depth {
        near: f32,
        far: f32,
        near_feather: f32,
        far_feather: f32,
    },
    /// The whole frame, edge to edge: one everywhere. It has no place
    /// and nothing to set, so it goes to another frame as it is.
    FillFrame {},
    /// A shape this build does not know, from a sidecar written by a
    /// later one: loaded so the rest of the edit is not lost with it,
    /// counted as nothing (not even joined, as a shape switched off
    /// is not), and dropped when the mask is written again.
    #[serde(other)]
    Unknown,
}

/// The picture at a point, as the range shapes read it: the developed
/// picture there before any look — before the mask's own adjustments,
/// before the global tone and color — brought to the picture's global
/// exposure (not the baseline a raw is shown brighter by), in Oklab.
/// `lightness` is the pixel's own L, not clipped: 1 is the sensor's
/// white at an exposure of nothing, and a highlight past it reads
/// more. `a` and `b` are the mean of a small box about it, the one the
/// mixer reads a hue from, so a color window does not pick noise.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Sample {
    pub lightness: f32,
    pub a: f32,
    pub b: f32,
}

impl Sample {
    /// The Oklch hue in degrees, 0 to 360.
    pub fn hue(self) -> f32 {
        self.b.atan2(self.a).to_degrees().rem_euclid(360.0)
    }

    pub fn chroma(self) -> f32 {
        self.a.hypot(self.b)
    }
}

/// The hue the vibrance protection centers on (notes §60), where skin
/// sits in Oklab: the Skin preset's center.
pub const SKIN_HUE: f32 = 55.0;

impl Shape {
    /// A luminance window over the bright part of the picture: what a
    /// new one starts at, which a sky is usually in.
    pub const LUMINANCE: Shape = Shape::Luminance {
        low: 0.7,
        high: 1.0,
        low_feather: 0.1,
        high_feather: 0.0,
    };

    /// A color window at `hue`: 30 degrees wide at full, a further 30
    /// each side to nothing, and a floor on the chroma that keeps the
    /// near-greys out, whose hue is their noise: full from 0.03, half
    /// at 0.02, nothing under 0.01, where a flat grey's local mean sits
    /// well below and a pale skin well above.
    pub fn color_at(hue: f32) -> Shape {
        Shape::Color {
            hue: hue.rem_euclid(360.0),
            width: 30.0,
            hue_feather: 30.0,
            chroma: 0.03,
            chroma_feather: 0.02,
        }
    }

    /// The Skin preset, and where a new color window starts: centered
    /// at the vibrance protection's skin hue (notes §60), but wider
    /// and lower than a window for a thing. Measured on a pale
    /// portrait (`066A3439.CR3`), the face's local mean runs from 18
    /// degrees at the lips, the nose and the pink of the forehead to
    /// 53 on the cheeks, at chromas down to 0.022 in its highlights; a
    /// window a skin's width round 55 left the pink half of that face
    /// at a quarter. So: full from 25 to 85 degrees, nothing by 0 or
    /// 110 (the greens and the blues stay out), full from a chroma of
    /// 0.02, nothing under 0.01, where the cream cardigan beside it
    /// sits.
    pub fn skin() -> Shape {
        Shape::Color {
            hue: SKIN_HUE,
            width: 60.0,
            hue_feather: 25.0,
            chroma: 0.02,
            chroma_feather: 0.01,
        }
    }

    /// A depth window over the near part of the picture, which a
    /// subject usually is in: what a new one starts at.
    pub const DEPTH: Shape = Shape::Depth {
        near: 0.0,
        far: 0.3,
        near_feather: 0.0,
        far_feather: 0.1,
    };

    /// Whether the shape reads the frame's depth map.
    pub fn is_depth(&self) -> bool {
        matches!(self, Shape::Depth { .. })
    }

    /// The shape with a depth window's ends in order: near past far is
    /// the two swapped, their feathers with them, so the edge each
    /// feather fades from keeps it. Every other shape as it is.
    pub fn normalized(self) -> Shape {
        match self {
            Shape::Depth {
                near,
                far,
                near_feather,
                far_feather,
            } if near > far => Shape::Depth {
                near: far,
                far: near,
                near_feather: far_feather,
                far_feather: near_feather,
            },
            other => other,
        }
    }

    /// A depth window's value at a point whose depth map reads
    /// `depth`; nothing for any other shape. Through [`open_window`],
    /// as a luminance window's lightness: an end at 0 or 1 is open, so
    /// the nearest (0) is in a window from 0 and the sky (1) in one to
    /// 1 fully, whatever the feathers.
    pub fn of_depth(&self, depth: f32) -> f32 {
        match *self {
            Shape::Depth {
                near,
                far,
                near_feather,
                far_feather,
            } => {
                // In order as the load puts it, for a shape made in code.
                let (near, far, near_feather, far_feather) = if near > far {
                    (far, near, far_feather, near_feather)
                } else {
                    (near, far, near_feather, far_feather)
                };
                open_window(depth, near, far, near_feather, far_feather)
            }
            _ => 0.0,
        }
    }

    /// Whether the shape reads the picture rather than a place in it.
    pub fn is_range(&self) -> bool {
        matches!(self, Shape::Luminance { .. } | Shape::Color { .. })
    }

    /// Whether the shape reads the picture's color, which is the mean
    /// about a pixel and costs a pass of its own.
    pub fn is_color(&self) -> bool {
        matches!(self, Shape::Color { .. })
    }

    /// A range shape's value for the picture's `sample` at a point;
    /// nothing for any other shape.
    pub fn of_sample(&self, s: Sample) -> f32 {
        match *self {
            Shape::Luminance {
                low,
                high,
                low_feather,
                high_feather,
            } => {
                // High under Low is High at Low: the sliders push one
                // another, and a sidecar written by hand is read so.
                // An edge at an end of the scale is open: a window up
                // to 1 takes the highlights past the sensor's white,
                // one down from 0 everything under it.
                open_window(s.lightness, low, high.max(low), low_feather, high_feather)
            }
            Shape::Color {
                hue,
                width,
                hue_feather,
                chroma,
                chroma_feather,
            } => {
                // No chroma, no hue: a true grey is in no color's window.
                let c = s.chroma();
                if c <= 0.0 {
                    return 0.0;
                }
                let d = (s.hue() - hue + 180.0).rem_euclid(360.0) - 180.0;
                let half = (width * 0.5).max(0.0);
                let h = window(d.abs(), 0.0, half, 0.0, hue_feather.max(0.0));
                // The fade runs down from the floor to no chroma at
                // most: under that there is nothing to fade to.
                let floor = chroma.max(0.0);
                let fade = chroma_feather.clamp(0.0, floor);
                h * smoothstep(floor - fade, floor, c)
            }
            _ => 0.0,
        }
    }
}

/// One from `low` to `high`, both ends in; rising from nothing at
/// `low - low_feather`, falling to nothing at `high + high_feather`,
/// each by Hermite's step; a feather of nothing a hard edge.
pub fn window(x: f32, low: f32, high: f32, low_feather: f32, high_feather: f32) -> f32 {
    smoothstep(low - low_feather.max(0.0), low, x)
        * smoothstep(-high - high_feather.max(0.0), -high, -x)
}

/// [`window`] on a scale from 0 to 1 whose ends are open: a `low` at 0
/// or under takes everything below it, a `high` at 1 or over
/// everything above, each whatever its feather, so the window is one
/// sided there. The luminance window's (a highlight past the sensor's
/// white is in a window up to 1) and the depth window's (the sky,
/// which the map puts at exactly 1, is in one to 1, and the nearest,
/// at 0, in one from 0, a texel read a hair past either end too).
pub fn open_window(x: f32, low: f32, high: f32, low_feather: f32, high_feather: f32) -> f32 {
    let rise = if low <= 0.0 {
        1.0
    } else {
        smoothstep(low - low_feather.max(0.0), low, x)
    };
    let fall = if high >= 1.0 {
        1.0
    } else {
        smoothstep(-high - high_feather.max(0.0), -high, -x)
    };
    rise * fall
}

impl Shape {
    /// This shape carried round with a picture that has been turned,
    /// so it covers the same pixels. A shape with no positions of
    /// its own (a subject) is unchanged; its raster is not, and the
    /// caller has to make that again.
    pub fn turn(&mut self, t: Turned) {
        if t.is_identity() {
            return;
        }
        match self {
            Shape::Linear { from, to, .. } => {
                *from = t.pos(*from);
                *to = t.pos(*to);
            }
            Shape::Radial {
                center,
                radius,
                angle,
                ..
            } => {
                *center = t.pos(*center);
                let s = t.scale();
                *radius = [radius[0] * s, radius[1] * s];
                *angle = t.angle(*angle);
            }
            Shape::Brush { strokes } => {
                for stroke in strokes {
                    stroke.turn(t);
                }
            }
            Shape::Subject { .. }
            | Shape::Background { .. }
            | Shape::Luminance { .. }
            | Shape::Color { .. }
            | Shape::Depth { .. }
            | Shape::FillFrame {}
            | Shape::Landscape { .. }
            | Shape::Unknown => {}
            Shape::Sky { picks } => {
                for pick in picks {
                    pick.pos = t.pos(pick.pos);
                }
            }
            Shape::Object { picks, boxes, .. } => {
                for pick in picks {
                    pick.pos = t.pos(pick.pos);
                }
                for b in boxes {
                    *b = [t.pos(b[0]), t.pos(b[1])];
                }
            }
            Shape::Part { person, .. } => {
                if let Some(p) = person {
                    p.at = t.pos(p.at);
                }
            }
        }
    }
}

/// How a part's phrase is asked: on the whole picture, or by a cascade
/// of crops through a face to an eye or the mouth. greycard-ai's
/// `sam3::Route`, by the same names. A route a later build added loads
/// as `Other` and is written back as it came; the part it is in counts
/// as a shape this build does not know ([`Shape::is_unknown`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum Route {
    Whole,
    Eye,
    Mouth,
    Other(String),
}

impl Route {
    pub fn name(&self) -> &str {
        match self {
            Route::Whole => "whole",
            Route::Eye => "eye",
            Route::Mouth => "mouth",
            Route::Other(name) => name,
        }
    }
}

impl From<String> for Route {
    fn from(name: String) -> Self {
        match name.as_str() {
            "whole" => Route::Whole,
            "eye" => Route::Eye,
            "mouth" => Route::Mouth,
            _ => Route::Other(name),
        }
    }
}

impl From<Route> for String {
    fn from(route: Route) -> Self {
        route.name().to_string()
    }
}

/// Which part of the landscape a [`Shape::Landscape`] is, by the same
/// names as greycard-ai's `landscape::Group`. A group a later build
/// added loads as `Other` and is written back as it came; the shape
/// counts as one this build does not know ([`Shape::is_unknown`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum LandscapeGroup {
    Water,
    Foliage,
    Mountain,
    Building,
    Other(String),
}

impl LandscapeGroup {
    /// The groups this build makes, in the order the panel names them.
    pub const KNOWN: [LandscapeGroup; 4] = [
        LandscapeGroup::Water,
        LandscapeGroup::Foliage,
        LandscapeGroup::Mountain,
        LandscapeGroup::Building,
    ];

    /// The sidecar's name.
    pub fn name(&self) -> &str {
        match self {
            LandscapeGroup::Water => "water",
            LandscapeGroup::Foliage => "foliage",
            LandscapeGroup::Mountain => "mountain",
            LandscapeGroup::Building => "building",
            LandscapeGroup::Other(name) => name,
        }
    }

    /// The panel's name: the shape's, and the offer's.
    pub fn label(&self) -> &'static str {
        match self {
            LandscapeGroup::Water => "Water",
            LandscapeGroup::Foliage => "Foliage",
            LandscapeGroup::Mountain => "Mountain",
            LandscapeGroup::Building => "Building",
            LandscapeGroup::Other(_) => "Landscape",
        }
    }

    /// The known group the panel calls `label`.
    pub fn of_label(label: &str) -> Option<Self> {
        Self::KNOWN.into_iter().find(|g| g.label() == label)
    }
}

impl From<String> for LandscapeGroup {
    fn from(name: String) -> Self {
        match name.as_str() {
            "water" => LandscapeGroup::Water,
            "foliage" => LandscapeGroup::Foliage,
            "mountain" => LandscapeGroup::Mountain,
            "building" => LandscapeGroup::Building,
            _ => LandscapeGroup::Other(name),
        }
    }
}

impl From<LandscapeGroup> for String {
    fn from(group: LandscapeGroup) -> Self {
        group.name().to_string()
    }
}

/// Who a Part is of: what they are known by, where their face was on
/// the picture the shape was made on (in the masks' units, turned with
/// the shape), and that picture, by its content hash (greycard-library's
/// `hash_file`, the library's and the archive's name for a file
/// whatever its path). On that picture the person is the face at `at`,
/// whatever has been done to the picture since; elsewhere they are
/// looked for by their signature.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Person {
    pub signature: Signature,
    pub at: Pos,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<String>,
}

/// A person's signature as stored: the kind by name and its values,
/// as greycard-ai's `sam3::Signature` writes them. Kept here as it
/// came, whatever the kind, so a kind this build does not know loads
/// and is written back unchanged; what the values mean is the model
/// side's, which compares them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Signature {
    pub kind: String,
    pub values: Vec<f32>,
}

/// One entry of the People menu: its label, the group it is under, the
/// phrase it asks for and how.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartKind {
    pub group: &'static str,
    pub label: &'static str,
    pub phrase: &'static str,
    pub route: Route,
}

const fn part(
    group: &'static str,
    label: &'static str,
    phrase: &'static str,
    route: Route,
) -> PartKind {
    PartKind {
        group,
        label,
        phrase,
        route,
    }
}

/// The People menu, in order: the whole person on their own at the
/// top, then Face, Body, Clothing. Clothing is by where it is worn, so
/// Top asks for "upper body clothing", which takes a coat and the top
/// under it as one.
pub const PARTS: &[PartKind] = &[
    part("Person", "Whole person", "person", Route::Whole),
    part("Face", "Face", "face", Route::Whole),
    part("Face", "Facial skin", "facial skin", Route::Whole),
    part("Face", "Eyebrows", "eyebrows", Route::Whole),
    part("Face", "Eyes", "eyes", Route::Whole),
    part("Face", "Iris", "iris of the eye", Route::Eye),
    part("Face", "Lips", "lips", Route::Mouth),
    part("Face", "Teeth", "teeth", Route::Mouth),
    part("Body", "Skin", "skin", Route::Whole),
    part("Body", "Hair", "hair", Route::Whole),
    part("Body", "Hands", "hands", Route::Whole),
    part("Clothing", "Top", "upper body clothing", Route::Whole),
    part("Clothing", "Bottoms", "lower body clothing", Route::Whole),
    part("Clothing", "Shoes", "shoes", Route::Whole),
    part("Clothing", "All clothing", "clothing", Route::Whole),
];

/// The menu's entry for `phrase`, if it is one of the menu's.
pub fn part_of(phrase: &str) -> Option<&'static PartKind> {
    PARTS.iter().find(|p| p.phrase == phrase)
}

/// A click for an object: on it, or (not positive) on what is not it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Pick {
    pub pos: Pos,
    pub positive: bool,
}

/// How a shape joins what is before it in the mask.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Where either is.
    #[default]
    Add,
    /// Taken away from what is there.
    Subtract,
    /// Only where both are.
    Intersect,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Add, Mode::Subtract, Mode::Intersect];

    pub fn name(self) -> &'static str {
        match self {
            Mode::Add => "Add",
            Mode::Subtract => "Subtract",
            Mode::Intersect => "Intersect",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.name() == name)
    }

    /// The sign the panel shows before a shape.
    pub fn sign(self) -> &'static str {
        match self {
            Mode::Add => "+",
            Mode::Subtract => "\u{2212}",
            Mode::Intersect => "\u{2229}",
        }
    }
}

/// A shape in a mask, and how it joins what is before it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Component {
    pub shape: Shape,
    #[serde(deserialize_with = "crate::meta::newer_loose")]
    pub mode: Mode,
    pub invert: bool,
    /// Off, the shape is not there at all: not "subtract nothing"
    /// but absent from the join, so the mask reads as it did before
    /// the shape was put in. Defaults to on, so a sidecar written
    /// before the field loads unchanged (§16: a new field with a
    /// default is not a change of meaning, so `VERSION` stands).
    pub enabled: bool,
}

impl Component {
    /// Whether this is a brush that paints on the mask before it: joined
    /// by Add and not inverted, so its paint adds and its cut takes
    /// away (`brush`'s doc). Any other brush joins its paint by its
    /// mode as any shape does, and its cut is not read.
    pub fn paints_on_mask(&self) -> bool {
        self.shape.is_brush() && self.mode == Mode::Add && !self.invert
    }
}

impl Default for Component {
    fn default() -> Self {
        Self {
            shape: Shape::Linear {
                from: [0.0, 0.0],
                to: [0.0, 1.0],
                curvature: 0.0,
            },
            mode: Mode::Add,
            invert: false,
            enabled: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Mask {
    /// Its shapes in order; one this build does not know
    /// ([`Shape::Unknown`]) is not written back.
    #[serde(serialize_with = "known_only")]
    pub components: Vec<Component>,
    pub invert: bool,
    /// Refine edge, 0 to 1: how far the composed mask's edge is drawn
    /// onto the picture's, by a guided filter against it. Nothing,
    /// the default, leaves the mask as its shapes make it, and is left
    /// out of the sidecar, so every sidecar written before it reads
    /// and writes as it did.
    #[serde(skip_serializing_if = "is_unrefined")]
    pub refine: f32,
}

fn is_unrefined(v: &f32) -> bool {
    *v == 0.0
}

impl Mask {
    /// Every shape carried round with a turned picture.
    pub fn turn(&mut self, t: Turned) {
        if t.is_identity() {
            return;
        }
        for c in &mut self.components {
            c.shape.turn(t);
        }
    }
}

impl Shape {
    /// The shape a drag will draw, before it has a place. A part is
    /// `Part:` and its phrase, of everyone; its route is the menu's, or
    /// the whole picture for a phrase the menu does not have.
    pub fn of_kind(kind: &str) -> Self {
        if let Some(phrase) = kind.strip_prefix("Part:") {
            return Shape::Part {
                phrase: phrase.to_string(),
                route: part_of(phrase).map_or(Route::Whole, |p| p.route.clone()),
                person: None,
            };
        }
        match kind {
            "Brush" => Self::Brush {
                strokes: Vec::new(),
            },
            "Subject" => Shape::Subject { fine: false },
            "Background" => Shape::Background { fine: false },
            "Luminance" => Shape::LUMINANCE,
            "Color" => Shape::skin(),
            "Depth" => Shape::DEPTH,
            "Fill frame" => Shape::FillFrame {},
            "Sky" => Shape::Sky { picks: Vec::new() },
            "Water" | "Foliage" | "Mountain" | "Building" => Shape::Landscape {
                group: LandscapeGroup::of_label(kind).expect("one of the four labels"),
            },
            "Object" => Shape::Object {
                picks: Vec::new(),
                boxes: Vec::new(),
                fine: false,
            },
            "Radial" => Shape::Radial {
                center: [0.0, 0.0],
                radius: [0.0, 0.0],
                angle: 0.0,
                feather: 0.5,
            },
            _ => Shape::Linear {
                from: [0.0, 0.0],
                to: [0.0, 0.0],
                curvature: 0.0,
            },
        }
    }

    /// Return handle positions in mask coordinates: center/move handle first,
    /// followed by reshape handles.
    /// - Linear: midpoint (0), `from` (1), `to` (2), turn handle past `to` (3).
    /// - Radial: center (0), axis ends (1..=4), inner feather ring (5..=8),
    ///   and outer turn handles (9..=12).
    /// - Other shapes return an empty list.
    pub fn handles(&self) -> Vec<(f32, f32)> {
        match *self {
            Shape::Brush { .. }
            | Shape::Subject { .. }
            | Shape::Background { .. }
            | Shape::Sky { .. }
            | Shape::Landscape { .. }
            | Shape::Object { .. }
            | Shape::Part { .. }
            | Shape::Luminance { .. }
            | Shape::Color { .. }
            | Shape::Depth { .. }
            | Shape::FillFrame {}
            | Shape::Unknown => Vec::new(),
            Shape::Linear { from, to, .. } => {
                let (mid, dir, len) = line_axis(from, to);
                // In line with the other three, a little past `to`.
                let reach = (len / 5.0).clamp(LINE_TURN_LEAST, LINE_TURN_MOST);
                vec![
                    mid,
                    (from[0], from[1]),
                    (to[0], to[1]),
                    (to[0] + dir.0 * reach, to[1] + dir.1 * reach),
                ]
            }
            Shape::Radial {
                center,
                radius,
                angle,
                feather,
            } => {
                // Center (0), axis ends (1..=4), inner feather handles (5..=8),
                // and outer rotation handles (9..=12).
                let (s, c) = angle.to_radians().sin_cos();
                let ends = |scale: f32| {
                    let (a, b) = (radius[0] * scale, radius[1] * scale);
                    [
                        (center[0] + a * c, center[1] + a * s),
                        (center[0] - a * c, center[1] - a * s),
                        (center[0] - b * s, center[1] + b * c),
                        (center[0] + b * s, center[1] - b * c),
                    ]
                };
                let mut all = vec![(center[0], center[1])];
                all.extend(ends(1.0));
                all.extend(ends(1.0 - feather.clamp(0.0, 1.0)));
                all.extend(ends(TURN_REACH));
                all
            }
        }
    }

    /// Whether `p`, in the masks' units, lies on the shape's body: the
    /// part a press can take hold of to move the whole. For a radial
    /// gradient the ellipse at its radii, the feather's outer edge; for
    /// a linear one the band between its two lines, where it fades,
    /// curved as they are on a picture `aspect` (height over width)
    /// tall. A shape with no handles has no body to hold.
    pub fn on_body(&self, p: (f32, f32), aspect: f32) -> bool {
        match *self {
            Shape::Linear {
                from,
                to,
                curvature,
            } => LinearRamp::new(from, to, curvature, aspect)
                .filter(|r| r.len2 > f32::EPSILON)
                .is_some_and(|r| (0.0..=1.0).contains(&r.at(p.0, p.1))),
            Shape::Radial {
                center,
                radius,
                angle,
                ..
            } => {
                let (rx, ry) = (radius[0].abs(), radius[1].abs());
                if rx <= f32::EPSILON || ry <= f32::EPSILON {
                    return false;
                }
                let (s, c) = angle.to_radians().sin_cos();
                let (dx, dy) = (p.0 - center[0], p.1 - center[1]);
                let (x, y) = ((dx * c + dy * s) / rx, (dy * c - dx * s) / ry);
                x * x + y * y <= 1.0
            }
            Shape::Brush { .. }
            | Shape::Subject { .. }
            | Shape::Background { .. }
            | Shape::Sky { .. }
            | Shape::Landscape { .. }
            | Shape::Object { .. }
            | Shape::Part { .. }
            | Shape::Luminance { .. }
            | Shape::Color { .. }
            | Shape::Depth { .. }
            | Shape::FillFrame {}
            | Shape::Unknown => false,
        }
    }

    /// The shape with handle `handle` moved to `p`, in the masks' units.
    pub fn dragged(&self, handle: usize, p: (f32, f32)) -> Self {
        match *self {
            Shape::Brush { .. }
            | Shape::Subject { .. }
            | Shape::Background { .. }
            | Shape::Sky { .. }
            | Shape::Landscape { .. }
            | Shape::Object { .. }
            | Shape::Part { .. }
            | Shape::Luminance { .. }
            | Shape::Color { .. }
            | Shape::Depth { .. }
            | Shape::FillFrame {}
            | Shape::Unknown => self.clone(),
            Shape::Linear {
                from,
                to,
                curvature,
            } => match handle {
                handles::LINEAR_TURN => {
                    // Turn handle: rotate the gradient around its midpoint while keeping its width.
                    let (mid, _, len) = line_axis(from, to);
                    let (dx, dy) = (p.0 - mid.0, p.1 - mid.1);
                    let d = (dx * dx + dy * dy).sqrt();
                    if d <= f32::EPSILON {
                        return self.clone();
                    }
                    // The turn handle sits past `to`, so the axis points toward it.
                    let dir = (dx / d, dy / d);
                    let h = len / 2.0;
                    Shape::Linear {
                        from: [mid.0 - dir.0 * h, mid.1 - dir.1 * h],
                        to: [mid.0 + dir.0 * h, mid.1 + dir.1 * h],
                        curvature,
                    }
                }
                handles::LINEAR_FROM | handles::LINEAR_TO => {
                    // End handle: move along the gradient axis while keeping the far end fixed.
                    let (_, dir, _) = line_axis(from, to);
                    let (near, far) = if handle == handles::LINEAR_FROM {
                        (from, to)
                    } else {
                        (to, from)
                    };
                    let anchor = (far[0], far[1]);
                    let p = onto_axis(anchor, dir, p);
                    let moved = toward_at_least(anchor, p, (near[0], near[1]));
                    if handle == handles::LINEAR_FROM {
                        Shape::Linear {
                            from: [moved.0, moved.1],
                            to,
                            curvature,
                        }
                    } else {
                        Shape::Linear {
                            from,
                            to: [moved.0, moved.1],
                            curvature,
                        }
                    }
                }
                _ => {
                    let mid = ((from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0);
                    let (dx, dy) = (p.0 - mid.0, p.1 - mid.1);
                    Shape::Linear {
                        from: [from[0] + dx, from[1] + dy],
                        to: [to[0] + dx, to[1] + dy],
                        curvature,
                    }
                }
            },
            Shape::Radial {
                center,
                radius,
                angle,
                feather,
            } => {
                if handle == handles::RADIAL_CENTER {
                    return Shape::Radial {
                        center: [p.0, p.1],
                        radius,
                        angle,
                        feather,
                    };
                }
                let (dx, dy) = (p.0 - center[0], p.1 - center[1]);
                let (s, c) = angle.to_radians().sin_cos();
                let axis_reach = |slot: usize| match slot {
                    0 => dx * c + dy * s,
                    1 => -dx * c - dy * s,
                    2 => dy * c - dx * s,
                    _ => dx * s - dy * c,
                };
                // Feather handles (5..=8): adjust feather from pointer distance along that axis.
                if handles::RADIAL_FEATHERS.contains(&handle) {
                    let slot = handle - handles::RADIAL_FEATHERS.start();
                    // Signed toward the handle's own end so dragging past center clamps to full feather.
                    let along = axis_reach(slot);
                    let r = radius[usize::from(slot >= 2)];
                    let inner = if r > f32::EPSILON { along / r } else { 1.0 };
                    return Shape::Radial {
                        center,
                        radius,
                        angle,
                        feather: (1.0 - inner).clamp(0.0, 1.0),
                    };
                }
                // Turn handles (9..=12): rotate the ellipse while keeping its radii fixed.
                if handles::RADIAL_TURNS.contains(&handle) {
                    // Pointer at center has no direction, so keep the current angle.
                    if dx * dx + dy * dy <= f32::EPSILON * f32::EPSILON {
                        return self.clone();
                    }
                    let towards = dy.atan2(dx).to_degrees();
                    let angle = match handle - handles::RADIAL_TURNS.start() {
                        0 => towards,
                        1 => towards + 180.0,
                        2 => towards - 90.0,
                        _ => towards + 90.0,
                    };
                    return Shape::Radial {
                        center,
                        radius,
                        angle: angle.rem_euclid(360.0),
                        feather,
                    };
                }
                // Axis end handles (1..=4): resize along that axis without rotating.
                if !handles::RADIAL_ENDS.contains(&handle) {
                    return self.clone();
                }
                let slot = handle - handles::RADIAL_ENDS.start();
                let reach = axis_reach(slot).max(MIN_RADIUS);
                let radius = if slot < 2 {
                    [reach, radius[1]]
                } else {
                    [radius[0], reach]
                };
                Shape::Radial {
                    center,
                    radius,
                    angle,
                    feather,
                }
            }
        }
    }

    /// Same as [`Self::dragged`], except dragging a linear gradient's end
    /// handle (with Alt held) resizes symmetrically around the midpoint.
    pub fn dragged_free(&self, handle: usize, p: (f32, f32)) -> Self {
        match (self, handle) {
            (
                Shape::Linear {
                    from,
                    to,
                    curvature,
                },
                handles::LINEAR_FROM | handles::LINEAR_TO,
            ) => {
                let (mid, dir, _) = line_axis(*from, *to);
                let p = onto_axis(mid, dir, p);
                let was = if handle == handles::LINEAR_FROM {
                    (from[0], from[1])
                } else {
                    (to[0], to[1])
                };
                let near = toward_at_least(mid, p, was);
                let far = (2.0 * mid.0 - near.0, 2.0 * mid.1 - near.1);
                if handle == handles::LINEAR_FROM {
                    Shape::Linear {
                        from: [near.0, near.1],
                        to: [far.0, far.1],
                        curvature: *curvature,
                    }
                } else {
                    Shape::Linear {
                        from: [far.0, far.1],
                        to: [near.0, near.1],
                        curvature: *curvature,
                    }
                }
            }
            _ => self.dragged(handle, p),
        }
    }

    /// Constrained drag (Shift held): snaps linear and radial turn handles
    /// via `step`, and constrains radial axis drags to a circle.
    pub fn dragged_held(
        &self,
        handle: usize,
        p: (f32, f32),
        free: bool,
        step: impl Fn((f32, f32), (f32, f32)) -> (f32, f32),
    ) -> Self {
        let plain = |p| {
            if free {
                self.dragged_free(handle, p)
            } else {
                self.dragged(handle, p)
            }
        };
        match (self, handle) {
            // The turn handle steps the angle about the middle. The
            // ends do not turn the gradient, so they hold nothing.
            (Shape::Linear { from, to, .. }, handles::LINEAR_TURN) => {
                plain(step(((from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0), p))
            }
            // A turn handle steps the angle about the center, as a
            // linear gradient's turn handle does.
            (Shape::Radial { center, .. }, h) if handles::RADIAL_TURNS.contains(&h) => {
                plain(step((center[0], center[1]), p))
            }
            (Shape::Radial { .. }, h) if handles::RADIAL_ENDS.contains(&h) => match plain(p) {
                Shape::Radial {
                    center,
                    radius,
                    angle,
                    feather,
                } => {
                    let r = radius[usize::from(handle > 2)];
                    Shape::Radial {
                        center,
                        radius: [r, r],
                        angle,
                        feather,
                    }
                }
                other => other,
            },
            _ => plain(p),
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Shape::Linear { .. } => "Linear",
            Shape::Radial { .. } => "Radial",
            Shape::Brush { .. } => "Brush",
            Shape::Subject { .. } => "Subject",
            Shape::Background { .. } => "Background",
            Shape::Sky { .. } => "Sky",
            Shape::Landscape { group } => group.label(),
            Shape::Object { .. } => "Object",
            Shape::Part { phrase, .. } => part_of(phrase).map_or("People", |p| p.label),
            Shape::Luminance { .. } => "Luminance",
            Shape::Color { .. } => "Color",
            Shape::Depth { .. } => "Depth",
            Shape::FillFrame {} => "Fill frame",
            Shape::Unknown => "Unknown shape",
        }
    }

    /// Whether this build does not know the shape: one of a kind it
    /// has not heard of, a part asked by a route it has not, or a part
    /// of the landscape of a group it has not. None counts in the mask.
    pub fn is_unknown(&self) -> bool {
        matches!(
            self,
            Shape::Unknown
                | Shape::Part {
                    route: Route::Other(_),
                    ..
                }
                | Shape::Landscape {
                    group: LandscapeGroup::Other(_)
                }
        )
    }

    /// Whether the shape is a linear gradient bent off its straight line.
    pub fn is_curved(&self) -> bool {
        matches!(self, Shape::Linear { curvature, .. } if !is_straight(curvature))
    }

    pub fn is_brush(&self) -> bool {
        matches!(self, Shape::Brush { .. })
    }

    /// Whether the shape is a raster made elsewhere: a brush, or a
    /// model's mask.
    pub fn is_raster(&self) -> bool {
        matches!(
            self,
            Shape::Brush { .. }
                | Shape::Subject { .. }
                | Shape::Background { .. }
                | Shape::Sky { .. }
                | Shape::Landscape { .. }
                | Shape::Object { .. }
                | Shape::Part { .. }
        )
    }

    /// Whether a model makes the shape's raster.
    pub fn is_learned(&self) -> bool {
        matches!(
            self,
            Shape::Subject { .. }
                | Shape::Background { .. }
                | Shape::Sky { .. }
                | Shape::Landscape { .. }
                | Shape::Object { .. }
                | Shape::Part { .. }
        )
    }

    /// Whether the shape has anything for a model to go on: an Object
    /// no one has picked anything for is nothing yet, not a mask still
    /// to be made, and nor is one with only what it is not.
    pub fn is_prompted(&self) -> bool {
        match self {
            Shape::Object { picks, boxes, .. } => {
                picks.iter().any(|p| p.positive) || !boxes.is_empty()
            }
            _ => self.is_learned() && !self.is_unknown(),
        }
    }

    /// The value at (u, v) of a picture `aspect` (height over width)
    /// tall, which only a curved linear gradient reads; nothing for a
    /// raster shape, whose raster the caller has, or a range shape,
    /// whose sample it has.
    ///
    /// The curvature model (edge distance `d = y0 - c * x0^2`) is the
    /// idea used by darktable's gradient mask ([`LinearRamp`]).
    pub fn at(&self, u: f32, v: f32, aspect: f32) -> f32 {
        match *self {
            Shape::Brush { .. }
            | Shape::Subject { .. }
            | Shape::Background { .. }
            | Shape::Sky { .. }
            | Shape::Landscape { .. }
            | Shape::Object { .. }
            | Shape::Part { .. }
            | Shape::Luminance { .. }
            | Shape::Color { .. }
            | Shape::Depth { .. }
            | Shape::Unknown => 0.0,
            Shape::FillFrame {} => 1.0,
            Shape::Linear {
                from,
                to,
                curvature,
            } => {
                let Some(ramp) = LinearRamp::new(from, to, curvature, aspect) else {
                    return 0.0;
                };
                // Eased as the radial's feather is: a straight ramp's
                // kink where it meets the flat shows as a Mach band, a
                // dark line along the 0% end when the look brightens.
                1.0 - smoothstep(0.0, 1.0, ramp.at(u, v))
            }
            Shape::Radial {
                center,
                radius,
                angle,
                feather,
            } => {
                let (s, c) = angle.to_radians().sin_cos();
                let (dx, dy) = (u - center[0], v - center[1]);
                // Into the ellipse's own axes.
                let (x, y) = (c * dx + s * dy, -s * dx + c * dy);
                let (rx, ry) = (radius[0].max(1e-6), radius[1].max(1e-6));
                let e = ((x / rx).powi(2) + (y / ry).powi(2)).sqrt();
                1.0 - smoothstep(1.0 - feather.clamp(0.0, 1.0), 1.0, e)
            }
        }
    }
}

impl Mask {
    /// The mask's value at (u, v) with its brushes counted as
    /// nothing; `at_with` gives them their rasters. Both, and
    /// `at_sampled`, on a square picture, whose shape only a curved
    /// linear gradient reads; `at_cut` is given it.
    pub fn at(&self, u: f32, v: f32) -> f32 {
        self.at_with(u, v, |_, _, _| 0.0)
    }

    /// The mask's value at (u, v): each shape in order joined to,
    /// taken from, or intersected with what is before it, the whole
    /// inverted if asked. A shape switched off is skipped, whatever
    /// its mode. `raster` gives a raster component's value (a
    /// brush's, a model's) by its index in the mask.
    ///
    /// A mask with nothing live is nothing everywhere, `invert` or
    /// not: an empty mask is no place rather than every place, so
    /// switching the last shape off does not turn the adjustment on
    /// over the whole frame.
    pub fn at_with(&self, u: f32, v: f32, raster: impl Fn(usize, f32, f32) -> f32) -> f32 {
        self.at_sampled(u, v, None, raster)
    }

    /// `at_with`, the range shapes given the picture's `sample` at
    /// (u, v). Without one they are nothing, as a raster shape is
    /// without its raster.
    pub fn at_sampled(
        &self,
        u: f32,
        v: f32,
        sample: Option<Sample>,
        raster: impl Fn(usize, f32, f32) -> f32,
    ) -> f32 {
        self.at_cut((u, v), 1.0, sample, None, raster, |_, _, _| 0.0)
    }

    /// `at_sampled`, a brush's cut given by `cut` as its paint is by
    /// `raster`, and the depth shapes given the frame's depth map at
    /// (u, v), `depth`: without it they are nothing, as a raster shape
    /// is without its raster. A brush that paints on the mask
    /// ([`Component::paints_on_mask`]) takes `acc` to
    /// `acc + p(1 - acc) - c acc`, its paint `p` and its cut `c`: the
    /// Add join where nothing is cut. `aspect` is the picture's height
    /// over its width, for a linear gradient's curvature.
    pub fn at_cut(
        &self,
        (u, v): (f32, f32),
        aspect: f32,
        sample: Option<Sample>,
        depth: Option<f32>,
        raster: impl Fn(usize, f32, f32) -> f32,
        cut: impl Fn(usize, f32, f32) -> f32,
    ) -> f32 {
        if self.is_empty() {
            return 0.0;
        }
        let mut acc = 0.0f32;
        for (i, c) in self.live() {
            let s = if c.shape.is_raster() {
                raster(i, u, v)
            } else if c.shape.is_range() {
                sample.map_or(0.0, |s| c.shape.of_sample(s))
            } else if c.shape.is_depth() {
                depth.map_or(0.0, |d| c.shape.of_depth(d))
            } else {
                c.shape.at(u, v, aspect)
            };
            if c.paints_on_mask() {
                acc = (acc + s - acc * s - cut(i, u, v) * acc).clamp(0.0, 1.0);
                continue;
            }
            let s = if c.invert { 1.0 - s } else { s };
            acc = match c.mode {
                Mode::Add => acc + s - acc * s,
                Mode::Subtract => acc * (1.0 - s),
                Mode::Intersect => acc * s,
            };
        }
        if self.invert { 1.0 - acc } else { acc }
    }

    /// Hold the mask back where the live shapes `unmade` names, a
    /// model's with no raster and no way to one, would decide it. Such a
    /// shape's value is not known, and it is read as nothing, which in
    /// an Add masks nothing but in a Subtract, or inverted, or under
    /// the mask's own invert, masks more than the whole of it would:
    /// highlights less a sky not found are the sky's highlights too. So
    /// each is turned, by its invert, to the value that leaves the mask
    /// the least it could be with the shape made: every join only rises
    /// or only falls with the shape's value, so that is one end of it.
    /// What the other shapes add after it stands.
    pub fn hold_back(&mut self, unmade: impl Fn(usize, &Shape) -> bool) {
        let whole = self.invert;
        for (i, c) in self.components.iter_mut().enumerate() {
            if c.enabled && !c.shape.is_unknown() && unmade(i, &c.shape) {
                c.invert = (c.mode == Mode::Subtract) != whole;
            }
        }
    }

    /// The components that count, with their index in the mask (the
    /// index a raster is held by): the switched-on ones, in order.
    pub fn live(&self) -> impl Iterator<Item = (usize, &Component)> {
        self.components
            .iter()
            .enumerate()
            .filter(|(_, c)| c.enabled && !c.shape.is_unknown())
    }

    /// Whether a live shape reads the picture's color, so the caller
    /// has to make the mean about each pixel.
    pub fn reads_color(&self) -> bool {
        self.live().any(|(_, c)| c.shape.is_color())
    }

    /// How many of its shapes this build does not know.
    pub fn unknown(&self) -> usize {
        self.components
            .iter()
            .filter(|c| c.shape.is_unknown())
            .count()
    }

    /// Whether a live shape reads the frame's depth map, so the caller
    /// has to have it.
    pub fn reads_depth(&self) -> bool {
        self.live().any(|(_, c)| c.shape.is_depth())
    }

    /// Whether a live shape reads the picture, so the caller has to
    /// sample it.
    pub fn reads_picture(&self) -> bool {
        self.live().any(|(_, c)| c.shape.is_range())
    }

    /// Whether the mask says nothing: no shapes, or none switched on.
    /// Either way the adjustment does nothing, and the callers turn
    /// their local off rather than blend a mask of zeroes.
    pub fn is_empty(&self) -> bool {
        self.live().next().is_none()
    }
}

/// A mask's components as written: the ones this build knows.
fn known_only<S: serde::Serializer>(components: &[Component], s: S) -> Result<S::Ok, S::Error> {
    s.collect_seq(components.iter().filter(|c| c.shape != Shape::Unknown))
}

/// Hermite's step from `e0` to `e1`, a hard step when they meet, `e1`
/// itself on the high side.
pub fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    if e1 - e0 < 1e-6 {
        return if x < e1 { 0.0 } else { 1.0 };
    }
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mask held back for a shape that is not made is nowhere more
    /// than it would be with the shape made, whatever that came to, and
    /// is exactly the least of those: every join, the shape inverted or
    /// not, the mask inverted or not, before and after a shape that is
    /// made.
    #[test]
    fn a_mask_held_back_is_the_least_it_could_be() {
        let of = |shape: Shape, mode, invert| Component {
            shape,
            mode,
            invert,
            enabled: true,
        };
        let sky = || Shape::Sky { picks: Vec::new() };
        for mode in [Mode::Add, Mode::Subtract, Mode::Intersect] {
            for bits in 0..8 {
                let (invert, whole, after) = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
                let mut mask = Mask {
                    components: vec![
                        of(Shape::Subject { fine: false }, Mode::Add, false),
                        of(sky(), mode, invert),
                    ],
                    invert: whole,
                    ..Default::default()
                };
                if after {
                    let last = of(Shape::Background { fine: false }, Mode::Add, false);
                    mask.components.push(last);
                }
                let at =
                    |mask: &Mask, sky: f32| mask.at_with(0.5, 0.5, |i, _, _| [0.75, sky, 0.25][i]);
                let least = (0..=10)
                    .map(|k| at(&mask, k as f32 / 10.0))
                    .fold(f32::INFINITY, f32::min);
                let mut held = mask.clone();
                held.hold_back(|_, s| matches!(s, Shape::Sky { .. }));
                let got = at(&held, 0.0);
                assert!(
                    (got - least).abs() < 1e-6,
                    "{mode:?} {invert} {whole} {after}: {got} against {least}"
                );
            }
        }
    }

    /// A shape switched off, and one that is made, are left as they are.
    #[test]
    fn a_mask_is_held_back_only_for_what_is_not_made() {
        let mut mask = Mask {
            components: vec![
                Component {
                    shape: Shape::Sky { picks: Vec::new() },
                    mode: Mode::Subtract,
                    enabled: false,
                    ..Default::default()
                },
                Component {
                    shape: Shape::Subject { fine: false },
                    mode: Mode::Subtract,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let was = mask.clone();
        mask.hold_back(|_, s| matches!(s, Shape::Sky { .. }));
        assert_eq!(mask, was);
        let object = |picks| Shape::Object {
            picks,
            boxes: Vec::new(),
            fine: false,
        };
        assert!(!object(Vec::new()).is_prompted());
        assert!(Shape::Subject { fine: false }.is_prompted());
        assert!(!Shape::DEPTH.is_prompted(), "a map, not a raster");
    }

    /// Refine edge at its default is left out of the sidecar, so a
    /// mask writes as it did before there was one; set, it goes round;
    /// a mask written before it reads as unrefined.
    #[test]
    fn refine_edge_round_trips_and_an_old_mask_reads_as_unrefined() {
        let mut mask = Mask {
            components: vec![Component {
                shape: Shape::Subject { fine: false },
                ..Default::default()
            }],
            ..Default::default()
        };
        let plain = serde_json::to_string(&mask).unwrap();
        assert!(!plain.contains("refine"), "{plain}");
        let old: Mask = serde_json::from_str(&plain).unwrap();
        assert_eq!(old.refine, 0.0);
        assert_eq!(old, mask);
        mask.refine = 0.35;
        let json = serde_json::to_string(&mask).unwrap();
        assert!(json.contains("\"refine\":0.35"), "{json}");
        assert_eq!(serde_json::from_str::<Mask>(&json).unwrap(), mask);
    }

    /// A gradient down a picture four by three, whose diagonal is 1.25
    /// of its width: full to 0.2, half at 0.3, nothing from 0.4.
    fn bent(curvature: f32) -> Shape {
        Shape::Linear {
            from: [0.5, 0.2],
            to: [0.5, 0.4],
            curvature,
        }
    }

    /// With no curvature the mask is, to the bit, the one from before
    /// there was any, whatever the picture's shape.
    #[test]
    fn a_linear_with_no_curvature_is_the_old_one_to_the_bit() {
        // `Shape::at` as it stood for a linear.
        let was = |from: Pos, to: Pos, u: f32, v: f32| {
            let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
            let len2 = dx * dx + dy * dy;
            if len2 < 1e-12 {
                return 0.0;
            }
            let d = ((u - from[0]) * dx + (v - from[1]) * dy) / len2;
            1.0 - smoothstep(0.0, 1.0, d)
        };
        for (from, to) in [
            ([0.5, 0.2], [0.5, 0.4]),
            ([0.13, 0.71], [0.62, 0.05]),
            ([-0.3, 0.4], [1.7, 0.9]),
            ([0.3, 0.3], [0.301, 0.3]),
            ([0.4, 0.4], [0.4, 0.4]),
        ] {
            for curvature in [0.0, -0.0] {
                let shape = Shape::Linear {
                    from,
                    to,
                    curvature,
                };
                for aspect in [0.75, 1.0, 1.5] {
                    for k in 0..101 * 101 {
                        let (u, v) = ((k % 101) as f32 / 100.0, (k / 101) as f32 / 67.0);
                        assert_eq!(
                            shape.at(u, v, aspect).to_bits(),
                            was(from, to, u, v).to_bits(),
                            "{from:?} {to:?} at {u}, {v}"
                        );
                    }
                }
            }
        }
    }

    /// The formula by hand. Half a width from the axis `x0` is
    /// 0.5 / 1.25 = 0.4 of the diagonal, so at a curvature of one the
    /// edge has moved 0.16 of it, 0.2 of the width: half at 0.5 there,
    /// full to 0.4, nothing from 0.6; at minus one as far the other way.
    #[test]
    fn a_curved_linear_is_the_formula_by_hand() {
        let near = |shape: &Shape, u: f32, v: f32, want: f32| {
            let got = shape.at(u, v, 0.75);
            assert!((got - want).abs() < 1e-5, "{got} for {want} at {u}, {v}");
        };
        for (c, half) in [(1.0, 0.5), (-1.0, 0.1), (0.5, 0.4), (-0.5, 0.2)] {
            let shape = bent(c);
            for u in [0.0, 1.0] {
                near(&shape, u, half - 0.1, 1.0);
                // A quarter of the way: one less 0.25^2 (3 - 0.5).
                near(&shape, u, half - 0.05, 0.84375);
                near(&shape, u, half, 0.5);
                near(&shape, u, half + 0.1, 0.0);
            }
            // On the axis it is where it was.
            near(&shape, 0.5, 0.3, 0.5);
        }
        // Across the picture: 0.25 down, `x0` is 0.2 and the edge has
        // moved 0.04 of the diagonal, 0.05 of the width.
        let across = Shape::Linear {
            from: [0.2, 0.5],
            to: [0.4, 0.5],
            curvature: 1.0,
        };
        near(&across, 0.35, 0.75, 0.5);
        near(&across, 0.35, 0.25, 0.5);
    }

    /// A quarter turn of the picture carries the curve with it, its
    /// curvature the same number: it is in the picture's diagonals.
    #[test]
    fn a_curved_linear_turns_with_the_picture() {
        let shape = Shape::Linear {
            from: [0.3, 0.2],
            to: [0.5, 0.45],
            curvature: -0.8,
        };
        for quarters in 1..4 {
            let t = Turned::new(quarters, 4.0 / 3.0);
            let aspect = if quarters % 2 == 1 { 4.0 / 3.0 } else { 0.75 };
            let mut turned = shape.clone();
            turned.turn(t);
            for k in 0..400 {
                let p = [(k % 20) as f32 / 19.0, (k / 20) as f32 / 19.0 * 0.75];
                let q = t.pos(p);
                let (a, b) = (shape.at(p[0], p[1], 0.75), turned.at(q[0], q[1], aspect));
                assert!((a - b).abs() < 1e-4, "{quarters}: {a} and {b} at {p:?}");
            }
        }
    }

    /// The guide's points lie on the line they are asked for, and each
    /// stretch's Bezier is that line between its ends too.
    #[test]
    fn a_curves_guide_is_where_the_mask_is_level() {
        for c in [MAX_CURVATURE, 0.3, -MAX_CURVATURE] {
            let ramp = LinearRamp::new([0.3, 0.2], [0.5, 0.45], c, 0.75).unwrap();
            for t in [0.0, 0.5, 1.0] {
                for (a, b) in [(-0.6, -0.5), (-0.1, 0.1), (0.4, 0.55)] {
                    let (p, q, m) = (ramp.point(t, a), ramp.point(t, b), ramp.control(t, a, b));
                    let middle = ((p.0 + 2.0 * m.0 + q.0) / 4.0, (p.1 + 2.0 * m.1 + q.1) / 4.0);
                    for at in [p, q, middle] {
                        let got = ramp.at(at.0, at.1);
                        assert!((got - t).abs() < 1e-4, "{got} for {t} at {at:?}");
                    }
                }
            }
        }
    }

    /// The body a drag takes hold of is the curved band, and no drag of
    /// a handle moves the curvature.
    #[test]
    fn a_curved_linears_body_is_its_band_and_a_drag_keeps_its_curvature() {
        let shape = bent(1.0);
        assert!(shape.on_body((0.5, 0.3), 0.75));
        assert!(!shape.on_body((1.0, 0.3), 0.75), "the straight band");
        assert!(shape.on_body((1.0, 0.5), 0.75));
        for handle in 0..3 {
            for moved in [
                shape.dragged(handle, (0.7, 0.1)),
                shape.dragged_free(handle, (0.7, 0.1)),
                shape.dragged_held(handle, (0.7, 0.1), true, on_angle_step),
            ] {
                assert!(
                    matches!(moved, Shape::Linear { curvature: 1.0, .. }),
                    "{moved:?}"
                );
            }
        }
    }

    /// The curvature goes round a sidecar; a straight gradient writes
    /// none, so it writes what it did before there was one; and a
    /// sidecar from before it reads as straight.
    #[test]
    fn a_curvature_round_trips_and_an_old_sidecar_reads_as_straight() {
        let side = |shape: Shape| {
            let mut s = crate::Sidecar::default();
            s.record(crate::Edit {
                adjustments: vec![crate::Adjustment {
                    id: 1,
                    mask: Mask {
                        components: vec![Component {
                            shape,
                            ..Default::default()
                        }],
                        ..Default::default()
                    },
                    ..Default::default()
                }],
                ..Default::default()
            });
            s.to_json()
        };
        let read = |text: &str| {
            let s = crate::Sidecar::from_json(text, &crate::Edit::default()).unwrap();
            assert!(!s.read_only());
            s.current().adjustments[0].mask.components[0].shape.clone()
        };
        let straight = side(bent(0.0));
        assert!(!straight.contains("curvature"), "{straight}");
        assert_eq!(read(&straight), bent(0.0));
        for c in [0.35, -2.0] {
            let text = side(bent(c));
            assert!(text.contains("\"curvature\""), "{text}");
            assert_eq!(read(&text), bent(c));
        }
        let old = r#"{"floors": {"read": 10, "write": 10}, "current": {"version": 10,
            "adjustments": [{"id": 1, "mask": {"components": [{"shape":
            {"kind": "linear", "from": [0.5, 0.2], "to": [0.5, 0.4]}}]}}]}}"#;
        assert_eq!(read(old), bent(0.0));
    }

    #[test]
    fn a_radial_body_is_its_turned_ellipse() {
        let radial = Shape::Radial {
            center: [0.5, 0.4],
            radius: [0.2, 0.1],
            angle: 90.0,
            feather: 0.5,
        };
        // Turned a quarter, its long axis runs down the picture.
        assert!(radial.on_body((0.5, 0.4), 1.0));
        assert!(radial.on_body((0.5, 0.59), 1.0));
        assert!(radial.on_body((0.59, 0.4), 1.0));
        assert!(!radial.on_body((0.5, 0.61), 1.0));
        assert!(
            !radial.on_body((0.65, 0.4), 1.0),
            "the long axis is not across"
        );
        // Just inside every axis end, and just beyond each: the center
        // and the four ends, before the feather's and the turn's.
        for (u, v) in radial.handles().into_iter().take(5) {
            let toward = |k: f32| (0.5 + (u - 0.5) * k, 0.4 + (v - 0.4) * k);
            assert!(radial.on_body(toward(0.99), 1.0));
            assert!(u == 0.5 && v == 0.4 || !radial.on_body(toward(1.01), 1.0));
        }
    }

    #[test]
    fn a_linear_body_is_the_band_between_its_lines() {
        let linear = Shape::Linear {
            from: [0.5, 0.2],
            to: [0.5, 0.4],
            curvature: 0.0,
        };
        assert!(linear.on_body((0.5, 0.3), 1.0));
        // The band runs the whole width, however far from the handles.
        assert!(linear.on_body((0.0, 0.25), 1.0));
        assert!(linear.on_body((3.0, 0.39), 1.0));
        assert!(!linear.on_body((0.5, 0.19), 1.0));
        assert!(!linear.on_body((0.5, 0.41), 1.0));
        let flat = Shape::Linear {
            from: [0.5, 0.5],
            to: [0.5, 0.5],
            curvature: 0.0,
        };
        assert!(!flat.on_body((0.5, 0.5), 1.0));
    }

    #[test]
    fn a_shape_without_handles_has_no_body() {
        assert!(!Shape::Subject { fine: false }.on_body((0.5, 0.5), 1.0));
        assert!(
            !Shape::Brush {
                strokes: Vec::new()
            }
            .on_body((0.5, 0.5), 1.0)
        );
    }

    #[test]
    fn a_brush_has_no_handles_and_a_drag_leaves_it() {
        let brush = Shape::Brush {
            strokes: vec![Stroke::default()],
        };
        assert!(brush.handles().is_empty());
        assert_eq!(brush.dragged(0, (0.5, 0.5)), brush);
    }

    /// A linear gradient's ends spread it along its axis and never turn
    /// it, wherever the pointer goes. Its fourth handle, on the axis
    /// past `to`, turns it about the middle and keeps its width.
    #[test]
    fn a_linears_ends_spread_it_and_its_turn_handle_turns_it() {
        let line = Shape::Linear {
            from: [0.2, 0.5],
            to: [0.4, 0.5],
            curvature: 0.0,
        };
        let h = line.handles();
        assert_eq!(h.len(), 4);
        // The turn handle in line, past `to` by a fifth of the
        // gradient's width.
        assert!(
            (h[3].0 - 0.44).abs() < 1e-6 && (h[3].1 - 0.5).abs() < 1e-6,
            "{h:?}"
        );
        // An end dragged off its axis: wider on its side, not turned.
        let Shape::Linear { from, to, .. } = line.dragged(2, (0.5, 0.9)) else {
            panic!()
        };
        for (got, want) in [from[0], from[1], to[0], to[1]]
            .iter()
            .zip([0.2, 0.5, 0.5, 0.5])
        {
            assert!((got - want).abs() < 1e-5, "{from:?} {to:?}");
        }
        // With Alt, about the center: the other end mirrors it.
        let Shape::Linear { from, to, .. } = line.dragged_free(1, (0.0, 0.1)) else {
            panic!()
        };
        assert!(
            (from[1] - 0.5).abs() < 1e-6 && (from[0] - 0.0).abs() < 1e-6,
            "{from:?}"
        );
        assert!(
            (to[0] - 0.6).abs() < 1e-6 && (to[1] - 0.5).abs() < 1e-6,
            "{to:?}"
        );
        // The turn handle taken a quarter round, below the middle: the
        // axis upright, `to` toward the pointer, the middle and the
        // width kept.
        let Shape::Linear { from, to, .. } = line.dragged(3, (0.3, 0.9)) else {
            panic!()
        };
        for (got, want) in [from[0], from[1], to[0], to[1]]
            .iter()
            .zip([0.3, 0.4, 0.3, 0.6])
        {
            assert!((got - want).abs() < 1e-5, "{from:?} {to:?}");
        }
    }

    #[test]
    fn a_shapes_handles_move_and_reshape_it() {
        let line = Shape::Linear {
            from: [0.2, 0.2],
            to: [0.4, 0.2],
            curvature: 0.0,
        };
        let handles = line.handles();
        assert_eq!(handles[0], (0.3, 0.2));
        // The middle moves the whole; an end pivots the line about
        // the center.
        let Shape::Linear { from, to, .. } = line.dragged(0, (0.5, 0.5)) else {
            panic!()
        };
        for (got, want) in [from[0], from[1], to[0], to[1]]
            .iter()
            .zip([0.4, 0.5, 0.6, 0.5])
        {
            assert!((got - want).abs() < 1e-6, "{from:?} {to:?}");
        }
        // An end line widens the fade on its side: the other end stays.
        let Shape::Linear { from, to, .. } = line.dragged(2, (0.9, 0.2)) else {
            panic!()
        };
        for (got, want) in [from[0], from[1], to[0], to[1]]
            .iter()
            .zip([0.2, 0.2, 0.9, 0.2])
        {
            assert!((got - want).abs() < 1e-5, "{from:?} {to:?}");
        }

        let disc = Shape::Radial {
            center: [0.5, 0.5],
            radius: [0.2, 0.1],
            angle: 0.0,
            feather: 0.5,
        };
        let h = disc.handles();
        assert_eq!(h[1], (0.7, 0.5));
        assert!((h[3].0 - 0.5).abs() < 1e-6 && (h[3].1 - 0.6).abs() < 1e-6);
        // The +x end dragged off its axis: only the reach along the
        // axis counts, and the ellipse does not turn.
        let Shape::Radial {
            radius,
            angle,
            center,
            ..
        } = disc.dragged(1, (0.8, 0.9))
        else {
            panic!()
        };
        assert_eq!(center, [0.5, 0.5]);
        assert_eq!(angle, 0.0);
        assert!((radius[0] - 0.3).abs() < 1e-6 && radius[1] == 0.1);
        // And the handle stays on the axis.
        let h2 = disc.dragged(1, (0.8, 0.9)).handles();
        assert!((h2[1].0 - 0.8).abs() < 1e-6 && (h2[1].1 - 0.5).abs() < 1e-6);
        // A +y end dragged keeps the angle too.
        let Shape::Radial { angle, radius, .. } = disc.dragged(3, (0.5, 0.75)) else {
            panic!()
        };
        assert!(
            angle.abs() < 1e-3 || (angle - 360.0).abs() < 1e-3,
            "{angle}"
        );
        assert!((radius[1] - 0.25).abs() < 1e-6);
        // Each end of a turned ellipse sets its own radius along its own
        // axis, and stops at the least radius when dragged past the center.
        let turned = Shape::Radial {
            center: [0.5, 0.5],
            radius: [0.2, 0.1],
            angle: 30.0,
            feather: 0.5,
        };
        let (s, c) = 30f32.to_radians().sin_cos();
        for (handle, axis) in [(1, (c, s)), (2, (-c, -s)), (3, (-s, c)), (4, (s, -c))] {
            // 0.3 out along the axis, and 0.1 off to its side.
            let to = |out: f32| {
                (
                    0.5 + out * axis.0 - 0.1 * axis.1,
                    0.5 + out * axis.1 + 0.1 * axis.0,
                )
            };
            for (out, want) in [(0.3, 0.3), (-0.3, MIN_RADIUS)] {
                let Shape::Radial { radius, angle, .. } = turned.dragged(handle, to(out)) else {
                    panic!()
                };
                let mut wanted = [0.2, 0.1];
                wanted[usize::from(handle > 2)] = want;
                assert_eq!(angle, 30.0, "handle {handle}");
                assert!(
                    (radius[0] - wanted[0]).abs() < 1e-6 && (radius[1] - wanted[1]).abs() < 1e-6,
                    "handle {handle}: {radius:?} for {wanted:?}"
                );
            }
        }
        // The center moves the whole.
        let Shape::Radial { center, .. } = disc.dragged(0, (0.1, 0.1)) else {
            panic!()
        };
        assert_eq!(center, [0.1, 0.1]);
    }

    /// A radial gradient's feather handles sit on the fade's inner
    /// ring, and a drag along an axis sets the feather. Its turn
    /// handles sit past the ends and turn it, the radii kept.
    #[test]
    fn a_radials_feather_and_turn_handles() {
        let disc = Shape::Radial {
            center: [0.5, 0.5],
            radius: [0.2, 0.1],
            angle: 0.0,
            feather: 0.5,
        };
        let h = disc.handles();
        assert_eq!(h.len(), 13);
        let near =
            |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6;
        // The inner ring, at half the radii.
        assert!(near(h[5], (0.6, 0.5)), "{:?}", h[5]);
        assert!(near(h[7], (0.5, 0.55)), "{:?}", h[7]);
        // The turn handles, a fifth past the ends.
        assert!(near(h[9], (0.74, 0.5)), "{:?}", h[9]);
        assert!(near(h[11], (0.5, 0.62)), "{:?}", h[11]);
        // The +x feather handle out to 0.65: the fade over the outer
        // quarter. Off its axis, only the part along it counts.
        let Shape::Radial {
            feather,
            radius,
            angle,
            ..
        } = disc.dragged(5, (0.65, 0.58))
        else {
            panic!()
        };
        assert!((feather - 0.25).abs() < 1e-5, "{feather}");
        assert_eq!((radius, angle), ([0.2, 0.1], 0.0));
        // The -y one out past the edge: no fade. Into the center: all.
        let Shape::Radial { feather, .. } = disc.dragged(8, (0.5, 0.3)) else {
            panic!()
        };
        assert_eq!(feather, 0.0);
        let Shape::Radial { feather, .. } = disc.dragged(6, (0.5, 0.5)) else {
            panic!()
        };
        assert_eq!(feather, 1.0);
        // The +x turn handle dragged straight down: a quarter turn,
        // however far, with the radii and the feather kept.
        let Shape::Radial {
            angle,
            radius,
            feather,
            center,
        } = disc.dragged(9, (0.5, 0.95))
        else {
            panic!()
        };
        assert!((angle - 90.0).abs() < 1e-3, "{angle}");
        assert_eq!((radius, feather, center), ([0.2, 0.1], 0.5, [0.5, 0.5]));
        // The +y one dragged to the left: +y points left, so +x up.
        let Shape::Radial { angle, .. } = disc.dragged(11, (0.3, 0.5)) else {
            panic!()
        };
        assert!((angle - 90.0).abs() < 1e-3, "{angle}");
    }

    #[test]
    fn alt_on_a_linear_gradients_end_spreads_it_about_its_center() {
        let line = Shape::Linear {
            from: [0.2, 0.2],
            to: [0.4, 0.2],
            curvature: 0.0,
        };
        let mid = (0.3_f32, 0.2_f32);

        // With Alt, either end lands on the pointer brought onto the
        // axis, and the center stays: the gradient spreads about it,
        // and does not turn (its turn handle does that).
        for handle in [1, 2] {
            for p in [(0.9, 0.6), (0.0, -0.5), (0.31, 0.19), (-1.0, 2.0)] {
                let Shape::Linear { from, to, .. } = line.dragged_free(handle, p) else {
                    panic!()
                };
                let end = if handle == handles::LINEAR_FROM {
                    from
                } else {
                    to
                };
                assert!((end[0] - p.0).abs() < 1e-5 && (end[1] - mid.1).abs() < 1e-5);
                let got_mid = ((from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0);
                assert!(
                    (got_mid.0 - mid.0).abs() < 1e-5 && (got_mid.1 - mid.1).abs() < 1e-5,
                    "handle {handle} to {p:?}: center moved to {got_mid:?}"
                );
            }
        }

        // A drag that crosses the center: "to" keeps tracking the
        // pointer onto what was the "from" side, and "from" mirrors
        // it onto what was the "to" side — the labels follow the
        // handle, not a side of the line.
        let Shape::Linear { from, to, .. } = line.dragged_free(2, (-0.4, 0.2)) else {
            panic!()
        };
        assert!((to[0] - -0.4).abs() < 1e-5 && (to[1] - 0.2).abs() < 1e-5);
        assert!((from[0] - 1.0).abs() < 1e-5 && (from[1] - 0.2).abs() < 1e-5);

        // A pointer just inside the minimum-radius disk, on the
        // opposite side from where the dragged end started: it still
        // follows the pointer's side, only held out to the minimum
        // length instead of collapsing toward the center — no dead
        // zone that snaps to the old side until the pointer clears it.
        let tiny = MIN_RADIUS * 0.3;
        let Shape::Linear { from, to, .. } = line.dragged_free(1, (mid.0 + tiny, mid.1)) else {
            panic!()
        };
        assert!((from[0] - (mid.0 + MIN_RADIUS)).abs() < 1e-5 && (from[1] - mid.1).abs() < 1e-6);
        assert!((to[0] - (mid.0 - MIN_RADIUS)).abs() < 1e-5 && (to[1] - mid.1).abs() < 1e-6);

        // Dropping the dragged end exactly on the center is
        // degenerate: it must not collapse to a zero-length line or
        // produce NaN, and it keeps the shape's press-time direction
        // rather than an arbitrary one.
        for handle in [1, 2] {
            let Shape::Linear { from, to, .. } = line.dragged_free(handle, mid) else {
                panic!()
            };
            assert!(from[0].is_finite() && from[1].is_finite());
            assert!(to[0].is_finite() && to[1].is_finite());
            let len = ((to[0] - from[0]).powi(2) + (to[1] - from[1]).powi(2)).sqrt();
            assert!(len > 0.0, "{from:?} {to:?}");
            let got_mid = ((from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0);
            assert!((got_mid.0 - mid.0).abs() < 1e-5 && (got_mid.1 - mid.1).abs() < 1e-5);
        }
    }

    #[test]
    fn dragging_a_linear_gradients_end_holds_the_other_end() {
        let line = Shape::Linear {
            from: [0.2, 0.2],
            to: [0.4, 0.2],
            curvature: 0.0,
        };
        // An end drag moves only the dragged end. The other stays
        // exactly where it was, pinning one edge on the horizon while
        // the fade lengthens.
        // Along the axis only, as every end drag is.
        let Shape::Linear { from, to, .. } = line.dragged(1, (0.9, 0.7)) else {
            panic!()
        };
        assert!(
            (from[0] - 0.9).abs() < 1e-6 && (from[1] - 0.2).abs() < 1e-6,
            "{from:?}"
        );
        assert_eq!(to, [0.4, 0.2]);
        let Shape::Linear { from, to, .. } = line.dragged(2, (-0.3, -0.1)) else {
            panic!()
        };
        assert_eq!(from, [0.2, 0.2]);
        assert!(
            (to[0] - -0.3).abs() < 1e-6 && (to[1] - 0.2).abs() < 1e-6,
            "{to:?}"
        );

        // The middle, and every other shape, read the same with Alt.
        assert_eq!(
            line.dragged(0, (0.5, 0.5)),
            line.dragged_free(0, (0.5, 0.5))
        );
        let disc = Shape::Radial {
            center: [0.5, 0.5],
            radius: [0.2, 0.1],
            angle: 0.0,
            feather: 0.5,
        };
        assert_eq!(
            disc.dragged(1, (0.5, 0.8)),
            disc.dragged_free(1, (0.5, 0.8))
        );
    }

    #[test]
    fn a_held_drag_steps_a_linear_and_rounds_a_radial() {
        let deg = |a: (f32, f32), b: (f32, f32)| (b.1 - a.1).atan2(b.0 - a.0).to_degrees();
        // The turn handle 20 degrees round about the middle: the axis
        // stepped to 15, the middle kept.
        let line = Shape::Linear {
            from: [0.2, 0.5],
            to: [0.6, 0.5],
            curvature: 0.0,
        };
        let t = 20f32.to_radians();
        let p = (0.4 + 0.3 * t.cos(), 0.5 + 0.3 * t.sin());
        let Shape::Linear { from, to, .. } = line.dragged_held(3, p, false, on_angle_step) else {
            panic!()
        };
        let a = deg((from[0], from[1]), (to[0], to[1]));
        assert!((a - 15.0).abs() < 1e-3, "{a}");
        assert!((from[0] + to[0] - 0.8).abs() < 1e-5, "the center holds");
        // An end held reads as an end plain: it does not turn.
        assert_eq!(
            line.dragged_held(2, (0.7, 0.6), false, on_angle_step),
            line.dragged(2, (0.7, 0.6))
        );
        // A radial's axis end: both radii its reach; its center plain.
        let disc = Shape::Radial {
            center: [0.5, 0.5],
            radius: [0.2, 0.1],
            angle: 0.0,
            feather: 0.5,
        };
        let Shape::Radial { radius, .. } = disc.dragged_held(3, (0.5, 0.8), false, on_angle_step)
        else {
            panic!()
        };
        assert!((radius[0] - 0.3).abs() < 1e-5 && radius[0] == radius[1]);
        assert_eq!(
            disc.dragged_held(0, (0.4, 0.4), false, on_angle_step),
            disc.dragged(0, (0.4, 0.4))
        );
    }

    /// No drag of a linear gradient's handles changes its curvature.
    #[test]
    fn a_linears_handles_keep_its_curvature() {
        let line = Shape::Linear {
            from: [0.2, 0.2],
            to: [0.4, 0.2],
            curvature: 0.7,
        };
        for handle in 0..handles::LINEAR_COUNT {
            let p = (0.6, 0.5);
            for moved in [
                line.dragged(handle, p),
                line.dragged_free(handle, p),
                line.dragged_held(handle, p, false, on_angle_step),
                line.dragged_held(handle, p, true, on_angle_step),
            ] {
                assert_ne!(moved, line, "handle {handle}");
                let Shape::Linear { curvature, .. } = moved else {
                    panic!("{moved:?}")
                };
                assert_eq!(curvature, 0.7, "handle {handle}");
            }
        }
    }

    #[test]
    fn a_radial_handle_on_its_center_keeps_the_angle() {
        let disc = Shape::Radial {
            center: [0.5, 0.4],
            radius: [0.2, 0.1],
            angle: 30.0,
            feather: 0.5,
        };
        // A turn handle on the center has no direction: nothing moves.
        for h in 9..=12 {
            assert_eq!(disc.dragged(h, (0.5, 0.4)), disc, "turn handle {h}");
        }
        // An axis end on the center keeps the angle, its radius held
        // at the least.
        for h in 1..=4 {
            let Shape::Radial { angle, .. } = disc.dragged(h, (0.5, 0.4)) else {
                panic!()
            };
            assert_eq!(angle, 30.0, "axis end {h}");
        }
    }

    #[test]
    fn dragging_a_linear_gradients_end_cannot_collapse_it() {
        let line = Shape::Linear {
            from: [0.2, 0.2],
            to: [0.4, 0.2],
            curvature: 0.0,
        };
        // Dragging "from" onto "to" exactly: no direction from the
        // pointer, so it keeps "from"'s press-time side rather than
        // landing on "to" and making a zero-length line.
        let Shape::Linear { from, to, .. } = line.dragged(1, (0.4, 0.2)) else {
            panic!()
        };
        assert_eq!(to, [0.4, 0.2]);
        let len = ((from[0] - to[0]).powi(2) + (from[1] - to[1]).powi(2)).sqrt();
        assert!((len - MIN_RADIUS).abs() < 1e-6, "{len}");
        assert!(from[0] < to[0], "{from:?}");

        // A pointer just past "to", on "from"'s original side, still
        // follows that side, only held out to MIN_RADIUS.
        let tiny = MIN_RADIUS * 0.3;
        let Shape::Linear { from, to, .. } = line.dragged(1, (0.4 - tiny, 0.2)) else {
            panic!()
        };
        assert!((from[0] - (0.4 - MIN_RADIUS)).abs() < 1e-5 && (from[1] - 0.2).abs() < 1e-6);
        assert_eq!(to, [0.4, 0.2]);

        // Symmetric for the "to" handle dragged onto "from".
        let Shape::Linear { from, to, .. } = line.dragged(2, (0.2, 0.2)) else {
            panic!()
        };
        assert_eq!(from, [0.2, 0.2]);
        let len = ((from[0] - to[0]).powi(2) + (from[1] - to[1]).powi(2)).sqrt();
        assert!((len - MIN_RADIUS).abs() < 1e-6, "{len}");
    }

    #[test]
    fn a_linear_gradient_runs_from_one_to_nothing() {
        let g = Shape::Linear {
            from: [0.2, 0.5],
            to: [0.6, 0.5],
            curvature: 0.0,
        };
        assert_eq!(g.at(0.0, 0.1, 1.0), 1.0);
        assert_eq!(g.at(0.2, 0.9, 1.0), 1.0);
        assert!((g.at(0.4, 0.5, 1.0) - 0.5).abs() < 1e-6);
        // Eased: past three quarters at a quarter of the way.
        assert!((g.at(0.3, 0.5, 1.0) - 0.84375).abs() < 1e-6);
        assert!((g.at(0.5, 0.5, 1.0) - 0.15625).abs() < 1e-6);
        assert_eq!(g.at(0.6, 0.5, 1.0), 0.0);
        assert_eq!(g.at(0.9, 0.5, 1.0), 0.0);
        // Along the line's own direction only: sideways changes nothing.
        assert_eq!(g.at(0.3, 0.0, 1.0), g.at(0.3, 1.0, 1.0));
        // A collapsed gradient is nothing.
        assert_eq!(
            Shape::Linear {
                from: [0.5, 0.5],
                to: [0.5, 0.5],
                curvature: 0.0,
            }
            .at(0.1, 0.1, 1.0),
            0.0
        );
    }

    /// Issue 182: a straight ramp's slope jumps from nothing to its
    /// whole where it meets the flat, and the eye draws a line there
    /// (a dark one at the 0% end when the look brightens). The eased
    /// ramp leaves both ends flat, falls the whole way without a rise,
    /// and is half at the middle.
    #[test]
    fn a_linear_gradient_eases_out_of_both_ends() {
        let g = Shape::Linear {
            from: [0.1, 0.5],
            to: [0.9, 0.5],
            curvature: 0.0,
        };
        let along = |t: f32| g.at(0.1 + 0.8 * t, 0.5, 1.0);
        assert_eq!(along(0.0), 1.0);
        assert_eq!(along(1.0), 0.0);
        assert!((along(0.5) - 0.5).abs() < 1e-6);
        let mut last = along(-0.01);
        for i in 0..=1000 {
            let w = along(i as f32 / 1000.0 - 0.005);
            assert!(w <= last, "rises at step {i}: {last} then {w}");
            last = w;
        }
        // The slope in units of the whole ramp: the straight ramp's is
        // one right up to each end (a half across the kink, which
        // this central difference reads), the eased one's is nothing
        // there.
        let slope = |t: f32| {
            let h = 1e-3;
            (along(t - h) - along(t + h)) / (2.0 * h)
        };
        for end in [0.0, 1.0] {
            assert!(slope(end) < 0.01, "the slope at {end} is {}", slope(end));
            // Just inside, it is still a small fraction of the
            // straight ramp's.
            let inside = if end == 0.0 { 0.01 } else { 0.99 };
            assert!(slope(inside) < 0.07, "{}", slope(inside));
        }
        // Steepest at the middle, half again the straight ramp's.
        assert!((slope(0.5) - 1.5).abs() < 1e-2, "{}", slope(0.5));
    }

    #[test]
    fn a_radial_gradient_is_one_inside_and_feathers_to_the_edge() {
        let r = Shape::Radial {
            center: [0.5, 0.3],
            radius: [0.2, 0.1],
            angle: 0.0,
            feather: 0.5,
        };
        assert_eq!(r.at(0.5, 0.3, 1.0), 1.0);
        assert_eq!(r.at(0.55, 0.3, 1.0), 1.0);
        assert!(r.at(0.65, 0.3, 1.0) > 0.0 && r.at(0.65, 0.3, 1.0) < 1.0);
        assert_eq!(r.at(0.71, 0.3, 1.0), 0.0);
        // The short axis is the short one.
        assert_eq!(r.at(0.5, 0.41, 1.0), 0.0);
        // Turned a quarter, the axes swap.
        let turned = Shape::Radial {
            center: [0.5, 0.3],
            radius: [0.2, 0.1],
            angle: 90.0,
            feather: 0.0,
        };
        assert_eq!(turned.at(0.5, 0.49, 1.0), 1.0);
        assert_eq!(turned.at(0.69, 0.3, 1.0), 0.0);
        // No feather is a hard edge.
        assert_eq!(turned.at(0.5, 0.499, 1.0), 1.0);
        assert_eq!(turned.at(0.5, 0.501, 1.0), 0.0);
    }

    #[test]
    fn components_join_subtract_intersect_and_invert() {
        let disc = |center: Pos| Component {
            shape: Shape::Radial {
                center,
                radius: [0.2, 0.2],
                angle: 0.0,
                feather: 0.0,
            },
            ..Default::default()
        };
        let mut mask = Mask {
            components: vec![disc([0.3, 0.5]), disc([0.6, 0.5])],
            invert: false,
            ..Default::default()
        };
        assert_eq!(mask.at(0.3, 0.5), 1.0);
        assert_eq!(mask.at(0.45, 0.5), 1.0);
        assert_eq!(mask.at(0.9, 0.5), 0.0);
        mask.components[1].mode = Mode::Subtract;
        assert_eq!(mask.at(0.45, 0.5), 0.0);
        assert_eq!(mask.at(0.15, 0.5), 1.0);
        mask.components[1].mode = Mode::Intersect;
        assert_eq!(mask.at(0.45, 0.5), 1.0);
        assert_eq!(mask.at(0.15, 0.5), 0.0);
        assert_eq!(mask.at(0.75, 0.5), 0.0);
        assert_eq!(Mode::from_name("Intersect"), Some(Mode::Intersect));
        mask.components[1].mode = Mode::Subtract;
        mask.invert = true;
        assert_eq!(mask.at(0.15, 0.5), 0.0);
        assert_eq!(mask.at(0.9, 0.5), 1.0);
        // An inverted component is the outside of it.
        mask.invert = false;
        mask.components.truncate(1);
        mask.components[0].invert = true;
        assert_eq!(mask.at(0.3, 0.5), 0.0);
        assert_eq!(mask.at(0.9, 0.5), 1.0);
        assert!(Mask::default().is_empty());
        assert_eq!(Mask::default().at(0.5, 0.5), 0.0);
    }

    /// Fine edges go round a sidecar; without them a shape writes nothing
    /// of it, as it did before there was a choice, and one from before
    /// reads as the plain one.
    #[test]
    fn fine_edges_round_trip_and_an_old_shape_reads_as_plain() {
        let object = |fine| Shape::Object {
            picks: Vec::new(),
            boxes: vec![[[0.1, 0.1], [0.4, 0.3]]],
            fine,
        };
        let asked = r#""picks":[],"boxes":[[[0.1,0.1],[0.4,0.3]]]"#;
        for (kind, rest, plain, fine) in [
            ("object", format!(",{asked}"), object(false), object(true)),
            (
                "subject",
                String::new(),
                Shape::Subject { fine: false },
                Shape::Subject { fine: true },
            ),
            (
                "background",
                String::new(),
                Shape::Background { fine: false },
                Shape::Background { fine: true },
            ),
        ] {
            for (shape, end) in [(plain, "}"), (fine, r#","fine":true}"#)] {
                let text = format!(r#"{{"kind":"{kind}"{rest}{end}"#);
                assert_eq!(serde_json::to_string(&shape).unwrap(), text);
                assert_eq!(serde_json::from_str::<Shape>(&text).unwrap(), shape);
            }
        }
    }

    #[test]
    fn learned_shapes_take_their_value_from_the_caller_and_round_trip() {
        let mask = Mask {
            components: vec![
                Component {
                    shape: Shape::Subject { fine: false },
                    mode: Mode::Add,
                    invert: false,
                    enabled: true,
                },
                Component {
                    shape: Shape::Object {
                        picks: vec![Pick {
                            pos: [0.25, 0.5],
                            positive: true,
                        }],
                        boxes: vec![[[0.1, 0.1], [0.4, 0.3]]],
                        fine: false,
                    },
                    mode: Mode::Subtract,
                    invert: false,
                    enabled: true,
                },
            ],
            invert: false,
            ..Default::default()
        };
        assert_eq!(mask.at(0.5, 0.5), 0.0);
        // The subject at 0.8, the object taking away 0.5 of it.
        let v = mask.at_with(0.5, 0.5, |i, _, _| if i == 0 { 0.8 } else { 0.5 });
        assert!((v - 0.4).abs() < 1e-6);
        assert!(
            mask.components
                .iter()
                .all(|c| c.shape.is_raster() && c.shape.is_learned())
        );
        let json = serde_json::to_string(&mask).unwrap();
        assert!(json.contains("\"kind\":\"subject\"") && json.contains("\"kind\":\"object\""));
        let back: Mask = serde_json::from_str(&json).unwrap();
        assert_eq!(back, mask);
    }

    /// The whole frame is one everywhere, the corners and the edges
    /// too, with no handles and nothing for a model to find.
    #[test]
    fn a_fill_frame_is_full_edge_to_edge_and_round_trips() {
        let frame = Shape::of_kind("Fill frame");
        assert_eq!(frame.name(), "Fill frame");
        assert!(!frame.is_raster() && !frame.is_learned() && !frame.is_unknown());
        assert!(frame.handles().is_empty());
        let aspect = 0.667;
        for u in [0.0, 0.5, 1.0] {
            for v in [0.0, 0.33, aspect] {
                assert_eq!(frame.at(u, v, aspect), 1.0, "at {u}, {v}");
            }
        }
        let json = serde_json::to_string(&frame).unwrap();
        assert_eq!(json, r#"{"kind":"fill_frame"}"#);
        assert_eq!(serde_json::from_str::<Shape>(&json).unwrap(), frame);
    }

    /// The whole frame joins as any shape does: another taken from it
    /// leaves the rest, one intersected with it stays as it was, it
    /// takes everything from what is before it, and switched off or
    /// inverted it is nothing.
    #[test]
    fn a_fill_frame_joins_by_its_mode_as_any_shape_does() {
        let frame = |mode| Component {
            shape: Shape::of_kind("Fill frame"),
            mode,
            ..Default::default()
        };
        let disc = |mode| Component {
            shape: Shape::Radial {
                center: [0.5, 0.5],
                radius: [0.2, 0.2],
                angle: 0.0,
                feather: 0.0,
            },
            mode,
            ..Default::default()
        };
        // In the disc's middle, and in the corner.
        let read = |components: Vec<Component>| {
            let mask = Mask {
                components,
                ..Default::default()
            };
            [mask.at(0.5, 0.5), mask.at(0.0, 0.0)]
        };
        use Mode::{Add, Intersect, Subtract};
        assert_eq!(read(vec![frame(Add)]), [1.0, 1.0]);
        assert_eq!(read(vec![frame(Add), disc(Subtract)]), [0.0, 1.0]);
        assert_eq!(read(vec![frame(Add), disc(Intersect)]), [1.0, 0.0]);
        assert_eq!(read(vec![disc(Add), frame(Add)]), [1.0, 1.0]);
        assert_eq!(read(vec![disc(Add), frame(Intersect)]), [1.0, 0.0]);
        assert_eq!(read(vec![disc(Add), frame(Subtract)]), [0.0, 0.0]);
        let mut off = frame(Add);
        off.enabled = false;
        assert_eq!(read(vec![off]), [0.0, 0.0]);
        let mut inverted = frame(Add);
        inverted.invert = true;
        assert_eq!(read(vec![inverted]), [0.0, 0.0]);
    }

    /// A Background is a kind of its own — not a Subject with
    /// `invert` set — so a sidecar says plainly which it is, and a
    /// later model can fill it differently without a schema change.
    #[test]
    fn a_background_is_learned_and_round_trips_on_its_own_kind() {
        let background = Shape::Background { fine: false };
        assert!(background.is_raster() && background.is_learned());
        assert!(background.handles().is_empty());
        assert_eq!(background.at(0.5, 0.5, 1.0), 0.0);
        assert_eq!(background.name(), "Background");
        assert_eq!(
            Shape::of_kind("Background"),
            Shape::Background { fine: false }
        );
        assert_ne!(
            Shape::Background { fine: false },
            Shape::Subject { fine: false }
        );
        let json = serde_json::to_string(&background).unwrap();
        assert_eq!(json, r#"{"kind":"background"}"#);
        assert_eq!(serde_json::from_str::<Shape>(&json).unwrap(), background);
    }

    #[test]
    fn a_sky_is_learned_and_round_trips_with_its_picks() {
        let sky = Shape::Sky {
            picks: vec![Pick {
                pos: [0.7, 0.2],
                positive: false,
            }],
        };
        assert!(sky.is_raster() && sky.is_learned());
        assert!(sky.handles().is_empty());
        assert_eq!(sky.at(0.5, 0.5, 1.0), 0.0);
        assert_eq!(sky.name(), "Sky");
        assert_eq!(Shape::of_kind("Sky"), Shape::Sky { picks: Vec::new() });
        let json = serde_json::to_string(&sky).unwrap();
        assert!(json.contains("\"kind\":\"sky\""), "{json}");
        assert_eq!(serde_json::from_str::<Shape>(&json).unwrap(), sky);
        // A sky with no picks written by hand, the field left out.
        assert_eq!(
            serde_json::from_str::<Shape>(r#"{"kind":"sky"}"#).unwrap(),
            Shape::Sky { picks: Vec::new() }
        );
        // Its picks turn with the picture, as an object's do.
        let mut turned = sky.clone();
        let t = Turned::new(1, 1.5);
        turned.turn(t);
        let Shape::Sky { picks } = &turned else {
            panic!("still a sky");
        };
        assert_eq!(picks[0].pos, t.pos([0.7, 0.2]));
    }

    fn lips_of(person: Option<Person>) -> Shape {
        Shape::Part {
            phrase: "lips".into(),
            route: Route::Mouth,
            person,
        }
    }

    #[test]
    fn a_part_is_learned_and_named_by_the_menu() {
        let lips = Shape::of_kind("Part:lips");
        assert_eq!(lips, lips_of(None));
        assert!(lips.is_raster() && lips.is_learned());
        assert!(lips.handles().is_empty());
        assert_eq!(lips.at(0.5, 0.5, 1.0), 0.0);
        assert_eq!(lips.name(), "Lips");
        assert_eq!(
            Shape::of_kind("Part:iris of the eye"),
            Shape::Part {
                phrase: "iris of the eye".into(),
                route: Route::Eye,
                person: None,
            }
        );
        assert_eq!(Shape::of_kind("Part:upper body clothing").name(), "Top");
        // A phrase the menu does not have: the whole picture, by the
        // kind's own name.
        let other = Shape::of_kind("Part:dress");
        assert!(matches!(
            other,
            Shape::Part {
                route: Route::Whole,
                ..
            }
        ));
        assert_eq!(other.name(), "People");
        // Every label is the menu's once, and every route is named.
        for p in PARTS {
            assert_eq!(PARTS.iter().filter(|q| q.label == p.label).count(), 1);
            assert_eq!(
                Shape::of_kind(&format!("Part:{}", p.phrase)).name(),
                p.label
            );
            assert!(!p.route.name().is_empty());
        }
    }

    #[test]
    fn a_part_round_trips_with_and_without_its_person() {
        let everyone = lips_of(None);
        let json = serde_json::to_string(&everyone).unwrap();
        assert_eq!(json, r#"{"kind":"part","phrase":"lips","route":"mouth"}"#);
        assert_eq!(serde_json::from_str::<Shape>(&json).unwrap(), everyone);

        let values: Vec<f32> = (0..22).map(|i| i as f32 * 1.25 - 3.0).collect();
        let her = lips_of(Some(Person {
            signature: Signature {
                kind: "colors-1".into(),
                values: values.clone(),
            },
            at: [0.31, 0.42],
            picture: Some("9f2c".into()),
        }));
        let json = serde_json::to_string(&her).unwrap();
        assert!(
            json.contains(r#""person":{"signature":{"kind":"colors-1","values":["#),
            "{json}"
        );
        assert!(
            json.contains(r#""at":[0.31,0.42],"picture":"9f2c"}"#),
            "{json}"
        );
        assert_eq!(serde_json::from_str::<Shape>(&json).unwrap(), her);

        // A person's place turns with the picture.
        let mut turned = her.clone();
        let t = Turned::new(1, 1.5);
        turned.turn(t);
        let Shape::Part {
            person: Some(p), ..
        } = &turned
        else {
            panic!("still a part of her");
        };
        assert_eq!(p.at, t.pos([0.31, 0.42]));
        assert_eq!(p.signature.values, values);
    }

    #[test]
    fn the_whole_person_heads_the_menu_and_round_trips() {
        let whole = &PARTS[0];
        assert_eq!(
            (whole.label, whole.phrase, &whole.route),
            ("Whole person", "person", &Route::Whole)
        );
        assert!(PARTS[1..].iter().all(|p| p.group != whole.group));
        let shape = Shape::of_kind("Part:person");
        assert_eq!(shape.name(), "Whole person");
        let her = Shape::Part {
            phrase: "person".into(),
            route: Route::Whole,
            person: Some(Person {
                signature: Signature {
                    kind: "colors-1".into(),
                    values: vec![0.5; 22],
                },
                at: [0.4, 0.3],
                picture: Some("ab12".into()),
            }),
        };
        let json = serde_json::to_string(&her).unwrap();
        assert!(
            json.starts_with(r#"{"kind":"part","phrase":"person","route":"whole","person":"#),
            "{json}"
        );
        assert_eq!(serde_json::from_str::<Shape>(&json).unwrap(), her);
        assert!(her.is_learned() && !her.is_unknown());
    }

    #[test]
    fn a_landscape_shape_is_learned_and_round_trips_by_its_group() {
        for group in LandscapeGroup::KNOWN {
            let shape = Shape::of_kind(group.label());
            assert_eq!(
                shape,
                Shape::Landscape {
                    group: group.clone()
                }
            );
            assert!(shape.is_raster() && shape.is_learned() && !shape.is_unknown());
            assert!(shape.handles().is_empty() && !shape.on_body((0.5, 0.5), 1.0));
            assert_eq!(shape.at(0.5, 0.5, 1.0), 0.0);
            assert_eq!(shape.name(), group.label());
            let json = serde_json::to_string(&shape).unwrap();
            assert_eq!(
                json,
                format!(r#"{{"kind":"landscape","group":"{}"}}"#, group.name())
            );
            assert_eq!(serde_json::from_str::<Shape>(&json).unwrap(), shape);
            // Nothing of its own to turn.
            let mut turned = shape.clone();
            turned.turn(Turned::new(1, 1.5));
            assert_eq!(turned, shape);
        }
        assert_eq!(LandscapeGroup::of_label("Sky"), None);
    }

    /// A group a later build added (Grass, say): the shape loads, counts
    /// as nothing, and is written back as it came, so the build after
    /// that finds it again; the shapes beside it are untouched.
    #[test]
    fn a_landscape_group_from_a_later_build_is_kept_and_counts_as_nothing() {
        let json = r#"{"kind":"landscape","group":"grass"}"#;
        let shape: Shape = serde_json::from_str(json).unwrap();
        assert!(matches!(
            &shape,
            Shape::Landscape { group: LandscapeGroup::Other(g) } if g == "grass"
        ));
        assert!(shape.is_unknown());
        assert_eq!(shape.name(), "Landscape");
        assert_eq!(serde_json::to_string(&shape).unwrap(), json);
        let mask = Mask {
            components: vec![
                Component {
                    shape: shape.clone(),
                    ..Default::default()
                },
                Component {
                    shape: Shape::of_kind("Water"),
                    ..Default::default()
                },
            ],
            invert: false,
            ..Default::default()
        };
        assert_eq!(mask.live().map(|(i, _)| i).collect::<Vec<_>>(), [1]);
        assert_eq!(mask.unknown(), 1);
        let back: Mask = serde_json::from_str(&serde_json::to_string(&mask).unwrap()).unwrap();
        assert_eq!(back, mask, "kept, not dropped, on the way out");
    }

    /// What a build from before the Landscape shapes reads of a mask
    /// with one: the kind is one it has not heard of, so the shape is
    /// `Unknown` and the rest of the mask loads. Shown with a stand-in
    /// for that build's enum, the same serde attributes without the
    /// variant, since the build itself is not here to ask.
    #[test]
    fn a_landscape_shape_reads_as_unknown_where_the_kind_is_not_known() {
        #[derive(Debug, PartialEq, Deserialize)]
        #[serde(tag = "kind", rename_all = "snake_case")]
        enum Before {
            Sky {
                #[serde(default)]
                picks: Vec<Pick>,
            },
            #[serde(other)]
            Unknown,
        }
        let shapes = [Shape::of_kind("Sky"), Shape::of_kind("Mountain")];
        let json = serde_json::to_string(&shapes).unwrap();
        let before: Vec<Before> = serde_json::from_str(&json).unwrap();
        assert_eq!(before, [Before::Sky { picks: Vec::new() }, Before::Unknown]);
    }

    #[test]
    fn a_part_with_an_unknown_route_loads_and_counts_as_nothing() {
        // A route a later build added: the part loads, is written back
        // as it came, and is a shape this build does not know.
        let json = r#"{"kind":"part","phrase":"iris of the eye","route":"ear"}"#;
        let shape: Shape = serde_json::from_str(json).unwrap();
        assert!(matches!(
            &shape,
            Shape::Part { route: Route::Other(r), .. } if r == "ear"
        ));
        assert!(shape.is_unknown() && !Shape::of_kind("Part:lips").is_unknown());
        assert_eq!(serde_json::to_string(&shape).unwrap(), json);
        let mask = Mask {
            components: vec![
                Component {
                    shape: shape.clone(),
                    ..Default::default()
                },
                Component {
                    shape: Shape::of_kind("Part:lips"),
                    ..Default::default()
                },
            ],
            invert: false,
            ..Default::default()
        };
        assert_eq!(mask.live().map(|(i, _)| i).collect::<Vec<_>>(), [1]);
        assert_eq!(mask.unknown(), 1);
        let back: Mask = serde_json::from_str(&serde_json::to_string(&mask).unwrap()).unwrap();
        assert_eq!(back, mask, "kept, not dropped, on the way out");
        // With no route at all it is malformed: no build writes one.
        assert!(serde_json::from_str::<Shape>(r#"{"kind":"part","phrase":"lips"}"#).is_err());
    }

    #[test]
    fn a_signature_of_a_kind_this_build_does_not_know_is_kept() {
        let json = r#"{"kind":"part","phrase":"hair","route":"whole","person":{"signature":{"kind":"face-embedding-9","values":[0.5,-1.0,2.25]},"at":[0.5,0.25]}}"#;
        let shape: Shape = serde_json::from_str(json).unwrap();
        let Shape::Part {
            person: Some(p), ..
        } = &shape
        else {
            panic!("a part with its person");
        };
        assert_eq!(p.signature.kind, "face-embedding-9");
        assert_eq!(p.signature.values, [0.5, -1.0, 2.25]);
        assert_eq!(serde_json::to_string(&shape).unwrap(), json);
    }

    #[test]
    fn a_brush_component_takes_its_value_from_the_caller() {
        let mask = Mask {
            components: vec![
                Component {
                    shape: Shape::Radial {
                        center: [0.3, 0.5],
                        radius: [0.2, 0.2],
                        angle: 0.0,
                        feather: 0.0,
                    },
                    ..Default::default()
                },
                Component {
                    shape: Shape::Brush {
                        strokes: Vec::new(),
                    },
                    mode: Mode::Subtract,
                    invert: false,
                    enabled: true,
                },
            ],
            invert: false,
            ..Default::default()
        };
        assert_eq!(mask.components[1].shape.name(), "Brush");
        // Without a raster the brush is nothing.
        assert_eq!(mask.at(0.3, 0.5), 1.0);
        // With one, it is what the raster says, by the component's index.
        let painted = |i: usize, u: f32, _v: f32| {
            assert_eq!(i, 1);
            if u > 0.25 { 0.5 } else { 0.0 }
        };
        assert_eq!(mask.at_with(0.2, 0.5, painted), 1.0);
        assert_eq!(mask.at_with(0.3, 0.5, painted), 0.5);
    }

    #[test]
    fn a_shape_switched_off_is_absent_from_the_join() {
        let disc = |center: Pos, mode: Mode| Component {
            shape: Shape::Radial {
                center,
                radius: [0.2, 0.2],
                angle: 0.0,
                feather: 0.0,
            },
            mode,
            ..Default::default()
        };
        let mut mask = Mask {
            components: vec![
                disc([0.3, 0.5], Mode::Add),
                disc([0.4, 0.5], Mode::Subtract),
            ],
            invert: false,
            ..Default::default()
        };
        let add_alone = Mask {
            components: vec![disc([0.3, 0.5], Mode::Add)],
            invert: false,
            ..Default::default()
        };
        // The two together: the second takes its disc away.
        assert_eq!(mask.at(0.45, 0.5), 0.0);
        // The subtraction switched off is not "subtract nothing" but
        // gone: the mask reads as the add alone, everywhere.
        mask.components[1].enabled = false;
        for k in 0..64 {
            let (u, v) = (k as f32 / 63.0, 0.5);
            assert_eq!(mask.at(u, v), add_alone.at(u, v));
        }
        assert!(!mask.is_empty());
        // The add switched off too and there is nothing left, whatever
        // the subtraction would have said.
        mask.components[0].enabled = false;
        mask.components[1].enabled = true;
        assert_eq!(mask.at(0.4, 0.5), 0.0);
        mask.components[1].enabled = false;
        assert!(mask.is_empty());
        for k in 0..64 {
            assert_eq!(mask.at(k as f32 / 63.0, 0.5), 0.0);
        }
        // Inverted it is still nothing: an empty mask is no place,
        // not every place, so the last shape switched off does not
        // put the adjustment over the whole frame.
        mask.invert = true;
        assert_eq!(mask.at(0.3, 0.5), 0.0);
        assert_eq!(Mask::default().at(0.5, 0.5), 0.0);
        mask.invert = false;
        // An intersection off is gone the same way: it does not leave
        // the mask multiplied by nothing.
        mask.components[0].enabled = true;
        mask.components[1] = disc([0.9, 0.5], Mode::Intersect);
        assert_eq!(mask.at(0.3, 0.5), 0.0);
        mask.components[1].enabled = false;
        assert_eq!(mask.at(0.3, 0.5), 1.0);
        // A raster component off never asks for its raster.
        let mut brushed = Mask {
            components: vec![Component {
                shape: Shape::Brush {
                    strokes: Vec::new(),
                },
                ..Default::default()
            }],
            invert: false,
            ..Default::default()
        };
        assert_eq!(brushed.at_with(0.5, 0.5, |_, _, _| 1.0), 1.0);
        brushed.components[0].enabled = false;
        assert_eq!(
            brushed.at_with(0.5, 0.5, |_, _, _| panic!("asked for the raster")),
            0.0
        );
    }

    #[test]
    fn a_sidecar_written_before_the_switch_loads_switched_on() {
        // No `enabled` in the JSON: §16's rule, a new field with a
        // default, so no schema bump and an older sidecar reads whole.
        let json = r#"{"components":[{"shape":{"kind":"radial","center":[0.5,0.5],
            "radius":[0.2,0.2],"angle":0.0,"feather":0.0},"mode":"add","invert":false}],
            "invert":false}"#;
        let mask: Mask = serde_json::from_str(json).unwrap();
        assert!(mask.components[0].enabled);
        assert!(!mask.is_empty());
        assert_eq!(mask.at(0.5, 0.5), 1.0);
        // And it is written back, so the next read says the same.
        let back: Mask = serde_json::from_str(&serde_json::to_string(&mask).unwrap()).unwrap();
        assert_eq!(back, mask);
    }

    #[test]
    fn a_sidecar_written_before_the_american_spelling_still_loads() {
        // "centre" was the field name before the 2026-09-19 rename; an
        // alias keeps sidecars written before it readable.
        let json = r#"{"components":[{"shape":{"kind":"radial","centre":[0.5,0.3],
            "radius":[0.2,0.1],"angle":0.0,"feather":0.0},"mode":"add","invert":false}],
            "invert":false}"#;
        let mask: Mask = serde_json::from_str(json).unwrap();
        let Shape::Radial { center, .. } = mask.components[0].shape else {
            panic!("expected a radial shape");
        };
        assert_eq!(center, [0.5, 0.3]);
    }

    fn lab(lightness: f32, hue: f32, chroma: f32) -> Sample {
        let (s, c) = hue.to_radians().sin_cos();
        Sample {
            lightness,
            a: chroma * c,
            b: chroma * s,
        }
    }

    #[test]
    fn a_luminance_window_is_one_inside_and_feathers_outward() {
        let w = Shape::Luminance {
            low: 0.4,
            high: 0.6,
            low_feather: 0.2,
            high_feather: 0.1,
        };
        let at = |l: f32| w.of_sample(lab(l, 0.0, 0.0));
        // In full from edge to edge, both edges in.
        for l in [0.4, 0.5, 0.6] {
            assert_eq!(at(l), 1.0, "{l}");
        }
        // Half way down each feather is half, by Hermite's step.
        assert!((at(0.3) - 0.5).abs() < 1e-5, "{}", at(0.3));
        assert!((at(0.65) - 0.5).abs() < 1e-5, "{}", at(0.65));
        // And nothing past them.
        assert!(at(0.2) < 1e-6);
        assert!(at(0.7) < 1e-6);
        assert_eq!(at(0.95), 0.0);
        // No feather is a hard edge.
        let hard = Shape::Luminance {
            low: 0.4,
            high: 0.6,
            low_feather: 0.0,
            high_feather: 0.0,
        };
        assert_eq!(hard.of_sample(lab(0.399, 0.0, 0.0)), 0.0);
        assert_eq!(hard.of_sample(lab(0.601, 0.0, 0.0)), 0.0);
        // The top of the scale includes what is past display white: a
        // blown sky is in a window reaching one, not dropped out of it.
        assert_eq!(Shape::LUMINANCE.of_sample(lab(1.4, 0.0, 0.0)), 1.0);
        assert_eq!(Shape::LUMINANCE.of_sample(lab(1.0, 0.0, 0.0)), 1.0);
        assert_eq!(Shape::LUMINANCE.of_sample(lab(0.5, 0.0, 0.0)), 0.0);
        // A place means nothing to it.
        assert_eq!(w.at(0.5, 0.5, 1.0), 0.0);
        assert!(w.is_range() && !w.is_raster());
    }

    #[test]
    fn a_color_window_goes_round_the_hue_circle_and_keeps_greys_out() {
        let w = Shape::Color {
            hue: 350.0,
            width: 20.0,
            hue_feather: 20.0,
            chroma: 0.05,
            chroma_feather: 0.04,
        };
        let at = |hue: f32, chroma: f32| w.of_sample(lab(0.5, hue, chroma));
        // Full within ten degrees either side, across the wrap.
        for hue in [340.0, 350.0, 359.0, 0.0] {
            assert_eq!(at(hue, 0.1), 1.0, "{hue}");
        }
        // Half way through the feather on both sides.
        assert!((at(10.0, 0.1) - 0.5).abs() < 1e-4, "{}", at(10.0, 0.1));
        assert!((at(330.0, 0.1) - 0.5).abs() < 1e-4, "{}", at(330.0, 0.1));
        assert_eq!(at(20.0, 0.1), 0.0);
        assert_eq!(at(170.0, 0.1), 0.0);
        // The chroma floor: full at it, half half way down its
        // feather, nothing under it, whatever the hue says.
        assert_eq!(at(350.0, 0.05), 1.0);
        assert!((at(350.0, 0.03) - 0.5).abs() < 1e-4);
        assert_eq!(at(350.0, 0.005), 0.0);
        assert_eq!(at(350.0, 0.0), 0.0);
        // The lightness is none of its business.
        assert_eq!(
            w.of_sample(lab(0.05, 350.0, 0.1)),
            w.of_sample(lab(0.95, 350.0, 0.1))
        );
    }

    #[test]
    fn the_skin_preset_takes_a_whole_face_and_not_what_is_beside_it() {
        let skin = Shape::skin();
        let Shape::Color { hue, .. } = skin else {
            panic!()
        };
        assert_eq!(hue, SKIN_HUE);
        // The face of the portrait the preset was measured on, as its
        // samples read (hue, chroma): the pink of the forehead and
        // the nose, under the eyes, the cheeks; all in, nearly whole.
        for (h, c) in [
            (19.2, 0.023),
            (22.0, 0.0275),
            (20.4, 0.0315),
            (18.3, 0.0226),
            (39.7, 0.031),
            (43.2, 0.0397),
            (53.3, 0.0382),
        ] {
            let w = skin.of_sample(lab(0.55, h, c));
            assert!(w > 0.8, "{h} {c}: {w}");
        }
        // And beside it: the cream cardigan (a near grey), the window
        // frame's green, the jeans' blue.
        for (h, c) in [(51.5, 0.01), (111.1, 0.0216), (265.5, 0.0569)] {
            assert_eq!(skin.of_sample(lab(0.55, h, c)), 0.0, "{h} {c}");
        }
        // A new color shape starts there, and a click moves it.
        assert_eq!(Shape::of_kind("Color"), Shape::skin());
        let Shape::Color { hue, .. } = Shape::color_at(-30.0) else {
            panic!()
        };
        assert_eq!(hue, 330.0);
    }

    #[test]
    fn a_range_shape_intersects_with_a_drawn_one() {
        // A sky: the top of the frame, and of that only what is bright.
        let mask = Mask {
            components: vec![
                Component {
                    shape: Shape::Linear {
                        from: [0.0, 0.0],
                        to: [0.0, 0.5],
                        curvature: 0.0,
                    },
                    ..Default::default()
                },
                Component {
                    shape: Shape::LUMINANCE,
                    mode: Mode::Intersect,
                    ..Default::default()
                },
            ],
            invert: false,
            ..Default::default()
        };
        assert!(mask.reads_picture());
        let none = |_: usize, _: f32, _: f32| 0.0;
        let bright = Some(lab(0.9, 0.0, 0.0));
        let dark = Some(lab(0.3, 0.0, 0.0));
        assert_eq!(mask.at_sampled(0.5, 0.0, bright, none), 1.0);
        assert_eq!(mask.at_sampled(0.5, 0.0, dark, none), 0.0);
        assert_eq!(mask.at_sampled(0.5, 0.9, bright, none), 0.0);
        // Without a sample the range shape is nothing, as a raster is
        // without its raster: the intersection is empty.
        assert_eq!(mask.at(0.5, 0.0), 0.0);
        // Switched off it is not read, and the mask does not ask.
        let mut off = mask.clone();
        off.components[1].enabled = false;
        assert!(!off.reads_picture());
        assert_eq!(off.at(0.5, 0.0), 1.0);
        // Inverted, it is the dark part of the top.
        let mut shade = mask.clone();
        shade.components[1].invert = true;
        assert_eq!(shade.at_sampled(0.5, 0.0, dark, none), 1.0);
        // A turn leaves it as it is: it has no place to carry.
        let mut turned = mask.clone();
        turned.turn(Turned::new(1, 1.5));
        assert_eq!(turned.components[1], mask.components[1]);
        assert!(Shape::LUMINANCE.handles().is_empty());
    }

    #[test]
    fn range_shapes_round_trip_and_older_sidecars_still_load() {
        let mask = Mask {
            components: vec![
                Component {
                    shape: Shape::LUMINANCE,
                    ..Default::default()
                },
                Component {
                    shape: Shape::skin(),
                    mode: Mode::Subtract,
                    invert: true,
                    enabled: false,
                },
            ],
            invert: true,
            ..Default::default()
        };
        let json = serde_json::to_string(&mask).unwrap();
        assert!(json.contains("\"kind\":\"luminance\""), "{json}");
        assert!(json.contains("\"kind\":\"color\""), "{json}");
        assert!(json.contains("\"low_feather\"") && json.contains("\"chroma_feather\""));
        let back: Mask = serde_json::from_str(&json).unwrap();
        assert_eq!(back, mask);
        // One written by hand, as a later sidecar would have it.
        let written = r#"{"components":[{"shape":{"kind":"color","hue":200.0,"width":40.0,
            "hue_feather":10.0,"chroma":0.05,"chroma_feather":0.02},"mode":"intersect",
            "invert":false,"enabled":true}],"invert":false}"#;
        let m: Mask = serde_json::from_str(written).unwrap();
        assert_eq!(m.components[0].mode, Mode::Intersect);
        assert_eq!(m.components[0].shape.name(), "Color");
    }

    #[test]
    fn a_luminance_window_is_open_at_the_ends_and_high_never_under_low() {
        let at = |w: &Shape, l: f32| w.of_sample(lab(l, 0.0, 0.0));
        // Pushed to the top, it takes what is past the sensor's white;
        // to the bottom, what is under nothing (a negative channel's
        // cube root), whatever the fades say.
        let top = Shape::Luminance {
            low: 0.9,
            high: 1.0,
            low_feather: 0.0,
            high_feather: 0.3,
        };
        assert_eq!(at(&top, 1.0), 1.0);
        assert_eq!(at(&top, 1.8), 1.0);
        let bottom = Shape::Luminance {
            low: 0.0,
            high: 0.2,
            low_feather: 0.3,
            high_feather: 0.0,
        };
        assert_eq!(at(&bottom, 0.0), 1.0);
        assert_eq!(at(&bottom, -0.1), 1.0);
        // Short of the top, the high edge falls as ever: a highlight
        // past it is out.
        let bright = Shape::Luminance {
            low: 0.7,
            high: 0.95,
            low_feather: 0.0,
            high_feather: 0.02,
        };
        assert_eq!(at(&bright, 0.95), 1.0);
        assert_eq!(at(&bright, 1.2), 0.0);
        // High under Low is High at Low: not a mask of nothing, nor a
        // bump between the two fades.
        let crossed = Shape::Luminance {
            low: 0.8,
            high: 0.2,
            low_feather: 0.0,
            high_feather: 0.0,
        };
        assert_eq!(at(&crossed, 0.8), 1.0);
        assert_eq!(at(&crossed, 0.5), 0.0);
        let soft = Shape::Luminance {
            low: 0.5,
            high: 0.4,
            low_feather: 0.1,
            high_feather: 0.1,
        };
        assert_eq!(at(&soft, 0.5), 1.0);
        assert!(at(&soft, 0.45) < 1.0 && at(&soft, 0.55) < 1.0);
    }

    #[test]
    fn a_grey_has_no_hue_and_the_chroma_fade_stops_at_none() {
        // A floor of nothing and no fade: every color at its hue, and
        // no true grey, which has no hue to be in the window by.
        let bare = Shape::Color {
            hue: 0.0,
            width: 20.0,
            hue_feather: 0.0,
            chroma: 0.0,
            chroma_feather: 0.0,
        };
        assert_eq!(bare.of_sample(lab(0.5, 0.0, 0.0)), 0.0);
        assert_eq!(bare.of_sample(lab(0.5, 5.0, 0.001)), 1.0);
        // A fade longer than the floor is the floor: it starts at no
        // chroma, so a grey is out and half the floor is half in.
        let long = Shape::Color {
            hue: 0.0,
            width: 20.0,
            hue_feather: 0.0,
            chroma: 0.02,
            chroma_feather: 0.05,
        };
        assert_eq!(long.of_sample(lab(0.5, 0.0, 0.0)), 0.0);
        assert!((long.of_sample(lab(0.5, 0.0, 0.01)) - 0.5).abs() < 1e-5);
        assert_eq!(long.of_sample(lab(0.5, 0.0, 0.02)), 1.0);
    }

    #[test]
    fn a_shape_from_a_later_build_is_nothing_and_the_rest_is_kept() {
        // A made-up kind between two shapes this build knows, with
        // fields of its own; the intersection it is in is not left
        // multiplied by nothing.
        let json = r#"{"components":[
            {"shape":{"kind":"radial","center":[0.5,0.5],"radius":[0.2,0.2],
                "angle":0.0,"feather":0.0},"mode":"add","invert":false},
            {"shape":{"kind":"haze","near":0.2,"far":[1,2]},"mode":"intersect",
                "invert":false,"enabled":true},
            {"shape":{"kind":"luminance","low":0.5,"high":1.0,"low_feather":0.1,
                "high_feather":0.0},"mode":"subtract","invert":false}],
            "invert":false}"#;
        let mask: Mask = serde_json::from_str(json).unwrap();
        assert_eq!(mask.components.len(), 3);
        assert_eq!(mask.components[1].shape, Shape::Unknown);
        assert_eq!(mask.unknown(), 1);
        assert_eq!(mask.at(0.5, 0.5), 1.0);
        assert_eq!(mask.live().count(), 2);
        assert!(mask.reads_picture());
        // Written again, it is gone and the others are as they were.
        let back: Mask = serde_json::from_str(&serde_json::to_string(&mask).unwrap()).unwrap();
        assert_eq!(back.components.len(), 2);
        assert_eq!(back.components[0], mask.components[0]);
        assert_eq!(back.components[1], mask.components[2]);
        // A mask of nothing but one is empty, not everywhere.
        let only: Mask = serde_json::from_str(
            r#"{"components":[{"shape":{"kind":"haze"},"mode":"add"}],"invert":true}"#,
        )
        .unwrap();
        assert!(only.is_empty());
        assert_eq!(only.at(0.5, 0.5), 0.0);
    }

    /// The mask's value with its brushes painted from their strokes:
    /// paint and cut, as the render side reads them.
    fn painted(mask: &Mask, aspect: f32) -> impl Fn(f32, f32) -> f32 + '_ {
        let rasters: Vec<Option<crate::brush::Raster>> = mask
            .components
            .iter()
            .map(|c| match &c.shape {
                Shape::Brush { strokes } => Some(crate::brush::Raster::of(strokes, aspect)),
                _ => None,
            })
            .collect();
        move |u, v| {
            let read = |plane: fn(&crate::brush::Raster, f32, f32) -> f32| {
                let rasters = &rasters;
                move |i: usize, u: f32, v: f32| rasters[i].as_ref().map_or(0.0, |r| plane(r, u, v))
            };
            mask.at_cut(
                (u, v),
                1.0,
                None,
                None,
                read(crate::brush::Raster::at),
                read(crate::brush::Raster::cut_at),
            )
        }
    }

    /// One brush row: on a mask whose first shape covers the place, a
    /// Subtract stroke takes the mask away there, an Add joins where
    /// nothing was, and an Erase removes the brush's own paint and cut,
    /// leaving what the shapes before it gave.
    #[test]
    fn a_brush_adds_to_takes_from_and_erases_on_the_mask() {
        use crate::brush::{Op, Stroke};
        let aspect = 0.75;
        let dab = |op: Op, at: Pos, flow: f32| Stroke {
            points: vec![at],
            ..Stroke::new(op, 0.05, 0.0, flow)
        };
        // A disc over the left half of the frame, a brush after it.
        let mask = |strokes: Vec<Stroke>| Mask {
            components: vec![
                Component {
                    shape: Shape::Radial {
                        center: [0.25, 0.375],
                        radius: [0.3, 0.3],
                        angle: 0.0,
                        feather: 0.0,
                    },
                    ..Default::default()
                },
                Component {
                    shape: Shape::Brush { strokes },
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let (inside, outside) = ([0.25, 0.375], [0.75, 0.375]);
        assert_eq!(painted(&mask(vec![]), aspect)(0.25, 0.375), 1.0);
        // Subtract inside the disc takes the mask away there, by the
        // flow; nowhere else.
        let cut = mask(vec![dab(Op::Subtract, inside, 1.0)]);
        assert!(painted(&cut, aspect)(0.25, 0.375) < 0.01);
        assert_eq!(painted(&cut, aspect)(0.25, 0.2), 1.0);
        let half = mask(vec![dab(Op::Subtract, inside, 0.5)]);
        assert!((painted(&half, aspect)(0.25, 0.375) - 0.5).abs() < 0.01);
        // Add outside joins.
        let add = mask(vec![dab(Op::Add, outside, 1.0)]);
        assert!(painted(&add, aspect)(0.75, 0.375) > 0.99);
        assert_eq!(painted(&add, aspect)(0.75, 0.2), 0.0);
        // Erase over both gives back what the disc gave.
        let erased = mask(vec![
            dab(Op::Subtract, inside, 1.0),
            dab(Op::Add, outside, 1.0),
            dab(Op::Erase, inside, 0.2),
            dab(Op::Erase, outside, 0.2),
        ]);
        assert_eq!(painted(&erased, aspect)(0.25, 0.375), 1.0);
        assert_eq!(painted(&erased, aspect)(0.75, 0.375), 0.0);
        // An Add over a cut paints it back in.
        let back = mask(vec![
            dab(Op::Subtract, inside, 1.0),
            dab(Op::Add, inside, 1.0),
        ]);
        assert!(painted(&back, aspect)(0.25, 0.375) > 0.99);
        // Under Intersect a Subtract narrows the paint, which takes
        // from the mask too.
        let mut within = mask(vec![
            dab(Op::Add, [0.2, 0.375], 1.0),
            dab(Op::Subtract, [0.2, 0.375], 1.0),
        ]);
        within.components[1].mode = Mode::Intersect;
        assert!(painted(&within, aspect)(0.2, 0.375) < 0.01);
    }

    /// An edit from before one brush row reads to the picture it had:
    /// a brush's Subtract strokes lifted its own paint, a "− Brush" cut
    /// by its paint, and the first day's `erase` flag was a Subtract.
    /// The old picture is worked out here by the old rule, from the
    /// paint alone, each brush joined by its mode.
    #[test]
    fn an_edit_from_before_one_brush_row_reads_unchanged() {
        use crate::brush::{Op, Raster, Stroke};
        let aspect = 2.0 / 3.0;
        let stroke = |op: &str, erase: bool, x: f32, flow: f32| {
            let erase = if erase { r#","erase":true"# } else { "" };
            format!(
                r#"{{"points":[[{x},0.2],[{},0.45]],"radius":0.08,"feather":0.5,"flow":{flow},"op":"{op}"{erase}}}"#,
                x + 0.2
            )
        };
        let strokes = [
            stroke("add", false, 0.1, 1.0),
            stroke("subtract", false, 0.2, 0.6),
            stroke("add", true, 0.3, 0.7),
            stroke("erase", false, 0.4, 1.0),
            stroke("add", false, 0.5, 0.5),
        ]
        .join(",");
        // The old meaning in this build's ops: what took paint away
        // without the hard edge of an erase is a lift.
        let old_ops = [Op::Add, Op::Lift, Op::Lift, Op::Erase, Op::Add];
        let linear = r#"{"shape":{"kind":"linear","from":[0.0,0.0],"to":[1.0,0.6]},"mode":"add"}"#;
        let brush = |mode: &str, invert: bool| {
            format!(
                r#"{{"shape":{{"kind":"brush","strokes":[{strokes}]}},"mode":"{mode}","invert":{invert}}}"#
            )
        };
        let cases = [
            ("add", false),
            ("subtract", false),
            ("intersect", false),
            ("subtract", true),
            ("add", true),
        ];
        let adjustments: Vec<String> = cases
            .iter()
            .enumerate()
            .map(|(i, (mode, invert))| {
                format!(
                    r#"{{"id":{i},"mask":{{"components":[{linear},{}]}}}}"#,
                    brush(mode, *invert)
                )
            })
            .collect();
        let json = format!(
            r#"{{"version":7,"adjustments":[{}]}}"#,
            adjustments.join(",")
        );
        let edit = crate::Edit::from_json(&json).unwrap();
        assert_eq!(edit.version, crate::VERSION);
        // The old raster: the strokes' paint by the old ops.
        let first = &edit.adjustments[0].mask.components[1].shape;
        let Shape::Brush { strokes: read } = first else {
            panic!("a brush");
        };
        let old_strokes: Vec<Stroke> = read
            .iter()
            .zip(old_ops)
            .map(|(s, op)| Stroke { op, ..s.clone() })
            .collect();
        let old = Raster::of(&old_strokes, aspect);
        for (a, (mode, invert)) in edit.adjustments.iter().zip(cases) {
            let c = &a.mask.components[1];
            // A plain "− Brush" now paints on the mask; the rest keep
            // their mode.
            let now = match (mode, invert) {
                ("subtract", true) => Mode::Subtract,
                ("intersect", _) => Mode::Intersect,
                _ => Mode::Add,
            };
            assert_eq!((c.mode, c.invert), (now, invert), "{mode} {invert}");
            let mut worst = 0.0f32;
            let now_at = painted(&a.mask, aspect);
            for y in 0..40 {
                for x in 0..60 {
                    let (u, v) = ((x as f32 + 0.5) / 60.0, (y as f32 + 0.5) / 60.0);
                    let lin = a.mask.components[0].shape.at(u, v, 1.0);
                    let s = old.at(u, v);
                    let s = if invert { 1.0 - s } else { s };
                    let was = match mode {
                        "add" => lin + s - lin * s,
                        "subtract" => lin * (1.0 - s),
                        _ => lin * s,
                    };
                    worst = worst.max((now_at(u, v) - was).abs());
                }
            }
            assert!(worst < 1e-5, "{mode} {invert}: {worst}");
        }
        // Written again, the edit reads as it is: no second step.
        let again = crate::Edit::from_json(&edit.to_json()).unwrap();
        assert_eq!(again, edit);
        assert!(!edit.to_json().contains("\"erase\": "));
    }

    /// An edit from before version 4 still waiting on its frame is
    /// brought up once: written back and read again, a "− Brush" keeps
    /// its strokes' new meaning rather than taking version 8's step a
    /// second time, and a Subtract stroke saved into it stays a
    /// Subtract.
    #[test]
    fn an_edit_waiting_on_its_frame_takes_one_brush_row_once() {
        use crate::brush::{Op, Stroke};
        let json = r#"{"version":3,"geometry":{"aspect":{"kind":"original"}},
            "adjustments":[{"id":1,"mask":{"components":[
            {"shape":{"kind":"linear","from":[0.0,0.0],"to":[1.0,0.6]},"mode":"add"},
            {"shape":{"kind":"brush","strokes":[
                {"points":[[0.3,0.3]],"radius":0.05,"feather":0,"flow":1,"op":"add"},
                {"points":[[0.4,0.3]],"radius":0.05,"feather":0,"flow":1,"op":"subtract"}]},
             "mode":"subtract"}]}}]}"#;
        let ops = |e: &crate::Edit| {
            let c = &e.adjustments[0].mask.components[1];
            let Shape::Brush { strokes } = &c.shape else {
                panic!("a brush");
            };
            (c.mode, strokes.iter().map(|s| s.op).collect::<Vec<_>>())
        };
        let mut first = crate::Edit::from_json(json).unwrap();
        assert!(first.needs_frame());
        assert_eq!(ops(&first), (Mode::Add, vec![Op::Subtract, Op::Lift]));
        let again = crate::Edit::from_json(&first.to_json()).unwrap();
        assert!(again.needs_frame());
        assert_eq!(again, first);
        // A stroke of the new meaning saved meanwhile keeps it.
        let Shape::Brush { strokes } = &mut first.adjustments[0].mask.components[1].shape else {
            panic!("a brush");
        };
        strokes.push(Stroke {
            points: vec![[0.5, 0.3]],
            ..Stroke::new(Op::Subtract, 0.05, 0.0, 1.0)
        });
        let saved = crate::Edit::from_json(&first.to_json()).unwrap();
        assert_eq!(ops(&saved).1, vec![Op::Subtract, Op::Lift, Op::Subtract]);
        // Finished with the frame, the mark goes.
        let mut done = saved.clone();
        done.migrate_with_frame(false);
        assert!(!done.needs_frame());
        assert!(!done.to_json().contains("frame_pending"));
    }
}

#[cfg(test)]
mod depth_tests {
    use super::*;

    fn depth(near: f32, far: f32, near_feather: f32, far_feather: f32) -> Shape {
        Shape::Depth {
            near,
            far,
            near_feather,
            far_feather,
        }
    }

    /// The tag and the four fields go round; a mask of one written by
    /// hand reads as the panel makes it.
    #[test]
    fn a_depth_shape_round_trips_under_its_tag() {
        let shape = depth(0.2, 0.6, 0.05, 0.1);
        let json = serde_json::to_string(&shape).unwrap();
        assert_eq!(
            json,
            r#"{"kind":"depth","near":0.2,"far":0.6,"near_feather":0.05,"far_feather":0.1}"#
        );
        assert_eq!(serde_json::from_str::<Shape>(&json).unwrap(), shape);
        let mask: Mask =
            serde_json::from_str(&format!(r#"{{"components":[{{"shape":{json}}}]}}"#)).unwrap();
        assert_eq!(mask.components[0].shape, shape);
        assert!(mask.reads_depth() && !mask.reads_picture());
        assert_eq!(Shape::of_kind("Depth"), Shape::DEPTH);
        assert_eq!(Shape::DEPTH.name(), "Depth");
        assert!(!shape.is_raster() && !shape.is_range() && !shape.is_learned());
        assert!(!shape.is_unknown());
    }

    /// What a build from before the Depth shape reads of a mask with
    /// one: a kind it has not heard of, so `Unknown` (§158), and the
    /// shapes either side load. Shown with a stand-in for that build's
    /// enum, the same serde attributes without the variant.
    #[test]
    fn a_depth_shape_reads_as_unknown_where_the_kind_is_not_known() {
        #[derive(Debug, PartialEq, Deserialize)]
        #[serde(tag = "kind", rename_all = "snake_case")]
        enum Before {
            Luminance {
                low: f32,
                high: f32,
                low_feather: f32,
                high_feather: f32,
            },
            #[serde(other)]
            Unknown,
        }
        let shapes = [Shape::LUMINANCE, Shape::DEPTH, Shape::LUMINANCE];
        let json = serde_json::to_string(&shapes).unwrap();
        let before: Vec<Before> = serde_json::from_str(&json).unwrap();
        assert_eq!(before[1], Before::Unknown);
        assert!(matches!(before[0], Before::Luminance { .. }));
        assert!(matches!(before[2], Before::Luminance { .. }));
    }

    /// Near past far is read as the pair in order, the feathers with
    /// their ends, where the window is read; the load keeps what was
    /// written, as a luminance window's.
    /// A Depth shape missing a field fails as a Luminance one does: the
    /// known kinds carry no defaults, and `Unknown` is for a kind this
    /// build has not heard of, not for a known one written wrong.
    #[test]
    fn a_depth_missing_a_field_fails_as_a_luminance_does() {
        for json in [
            r#"{"kind":"depth","near":0.1,"far":0.5,"near_feather":0.0}"#,
            r#"{"kind":"luminance","low":0.1,"high":0.5,"low_feather":0.0}"#,
        ] {
            assert!(serde_json::from_str::<Shape>(json).is_err(), "{json}");
        }
    }

    #[test]
    fn near_past_far_is_read_in_order() {
        let crossed = r#"{"components":[{"shape":{"kind":"depth","near":0.7,"far":0.2,"near_feather":0.05,"far_feather":0.1}}]}"#;
        let mask: Mask = serde_json::from_str(crossed).unwrap();
        assert_eq!(mask.components[0].shape, depth(0.7, 0.2, 0.05, 0.1));
        let raw = depth(0.7, 0.2, 0.05, 0.1);
        let ordered = raw.clone().normalized();
        for d in [0.0, 0.1, 0.15, 0.2, 0.5, 0.7, 0.72, 0.8, 1.0] {
            assert_eq!(raw.of_depth(d), ordered.of_depth(d), "{d}");
        }
        // Every other shape as it is.
        assert_eq!(Shape::LUMINANCE.normalized(), Shape::LUMINANCE);
    }

    /// The window: in full from near to far, feathered outward by
    /// Hermite's step, a feather of nothing a hard edge.
    #[test]
    fn a_depth_window_is_one_inside_and_feathers_outward() {
        let w = depth(0.4, 0.6, 0.2, 0.1);
        for d in [0.4, 0.5, 0.6] {
            assert_eq!(w.of_depth(d), 1.0, "{d}");
        }
        assert!((w.of_depth(0.3) - 0.5).abs() < 1e-5);
        assert!((w.of_depth(0.65) - 0.5).abs() < 1e-5);
        assert!(w.of_depth(0.2) < 1e-6);
        assert!(w.of_depth(0.7) < 1e-6);
        assert_eq!(w.of_depth(0.1), 0.0);
        assert_eq!(w.of_depth(0.9), 0.0);
        let hard = depth(0.4, 0.6, 0.0, 0.0);
        assert_eq!(hard.of_depth(0.399), 0.0);
        assert_eq!(hard.of_depth(0.601), 0.0);
        assert_eq!(hard.of_depth(0.4), 1.0);
        assert_eq!(hard.of_depth(0.6), 1.0);
        // A place and a sample mean nothing to it.
        assert_eq!(w.at(0.5, 0.5, 1.0), 0.0);
        assert_eq!(w.of_sample(Sample::default()), 0.0);
    }

    /// At the clamps: the sky, which the map puts at exactly 1, is in a
    /// window to 1 fully, and the nearest, at 0, in one from 0, whatever
    /// the feathers and a hair past either end (a bilinear read, a
    /// 16-bit level); a window short of the end leaves it out.
    #[test]
    fn a_window_to_an_end_of_the_map_takes_that_end_whole() {
        for feather in [0.0, 0.05, 0.5, 2.0] {
            let far = depth(0.5, 1.0, feather, feather);
            for d in [1.0, 1.0 + 1e-6, 1.0 - 0.5 / 65535.0, 2.0] {
                assert_eq!(far.of_depth(d), 1.0, "far {feather} {d}");
            }
            let near = depth(0.0, 0.5, feather, feather);
            for d in [0.0, -1e-6, 0.5 / 65535.0, -1.0] {
                assert_eq!(near.of_depth(d), 1.0, "near {feather} {d}");
            }
            // Both ends open: everything.
            assert_eq!(depth(0.0, 1.0, feather, feather).of_depth(0.37), 1.0);
        }
        // Short of the end: the sky is out of a hard window to 0.99.
        assert_eq!(depth(0.5, 0.99, 0.0, 0.0).of_depth(1.0), 0.0);
        assert_eq!(depth(0.01, 0.5, 0.0, 0.0).of_depth(0.0), 0.0);
    }

    /// Luminance through the same open window reads as it did.
    #[test]
    fn the_luminance_window_reads_through_the_open_window() {
        let at = |s: &Shape, l: f32| {
            s.of_sample(Sample {
                lightness: l,
                ..Default::default()
            })
        };
        let w = Shape::Luminance {
            low: 0.0,
            high: 1.0,
            low_feather: 0.3,
            high_feather: 0.3,
        };
        assert_eq!(at(&w, -0.2), 1.0);
        assert_eq!(at(&w, 1.4), 1.0);
        // High under low is high at low.
        let crossed = Shape::Luminance {
            low: 0.6,
            high: 0.4,
            low_feather: 0.0,
            high_feather: 0.0,
        };
        assert_eq!(at(&crossed, 0.6), 1.0);
        assert_eq!(at(&crossed, 0.5), 0.0);
        assert_eq!(
            open_window(0.5, 0.4, 0.6, 0.1, 0.1),
            window(0.5, 0.4, 0.6, 0.1, 0.1)
        );
    }

    /// In a mask the shape reads the depth it is given, nothing without.
    #[test]
    fn a_depth_shape_in_a_mask_reads_the_map_it_is_given() {
        let mask = Mask {
            components: vec![Component {
                shape: depth(0.0, 0.3, 0.0, 0.0),
                ..Default::default()
            }],
            ..Default::default()
        };
        let none = |_: usize, _: f32, _: f32| 0.0;
        assert_eq!(
            mask.at_cut((0.5, 0.5), 1.0, None, Some(0.1), none, none),
            1.0
        );
        assert_eq!(
            mask.at_cut((0.5, 0.5), 1.0, None, Some(0.9), none, none),
            0.0
        );
        assert_eq!(mask.at_cut((0.5, 0.5), 1.0, None, None, none, none), 0.0);
    }
}
