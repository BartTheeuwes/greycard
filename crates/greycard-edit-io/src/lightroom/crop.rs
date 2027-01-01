//! Lightroom's crop onto ours.
//!
//! Lightroom keeps a crop as two opposite corners of the cropped
//! rectangle, shares of the file's width and height in the file's own
//! way up (before its orientation tag or a turn in Lightroom), and the
//! angle the rectangle is turned by: its sides run along (cos, sin) and
//! (-sin, cos) from the corner at `CropLeft`, `CropTop`, down being
//! positive. The export is that rectangle sampled out, then turned by
//! Lightroom's orientation of the image.
//!
//! Ours is the other way about ([`greycard_edit::geometry`]): the picture is
//! taken the way up its tag and the frame's turn say, turned by the
//! edit's quarter turns, then by the fine angle about its center, and
//! the crop is an upright rectangle of that leveled plane. So the
//! mapping is a change of frame, done on points: the rectangle's
//! corners taken from the file's way up to the way the picture is
//! shown, then into the leveled plane through
//! [`Geometry::to_plane`], where they stand upright.
//!
//! **The angle.** A side along (cos, sin) in the file is level once the
//! picture is turned the other way by the same angle, which is our
//! counter-clockwise turn, `angle = CropAngle`. The tag's quarter turns
//! commute with it; a tag that mirrors the picture reverses it, so a
//! mirrored frame takes `-CropAngle`.
//!
//! **The quarter turns.** Lightroom's orientation of an image starts at
//! the file's tag and moves with its Rotate Left and Right. Where it
//! differs from the tag by quarter turns, the edit takes those turns,
//! so the plane stands the way Lightroom's export does. An orientation
//! mirrored where the tag is not (Lightroom's Flip) has no quarter
//! turn, and the crop is not carried.
//!
//! **A Transform.** A crop drawn over an Upright or the Transform
//! sliders is a rectangle of the picture Lightroom had transformed
//! first ([`super::transform`]), so its corners laid straight onto our
//! plane frame something else. Such a crop is placed through the
//! transform instead: each point of the rectangle is taken back through
//! Lightroom's matrix to the file, and the turn, the tilts, the
//! stretch, the shear, and the crop are the ones whose plane puts those
//! points there ([`place_through`]). A Transform with no crop sets the
//! turn and the perspective, and the crop too where Lightroom's whole
//! frame is one ([`place_transform`]).

use std::collections::BTreeMap;

use greycard_core::decode::Stance;
use greycard_core::raw::Orientation;
use greycard_edit::Edit;
use greycard_edit::geometry::{self, Aspect, Geometry};

use super::transform::{self, Matrix, Transform, Transformed};

pub use greycard_core::decode::xmp_crop::{Crop, KEYS};

/// What the crop is laid over: the frame as the catalog has it and as
/// this build develops it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    /// The develop's size before its tag turns it (the decoder's
    /// stance).
    pub size: (f64, f64),
    /// The catalog's size of the file before any turn
    /// (`fileWidth`, `fileHeight`), in which its shares were taken;
    /// none to take ours. The two differ by the few pixels of border
    /// one raw converter keeps and the other does not, and the shares
    /// are carried as shares of the frame.
    pub catalog: Option<(f64, f64)>,
    /// The file's orientation tag.
    pub tag: Orientation,
    /// The frame's own quarter turns clockwise over the tag (the
    /// sidecar's `turn`).
    pub turn: u8,
    /// Lightroom's orientation of the image (`orientation`), none when
    /// it does not say.
    pub lightroom: Option<Orientation>,
}

/// Why a crop could not be carried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotPlaced {
    /// Lightroom's orientation mirrors the picture where the frame's
    /// does not, or the other way: no quarter turn takes one to the
    /// other.
    Mirrored,
    /// The frame has no size.
    NoSize,
    /// The crop lands nowhere a number can say: an edge so far out,
    /// on a turned frame, that the arithmetic runs past the floats.
    Unreadable,
    /// Its Transform wants more turn, tilt, stretch or shear than the
    /// sliders reach.
    PastSliders,
    /// Its Transform is none our plane makes: it mirrors the picture
    /// or flattens it, or the numbers read off it land a point farther
    /// off than [`transform::MAX_MISS`] of the rectangle's side.
    PoorFit,
}

/// The perspective a Transform is carried as: the geometry's fields of
/// the same names. A Transform is the whole of its keystone, so one
/// carried has its strength at full, whatever the frame had.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Perspective {
    pub vertical: f32,
    pub horizontal: f32,
    pub stretch: f32,
    pub shear: f32,
    pub strength: f32,
}

impl Perspective {
    /// The perspective `g` has.
    fn of(g: &Geometry) -> Perspective {
        Perspective {
            vertical: g.vertical,
            horizontal: g.horizontal,
            stretch: g.stretch,
            shear: g.shear,
            strength: g.strength,
        }
    }
}

/// A crop carried: the geometry's fields it sets, and whether it had to
/// be drawn in to stay on the picture (its corners past the turned
/// picture's edge by more than the geometry's own tolerance, as a crop
/// Lightroom let run onto the blank corners of a turned frame is). A
/// crop is held on the picture unless the caller, knowing Lightroom did
/// not hold it there, lets it past ([`Placed::let_past`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    pub turns: u8,
    pub angle: f32,
    pub crop: geometry::Crop,
    pub aspect: Aspect,
    pub portrait: bool,
    pub drawn_in: bool,
    /// The crop reaches past the picture's edge, and the edit lets it
    /// (`Geometry::past_edge`).
    pub past_edge: bool,
    /// The crop as Lightroom had it, where that stands past the
    /// picture's edge by more than [`PAST_EDGE`] and within what a
    /// crop of ours let past the edge may reach; none for a crop on
    /// the picture.
    pub reach: Option<geometry::Crop>,
    /// The perspective of a Transform the crop was placed through,
    /// none for a crop with no Transform under it.
    pub perspective: Option<Perspective>,
}

impl Placed {
    /// `g` with the crop laid on: its quarter turns, its angle, its crop
    /// and the shape it keeps; the mirror as it was, and the
    /// perspective too unless the crop came through a Transform, whose
    /// own it then takes.
    pub fn applied(&self, g: &Geometry) -> Geometry {
        let p = self.perspective.unwrap_or(Perspective::of(g));
        Geometry {
            turns: self.turns,
            angle: self.angle,
            vertical: p.vertical,
            horizontal: p.horizontal,
            stretch: p.stretch,
            shear: p.shear,
            strength: p.strength,
            crop: Some(self.crop),
            aspect: self.aspect,
            portrait: self.portrait,
            past_edge: self.past_edge,
            ..g.clone()
        }
    }

    /// The crop as Lightroom had it, past the picture's edge, where it
    /// has such a reach; itself, held on the picture, where it has
    /// none. For a crop Lightroom did not hold on the picture
    /// ([`free`]).
    pub fn let_past(self) -> Placed {
        match self.reach {
            Some(crop) => Placed {
                crop,
                drawn_in: false,
                past_edge: true,
                ..self
            },
            None => self,
        }
    }
}

/// Whether Lightroom left the crop free to run onto the blank past the
/// picture: everywhere but where its Constrain Crop is ticked
/// (`CropConstrainToWarp` 1). Unticked is its default, which a sidecar
/// writes as 0 and a catalog leaves out, so only a 1 holds the crop.
pub fn free(words: &std::collections::BTreeMap<String, String>) -> bool {
    !words.get("CropConstrainToWarp").is_some_and(|v| {
        let v = v.trim();
        v == "1" || v.eq_ignore_ascii_case("true")
    })
}

/// How far past the picture's edge a crop's corner must stand, in
/// source pixels, for the crop to be one Lightroom let past it: more
/// than the pixel and a half its numbers and ours may differ by in
/// naming the same rectangle.
const PAST_EDGE: f32 = 1.5;

/// The farthest a corner of `c` stands off the source `sw` by `sh`,
/// source pixels; none where every corner is on it.
fn past_by(g: &Geometry, c: &geometry::Crop, (sw, sh): (f32, f32)) -> f32 {
    let (pw, ph) = g.plane_size(sw, sh);
    let (x0, y0) = (c.x * pw, c.y * ph);
    let (x1, y1) = ((c.x + c.w) * pw, (c.y + c.h) * ph);
    [(x0, y0), (x1, y0), (x0, y1), (x1, y1)]
        .into_iter()
        .map(|p| {
            let s = g.to_source(p, sw, sh);
            let off = |v: f32, side: f32| (-v).max(v - side).max(0.0);
            off(s.0, sw).max(off(s.1, sh))
        })
        .fold(0.0, f32::max)
}

/// A Transform with no crop over it carried: the geometry's fields it
/// sets.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlacedTransform {
    pub turns: u8,
    pub angle: f32,
    pub perspective: Perspective,
    /// Lightroom's whole frame as our crop, where it shows no blank
    /// (a Scale past 100, say): the crop, its aspect and whether it
    /// stands tall. None where it does, and the frame is ours to draw.
    pub frame: Option<(geometry::Crop, Aspect, bool)>,
}

impl PlacedTransform {
    /// `g` with the Transform laid on: its quarter turns, its angle
    /// and its perspective, and Lightroom's frame where that is a crop
    /// of ours; else the crop and its shape as they were.
    pub fn applied(&self, g: &Geometry) -> Geometry {
        let g = Geometry {
            turns: self.turns,
            angle: self.angle,
            vertical: self.perspective.vertical,
            horizontal: self.perspective.horizontal,
            stretch: self.perspective.stretch,
            shear: self.perspective.shear,
            strength: self.perspective.strength,
            ..g.clone()
        };
        match self.frame {
            Some((crop, aspect, portrait)) => Geometry {
                crop: Some(crop),
                aspect,
                portrait,
                ..g
            },
            None => g,
        }
    }
}

/// Lightroom's orientation code, as the catalog keeps it for each
/// image: the shown picture's corners named A to D clockwise from its
/// top left, and the two letters where the file's own top left and top
/// right land in it. `AB` is the file as it is; `DA`, its top edge
/// standing up the left side, is a quarter turn counter-clockwise
/// (`Rotate270`), which every frame tagged 8 in the catalogs we hold
/// has. The four with the letters the other way round are mirrored:
/// `BA` across, `DC` up and down, `AD` and `CB` about a diagonal. None
/// for anything else.
pub fn orientation_of(code: &str) -> Option<Orientation> {
    Some(match code.trim() {
        "AB" => Orientation::Normal,
        "BC" => Orientation::Rotate90,
        "CD" => Orientation::Rotate180,
        "DA" => Orientation::Rotate270,
        "BA" => Orientation::FlipHorizontal,
        "AD" => Orientation::Transpose,
        "DC" => Orientation::FlipVertical,
        "CB" => Orientation::Transverse,
        _ => return None,
    })
}

/// The edit's quarter turns, counter-clockwise, that stand a frame
/// shown as `shown` (its tag and its own turn) the way Lightroom's
/// orientation `lightroom` does; none when Lightroom's mirrors it where
/// the frame's does not, or the other way, which no quarter turn
/// undoes.
pub fn turns_for(shown: Orientation, lightroom: Orientation) -> Result<u8, NotPlaced> {
    let quarters = lightroom.turns_from(shown).ok_or(NotPlaced::Mirrored)?;
    Ok((4 - quarters) % 4)
}

/// Whether an orientation lays the picture on its side.
fn swaps(o: Orientation) -> bool {
    matches!(
        o,
        Orientation::Transpose
            | Orientation::Rotate90
            | Orientation::Transverse
            | Orientation::Rotate270
    )
}

/// Whether an orientation mirrors the picture.
pub fn mirrors(o: Orientation) -> bool {
    matches!(
        o,
        Orientation::FlipHorizontal
            | Orientation::FlipVertical
            | Orientation::Transpose
            | Orientation::Transverse
    )
}

/// A point of a frame `w` by `h` in its own way up, where it stands once
/// the frame is turned by `o`: the inverse of the develop's `orient`,
/// on points rather than pixels.
pub fn shown_point(o: Orientation, (x, y): (f64, f64), w: f64, h: f64) -> (f64, f64) {
    match o {
        Orientation::Normal => (x, y),
        Orientation::FlipHorizontal => (w - x, y),
        Orientation::Rotate180 => (w - x, h - y),
        Orientation::FlipVertical => (x, h - y),
        Orientation::Transpose => (y, x),
        Orientation::Rotate90 => (h - y, x),
        Orientation::Transverse => (h - y, w - x),
        Orientation::Rotate270 => (y, w - x),
    }
}

/// How a frame stands for a crop to be laid on it.
struct Stand {
    /// The develop's size before its tag turns it.
    size: (f64, f64),
    /// The size Lightroom's shares are of.
    catalog: (f64, f64),
    /// The way the picture is shown: its tag and the frame's own turn.
    shown: Orientation,
    /// The shown picture's size.
    shown_size: (f64, f64),
    /// The edit's quarter turns that stand it as Lightroom does.
    turns: u8,
}

fn stand(frame: &Frame) -> Result<Stand, NotPlaced> {
    let (w, h) = frame.size;
    if w < 1.0 || h < 1.0 {
        return Err(NotPlaced::NoSize);
    }
    // The shares are of the catalog's frame, its angle in its pixels;
    // the corners scaled onto ours, which differ by a border at most.
    let catalog = frame
        .catalog
        .filter(|s| s.0 >= 1.0 && s.1 >= 1.0)
        .unwrap_or((w, h));
    let shown = frame.tag.turned(i32::from(frame.turn % 4));
    let shown_size = if swaps(shown) { (h, w) } else { (w, h) };
    let wanted = frame.lightroom.unwrap_or(shown);
    Ok(Stand {
        size: (w, h),
        catalog,
        shown,
        shown_size,
        turns: turns_for(shown, wanted)?,
    })
}

/// Lightroom's crop laid onto a frame as our geometry has it, with
/// `constrained` for Lightroom's lock on the crop's shape
/// (`CropConstrainAspectRatio`).
pub fn place(crop: &Crop, constrained: bool, frame: &Frame) -> Result<Placed, NotPlaced> {
    let Stand {
        size: (w, h),
        catalog: (cw, ch),
        shown,
        shown_size: (sw, sh),
        turns,
    } = stand(frame)?;
    let (kx, ky) = (w / cw, h / ch);
    let corners = crop.corners(cw, ch).map(|(x, y)| (x * kx, y * ky));
    let angle = if mirrors(shown) {
        -crop.angle
    } else {
        crop.angle
    };
    let g = Geometry {
        turns,
        angle: angle.clamp(
            -f64::from(geometry::MAX_ANGLE),
            f64::from(geometry::MAX_ANGLE),
        ) as f32,
        ..Geometry::default()
    };
    let (pw, ph) = g.plane_size(sw as f32, sh as f32);
    let plane = corners.map(|p| {
        let s = shown_point(shown, p, w, h);
        g.to_plane((s.0 as f32, s.1 as f32), sw as f32, sh as f32)
    });
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for (x, y) in plane {
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
    }
    let mut c = geometry::Crop {
        x: x0 / pw,
        y: y0 / ph,
        w: (x1 - x0) / pw,
        h: (y1 - y0) / ph,
    };
    if g.angle == 0.0 {
        // Unturned, an edge at the frame's own is exactly there.
        let (r, b) = ((c.x + c.w).min(1.0), (c.y + c.h).min(1.0));
        c.x = c.x.max(0.0);
        c.y = c.y.max(0.0);
        c.w = r - c.x;
        c.h = b - c.y;
    }
    settle(&g, c, constrained, (sw as f32, sh as f32))
}

/// A crop found in the plane of `g` made the crop the edit takes: drawn
/// in where it runs off the picture, and with the shape it keeps.
fn settle(
    g: &Geometry,
    mut c: geometry::Crop,
    constrained: bool,
    (sw, sh): (f32, f32),
) -> Result<Placed, NotPlaced> {
    let (pw, ph) = g.plane_size(sw, sh);
    let ratio = (c.w * pw) / (c.h * ph).max(1e-3);
    let drawn_in = !g.fits(&c, sw, sh);
    // Where it stands as Lightroom had it, for a caller that lets it
    // past the edge: only a crop plainly past it, which ours may hold.
    let reach = (drawn_in && past_by(g, &c, (sw, sh)) > PAST_EDGE)
        .then(|| Geometry {
            past_edge: true,
            ..g.clone()
        })
        .filter(|free| free.holds(&c, sw, sh))
        .map(|_| c);
    if drawn_in {
        // Lightroom lets a turned crop's corners run onto the blank
        // past the picture only when told not to hold it on the
        // picture; ours is held unless the caller says so
        // ([`Placed::let_past`]), so it is drawn in about its center
        // to the largest of its shape that stays on.
        c = g.largest_fit(c.center(), ratio, sw, sh);
    }
    // The shape it keeps: the frame's own when Lightroom held that one,
    // the crop's otherwise; free when Lightroom held none.
    let own = pw / ph;
    let (aspect, portrait) = if !constrained {
        (Aspect::Free, false)
    } else if ((ratio / own) - 1.0).abs() < 0.005 {
        (Aspect::Original, false)
    } else {
        // Landscape, with `portrait` to turn it: one of the panel's
        // when it is within half a percent of one, else its own to
        // three places.
        let wide = if ratio >= 1.0 { ratio } else { 1.0 / ratio };
        let named = geometry::PRESETS.iter().find_map(|(_, a)| match *a {
            Aspect::Ratio { w, h } if ((w / h) / wide - 1.0).abs() < 0.005 => Some(*a),
            _ => None,
        });
        (
            named.unwrap_or(Aspect::Ratio {
                w: (wide * 1000.0).round() / 1000.0,
                h: 1.0,
            }),
            ratio < 1.0,
        )
    };
    // Every number the geometry takes, finite: one that is not writes
    // a sidecar that does not read back.
    let ratio_finite = match aspect {
        Aspect::Ratio { w, h } => w.is_finite() && h.is_finite(),
        _ => true,
    };
    if ![g.angle, c.x, c.y, c.w, c.h].iter().all(|v| v.is_finite()) || !ratio_finite {
        return Err(NotPlaced::Unreadable);
    }
    Ok(Placed {
        turns: g.turns,
        angle: g.angle,
        crop: c,
        aspect,
        portrait,
        drawn_in,
        past_edge: false,
        reach,
        perspective: None,
    })
}

/// A stretch or a shear that moves no corner of the plane by this
/// much or more, in plane pixels, is taken for none. Any value set
/// raises the sidecar's level ([`greycard_edit::levels`]), and an
/// older greycard then opens the frame read-only, which the residue
/// nearly every Upright leaves is not worth for under half a pixel.
const SNAP: f64 = 0.5;

/// How far `stretch`, percent, moves a corner of a plane of `(pw, ph)`
/// pixels about its center: the stretched axis reads `1 / (1 + s)` of
/// what it did, so its half side moves by the difference. We measure
/// with the tilts and the turn at rest; they scale it by a divisor
/// near one at the sizes this rule is for.
fn stretch_moves(stretch: f64, (pw, ph): (f64, f64)) -> f64 {
    let s = stretch / 100.0;
    if s >= 0.0 {
        pw / 2.0 * (1.0 - 1.0 / (1.0 + s))
    } else {
        ph / 2.0 * (1.0 - 1.0 / (1.0 - s))
    }
}

/// How far `shear`, degrees, moves a corner of a plane of `(pw, ph)`
/// pixels about its center: each axis leans toward the other by the
/// tangent, so a corner, a half diagonal out, moves by that share of
/// it.
fn shear_moves(shear: f64, (pw, ph): (f64, f64)) -> f64 {
    shear.to_radians().tan().abs() * pw.hypot(ph) / 2.0
}

/// `value`, or zero where `moves` says it shifts no corner by
/// [`SNAP`].
fn snapped(value: f64, moves: impl Fn(f64) -> f64) -> f64 {
    if moves(value) < SNAP { 0.0 } else { value }
}

/// The turn, the tilts, the stretch and the shear of ours that
/// Lightroom's Transform `matrix` is over `rect`, a rectangle of the
/// picture it corrected, and the rectangle of that plane `rect` is: the
/// geometry with no crop, the crop, and the shown picture's size.
fn fit_through(
    rect: &Crop,
    frame: &Frame,
    matrix: &Matrix,
) -> Result<(Geometry, geometry::Crop, (f32, f32)), NotPlaced> {
    let Stand {
        size: (w, h),
        catalog: (cw, ch),
        shown,
        shown_size: (sw, sh),
        turns,
    } = stand(frame)?;
    let back = transform::inverse(matrix).ok_or(NotPlaced::Unreadable)?;
    let quarters = Geometry {
        turns,
        ..Geometry::default()
    };
    let quarter = quarters
        .matrix(sw as f32, sh as f32)
        .map(|row| row.map(f64::from));
    // The file's two axes as the plane has them, the fine turn apart:
    // through the way the picture is shown, then back through the
    // quarter turns. Each is one of the plane's own, one way or the
    // other.
    let along = |axis: (f64, f64)| {
        let o = shown_point(shown, (0.0, 0.0), w, h);
        let p = shown_point(shown, axis, w, h);
        let d = (p.0 - o.0, p.1 - o.1);
        (
            quarter[0][0] * d.0 + quarter[1][0] * d.1,
            quarter[0][1] * d.0 + quarter[1][1] * d.1,
        )
    };
    let (ax, ay) = (along((1.0, 0.0)), along((0.0, 1.0)));
    // The rectangle's size in the catalog's pixels and in ours, which
    // differ by a border at most.
    let (rw, rh) = rect.size(cw, ch);
    let ours = ((w / cw) * (h / ch)).sqrt();
    let (fw, fh) = (rw * ours, rh * ours);
    let size = ((ax.0 * fw + ay.0 * fh).abs(), (ax.1 * fw + ay.1 * fh).abs());
    let (sin, cos) = rect.radians().sin_cos();
    // Where a point of the plane's rectangle, about its center, should
    // land on the shown picture, about its center: along the
    // rectangle's own sides in Lightroom's corrected picture, back
    // through the matrix to the file, and the way the file is shown.
    let target = |p: (f64, f64)| {
        let a = ((ax.0 * p.0 + ax.1 * p.1) / fw + 0.5) * rw;
        let b = ((ay.0 * p.0 + ay.1 * p.1) / fh + 0.5) * rh;
        let corrected = (
            rect.left * cw + a * cos - b * sin,
            rect.top * ch + a * sin + b * cos,
        );
        let share = transform::through(&back, (corrected.0 / cw, corrected.1 / ch))?;
        let at = shown_point(shown, (share.0 * w, share.1 * h), w, h);
        Some((at.0 - sw / 2.0, at.1 - sh / 2.0))
    };
    let fit = transform::fit(size, &quarter, target).ok_or(NotPlaced::PoorFit)?;
    if fit.miss > transform::MAX_MISS * fit.scale * size.0.max(size.1) {
        return Err(NotPlaced::PoorFit);
    }
    let (pw, ph) = if turns % 2 == 1 { (sh, sw) } else { (sw, sh) };
    // A number the read leaves at the arithmetic's last digits is
    // none: a ten-thousandth of a degree, or of a percent, is a
    // hundredth of a pixel across the largest frame.
    let settled = |v: f64| if v.abs() < 1e-4 { 0.0 } else { v };
    let vertical = settled((-fit.row[1] * ph / 2.0).atan().to_degrees());
    let horizontal = settled((fit.row[0] * pw / 2.0).atan().to_degrees());
    let (stretch, shear) = (
        snapped(settled(fit.stretch), |s| stretch_moves(s, (pw, ph))),
        snapped(settled(fit.shear), |s| shear_moves(s, (pw, ph))),
    );
    if fit.angle.abs() > f64::from(geometry::MAX_ANGLE)
        || vertical.abs() > f64::from(geometry::MAX_TILT)
        || horizontal.abs() > f64::from(geometry::MAX_TILT)
        || stretch.abs() > f64::from(geometry::MAX_STRETCH)
        || shear.abs() > f64::from(geometry::MAX_SHEAR)
    {
        return Err(NotPlaced::PastSliders);
    }
    let (rect_w, rect_h) = (fit.scale * size.0, fit.scale * size.1);
    let c = geometry::Crop {
        x: ((pw / 2.0 + fit.center.0 - rect_w / 2.0) / pw) as f32,
        y: ((ph / 2.0 + fit.center.1 - rect_h / 2.0) / ph) as f32,
        w: (rect_w / pw) as f32,
        h: (rect_h / ph) as f32,
    };
    let g = Geometry {
        turns,
        angle: settled(fit.angle) as f32,
        vertical: vertical as f32,
        horizontal: horizontal as f32,
        stretch: stretch as f32,
        shear: shear as f32,
        ..Geometry::default()
    };
    Ok((g, c, (sw as f32, sh as f32)))
}

/// Lightroom's crop over its Transform `matrix` laid onto a frame as
/// our geometry has it: [`place`], through the transform the crop was
/// drawn over.
pub fn place_through(
    crop: &Crop,
    constrained: bool,
    frame: &Frame,
    matrix: &Matrix,
) -> Result<Placed, NotPlaced> {
    let (g, c, shown_size) = fit_through(crop, frame, matrix)?;
    let placed = settle(&g, c, constrained, shown_size)?;
    Ok(Placed {
        perspective: Some(Perspective::of(&g)),
        ..placed
    })
}

/// Lightroom's Transform `matrix` with no crop over it laid onto a
/// frame: the turn and the perspective it is, read over the whole
/// corrected picture. Where that picture shows blank beside ours, as an Upright's
/// does, the frame is ours to draw, the largest that stays on the
/// picture; where it shows none (a Scale past 100, an offset under
/// one), it is the frame Lightroom showed, and is carried as the crop.
pub fn place_transform(frame: &Frame, matrix: &Matrix) -> Result<PlacedTransform, NotPlaced> {
    let whole = Crop {
        left: 0.0,
        top: 0.0,
        right: 1.0,
        bottom: 1.0,
        angle: 0.0,
    };
    let (g, c, (sw, sh)) = fit_through(&whole, frame, matrix)?;
    // The picture Lightroom showed may lie on ours to the edge, and a
    // stretch or a shear snapped to none can leave it a hair over:
    // within the half pixel of the snap it is still the frame.
    let (pw, ph) = if g.turns % 2 == 1 { (sh, sw) } else { (sw, sh) };
    let (dx, dy) = (SNAP as f32 / pw, SNAP as f32 / ph);
    let inset = geometry::Crop {
        x: c.x + dx,
        y: c.y + dy,
        w: c.w - 2.0 * dx,
        h: c.h - 2.0 * dy,
    };
    let c = if g.fits(&c, sw, sh) { c } else { inset };
    let frame = if g.fits(&c, sw, sh) {
        let placed = settle(&g, c, true, (sw, sh))?;
        Some((placed.crop, placed.aspect, placed.portrait))
    } else {
        None
    };
    Ok(PlacedTransform {
        turns: g.turns,
        angle: g.angle,
        perspective: Perspective::of(&g),
        frame,
    })
}

/// What became of Lightroom's crop.
#[derive(Debug, Clone, PartialEq)]
pub enum Cropped {
    /// The settings hold none.
    None,
    /// Carried, and whether drawn in to stay on the turned picture or
    /// let past its edge (`Geometry::past_edge`, the Crop section's Past
    /// the edge on) as Lightroom had it; never both.
    Carried { drawn_in: bool, past_edge: bool },
    /// The settings hold none, and the whole frame laid through their
    /// Transform is the edit's crop, let past the picture's edge as
    /// Lightroom shows it ([`whole_past`]).
    WholePastEdge,
    /// Not carried, and why.
    Not(String),
}

impl Cropped {
    /// Whether the edit's crop was let past the picture's edge: what
    /// the picture does not cover there exports black, which the
    /// import's report says.
    pub fn past_edge(&self) -> bool {
        matches!(
            self,
            Cropped::Carried {
                past_edge: true,
                ..
            } | Cropped::WholePastEdge
        )
    }
}

/// The whole frame laid through `matrix` as a crop past the picture's
/// edge, where it reaches past it and `words` do not hold the crop on
/// the picture ([`free`]): what Lightroom shows of a Transform with no
/// crop over it.
fn whole_past(words: &BTreeMap<String, String>, frame: &Frame, matrix: &Matrix) -> Option<Placed> {
    let whole = Crop {
        left: 0.0,
        top: 0.0,
        right: 1.0,
        bottom: 1.0,
        angle: 0.0,
    };
    let placed = place_through(&whole, false, frame, matrix).ok()?.let_past();
    (free(words) && placed.past_edge).then_some(placed)
}

/// The crop and the Transform `words` (the settings' keys as written)
/// hold laid onto `edit`'s geometry, for the file that stands as
/// `stance` says (none when it would not say), its frame turned `turn`
/// quarters over its tag: placed in the frame as the decoder reads its
/// size and its tag, against `catalog`, Lightroom's size of the file
/// when it keeps one, and `lightroom`, its orientation of the image
/// when it says; `focal35` is the focal length Lightroom has for the
/// file as 35 mm film would have it ([`transform::focal_for`]), which
/// its tilt sliders go by. A crop over a Transform is placed through
/// it; where the Transform cannot be carried the crop is laid as if
/// there were none, on a picture Lightroom had corrected and we have
/// not.
pub fn crop_and_transform_onto(
    edit: &mut Edit,
    stance: Option<&Stance>,
    words: &BTreeMap<String, String>,
    catalog: Option<(f64, f64)>,
    lightroom: Option<Orientation>,
    focal35: Option<f64>,
    turn: u8,
) -> (Cropped, Transformed) {
    const UNREAD: &str = "its crop does not read";
    const NO_SIZE: &str = "its file says no size";
    let sized = stance.and_then(|s| Some((s, s.size?)));
    // The size the sliders' shares are of, as [`stand`] takes it. A
    // file with no size has nothing laid on it, and its Transform is
    // only asked whether it is one, which any size answers.
    let of = catalog
        .filter(|s| s.0 >= 1.0 && s.1 >= 1.0)
        .or(sized.map(|(_, (w, h))| (f64::from(w), f64::from(h))))
        .unwrap_or((1.0, 1.0));
    // The matrix to lay, or what became of a Transform that has none.
    let matrix = match Transform::of(words, of, focal35) {
        Transform::Matrix(m) => Ok(m),
        Transform::None => Err(Transformed::None),
        Transform::Not(why) => Err(Transformed::Not(why)),
    };
    // What became of the Transform where nothing is laid: not carried
    // for `why` when it had a matrix.
    let not_laid = |why: &str| match &matrix {
        Ok(_) => Transformed::Not(why.into()),
        Err(transformed) => transformed.clone(),
    };
    if Crop::unreadable(words) {
        return (Cropped::Not(UNREAD.into()), not_laid(UNREAD));
    }
    let crop = Crop::of(words);
    let constrained = words
        .get("CropConstrainAspectRatio")
        .is_some_and(|v| v.eq_ignore_ascii_case("true"));
    // A crop Lightroom did not hold on the picture is not held on ours.
    let held = |placed: Placed| {
        if free(words) {
            placed.let_past()
        } else {
            placed
        }
    };
    let Some((stance, (w, h))) = sized else {
        let cropped = match crop {
            Some(_) => Cropped::Not(NO_SIZE.into()),
            None => Cropped::None,
        };
        return (cropped, not_laid(NO_SIZE));
    };
    let frame = Frame {
        size: (f64::from(w), f64::from(h)),
        catalog,
        tag: stance.orientation,
        turn,
        lightroom,
    };
    let why = |e: NotPlaced, what: &str| match e {
        NotPlaced::Mirrored => "Lightroom's orientation mirrors the frame".to_string(),
        NotPlaced::NoSize => NO_SIZE.to_string(),
        NotPlaced::Unreadable => format!("its {what} does not read"),
        NotPlaced::PastSliders => "its Transform is past what the sliders reach".to_string(),
        NotPlaced::PoorFit => "its Transform can't be made with the sliders".to_string(),
    };
    // The crop laid with no Transform under it.
    let plain = |edit: &mut Edit, crop: &Crop| match place(crop, constrained, &frame).map(held) {
        Ok(placed) => {
            edit.geometry = placed.applied(&edit.geometry);
            Cropped::Carried {
                drawn_in: placed.drawn_in,
                past_edge: placed.past_edge,
            }
        }
        Err(e) => Cropped::Not(why(e, "crop")),
    };
    match (crop, matrix) {
        (Some(crop), Ok(matrix)) => {
            match place_through(&crop, constrained, &frame, &matrix).map(held) {
                Ok(placed) => {
                    edit.geometry = placed.applied(&edit.geometry);
                    (
                        Cropped::Carried {
                            drawn_in: placed.drawn_in,
                            past_edge: placed.past_edge,
                        },
                        Transformed::Carried,
                    )
                }
                Err(e) => (plain(edit, &crop), Transformed::Not(why(e, "Transform"))),
            }
        }
        (Some(crop), Err(transformed)) => (plain(edit, &crop), transformed),
        // No crop is the whole frame, which Lightroom shows with the
        // blank a Transform leaves in it unless it held the crop.
        (None, Ok(matrix)) => match (
            whole_past(words, &frame, &matrix),
            place_transform(&frame, &matrix),
        ) {
            (Some(placed), Ok(_)) => {
                edit.geometry = placed.applied(&edit.geometry);
                (Cropped::WholePastEdge, Transformed::Carried)
            }
            (None, Ok(placed)) => {
                edit.geometry = placed.applied(&edit.geometry);
                (Cropped::None, Transformed::Carried)
            }
            (_, Err(e)) => (Cropped::None, Transformed::Not(why(e, "Transform"))),
        },
        (None, Err(transformed)) => (Cropped::None, transformed),
    }
}

/// What Lightroom's orientation of an image did to its edit.
#[derive(Debug, Clone, PartialEq)]
pub enum Turned {
    /// It stands as the frame does here, or Lightroom does not say.
    Same,
    /// Turned in Lightroom: the edit's quarter turns take the turn.
    Turned,
    /// Mirrored in Lightroom where the frame is not, or the other way:
    /// a Flip, which no quarter turn carries.
    Mirrored,
    /// A code the import does not read, as the catalog spells it.
    Unread(String),
}

/// Lightroom's orientation of the image, `lightroom`, laid onto
/// `edit`'s quarter turns, for the file that stands as `stance` says
/// (none when it would not say) turned `turn` quarters over its tag.
pub fn turn_onto(
    edit: &mut Edit,
    stance: Option<&Stance>,
    lightroom: Orientation,
    turn: u8,
) -> Turned {
    let Some(stance) = stance else {
        return Turned::Same;
    };
    let shown = stance.orientation.turned(i32::from(turn % 4));
    match turns_for(shown, lightroom) {
        Ok(turns) => {
            edit.geometry.turns = turns;
            if turns == 0 {
                Turned::Same
            } else {
                Turned::Turned
            }
        }
        Err(_) => Turned::Mirrored,
    }
}

#[cfg(test)]
mod tests;
