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
mod tests {
    use super::*;

    /// A crop carried on the picture: neither drawn in nor let past.
    const ON: Cropped = Cropped::Carried {
        drawn_in: false,
        past_edge: false,
    };
    use greycard_edit::Edit;
    use greycard_edit::geometry::Handle;

    use crate::lightroom::transform::product;
    use crate::lightroom::transform::tests::{GUIDED, ends, off_axis};

    /// The plane's crop in pixels: origin and size.
    fn pixels(p: &Placed, shown: (f32, f32)) -> (f32, f32, f32, f32) {
        let g = p.applied(&Geometry::default());
        let (pw, ph) = g.plane_size(shown.0, shown.1);
        (p.crop.x * pw, p.crop.y * ph, p.crop.w * pw, p.crop.h * ph)
    }

    /// A sweep of the Transform sliders over a 6000 by 4000 frame, at
    /// four focal lengths: how many are carried, and why the rest are
    /// not. Run by hand, `-- --ignored --nocapture sweep`; the line of
    /// ones and zeros is each case's, in a fixed order, for comparing
    /// two builds.
    #[test]
    #[ignore = "a sweep, run by hand"]
    fn sweep_of_the_sliders_counts_what_is_carried() {
        let size = (6000.0, 4000.0);
        let f = frame(size, Orientation::Normal);
        let steps = ["-100", "-60", "-25", "0", "25", "60", "100"];
        let mut line = String::new();
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for focal35 in [24.0, 28.0, 41.0, 50.0] {
            for vertical in steps {
                for horizontal in steps {
                    for (rotate, aspect, scale) in [
                        ("0", "0", "100"),
                        ("3", "0", "100"),
                        ("0", "-30", "100"),
                        ("0", "30", "114"),
                        ("-5", "20", "90"),
                    ] {
                        let set = [
                            ("Vertical", vertical),
                            ("Horizontal", horizontal),
                            ("Rotate", rotate),
                            ("Aspect", aspect),
                            ("Scale", scale),
                        ];
                        let words = set
                            .iter()
                            .map(|(k, v)| (format!("Perspective{k}"), v.to_string()))
                            .collect();
                        let seen = match Transform::of(&words, size, Some(focal35)) {
                            Transform::Matrix(m) => match place_transform(&f, &m) {
                                Ok(_) => "carried".to_string(),
                                Err(why) => format!("{why:?}"),
                            },
                            Transform::None => "carried".to_string(),
                            Transform::Not(_) => "Transform::Not".to_string(),
                        };
                        line.push(if seen == "carried" { '1' } else { '0' });
                        *counts.entry(seen).or_default() += 1;
                    }
                }
            }
        }
        eprintln!("SWEEP {counts:?}");
        eprintln!("SWEEPLINE {line}");
    }

    fn frame(size: (f64, f64), tag: Orientation) -> Frame {
        Frame {
            size,
            catalog: None,
            tag,
            turn: 0,
            lightroom: None,
        }
    }

    /// The vertical and the horizontal tilt a crop was placed through.
    fn tilts(p: &Placed) -> (f32, f32) {
        let through = p.perspective.unwrap();
        (through.vertical, through.horizontal)
    }

    /// The stretch and the shear a crop was placed through.
    fn skew(p: &Placed) -> (f32, f32) {
        let through = p.perspective.unwrap();
        (through.stretch, through.shear)
    }

    fn near(a: f32, b: f32, by: f32) -> bool {
        (a - b).abs() <= by
    }

    #[test]
    fn an_unturned_crop_on_an_untagged_frame_is_its_rectangle() {
        let crop = Crop {
            left: 0.1,
            top: 0.2,
            right: 0.7,
            bottom: 0.9,
            angle: 0.0,
        };
        let p = place(&crop, false, &frame((6000.0, 4000.0), Orientation::Normal)).unwrap();
        assert_eq!((p.turns, p.angle), (0, 0.0));
        let (x, y, w, h) = pixels(&p, (6000.0, 4000.0));
        assert!(near(x, 600.0, 0.5) && near(y, 800.0, 0.5), "{x} {y}");
        assert!(near(w, 3600.0, 0.5) && near(h, 2800.0, 0.5), "{w} {h}");
        assert_eq!(p.aspect, Aspect::Free);
        assert!(!p.drawn_in);
    }

    #[test]
    fn a_tagged_frame_takes_the_rectangle_the_way_it_is_shown() {
        // A frame tagged 8 (the camera turned left) is shown on its
        // side: its own right edge on top. The file's rectangle from
        // (600, 800) to (4200, 3600) of 6000 by 4000 is shown at
        // (800, 6000 - 4200) to (3600, 6000 - 600).
        let crop = Crop {
            left: 0.1,
            top: 0.2,
            right: 0.7,
            bottom: 0.9,
            angle: 0.0,
        };
        let p = place(
            &crop,
            false,
            &frame((6000.0, 4000.0), Orientation::Rotate270),
        )
        .unwrap();
        assert_eq!(p.turns, 0);
        let (x, y, w, h) = pixels(&p, (4000.0, 6000.0));
        assert!(near(x, 800.0, 0.5) && near(y, 1800.0, 0.5), "{x} {y}");
        assert!(near(w, 2800.0, 0.5) && near(h, 3600.0, 0.5), "{w} {h}");
        // The other way round, tagged 6, the left edge on top.
        let p = place(
            &crop,
            false,
            &frame((6000.0, 4000.0), Orientation::Rotate90),
        )
        .unwrap();
        let (x, y, w, h) = pixels(&p, (4000.0, 6000.0));
        assert!(
            near(x, 4000.0 - 3600.0, 0.5) && near(y, 600.0, 0.5),
            "{x} {y}"
        );
        assert!(near(w, 2800.0, 0.5) && near(h, 3600.0, 0.5), "{w} {h}");
    }

    #[test]
    fn a_turned_crop_is_the_turned_rectangle_level_in_the_plane() {
        // The catalog's own: a 6000 by 4000 frame at 1.1 degrees, whose
        // cropped size Lightroom keeps as 5201 by 3901.
        let crop = Crop {
            left: 0.066054,
            top: 1e-6,
            right: 0.920273,
            bottom: 1.0,
            angle: 1.1,
        };
        let p = place(&crop, true, &frame((6000.0, 4000.0), Orientation::Normal)).unwrap();
        assert_eq!(p.angle, 1.1);
        let (_, _, w, h) = pixels(&p, (6000.0, 4000.0));
        assert!(near(w, 5201.0, 1.0) && near(h, 3901.0, 1.0), "{w} {h}");
        // Each corner of Lightroom's rectangle lands on a corner of
        // ours: the plane's corners taken back to the file are the
        // rectangle's.
        let g = p.applied(&Geometry::default());
        let (x, y, w, h) = pixels(&p, (6000.0, 4000.0));
        let ours = [(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
            .map(|q| g.to_source(q, 6000.0, 4000.0));
        for (a, b) in ours.iter().zip(crop.corners(6000.0, 4000.0)) {
            assert!(
                near(a.0, b.0 as f32, 1.0) && near(a.1, b.1 as f32, 1.0),
                "{a:?} {b:?}"
            );
        }
        // Held to its shape in Lightroom, which is not the frame's:
        // 4:3 within its rounding, one of the panel's.
        assert_eq!(p.aspect, Aspect::Ratio { w: 4.0, h: 3.0 });
        assert!(!p.portrait);
        // A tall shape of none of the panel's is its own, turned.
        let tall = Crop {
            left: 0.3,
            top: 0.0,
            right: 0.7,
            bottom: 1.0,
            angle: 0.0,
        };
        let p = place(&tall, true, &frame((6000.0, 4000.0), Orientation::Normal)).unwrap();
        assert_eq!(p.aspect, Aspect::Ratio { w: 1.667, h: 1.0 });
        assert!(p.portrait);
    }

    #[test]
    fn a_turned_crop_on_a_frame_on_its_side_keeps_its_corners() {
        // Tagged 8, 2 degrees: every corner of the file's rectangle,
        // shown, is a corner of the plane's crop taken back.
        let crop = Crop {
            left: 0.08,
            top: 0.05,
            right: 0.9,
            bottom: 0.93,
            angle: 2.0,
        };
        for tag in [
            Orientation::Rotate270,
            Orientation::Rotate90,
            Orientation::Rotate180,
            Orientation::FlipHorizontal,
            Orientation::Transpose,
        ] {
            let f = frame((6000.0, 4000.0), tag);
            let p = place(&crop, false, &f).unwrap();
            let shown = if swaps(tag) {
                (4000.0, 6000.0)
            } else {
                (6000.0, 4000.0)
            };
            let g = p.applied(&Geometry::default());
            let (x, y, w, h) = pixels(&p, shown);
            let ours: Vec<(f32, f32)> = [(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
                .iter()
                .map(|&q| g.to_source(q, shown.0, shown.1))
                .collect();
            for c in crop.corners(6000.0, 4000.0) {
                let s = shown_point(tag, c, 6000.0, 4000.0);
                assert!(
                    ours.iter()
                        .any(|o| near(o.0, s.0 as f32, 1.0) && near(o.1, s.1 as f32, 1.0)),
                    "{tag:?}: {s:?} not among {ours:?}"
                );
            }
            let expected = if mirrors(tag) { -2.0 } else { 2.0 };
            assert_eq!(p.angle, expected, "{tag:?}");
        }
    }

    #[test]
    fn a_turn_in_lightroom_becomes_the_edit_s_quarter_turns() {
        // The file untagged, turned right in Lightroom (`BC`): the
        // export stands on its side, the file's left edge on top. A
        // point of the file lands in our plane where Lightroom's
        // orientation puts it.
        let crop = Crop {
            left: 0.1,
            top: 0.2,
            right: 0.7,
            bottom: 0.9,
            angle: 0.0,
        };
        let f = Frame {
            lightroom: orientation_of("BC"),
            ..frame((6000.0, 4000.0), Orientation::Normal)
        };
        let p = place(&crop, false, &f).unwrap();
        assert_eq!(p.turns, 3, "a quarter clockwise is three of ours");
        let g = p.applied(&Geometry::default());
        let (x, y, w, h) = pixels(&p, (6000.0, 4000.0));
        assert!(near(w, 2800.0, 0.5) && near(h, 3600.0, 0.5), "{w} {h}");
        let point = (1000.0, 1000.0);
        let want = shown_point(Orientation::Rotate90, point, 6000.0, 4000.0);
        let got = g.to_plane((point.0 as f32, point.1 as f32), 6000.0, 4000.0);
        assert!(
            near(got.0, want.0 as f32, 0.5) && near(got.1, want.1 as f32, 0.5),
            "{got:?} {want:?}"
        );
        // And the crop's corner is the shown rectangle's.
        let corner = shown_point(Orientation::Rotate90, (600.0, 3600.0), 6000.0, 4000.0);
        assert!(near(x, corner.0 as f32, 0.5) && near(y, corner.1 as f32, 0.5));
        // A Lightroom turn agreeing with the tag adds none.
        let f = Frame {
            lightroom: orientation_of("DA"),
            ..frame((6000.0, 4000.0), Orientation::Rotate270)
        };
        assert_eq!(place(&crop, false, &f).unwrap().turns, 0);
        // A mirror Lightroom has and the frame has not is refused.
        let f = Frame {
            lightroom: Some(Orientation::FlipHorizontal),
            ..frame((6000.0, 4000.0), Orientation::Normal)
        };
        assert_eq!(place(&crop, false, &f), Err(NotPlaced::Mirrored));
    }

    #[test]
    fn the_shares_are_of_the_catalog_s_frame_and_land_on_ours() {
        // Lightroom's 6000 by 4000 against our 6024 by 4016 of the same
        // sensor: the crop's middle is the frame's middle either way.
        let crop = Crop {
            left: 0.25,
            top: 0.25,
            right: 0.75,
            bottom: 0.75,
            angle: 0.0,
        };
        let f = Frame {
            catalog: Some((6000.0, 4000.0)),
            ..frame((6024.0, 4016.0), Orientation::Normal)
        };
        let p = place(&crop, true, &f).unwrap();
        let (x, y, w, h) = pixels(&p, (6024.0, 4016.0));
        assert!(near(x + w / 2.0, 3012.0, 0.5) && near(y + h / 2.0, 2008.0, 0.5));
        assert!(near(w, 3012.0, 0.5) && near(h, 2008.0, 0.5));
        // Its shape the frame's own: held as Original.
        assert_eq!(p.aspect, Aspect::Original);
    }

    #[test]
    fn a_crop_past_the_turned_picture_is_drawn_in_to_stay_on_it() {
        // The whole frame at 5 degrees: its corners are off the picture,
        // which ours never shows, so it is drawn in about its center.
        let crop = Crop {
            left: 0.0,
            top: 0.0,
            right: 1.0,
            bottom: 1.0,
            angle: 5.0,
        };
        let f = frame((6000.0, 4000.0), Orientation::Normal);
        let p = place(&crop, false, &f).unwrap();
        assert!(p.drawn_in);
        let g = p.applied(&Geometry::default());
        assert!(g.fits(&p.crop, 6000.0, 4000.0));
        assert_eq!(g.effective_crop(6000.0, 4000.0, None), p.crop);
    }

    /// An edge finite but far past the frame, on a turned crop, runs
    /// the arithmetic past the floats: refused, not placed as `NaN`.
    #[test]
    fn a_crop_past_the_floats_is_not_placed() {
        let crop = Crop {
            left: 0.0,
            top: 0.0,
            right: 1e300,
            bottom: 0.9,
            angle: 5.0,
        };
        let f = frame((6000.0, 4000.0), Orientation::Normal);
        for constrained in [false, true] {
            assert_eq!(
                place(&crop, constrained, &f),
                Err(NotPlaced::Unreadable),
                "{constrained}"
            );
        }
    }

    /// A crop key there and no finite number is a crop that does not
    /// read, not an edge at the file's own; `HasCrop` false is still no
    /// crop.
    #[test]
    fn a_crop_key_that_is_no_number_is_no_crop_and_says_so() {
        let words = |pairs: &[(&str, &str)]| -> std::collections::BTreeMap<String, String> {
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        };
        for v in ["nan", "NaN", "inf", "-inf", "infinity", "wide"] {
            for key in KEYS {
                let w = words(&[("CropLeft", "0.1"), ("CropTop", "0.1"), (key, v)]);
                assert!(Crop::unreadable(&w), "{key} {v}");
                assert_eq!(Crop::of(&w), None, "{key} {v}");
            }
            let off = words(&[("HasCrop", "False"), ("CropAngle", v)]);
            assert!(!Crop::unreadable(&off), "{v}");
            assert_eq!(Crop::of(&off), None, "{v}");
        }
        let fine = words(&[("CropLeft", "0.1"), ("CropAngle", "2")]);
        assert!(!Crop::unreadable(&fine));
        assert!(Crop::of(&fine).is_some());
    }

    #[test]
    fn no_size_is_no_crop() {
        let crop = Crop {
            left: 0.1,
            top: 0.1,
            right: 0.9,
            bottom: 0.9,
            angle: 0.0,
        };
        assert_eq!(
            place(&crop, false, &frame((0.0, 0.0), Orientation::Normal)),
            Err(NotPlaced::NoSize)
        );
    }

    #[test]
    fn the_four_codes_read_and_others_do_not() {
        assert_eq!(orientation_of("AB"), Some(Orientation::Normal));
        assert_eq!(orientation_of("BC"), Some(Orientation::Rotate90));
        assert_eq!(orientation_of("CD"), Some(Orientation::Rotate180));
        assert_eq!(orientation_of("DA"), Some(Orientation::Rotate270));
        assert_eq!(orientation_of("BA"), Some(Orientation::FlipHorizontal));
        assert_eq!(orientation_of("AD"), Some(Orientation::Transpose));
        assert_eq!(orientation_of("DC"), Some(Orientation::FlipVertical));
        assert_eq!(orientation_of("CB"), Some(Orientation::Transverse));
        assert_eq!(orientation_of("XY"), None);
        assert_eq!(orientation_of(""), None);
        // Each code read as the corners it names: the file's top left
        // and top right land where its letters are in the shown frame.
        let corners = |o: Orientation| {
            let (w, h) = (6.0, 4.0);
            let (sw, sh) = if swaps(o) { (h, w) } else { (w, h) };
            let named = |p: (f64, f64)| match (p.0 == 0.0, p.1 == 0.0) {
                (true, true) => 'A',
                (false, true) => 'B',
                (false, false) => 'C',
                (true, false) => 'D',
            };
            let at = |p: (f64, f64)| {
                let s = shown_point(o, p, w, h);
                named(((s.0 / sw).round(), (s.1 / sh).round()))
            };
            format!("{}{}", at((0.0, 0.0)), at((w, 0.0)))
        };
        for code in ["AB", "BC", "CD", "DA", "BA", "AD", "DC", "CB"] {
            assert_eq!(corners(orientation_of(code).unwrap()), code);
        }
    }

    /// The Upright in settings holding `transform` as a Guided one's.
    fn matrix(transform: &str) -> Matrix {
        let words = BTreeMap::from([
            ("PerspectiveUpright".to_string(), "5".to_string()),
            ("UprightTransform_5".to_string(), transform.to_string()),
        ]);
        match Transform::upright(&words) {
            Transform::Matrix(m) => m,
            other => panic!("{other:?}"),
        }
    }

    /// The matrix Lightroom would keep for a correction that is `g`
    /// exactly, on an untagged frame `w` by `h` with no quarter turn:
    /// the file's shares to the plane's, the inverse of `to_source`
    /// with tilts of any size.
    fn as_lightroom_keeps(
        angle: f64,
        vertical: f64,
        horizontal: f64,
        (w, h): (f64, f64),
    ) -> Matrix {
        let (sin, cos) = angle.to_radians().sin_cos();
        let (kh, kv) = (
            horizontal.to_radians().tan() / (w / 2.0),
            -vertical.to_radians().tan() / (h / 2.0),
        );
        let core = [[cos, -sin, 0.0], [sin, cos, 0.0], [kh, kv, 1.0]];
        let to = [[1.0, 0.0, w / 2.0], [0.0, 1.0, h / 2.0], [0.0, 0.0, 1.0]];
        let from = [[1.0, 0.0, -w / 2.0], [0.0, 1.0, -h / 2.0], [0.0, 0.0, 1.0]];
        let pixels = [[w, 0.0, 0.0], [0.0, h, 0.0], [0.0, 0.0, 1.0]];
        let shares = [[1.0 / w, 0.0, 0.0], [0.0, 1.0 / h, 0.0], [0.0, 0.0, 1.0]];
        let to_source = product(&to, &product(&core, &from));
        let m = product(
            &shares,
            &product(&transform::inverse(&to_source).unwrap(), &pixels),
        );
        m.map(|row| row.map(|v| v / m[2][2]))
    }

    #[test]
    fn a_crop_over_a_correction_of_our_own_kind_is_placed_exactly() {
        let size = (6000.0, 4000.0);
        let f = frame(size, Orientation::Normal);
        for (angle, vertical, horizontal) in [
            (3.5, 12.0, -7.0),
            (-1.2, 0.0, 25.0),
            (0.0, -30.0, 0.0),
            (10.0, 0.0, 0.0),
        ] {
            let m = as_lightroom_keeps(angle, vertical, horizontal, size);
            let crop = Crop {
                left: 0.3,
                top: 0.25,
                right: 0.7,
                bottom: 0.65,
                angle: 0.0,
            };
            let p = place_through(&crop, true, &f, &m).unwrap();
            let said = format!("{angle} {vertical} {horizontal}: {p:?}");
            let (v, h) = tilts(&p);
            assert!(near(p.angle, angle as f32, 1e-3), "{said}");
            assert!(
                near(v, vertical as f32, 1e-3) && near(h, horizontal as f32, 1e-3),
                "{said}"
            );
            let (x, y, cw, ch) = pixels(&p, (6000.0, 4000.0));
            assert!(near(x, 1800.0, 0.05) && near(y, 1000.0, 0.05), "{said}");
            assert!(near(cw, 2400.0, 0.05) && near(ch, 1600.0, 0.05), "{said}");
            assert!(!p.drawn_in, "{said}");
            assert_eq!(
                (p.turns, p.aspect, p.portrait),
                (0, Aspect::Original, false)
            );
            // Laid on an edit, the tilts are the Upright's.
            let g = p.applied(&Geometry {
                vertical: 5.0,
                flip: true,
                ..Geometry::default()
            });
            assert_eq!((g.vertical, g.horizontal, g.flip), (v, h, true));
        }
        // With no Upright under it a crop leaves the tilts alone.
        let crop = Crop {
            left: 0.1,
            top: 0.2,
            right: 0.7,
            bottom: 0.9,
            angle: 0.0,
        };
        let p = place(&crop, false, &f).unwrap();
        assert_eq!(p.perspective, None);
        let kept = Geometry {
            vertical: 5.0,
            ..Geometry::default()
        };
        assert_eq!(p.applied(&kept).vertical, 5.0);
    }

    /// The frames of the catalog the Uprights were read from, with the
    /// crop Lightroom drew over each and its orientation of the image.
    fn guided() -> [(Matrix, Crop, bool, Frame); 3] {
        let of = |n: usize, crop: [f64; 4], held: bool, o: Orientation| {
            let size = GUIDED[n].size;
            (
                matrix(GUIDED[n].transform),
                Crop {
                    left: crop[0],
                    top: crop[1],
                    right: crop[2],
                    bottom: crop[3],
                    angle: 0.0,
                },
                held,
                Frame {
                    size,
                    catalog: Some(size),
                    tag: o,
                    turn: 0,
                    lightroom: Some(o),
                },
            )
        };
        [
            of(
                0,
                [0.07801, 0.049951, 0.856236, 0.977599],
                false,
                Orientation::Rotate90,
            ),
            of(
                1,
                [0.185894, 0.041166, 0.803458, 0.967512],
                true,
                Orientation::Rotate180,
            ),
            of(
                2,
                [0.0, 0.141567, 0.914771, 0.872578],
                false,
                Orientation::Normal,
            ),
        ]
    }

    /// How far the placed crop's corners stand from where Lightroom's
    /// rectangle's do on the shown picture, at the farthest, in pixels:
    /// each of Lightroom's taken back through its matrix to the file
    /// and shown the frame's way, against ours through `to_source`.
    fn corners_apart(p: &Placed, crop: &Crop, m: &Matrix, f: &Frame) -> f64 {
        let (w, h) = f.size;
        let (cw, ch) = f.catalog.unwrap_or(f.size);
        let shown = f.tag.turned(i32::from(f.turn % 4));
        let (sw, sh) = if swaps(shown) { (h, w) } else { (w, h) };
        let back = transform::inverse(m).unwrap();
        let g = p.applied(&Geometry::default());
        let (pw, ph) = g.plane_size(sw as f32, sh as f32);
        let c = p.crop;
        let ours = [
            (c.x, c.y),
            (c.x + c.w, c.y),
            (c.x + c.w, c.y + c.h),
            (c.x, c.y + c.h),
        ]
        .map(|(x, y)| g.to_source((x * pw, y * ph), sw as f32, sh as f32));
        crop.corners(cw, ch)
            .iter()
            .map(|corner| {
                let share = transform::through(&back, (corner.0 / cw, corner.1 / ch)).unwrap();
                let at = shown_point(shown, (share.0 * w, share.1 * h), w, h);
                ours.iter()
                    .map(|o| (f64::from(o.0) - at.0).hypot(f64::from(o.1) - at.1))
                    .fold(f64::MAX, f64::min)
            })
            .fold(0.0, f64::max)
    }

    /// A file's point, in shares, in the plane `g` gives the frame.
    fn in_plane(g: &Geometry, f: &Frame, share: (f64, f64)) -> (f64, f64) {
        let (w, h) = f.size;
        let shown = f.tag.turned(i32::from(f.turn % 4));
        let (sw, sh) = if swaps(shown) { (h, w) } else { (w, h) };
        let s = shown_point(shown, (share.0 * w, share.1 * h), w, h);
        let q = g.to_plane((s.0 as f32, s.1 as f32), sw as f32, sh as f32);
        (f64::from(q.0), f64::from(q.1))
    }

    #[test]
    fn the_catalogs_crops_land_where_lightroom_drew_them_over_its_uprights() {
        let frames = guided();
        // Held upside down, four guides, the crop held square: a
        // correction of well under a degree each way, and hardly a
        // stretch or a shear.
        let (m, crop, held, f) = &frames[1];
        let p = place_through(crop, *held, f, m).unwrap();
        assert!(near(p.angle, 0.084, 0.001), "{p:?}");
        let (v, h) = tilts(&p);
        assert!(near(v, 0.438, 0.001) && near(h, -0.622, 0.001), "{p:?}");
        let (stretch, shear) = skew(&p);
        assert!(stretch == 0.0 && near(shear, -0.036, 0.001), "{p:?}");
        assert_eq!(
            (p.turns, p.aspect, p.portrait, p.drawn_in),
            (0, Aspect::Ratio { w: 1.0, h: 1.0 }, false, false)
        );
        // Lightroom's export of it is 4773 square, at the scale of its
        // corrected picture; ours is the same rectangle of the file at
        // our plane's scale, a hundredth smaller.
        let (_, _, cw, ch) = pixels(&p, (7728.0, 5152.0));
        assert!(near(cw, 4720.9, 0.2) && near(ch, 4720.9, 0.2), "{cw} {ch}");
        let apart = corners_apart(&p, crop, m, f);
        assert!(apart < 0.1, "{apart}");

        // Held level, two level guides and one plumb.
        let (m, crop, held, f) = &frames[2];
        let p = place_through(crop, *held, f, m).unwrap();
        assert!(near(p.angle, -1.125, 0.001), "{p:?}");
        let (v, h) = tilts(&p);
        assert!(near(v, 0.666, 0.001) && near(h, 0.966, 0.001), "{p:?}");
        let (stretch, shear) = skew(&p);
        assert!(stretch == 0.0 && near(shear, -0.124, 0.001), "{p:?}");
        assert_eq!((p.turns, p.aspect, p.drawn_in), (0, Aspect::Free, false));
        // Lightroom's is 7069 by 3766: the same shape.
        let (_, _, cw, ch) = pixels(&p, (7728.0, 5152.0));
        assert!(near(cw / ch, 7069.0 / 3766.0, 5e-4), "{cw} {ch}");
        let apart = corners_apart(&p, crop, m, f);
        assert!(apart < 0.1, "{apart}");

        // Held on its side, the strongest of the three: a tilt of
        // nearly seven on the slider, which stands as the vertical one
        // on a frame shown on its side, and a stretch of over a
        // percent. Lightroom's crop runs some seventy pixels past the
        // file's edge at one corner, so ours is drawn in, at
        // Lightroom's shape (3859 by 4856).
        let (m, crop, held, f) = &frames[0];
        let p = place_through(crop, *held, f, m).unwrap();
        assert!(near(p.angle, -2.299, 0.001), "{p:?}");
        let (v, h) = tilts(&p);
        assert!(near(v, 6.610, 0.001) && near(h, -0.266, 0.001), "{p:?}");
        let (stretch, shear) = skew(&p);
        assert!(
            near(stretch, -1.241, 0.001) && near(shear, 0.084, 0.001),
            "{p:?}"
        );
        assert_eq!((p.turns, p.aspect, p.drawn_in), (0, Aspect::Free, true));
        let (_, _, cw, ch) = pixels(&p, (4160.0, 6240.0));
        assert!(near(cw / ch, 3859.0 / 4856.0, 5e-4), "{cw} {ch}");
        // Before it is drawn in, the rectangle read off is Lightroom's
        // own, past the picture as Lightroom's is.
        let (g, c, _) = fit_through(crop, f, m).unwrap();
        let read = Placed {
            crop: c,
            ..p.clone()
        };
        assert!(!g.fits(&c, 4160.0, 6240.0));
        let apart = corners_apart(&read, crop, m, f);
        assert!(apart < 0.05, "{apart}");
    }

    #[test]
    fn an_auto_uprights_crop_turned_besides_lands_to_the_pixel() {
        // The same catalog's Auto: Lightroom's analysis, kept as mode
        // 1's transform, and over it a square crop turned 4.76 degrees.
        // Auto is a turn of the camera and one scale, nearly all of it
        // a turn and tilts of ours: the stretch it leaves is a few
        // hundredths of a percent.
        let size = (7728.0, 5152.0);
        let m = matrix(
            "1.018988782,-0.007759423,-0.004934913,0.019090474,1.019980469,\
             -0.018844329,0.000124045,0.001367346,1.000000000",
        );
        let crop = Crop {
            left: 0.196395,
            top: 0.077289,
            right: 0.843322,
            bottom: 0.898495,
            angle: -4.76,
        };
        let f = frame(size, Orientation::Normal);
        let p = place_through(&crop, true, &f, &m).unwrap();
        assert!(near(p.angle, -5.473, 0.001), "{p:?}");
        let (v, h) = tilts(&p);
        assert!(near(v, 0.039, 0.001) && near(h, 0.002, 0.001), "{p:?}");
        let (stretch, shear) = skew(&p);
        assert!(near(stretch, -0.036, 0.001) && shear == 0.0, "{p:?}");
        assert_eq!(
            (p.aspect, p.drawn_in),
            (Aspect::Ratio { w: 1.0, h: 1.0 }, false)
        );
        // Lightroom's export is 4631 square.
        let (_, _, cw, ch) = pixels(&p, (7728.0, 5152.0));
        assert!(near(cw, 4548.1, 0.2) && near(ch, 4548.1, 0.2), "{cw} {ch}");
        let apart = corners_apart(&p, &crop, &m, &f);
        assert!(apart < 0.1, "{apart}");
        // Laid with no thought for the Upright, the crop's own angle
        // alone is carried and its corners stand tens of pixels off.
        let plain = place(&crop, true, &f).unwrap();
        assert_eq!((plain.angle, plain.perspective), (-4.76, None));
        assert!(corners_apart(&plain, &crop, &m, &f) > 40.0);
    }

    /// Lightroom's matrix for a picture whose plane is ours stretched
    /// by `stretch` percent (negative: taller) and sheared by `shear`
    /// degrees: the inverse of the geometry's own skew, about the
    /// center of a frame `(w, h)`, in shares.
    fn skewed_matrix(stretch: f64, shear: f64, (w, h): (f64, f64)) -> Matrix {
        let s = stretch / 100.0;
        let c = shear.to_radians().tan();
        let (ax, ay) = if s >= 0.0 {
            (1.0 / (1.0 + s), 1.0)
        } else {
            (1.0, 1.0 / (1.0 - s))
        };
        let det = ax * ay - c * c;
        let undone = [
            [ay / det, -c / det, 0.0],
            [-c / det, ax / det, 0.0],
            [0.0, 0.0, 1.0],
        ];
        let to = [[w, 0.0, -w / 2.0], [0.0, h, -h / 2.0], [0.0, 0.0, 1.0]];
        let back = [[1.0 / w, 0.0, 0.5], [0.0, 1.0 / h, 0.5], [0.0, 0.0, 1.0]];
        product(&back, &product(&undone, &to))
    }

    /// The level a sidecar of a frame with `g` is written at.
    fn level_of(g: &Geometry) -> u32 {
        let edit = Edit {
            geometry: g.clone(),
            ..Edit::default()
        };
        greycard_edit::levels::write_floor([&edit])
    }

    #[test]
    fn a_stretch_or_a_shear_under_half_a_pixel_of_a_corner_is_none() {
        // The rule's own edge, on a 45 MP frame: a stretch of the wide
        // way moves a corner by half the width times s / (1 + s), a
        // shear by half the diagonal times its tangent.
        let size = (8256.0, 5504.0);
        let moves = |s: f64| stretch_moves(s, size);
        assert_eq!(snapped(0.0121, moves), 0.0);
        assert_eq!(snapped(0.0122, moves), 0.0122);
        // Taller, the height's half is the one that moves.
        assert_eq!(snapped(-0.0181, moves), 0.0);
        assert_eq!(snapped(-0.0182, moves), -0.0182);
        let moves = |s: f64| shear_moves(s, size);
        assert_eq!(snapped(0.0057, moves), 0.0);
        assert_eq!(snapped(-0.0058, moves), -0.0058);
        // The sign never matters, and a frame's own size does.
        assert_eq!(snapped(-0.0057, moves), 0.0);
        assert_eq!(snapped(0.0057, |s| shear_moves(s, (4000.0, 3000.0))), 0.0);
        assert_eq!(snapped(0.0114, |s| shear_moves(s, (4000.0, 3000.0))), 0.0);
        assert_eq!(
            snapped(0.0116, |s| shear_moves(s, (4000.0, 3000.0))),
            0.0116
        );
    }

    #[test]
    fn a_residue_of_the_read_is_none_and_leaves_the_sidecars_level_alone() {
        let size = (8256.0, 5504.0);
        let f = frame(size, Orientation::Normal);
        let crop = Crop {
            left: 0.1,
            top: 0.1,
            right: 0.9,
            bottom: 0.9,
            angle: 0.0,
        };
        let carried = |stretch: f64, shear: f64| {
            let m = skewed_matrix(stretch, shear, size);
            let p = place_through(&crop, false, &f, &m).unwrap();
            let apart = corners_apart(&p, &crop, &m, &f);
            let level = level_of(&p.applied(&Geometry::default()));
            // Whole, with no crop, it is the same numbers.
            let alone = place_transform(&f, &m).unwrap();
            assert_eq!(
                (alone.perspective.stretch, alone.perspective.shear),
                skew(&p)
            );
            (skew(&p), apart, level)
        };
        // The review's test frame had -0.0016 percent and -0.026
        // degrees: the stretch is a twentieth of a pixel at a corner of
        // this one, and the shear is nearly three.
        let ((stretch, shear), apart, level) = carried(-0.0016, 0.0);
        assert_eq!((stretch, shear, level), (0.0, 0.0, greycard_edit::VERSION));
        assert!(apart < 0.5, "{apart}");
        let ((stretch, shear), apart, level) = carried(0.0, 0.004);
        assert_eq!((stretch, shear, level), (0.0, 0.0, greycard_edit::VERSION));
        assert!(apart < 0.5, "{apart}");
        let ((stretch, shear), apart, level) = carried(0.01, -0.005);
        assert_eq!((stretch, shear, level), (0.0, 0.0, greycard_edit::VERSION));
        assert!(apart < 1.0, "{apart}");
        // Over the bound each is kept, as read, at the review's own
        // tolerance for the corners, and raises the level its field
        // holds.
        let ((stretch, shear), apart, level) = carried(-0.02, 0.0);
        assert!(
            near(stretch, -0.02, 2e-4) && shear == 0.0,
            "{stretch} {shear}"
        );
        assert_eq!(level, 15);
        assert!(apart < 0.05, "{apart}");
        let ((stretch, shear), apart, level) = carried(0.02, 0.0);
        assert!(
            near(stretch, 0.02, 2e-4) && shear == 0.0,
            "{stretch} {shear}"
        );
        assert_eq!(level, 15);
        assert!(apart < 0.05, "{apart}");
        let ((stretch, shear), apart, level) = carried(0.0, -0.026);
        assert!(
            stretch == 0.0 && near(shear, -0.026, 2e-4),
            "{stretch} {shear}"
        );
        assert_eq!(level, 16);
        assert!(apart < 0.05, "{apart}");
        // One kept and one not: the frame's own is not touched.
        let ((stretch, shear), apart, level) = carried(0.004, 0.026);
        assert!(
            stretch == 0.0 && near(shear, 0.026, 2e-4),
            "{stretch} {shear}"
        );
        assert_eq!(level, 16);
        assert!(apart < 0.5, "{apart}");
    }

    #[test]
    fn a_crop_laid_past_the_planes_edge_by_a_stretch_can_be_dragged() {
        // Taller by a third, and the picture drawn a sixth smaller
        // (a Scale of 83): the crop Lightroom drew over the full
        // height of its picture is a fifth taller than our plane, and
        // lies past its top and bottom edges, on the source the
        // stretch draws out.
        let size = (6000.0, 4000.0);
        let f = frame(size, Orientation::Normal);
        let crop = Crop {
            left: 0.1,
            top: 0.0,
            right: 0.9,
            bottom: 1.0,
            angle: 0.0,
        };
        let k = 1.0 / 1.2;
        let smaller = [
            [k, 0.0, 0.5 * (1.0 - k)],
            [0.0, k, 0.5 * (1.0 - k)],
            [0.0, 0.0, 1.0],
        ];
        let m = product(&smaller, &skewed_matrix(-33.0, 0.0, size));
        let p = place_through(&crop, false, &f, &m).unwrap();
        assert!(near(skew(&p).0, -33.0, 0.01), "{p:?}");
        assert!(p.crop.y < -0.05 && p.crop.y + p.crop.h > 1.05, "{p:?}");
        assert!(!p.drawn_in, "{p:?}");
        let g = p.applied(&Geometry::default());
        let (sw, sh) = (size.0 as f32, size.1 as f32);
        assert!(g.fits(&p.crop, sw, sh));
        let (pw, ph) = g.plane_size(sw, sh);
        let edges = |c: &geometry::Crop| [c.x, c.y, c.x + c.w, c.y + c.h];
        for handle in [
            Handle::TopLeft,
            Handle::Top,
            Handle::TopRight,
            Handle::Right,
            Handle::BottomRight,
            Handle::Bottom,
            Handle::BottomLeft,
            Handle::Left,
            Handle::Move,
        ] {
            for ratio in [None, Some(p.crop.w * pw / (p.crop.h * ph))] {
                for (dx, dy) in [
                    (0.0, 0.0),
                    (0.02, 0.0),
                    (-0.02, 0.0),
                    (0.0, 0.05),
                    (0.0, -0.05),
                    (0.3, 0.3),
                    (-0.3, -0.3),
                    (0.3, -0.3),
                    (-0.2, 0.4),
                ] {
                    let said = format!("{handle:?} {ratio:?} {dx} {dy}");
                    let got = g.drag_within(&p.crop, handle, dx, dy, ratio, (sw, sh));
                    assert!(edges(&got).iter().all(|v| v.is_finite()), "{said}: {got:?}");
                    assert!(got.w > 0.0 && got.h > 0.0, "{said}: {got:?}");
                    // Never past the picture.
                    assert!(g.fits(&got, sw, sh) || got == p.crop, "{said}: {got:?}");
                    if ratio.is_some() {
                        continue;
                    }
                    // With no shape held, each edge lands between where
                    // it was and where the drag put it, which a jump
                    // would not.
                    let asked = p.crop.dragged(handle, dx, dy, None, pw, ph);
                    for ((was, want), now) in edges(&p.crop)
                        .into_iter()
                        .zip(edges(&asked))
                        .zip(edges(&got))
                    {
                        let (lo, hi) = (was.min(want) - 1e-3, was.max(want) + 1e-3);
                        assert!((lo..=hi).contains(&now), "{said}: {got:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn lightrooms_guides_stand_level_and_plumb_in_the_fitted_plane() {
        // What the Upright was for: the lines its guides were drawn
        // along. Through Lightroom's own matrix they are level and
        // plumb exactly; through the numbers of ours read off it, to a
        // thousandth of a degree, the plane's own arithmetic being in
        // f32, with a crop over it or with none.
        for (n, (m, crop, held, f)) in guided().iter().enumerate() {
            let placed = place_through(crop, *held, f, m)
                .unwrap()
                .applied(&Geometry::default());
            let alone = place_transform(f, m).unwrap().applied(&Geometry::default());
            let plain = Geometry::default();
            for guide in GUIDED[n].guides {
                let [a, b] = ends(guide);
                let off = |g: &Geometry| off_axis(in_plane(g, f, a), in_plane(g, f, b));
                assert!(off(&placed) < 0.001, "{n} {guide}: {}", off(&placed));
                assert!(off(&alone) < 0.001, "{n} {guide}: {}", off(&alone));
                assert!(off(&plain) > off(&placed), "{n} {guide}");
            }
        }
    }

    #[test]
    fn an_upright_with_no_crop_sets_the_turn_and_the_tilts() {
        let frames = guided();
        let (m, _, _, f) = &frames[2];
        let l = place_transform(f, m).unwrap();
        assert_eq!(l.turns, 0);
        // The same numbers as under its crop: they are the
        // transform's, wherever the rectangle lies.
        let under = place_through(&frames[2].1, false, f, m).unwrap();
        assert_eq!(
            (l.angle, Some(l.perspective)),
            (under.angle, under.perspective)
        );
        assert!(near(l.angle, -1.125, 0.001), "{l:?}");
        assert!(
            near(l.perspective.vertical, 0.666, 0.001)
                && near(l.perspective.horizontal, 0.966, 0.001),
            "{l:?}"
        );
        assert!(
            l.perspective.stretch == 0.0 && near(l.perspective.shear, -0.124, 0.001),
            "{l:?}"
        );
        // This Upright's whole picture lies on ours, no blank beside
        // it: Lightroom's frame, and so the crop.
        let (c, aspect, portrait) = l.frame.unwrap();
        assert!(
            near(c.x, 0.0206, 0.001) && near(c.y, 0.0050, 0.001),
            "{c:?}"
        );
        assert!(
            near(c.w, 0.9658, 0.001) && near(c.h, 0.9658, 0.001),
            "{c:?}"
        );
        assert_eq!((aspect, portrait), (Aspect::Original, false));
        let had = Geometry {
            crop: Some(geometry::Crop::of([0.1, 0.1, 0.5, 0.5])),
            aspect: Aspect::Free,
            flip: true,
            ..Geometry::default()
        };
        let g = l.applied(&had);
        assert_eq!((g.crop, g.aspect, g.flip), (Some(c), aspect, true));
        assert_eq!(
            (g.angle, g.vertical, g.horizontal),
            (l.angle, l.perspective.vertical, l.perspective.horizontal)
        );
        assert_eq!(
            (g.stretch, g.shear),
            (l.perspective.stretch, l.perspective.shear)
        );
        // One that shows blank beside the picture (the first frame's,
        // which tilts it hard) leaves the crop and its shape as the
        // edit had them: the frame is ours to draw.
        let (m, _, _, f) = &frames[0];
        let l = place_transform(f, m).unwrap();
        assert_eq!(l.frame, None, "{l:?}");
        let g = l.applied(&had);
        assert_eq!((g.crop, g.aspect, g.flip), (had.crop, had.aspect, true));
        assert_eq!(g.horizontal, l.perspective.horizontal);
        assert_eq!(g.stretch, l.perspective.stretch);
    }

    /// Settings holding the Transform sliders `set`, each by its key's
    /// last word, as the matrix a file `size` at `focal35` gives.
    fn sliders(set: &[(&str, &str)], size: (f64, f64), focal35: Option<f64>) -> Matrix {
        let words = set
            .iter()
            .map(|(k, v)| (format!("Perspective{k}"), v.to_string()))
            .collect();
        match Transform::of(&words, size, focal35) {
            Transform::Matrix(m) => m,
            other => panic!("no matrix: {other:?}"),
        }
    }

    #[test]
    fn a_turn_a_scale_and_an_offset_of_the_sliders_come_back_exactly() {
        // Rotate, Scale and the offsets are a turn and a rectangle of
        // our plane, so Lightroom's frame under them is a crop of ours
        // to the pixel, however the file stands.
        let size = (6000.0, 4000.0);
        for tag in [
            Orientation::Normal,
            Orientation::Rotate90,
            Orientation::Rotate180,
            Orientation::Rotate270,
        ] {
            let f = Frame {
                size,
                catalog: None,
                tag,
                turn: 0,
                lightroom: None,
            };
            let m = sliders(
                &[("Rotate", "4"), ("Scale", "130"), ("X", "3"), ("Y", "-2")],
                size,
                None,
            );
            let l = place_transform(&f, &m).unwrap();
            assert!(near(l.angle.abs(), 4.0, 1e-3), "{tag:?}: {l:?}");
            assert_eq!(
                (l.perspective.vertical, l.perspective.horizontal),
                (0.0, 0.0),
                "{tag:?}"
            );
            let (c, aspect, _) = l.frame.unwrap();
            assert_eq!(aspect, Aspect::Original, "{tag:?}");
            let g = l.applied(&Geometry::default());
            // Each corner of the crop is the file's point Lightroom's
            // frame has at that corner.
            let (sw, sh) = if swaps(tag) { (size.1, size.0) } else { size };
            let (pw, ph) = g.plane_size(sw as f32, sh as f32);
            let back = transform::inverse(&m).unwrap();
            let mut seen = 0;
            for (cx, cy) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
                let share = transform::through(&back, (cx, cy)).unwrap();
                let want = shown_point(tag, (share.0 * size.0, share.1 * size.1), size.0, size.1);
                // The crop's corners in the picture as shown.
                let hit = [
                    (c.x, c.y),
                    (c.x + c.w, c.y),
                    (c.x + c.w, c.y + c.h),
                    (c.x, c.y + c.h),
                ]
                .iter()
                .any(|(x, y)| {
                    let at = g.to_source((x * pw, y * ph), sw as f32, sh as f32);
                    (f64::from(at.0) - want.0).hypot(f64::from(at.1) - want.1) < 1.0
                });
                seen += usize::from(hit);
            }
            assert_eq!(seen, 4, "{tag:?}: {c:?}");
        }
    }

    #[test]
    fn the_sliders_tilt_is_carried_with_its_stretch_and_a_strong_one_is_not() {
        let size = (6000.0, 4000.0);
        let f = Frame {
            size,
            catalog: None,
            tag: Orientation::Normal,
            turn: 0,
            lightroom: None,
        };
        let at = |set: &[(&str, &str)], focal35: f64| {
            place_transform(&f, &sliders(set, size, Some(focal35))).map(|l| {
                assert_eq!((l.turns, l.angle), (0, 0.0), "{set:?}: {l:?}");
                l.perspective
            })
        };
        // A light tilt is a tilt of ours, with the little stretch
        // Lightroom gives the picture along it.
        let l = at(&[("Vertical", "-10")], 28.0).unwrap();
        assert!(near(l.vertical, 1.906, 0.001), "{l:?}");
        assert!(near(l.stretch, 0.021, 0.001), "{l:?}");
        assert_eq!((l.horizontal, l.shear), (0.0, 0.0), "{l:?}");
        // The two tilts are one, along a diagonal: both of ours move.
        // The stretch and the shear that go with it are under half a
        // pixel of the frame's corners here, and so none.
        let l = at(&[("Vertical", "-8"), ("Horizontal", "6")], 28.0).unwrap();
        assert!(
            near(l.vertical, 1.525, 0.001) && near(l.horizontal, 1.716, 0.001),
            "{l:?}"
        );
        assert_eq!((l.stretch, l.shear), (0.0, 0.0), "{l:?}");
        // A strong one stretches the picture by a quarter and more.
        let l = at(&[("Vertical", "60")], 41.0).unwrap();
        assert!(
            near(l.vertical, -11.293, 0.001) && near(l.stretch, -27.224, 0.001),
            "{l:?}"
        );
        assert_eq!((l.horizontal, l.shear), (0.0, 0.0), "{l:?}");
        // A tester's frame, which no turn and tilts alone came within
        // seven percent of.
        let l = at(
            &[("Horizontal", "-56"), ("Vertical", "16"), ("Scale", "114")],
            41.0,
        )
        .unwrap();
        assert!(
            near(l.vertical, -3.048, 0.001) && near(l.horizontal, -15.619, 0.001),
            "{l:?}"
        );
        assert!(
            near(l.stretch, 21.059, 0.001) && near(l.shear, 3.098, 0.001),
            "{l:?}"
        );
        // Aspect is a stretch and nothing else: one axis longer by the
        // square root of 1.2 and the other as much shorter, a fifth
        // between them.
        for (aspect, stretch) in [("100", -20.0), ("-100", 20.0), ("50", -10.0)] {
            let l = at(&[("Aspect", aspect)], 41.0).unwrap();
            assert!(near(l.stretch, stretch, 1e-4), "{aspect}: {l:?}");
            assert_eq!(
                (l.vertical, l.horizontal, l.shear),
                (0.0, 0.0, 0.0),
                "{aspect}: {l:?}"
            );
        }
        // One tilt at its end is within the stretch's reach on any
        // lens, a quarter on a wide one, where Lightroom's is nearly a
        // camera's turn, and most of the way to doubling on a normal
        // one.
        let l = at(&[("Vertical", "100")], 24.0).unwrap();
        assert!(
            near(l.vertical, -18.408, 0.001) && near(l.stretch, -24.253, 0.001),
            "{l:?}"
        );
        let l = at(&[("Vertical", "100")], 41.0).unwrap();
        assert!(near(l.stretch, -92.870, 0.001), "{l:?}");
        let l = at(&[("Horizontal", "100")], 50.0).unwrap();
        assert!(near(l.stretch, 130.926, 0.001), "{l:?}");
        // Both at their ends are past it.
        let both = [("Vertical", "100"), ("Horizontal", "100")];
        assert_eq!(at(&both, 50.0), Err(NotPlaced::PastSliders));
    }

    #[test]
    fn sliders_that_tilt_nothing_are_read_with_no_tilt() {
        // Off center a tilt changes the aspect locally, and a fit of a
        // turn and tilts took an Aspect under an offset for a tilt
        // Lightroom never made. Read off whole it is a stretch, and no
        // tilt at all.
        let size = (6000.0, 4000.0);
        let f = frame(size, Orientation::Normal);
        let crop = Crop {
            left: 0.1,
            top: 0.1,
            right: 0.9,
            bottom: 0.9,
            angle: 0.0,
        };
        for set in [
            &[("Aspect", "-10"), ("X", "50")][..],
            &[("Aspect", "-5"), ("X", "100")],
            &[("Aspect", "-50"), ("X", "50")],
            &[("Aspect", "10"), ("Y", "-40"), ("Rotate", "3")],
        ] {
            let m = sliders(set, size, None);
            let l = place_transform(&f, &m).unwrap().perspective;
            assert_eq!((l.vertical, l.horizontal), (0.0, 0.0), "{set:?}");
            assert!(l.stretch != 0.0, "{set:?}");
            let p = place_through(&crop, false, &f, &m).unwrap();
            assert_eq!(tilts(&p), (0.0, 0.0), "{set:?}");
            assert!(skew(&p).0 != 0.0, "{set:?}");
        }
    }

    #[test]
    fn a_crop_over_an_upright_frames_one_picture_however_the_file_stands() {
        let frames = guided();
        let (m, crop, _, f) = &frames[2];
        let level = place_through(crop, false, f, m).unwrap();
        // The same file tagged each way, shown as its tag says.
        for tag in [
            Orientation::Normal,
            Orientation::Rotate90,
            Orientation::Rotate180,
            Orientation::Rotate270,
        ] {
            let f = Frame {
                tag,
                lightroom: None,
                ..*f
            };
            let p = place_through(crop, false, &f, m).unwrap();
            assert_eq!((p.turns, p.drawn_in), (0, false), "{tag:?}");
            assert!(near(p.angle, level.angle, 1e-3), "{tag:?}: {p:?}");
            let apart = corners_apart(&p, crop, m, &f);
            assert!(apart < 0.1, "{tag:?}: {apart}");
        }
        // Turned in Lightroom, or turned here and not there: the edit's
        // quarter turns stand it as Lightroom does, and the tilts turn
        // with it.
        for (tag, turn, lightroom, turns) in [
            (Orientation::Normal, 0, Orientation::Rotate90, 3),
            (Orientation::Rotate270, 0, Orientation::Normal, 3),
            (Orientation::Normal, 1, Orientation::Normal, 1),
            (Orientation::Rotate90, 2, Orientation::Rotate180, 1),
        ] {
            let f = Frame {
                tag,
                turn,
                lightroom: Some(lightroom),
                ..*f
            };
            let p = place_through(crop, false, &f, m).unwrap();
            assert_eq!((p.turns, p.drawn_in), (turns, false), "{tag:?} {turn}");
            assert!(near(p.angle, level.angle, 1e-3), "{tag:?} {turn}: {p:?}");
            let apart = corners_apart(&p, crop, m, &f);
            assert!(apart < 0.1, "{tag:?} {turn}: {apart}");
        }
        // Mirrored by its tag and shown so in Lightroom too: the turn
        // goes the other way round.
        let f = Frame {
            tag: Orientation::FlipHorizontal,
            lightroom: Some(Orientation::FlipHorizontal),
            ..*f
        };
        let p = place_through(crop, false, &f, m).unwrap();
        assert!(near(p.angle, -level.angle, 1e-3), "{p:?}");
        assert!(corners_apart(&p, crop, m, &f) < 0.1);
        // Mirrored in Lightroom alone: not carried, as a crop is not.
        let f = Frame {
            tag: Orientation::Normal,
            lightroom: Some(Orientation::FlipHorizontal),
            ..f
        };
        assert_eq!(place_through(crop, false, &f, m), Err(NotPlaced::Mirrored));
        assert_eq!(place_transform(&f, m), Err(NotPlaced::Mirrored));
        // A frame of no size.
        let f = frame((0.0, 0.0), Orientation::Normal);
        assert_eq!(place_through(crop, false, &f, m), Err(NotPlaced::NoSize));
    }

    #[test]
    fn an_upright_past_the_sliders_or_not_of_our_kind_is_refused() {
        let size = (6000.0, 4000.0);
        let f = frame(size, Orientation::Normal);
        let crop = Crop {
            left: 0.4,
            top: 0.4,
            right: 0.6,
            bottom: 0.6,
            angle: 0.0,
        };
        // A tilt of 43, three past the slider's end; a turn of 50.
        let m = as_lightroom_keeps(0.0, 43.0, 0.0, size);
        assert_eq!(
            place_through(&crop, false, &f, &m),
            Err(NotPlaced::PastSliders)
        );
        assert_eq!(place_transform(&f, &m), Err(NotPlaced::PastSliders));
        let m = as_lightroom_keeps(0.0, 0.0, -43.0, size);
        assert_eq!(
            place_through(&crop, false, &f, &m),
            Err(NotPlaced::PastSliders)
        );
        let m = as_lightroom_keeps(50.0, 0.0, 0.0, size);
        assert_eq!(
            place_through(&crop, false, &f, &m),
            Err(NotPlaced::PastSliders)
        );
        // At the sliders' ends it is carried.
        let m = as_lightroom_keeps(0.0, 39.5, 0.0, size);
        let p = place_through(&crop, false, &f, &m).unwrap();
        assert!(near(p.perspective.unwrap().vertical, 39.5, 1e-3), "{p:?}");
        // One axis stretched by three tenths is a stretch of thirty,
        // and Lightroom's frame, which shows the picture's left end,
        // the crop.
        let m = [[1.3, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let p = place_through(&crop, false, &f, &m).unwrap();
        assert_eq!((p.angle, tilts(&p)), (0.0, (0.0, 0.0)), "{p:?}");
        assert!(near(skew(&p).0, 30.0, 1e-4) && skew(&p).1 == 0.0, "{p:?}");
        let c = p.crop;
        assert!(near(c.x, 0.25, 1e-5) && near(c.w, 0.2, 1e-5), "{c:?}");
        assert!(near(c.y, 0.4, 1e-5) && near(c.h, 0.2, 1e-5), "{c:?}");
        let l = place_transform(&f, &m).unwrap();
        assert!(near(l.perspective.stretch, 30.0, 1e-4), "{l:?}");
        let (c, _, _) = l.frame.unwrap();
        assert!(near(c.x, -0.15, 1e-5) && near(c.w, 1.0, 1e-5), "{c:?}");
        // Drawn out to 2.6 times, either way, it is past the slider's
        // end, and so is each axis leaning toward the other by four
        // tenths.
        for m in [
            [[2.6, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            [[1.0, 0.0, 0.0], [0.0, 2.6, 0.0], [0.0, 0.0, 1.0]],
            [[1.0, 0.4, -0.2], [0.4, 1.0, -0.2], [0.0, 0.0, 1.0]],
        ] {
            assert_eq!(
                place_through(&crop, false, &f, &m),
                Err(NotPlaced::PastSliders),
                "{m:?}"
            );
            assert_eq!(place_transform(&f, &m), Err(NotPlaced::PastSliders));
        }
        // One that mirrors the picture is none of ours.
        let m = [[-1.0, 0.0, 1.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        assert_eq!(place_through(&crop, false, &f, &m), Err(NotPlaced::PoorFit));
        assert_eq!(place_transform(&f, &m), Err(NotPlaced::PoorFit));
    }

    #[test]
    fn a_stretch_and_a_shear_stand_with_the_picture_however_the_file_stands() {
        // The tester's sliders, a fifth of a stretch and three degrees
        // of shear, under a crop of the middle: the same rectangle of
        // the file whichever way the file is tagged, turned here, or
        // turned in Lightroom. On a plane that stands a quarter turn
        // round from the file the stretch is the other way and the
        // shear leans the other way.
        let size = (6000.0, 4000.0);
        let m = sliders(
            &[("Horizontal", "-56"), ("Vertical", "16"), ("Scale", "114")],
            size,
            Some(41.0),
        );
        let crop = Crop {
            left: 0.3,
            top: 0.3,
            right: 0.7,
            bottom: 0.7,
            angle: 0.0,
        };
        let level = place_through(&crop, false, &frame(size, Orientation::Normal), &m).unwrap();
        let (stretch, shear) = skew(&level);
        assert!(near(stretch, 21.059, 0.001) && near(shear, 3.098, 0.001));
        for (tag, turn, lightroom, turns) in [
            (Orientation::Rotate90, 0, None, 0),
            (Orientation::Rotate180, 0, None, 0),
            (Orientation::Rotate270, 0, None, 0),
            (Orientation::Normal, 0, Some(Orientation::Rotate90), 3),
            (Orientation::Rotate270, 0, Some(Orientation::Normal), 3),
            (Orientation::Normal, 1, Some(Orientation::Normal), 1),
            (Orientation::Rotate90, 2, Some(Orientation::Rotate180), 1),
            (Orientation::Normal, 0, Some(Orientation::Rotate180), 2),
        ] {
            let f = Frame {
                size,
                catalog: None,
                tag,
                turn,
                lightroom,
            };
            let said = format!("{tag:?} {turn} {lightroom:?}");
            let p = place_through(&crop, false, &f, &m).unwrap();
            assert_eq!((p.turns, p.drawn_in), (turns, false), "{said}");
            let apart = corners_apart(&p, &crop, &m, &f);
            assert!(apart < 0.05, "{said}: {apart}");
            // The plane is the picture as shown, turned by the edit.
            let shown = tag.turned(i32::from(turn));
            let sign = if swaps(shown) != (turns % 2 == 1) {
                -1.0
            } else {
                1.0
            };
            let (s, c) = skew(&p);
            assert!(
                near(s, sign * stretch, 1e-3) && near(c, sign * shear, 1e-3),
                "{said}: {p:?}"
            );
        }
    }

    fn settings(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    /// Settings of the third Guided frame: its Upright, and the crop
    /// Lightroom drew over it first.
    fn guided_settings() -> [(&'static str, &'static str); 6] {
        [
            ("CropTop", "0.141567"),
            ("CropRight", "0.914771"),
            ("CropBottom", "0.872578"),
            ("PerspectiveUpright", "5"),
            ("UprightTransform_5", GUIDED[2].transform),
            ("PerspectiveScale", "100"),
        ]
    }

    /// `words` laid onto an edit already tilted 3 on a file of the
    /// third Guided frame's size, or on one that says none: what became
    /// of the crop and the Transform, and the geometry.
    fn lay(words: &BTreeMap<String, String>, sized: bool) -> ((Cropped, Transformed), Geometry) {
        let stance = Stance {
            orientation: Orientation::Normal,
            size: Some((7728, 5152)),
            mosaic: None,
        };
        let mut edit = Edit::default();
        edit.geometry.vertical = 3.0;
        let did = crop_and_transform_onto(
            &mut edit,
            sized.then_some(&stance),
            words,
            Some((7728.0, 5152.0)),
            None,
            None,
            0,
        );
        (did, edit.geometry)
    }

    /// A crop past the turned picture stays held on it, and is said to
    /// be drawn in, unless Lightroom's own Constrain Crop was off
    /// (`CropConstrainToWarp` 0): then it is carried past the edge as
    /// Lightroom had it. A crop on the picture is the same either way.
    #[test]
    fn a_crop_past_the_edge_is_let_past_only_where_lightroom_did() {
        let words = |angle: &str, warp: Option<&str>| {
            let mut w: BTreeMap<String, String> = [
                ("CropLeft", "0"),
                ("CropTop", "0"),
                ("CropRight", "1"),
                ("CropBottom", "1"),
                ("CropAngle", angle),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
            if let Some(v) = warp {
                w.insert("CropConstrainToWarp".into(), v.into());
            }
            w
        };
        let (sw, sh) = (7728.0, 5152.0);
        // Onto an edit with no perspective of its own.
        let lay = |words: &BTreeMap<String, String>| {
            let stance = Stance {
                orientation: Orientation::Normal,
                size: Some((7728, 5152)),
                mosaic: None,
            };
            let mut edit = Edit::default();
            let did = crop_and_transform_onto(&mut edit, Some(&stance), words, None, None, None, 0);
            (did, edit.geometry)
        };
        // Ticked, Lightroom held it: what is past the edge is drawn in.
        let ((cropped, _), g) = lay(&words("5", Some("1")));
        let held = Cropped::Carried {
            drawn_in: true,
            past_edge: false,
        };
        assert_eq!(cropped, held);
        assert!(!cropped.past_edge());
        assert!(!g.past_edge && g.fits(&g.crop.unwrap(), sw, sh));
        // Unticked is a 0 in a sidecar and no key in a catalog.
        for free in [None, Some("0")] {
            let ((cropped, _), g) = lay(&words("5", free));
            let past = Cropped::Carried {
                drawn_in: false,
                past_edge: true,
            };
            assert_eq!(cropped, past, "{free:?}");
            assert!(cropped.past_edge(), "{free:?}");
            let c = g.crop.unwrap();
            assert!(g.past_edge && !g.fits(&c, sw, sh) && g.holds(&c, sw, sh));
            assert!(c.x < 0.0 && c.w > 1.0, "{free:?} {c:?}");
        }
        // On the picture, the switch stays off whatever Lightroom's was.
        let mut on = words("0", Some("0"));
        on.insert("CropRight".into(), "0.5".into());
        let ((cropped, _), g) = lay(&on);
        assert_eq!(cropped, ON);
        assert!(!cropped.past_edge() && !g.past_edge);
    }

    /// The copies of the chart a32__Vp060 in the test catalogue, by the
    /// settings the catalog keeps of them: Constrain Crop ticked, which
    /// it writes as a 1, and unticked again with the crop left where the
    /// tick had put it, which it writes as no key at all. Lightroom
    /// exports the two alike, 1572 by 1048 of the 1800 by 1200.
    #[test]
    fn a_crop_the_catalog_holds_on_the_picture_comes_the_same_ticked_or_not() {
        let lay = |pairs: &[(&str, &str)]| {
            let stance = Stance {
                orientation: Orientation::Normal,
                size: Some((1800, 1200)),
                mosaic: None,
            };
            let mut edit = Edit::default();
            let did = crop_and_transform_onto(
                &mut edit,
                Some(&stance),
                &settings(pairs),
                Some((1800.0, 1200.0)),
                None,
                Some(35.0),
                0,
            );
            (did, edit.geometry)
        };
        let ticked = [
            ("PerspectiveVertical", "60"),
            ("CropLeft", "0.063344"),
            ("CropTop", "0.126687"),
            ("CropRight", "0.936656"),
            ("CropConstrainToWarp", "1"),
        ];
        // With no crop over it Lightroom exports the whole frame, blank
        // corners and all.
        let (did, g) = lay(&ticked[..1]);
        assert_eq!(did, (Cropped::WholePastEdge, Transformed::Carried));
        assert!(did.0.past_edge());
        let c = g.crop.unwrap();
        assert!(g.past_edge && !g.fits(&c, 1800.0, 1200.0), "{g:?}");
        assert!(
            near(c.w * 1800.0, 1800.0, 0.5) && near(c.h * 1200.0, 1200.0, 0.5),
            "{c:?}"
        );
        let (held, unticked) = (lay(&ticked), lay(&ticked[..4]));
        assert_eq!(held, unticked);
        let (did, g) = held;
        assert_eq!(did, (ON, Transformed::Carried));
        let c = g.crop.unwrap();
        assert!(!g.past_edge && g.fits(&c, 1800.0, 1200.0));
        assert!(
            near(c.w * 1800.0, 1572.0, 0.5) && near(c.h * 1200.0, 1048.0, 0.5),
            "{c:?}"
        );
    }

    #[test]
    fn settings_with_a_transform_lay_their_crop_through_it() {
        let cropped = guided_settings();
        // Both carried: the crop, and the turn and the perspective it
        // stands in.
        let (did, g) = lay(&settings(&cropped), true);
        assert_eq!(did, (ON, Transformed::Carried));
        assert!(
            near(g.angle, -1.125, 0.001) && near(g.vertical, 0.666, 0.001),
            "{g:?}"
        );
        assert!(
            near(g.horizontal, 0.966, 0.001) && g.crop.is_some(),
            "{g:?}"
        );
        assert!(g.stretch == 0.0 && near(g.shear, -0.124, 0.001), "{g:?}");
        // The Upright alone: Lightroom's settings hold no crop, and
        // its whole frame, which lies on the picture, is ours.
        let (did, alone) = lay(&settings(&cropped[3..]), true);
        assert_eq!(did, (Cropped::None, Transformed::Carried));
        assert_eq!(
            (alone.angle, alone.vertical, alone.horizontal),
            (g.angle, g.vertical, g.horizontal)
        );
        assert_eq!((alone.stretch, alone.shear), (g.stretch, g.shear));
        assert!(alone.crop.is_some_and(|c| near(c.w, 0.9658, 0.001)));
        // A Transform slider over it: the two are one transform, the
        // frame under a Scale of 114 the smaller by as much, the turn
        // and the perspective the same.
        let mut words = settings(&cropped[3..]);
        words.insert("PerspectiveScale".into(), "114".into());
        let (did, g) = lay(&words, true);
        assert_eq!(did, (Cropped::None, Transformed::Carried));
        assert!(
            near(g.angle, alone.angle, 1e-4) && near(g.vertical, alone.vertical, 1e-4),
            "{g:?}"
        );
        assert!(
            near(g.stretch, alone.stretch, 1e-4) && near(g.shear, alone.shear, 1e-4),
            "{g:?}"
        );
        assert!(
            g.crop.is_some_and(|c| near(c.w, 0.9659 / 1.14, 0.0005)),
            "{g:?}"
        );
        // The sliders with no Upright under them are a Transform too.
        let mut words = settings(&cropped[..3]);
        words.insert("PerspectiveScale".into(), "114".into());
        assert_eq!(lay(&words, true).0, (ON, Transformed::Carried));
        // Settings with neither.
        assert_eq!(
            lay(&settings(&[("Exposure2012", "0.5")]), true).0,
            (Cropped::None, Transformed::None)
        );
    }

    #[test]
    fn a_transform_not_carried_leaves_the_crop_laid_without_it() {
        let cropped = guided_settings();
        let carried = ON;
        // A slider that does not read holds the Upright back with it:
        // the crop is laid as with none, the edit's tilt as it was.
        let mut words = settings(&cropped);
        words.insert("PerspectiveScale".into(), "1140".into());
        let (did, g) = lay(&words, true);
        let unread = "its Transform sliders do not read";
        assert_eq!(did, (carried.clone(), Transformed::Not(unread.into())));
        assert_eq!((g.angle, g.vertical, g.horizontal), (0.0, 3.0, 0.0));
        // An Upright past the sliders is named for it, and one that
        // mirrors the picture.
        for (transform, why) in [
            (
                "2.6,0,0,0,1,0,0,0,1",
                "its Transform is past what the sliders reach",
            ),
            (
                "-1,0,1,0,1,0,0,0,1",
                "its Transform can't be made with the sliders",
            ),
        ] {
            let mut words = settings(&cropped);
            words.insert("UprightTransform_5".into(), transform.into());
            let (did, g) = lay(&words, true);
            assert_eq!(did, (carried.clone(), Transformed::Not(why.into())));
            assert_eq!((g.angle, g.vertical, g.stretch), (0.0, 3.0, 0.0));
        }
        // A file that says no size carries neither, with a crop or
        // with none.
        let no_size = "its file says no size";
        let (did, g) = lay(&settings(&cropped), false);
        assert_eq!(
            did,
            (
                Cropped::Not(no_size.into()),
                Transformed::Not(no_size.into())
            )
        );
        assert_eq!(g.vertical, 3.0);
        assert_eq!(
            lay(&settings(&cropped[3..]), false).0,
            (Cropped::None, Transformed::Not(no_size.into()))
        );
        // Nor does a crop that does not read.
        let mut words = settings(&cropped);
        words.insert("CropAngle".into(), "nan".into());
        let unread = "its crop does not read";
        assert_eq!(
            lay(&words, true).0,
            (Cropped::Not(unread.into()), Transformed::Not(unread.into()))
        );
    }
}
